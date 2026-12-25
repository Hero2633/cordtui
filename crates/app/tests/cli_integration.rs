use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use clap::Parser;
use cordtui_app::cli::Cli;
use cordtui_app::config::{
    AppConfig, DEFAULT_SYSTEM_DAEMON_SOCKET, EnvVars, load_config_with_env, save_app_config,
};
use cordtui_app::{format_daemon_connect_error, run_with_config};
use cordtui_backend_daemon::frame::{CTL_WRITE_TIMEOUT, read_ctl_frame, write_ctl_frame};
use cordtui_domain::{
    BackendCapabilities, BackendError, CoreBackend, CtlEnvelope, CtlMessage, CtlRequest,
    CtlResponse, MockBackend, MockProfileStore, ProfileStore,
};
use tokio::net::UnixListener;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "cordtui-app-it-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self { path: dir }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn config_loading_zero_config_defaults_and_0600_persistence() {
    let tmp = TempDirGuard::new("cfg");
    let xdg_cfg = tmp.path().join("xdg-config");
    let xdg_state = tmp.path().join("xdg-state");
    let sys_cfg = tmp.path().join("etc-cordtui").join("app.toml");
    fs::create_dir_all(sys_cfg.parent().expect("sys parent")).expect("mkdir sys");

    let env = EnvVars {
        xdg_config_home: Some(xdg_cfg.clone()),
        xdg_state_home: Some(xdg_state.clone()),
        home: Some(tmp.path().join("home")),
        ..EnvVars::default()
    };

    // 1. 无任何 app.toml 时直接返回零配置默认值，且不强制创建文件。
    let cli = Cli::try_parse_from(["cordtui"]).expect("parse cli");
    let default_cfg = load_config_with_env(&cli, &env, Some(&sys_cfg)).expect("load defaults");
    assert_eq!(default_cfg.config_path, None);
    assert_eq!(
        default_cfg.backend.socket,
        PathBuf::from(DEFAULT_SYSTEM_DAEMON_SOCKET)
    );
    assert_eq!(
        default_cfg.logging.file,
        xdg_state.join("cordtui").join("cordtui.log")
    );
    assert!(!xdg_cfg.join("cordtui").join("app.toml").exists());

    // 2. 存在系统可选配置且用户配置缺失时自动回退系统配置。
    fs::write(
        &sys_cfg,
        r#"
[backend]
socket = "/run/cordtui/custom.sock"

[ui]
mouse_enabled = false
delay_test_timeout_ms = 4200
"#,
    )
    .expect("write sys cfg");

    let fallback_cfg = load_config_with_env(&cli, &env, Some(&sys_cfg)).expect("load sys fallback");
    assert_eq!(fallback_cfg.config_path.as_deref(), Some(sys_cfg.as_path()));
    assert_eq!(
        fallback_cfg.backend.socket,
        PathBuf::from("/run/cordtui/custom.sock")
    );
    assert!(!fallback_cfg.ui.mouse_enabled);
    assert_eq!(fallback_cfg.ui.delay_test_timeout_ms, 4200);

    // 3. save_app_config 保持 0600 权限与往返一致。
    let user_cfg_path = xdg_cfg.join("cordtui").join("app.toml");
    let mut to_save = AppConfig::default_for_env(&env);
    to_save.ui.delay_test_url = Some("https://example.com/generate_204".to_owned());
    save_app_config(&user_cfg_path, &to_save).expect("save app.toml");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&user_cfg_path)
            .expect("stat saved app.toml")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "app.toml must be written with 0600 mode");
    }

    let reloaded = load_config_with_env(&cli, &env, Some(&sys_cfg)).expect("reload user config");
    assert_eq!(
        reloaded.config_path.as_deref(),
        Some(user_cfg_path.as_path())
    );
    assert_eq!(
        reloaded.ui.delay_test_url.as_deref(),
        Some("https://example.com/generate_204")
    );

    // 4. 显式指定不存在的 --config 时报错，而不是静默回退。
    let missing_cli = Cli::try_parse_from([
        "cordtui",
        "--config",
        tmp.path().join("missing.toml").to_str().expect("utf8 path"),
    ])
    .expect("parse missing cli");
    assert!(load_config_with_env(&missing_cli, &env, Some(&sys_cfg)).is_err());
}

#[test]
fn daemon_connect_error_formats_bilingual_hints() {
    let sock = Path::new("/run/cordtui/ctl.sock");
    let missing_err = BackendError::Unreachable {
        message: "No such file or directory (os error 2)".into(),
    };
    let missing_msg = format_daemon_connect_error(sock, &missing_err);
    assert!(missing_msg.contains("systemctl status cordd"));
    assert!(missing_msg.contains("cordd 守护进程未运行"));

    let perm_err = BackendError::Unreachable {
        message: "Permission denied (os error 13)".into(),
    };
    let perm_msg = format_daemon_connect_error(sock, &perm_err);
    assert!(perm_msg.contains("cordtui"));
    assert!(perm_msg.contains("权限不足"));
    assert!(perm_msg.contains("Permission denied"));
}

#[tokio::test]
async fn daemon_cli_status_mode_switch_and_profile_commands_via_unix_socket() {
    let tmp = TempDirGuard::new("daemon-cli");
    let sock_path = tmp.path().join("ctl.sock");
    let listener = UnixListener::bind(&sock_path).expect("bind mock cordd socket");

    let mock_backend = MockBackend::with_daemon_sample_data();
    let mock_profiles = MockProfileStore::new();
    let imported = mock_profiles
        .import_url(
            "Daemon Sub",
            "https://example.com/sub.yaml?token=secret-123",
        )
        .await
        .expect("seed mock profile");

    let server_task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let backend = mock_backend.clone();
            let profiles = mock_profiles.clone();
            tokio::spawn(async move {
                let Ok(env) = read_ctl_frame(&mut stream).await else {
                    return;
                };
                let CtlMessage::Request(req) = env.message else {
                    return;
                };
                let resp = match req {
                    CtlRequest::GetCapabilities => {
                        CtlResponse::Capabilities(BackendCapabilities::daemon_native())
                    }
                    CtlRequest::Version => {
                        CtlResponse::Version(backend.version().await.expect("version"))
                    }
                    CtlRequest::RuntimeInfo => {
                        CtlResponse::RuntimeInfo(backend.runtime_info().await.expect("runtime"))
                    }
                    CtlRequest::General => {
                        CtlResponse::General(backend.general().await.expect("general"))
                    }
                    CtlRequest::PatchGeneral { patch } => {
                        backend.patch_general(patch).await.expect("patch");
                        CtlResponse::Ack
                    }
                    CtlRequest::Proxies => {
                        CtlResponse::Proxies(backend.proxies().await.expect("proxies"))
                    }
                    CtlRequest::ConnectionsSnapshot => CtlResponse::Connections(
                        backend.connections_snapshot().await.expect("conns"),
                    ),
                    CtlRequest::ProfileList => {
                        CtlResponse::Profiles(profiles.list_profiles().await.expect("profiles"))
                    }
                    other => CtlResponse::Error(
                        BackendError::Protocol {
                            message: format!("unexpected test request: {other:?}"),
                        }
                        .into(),
                    ),
                };
                let _ = write_ctl_frame(
                    &mut stream,
                    &CtlEnvelope::response(env.id, resp),
                    CTL_WRITE_TIMEOUT,
                )
                .await;
            });
        }
    });

    // 1. status 文本输出包含 Backend: daemon、Engine: running 与 Uptime
    let cli = Cli::try_parse_from([
        "cordtui",
        "--socket",
        sock_path.to_str().expect("utf8 sock"),
        "status",
    ])
    .expect("parse daemon status cli");
    let cfg = load_config_with_env(&cli, &EnvVars::default(), None).expect("load daemon cfg");
    let mut text_buf = Vec::new();
    run_with_config(&cli, &cfg, &mut text_buf)
        .await
        .expect("daemon status text ok");
    let text_out = String::from_utf8(text_buf).expect("utf8");
    assert!(text_out.contains("Backend:     daemon"));
    assert!(text_out.contains("Engine:      running"));
    assert!(text_out.contains("Uptime:"));

    // 2. status --json 输出包含 backend_mode / engine_state / started_at_unix / uptime_secs
    let json_cli = Cli::try_parse_from([
        "cordtui",
        "--socket",
        sock_path.to_str().expect("utf8 sock"),
        "status",
        "--json",
    ])
    .expect("parse daemon status --json cli");
    let mut json_buf = Vec::new();
    run_with_config(&json_cli, &cfg, &mut json_buf)
        .await
        .expect("daemon status --json ok");
    let json_out = String::from_utf8(json_buf).expect("utf8");
    assert!(json_out.contains("\"backend_mode\": \"daemon\""));
    assert!(json_out.contains("\"engine_state\": \"running\""));
    assert!(json_out.contains("\"started_at_unix\": 1700000000"));

    // 3. mode 切换成功
    let mode_cli = Cli::try_parse_from([
        "cordtui",
        "--socket",
        sock_path.to_str().expect("utf8 sock"),
        "mode",
        "global",
    ])
    .expect("parse mode cli");
    let mut mode_buf = Vec::new();
    run_with_config(&mode_cli, &cfg, &mut mode_buf)
        .await
        .expect("mode global ok");

    // 4. profile list 通过 DaemonProfileStore 走 ctl.sock 返回并保持脱敏
    let list_cli = Cli::try_parse_from([
        "cordtui",
        "--socket",
        sock_path.to_str().expect("utf8 sock"),
        "profile",
        "list",
    ])
    .expect("parse daemon profile list cli");
    let mut list_buf = Vec::new();
    run_with_config(&list_cli, &cfg, &mut list_buf)
        .await
        .expect("daemon profile list ok");
    let list_out = String::from_utf8(list_buf).expect("utf8");
    assert!(list_out.contains(&imported.id));
    assert!(list_out.contains("Daemon Sub"));
    assert!(!list_out.contains("secret-123"));

    server_task.abort();
}

#[test]
fn binary_reports_bilingual_hint_when_cordd_socket_missing() {
    let tmp = TempDirGuard::new("missing-sock");
    let missing_sock = tmp.path().join("nope.sock");
    let output = Command::new(env!("CARGO_BIN_EXE_cordtui"))
        .args([
            "--socket",
            missing_sock.to_str().expect("utf8 sock"),
            "status",
        ])
        .output()
        .expect("run cordtui binary");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("systemctl status cordd"), "stderr={stderr}");
}
