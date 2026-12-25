use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use clap::Parser;
use cordtui_app::cli::Cli;
use cordtui_app::config::{
    AppConfig, DeploymentMode, EnvVars, ensure_config_file, load_config_with_env, save_app_config,
};
use cordtui_app::run_with_config;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cordtui-app-it-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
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

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    authorization: Option<String>,
    body: String,
}

#[derive(Debug)]
struct MockState {
    expected_secret: String,
    mode: String,
    tun_enable: bool,
    selected_proxy: String,
    sub_version: u32,
    fail_second_sub: bool,
    leak_secret_in_error: bool,
    reloaded_bodies: Vec<String>,
    requests: Vec<RecordedRequest>,
}

struct MockHttpServer {
    addr: SocketAddr,
    state: Arc<Mutex<MockState>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockHttpServer {
    fn start(expected_secret: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        listener
            .set_nonblocking(true)
            .expect("set listener nonblocking");
        let addr = listener.local_addr().expect("get local addr");

        let state = Arc::new(Mutex::new(MockState {
            expected_secret: expected_secret.to_owned(),
            mode: "rule".to_owned(),
            tun_enable: false,
            selected_proxy: "HK-01".to_owned(),
            sub_version: 1,
            fail_second_sub: false,
            leak_secret_in_error: false,
            reloaded_bodies: Vec::new(),
            requests: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let thread_state = Arc::clone(&state);
        let thread_stop = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        handle_connection(stream, &thread_state);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            state,
            stop,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().expect("lock state").requests.clone()
    }

    fn reloaded_bodies(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("lock state")
            .reloaded_bodies
            .clone()
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<MockState>>) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_owned();
    let target = parts[1].to_owned();

    let mut headers: HashMap<String, String> = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body_bytes = vec![0_u8; content_len];
    if content_len > 0 && reader.read_exact(&mut body_bytes).is_err() {
        return;
    }
    let body = String::from_utf8_lossy(&body_bytes).into_owned();
    let auth = headers.get("authorization").cloned();

    let (status, extra_headers, resp_body) = {
        let mut guard = state.lock().expect("lock mock state");
        guard.requests.push(RecordedRequest {
            method: method.clone(),
            target: target.clone(),
            authorization: auth.clone(),
            body: body.clone(),
        });

        let path_only = target.split('?').next().unwrap_or(&target);
        if path_only.starts_with("/sub/") {
            if path_only == "/sub/ok" {
                let yaml = format!(
                    "mixed-port: 7890\nmode: rule\nexternal-controller: 0.0.0.0:9999\nsecret: remote-override-attempt\nproxies:\n  - name: node-v{}\n    type: direct\n",
                    guard.sub_version
                );
                (
                    "200 OK",
                    vec![
                        ("Content-Type", "text/yaml; charset=utf-8".to_owned()),
                        (
                            "Subscription-Userinfo",
                            "upload=1024; download=2048; total=1048576; expire=1900000000"
                                .to_owned(),
                        ),
                    ],
                    yaml,
                )
            } else if path_only == "/sub/flaky" {
                if guard.fail_second_sub {
                    (
                        "500 Internal Server Error",
                        vec![("Content-Type", "text/plain".to_owned())],
                        "upstream failure for https://sub.example.com/sub/flaky?token=flaky-secret-token-888"
                            .to_owned(),
                    )
                } else {
                    (
                        "200 OK",
                        vec![("Content-Type", "text/yaml; charset=utf-8".to_owned())],
                        "mixed-port: 7890\nmode: rule\nproxies: []\n".to_owned(),
                    )
                }
            } else {
                (
                    "404 Not Found",
                    vec![("Content-Type", "text/plain".to_owned())],
                    "not found".to_owned(),
                )
            }
        } else {
            let expected_auth = format!("Bearer {}", guard.expected_secret);
            if !guard.expected_secret.is_empty() && auth.as_deref() != Some(expected_auth.as_str())
            {
                let msg = if guard.leak_secret_in_error {
                    format!(
                        "{{\"message\":\"invalid bearer token: expected {}\"}}",
                        guard.expected_secret
                    )
                } else {
                    "{\"message\":\"unauthorized\"}".to_owned()
                };
                (
                    "401 Unauthorized",
                    vec![("Content-Type", "application/json".to_owned())],
                    msg,
                )
            } else if guard.leak_secret_in_error && path_only == "/version" {
                (
                    "500 Internal Server Error",
                    vec![("Content-Type", "application/json".to_owned())],
                    format!(
                        "{{\"message\":\"internal error with secret {}\"}}",
                        guard.expected_secret
                    ),
                )
            } else {
                match (method.as_str(), path_only) {
                    ("GET", "/version") => (
                        "200 OK",
                        vec![("Content-Type", "application/json".to_owned())],
                        r#"{"version":"concord-0.9.1","meta":true}"#.to_owned(),
                    ),
                    ("GET", "/configs") => (
                        "200 OK",
                        vec![("Content-Type", "application/json".to_owned())],
                        format!(
                            r#"{{"mode":"{}","log-level":"info","mixed-port":7890,"allow-lan":false,"ipv6":true,"tun":{{"enable":{},"device":"utun0"}}}}"#,
                            guard.mode, guard.tun_enable
                        ),
                    ),
                    ("PATCH", "/configs") => {
                        if body.contains("\"global\"") {
                            guard.mode = "global".to_owned();
                        } else if body.contains("\"direct\"") {
                            guard.mode = "direct".to_owned();
                        } else if body.contains("\"rule\"") {
                            guard.mode = "rule".to_owned();
                        }
                        if body.contains("\"enable\":true") {
                            guard.tun_enable = true;
                        } else if body.contains("\"enable\":false") {
                            guard.tun_enable = false;
                        }
                        ("204 No Content", Vec::new(), String::new())
                    }
                    ("PUT", "/configs") => {
                        guard.reloaded_bodies.push(body.clone());
                        ("204 No Content", Vec::new(), String::new())
                    }
                    ("GET", "/proxies") => (
                        "200 OK",
                        vec![("Content-Type", "application/json".to_owned())],
                        format!(
                            r#"{{"proxies":{{"Proxy":{{"name":"Proxy","type":"Selector","now":"{}","all":["HK-01","JP-01"]}},"HK-01":{{"name":"HK-01","type":"Shadowsocks","udp":true,"alive":true}},"JP-01":{{"name":"JP-01","type":"Shadowsocks","udp":true,"alive":true}}}}}}"#,
                            guard.selected_proxy
                        ),
                    ),
                    ("PUT", "/proxies/Proxy") => {
                        if body.contains("JP-01") {
                            guard.selected_proxy = "JP-01".to_owned();
                        } else if body.contains("HK-01") {
                            guard.selected_proxy = "HK-01".to_owned();
                        }
                        ("204 No Content", Vec::new(), String::new())
                    }
                    ("GET", "/connections") => (
                        "200 OK",
                        vec![("Content-Type", "application/json".to_owned())],
                        r#"{"downloadTotal":4096,"uploadTotal":2048,"connections":[{"id":"c-1","metadata":{"network":"tcp","host":"example.com","destinationIP":"93.184.216.34","destinationPort":"443"},"upload":512,"download":1024,"start":"2026-01-01T00:00:00Z","chains":["Proxy","HK-01"],"rule":"MATCH"}]}"#
                            .to_owned(),
                    ),
                    _ => (
                        "404 Not Found",
                        vec![("Content-Type", "application/json".to_owned())],
                        r#"{"message":"not found"}"#.to_owned(),
                    ),
                }
            }
        }
    };

    let mut response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp_body.len()
    );
    for (k, v) in extra_headers {
        response.push_str(&format!("{k}: {v}\r\n"));
    }
    response.push_str("\r\n");
    response.push_str(&resp_body);
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn create_fake_concord_script(dir: &Path) -> PathBuf {
    let script_path = dir.join("fake-concord.sh");
    let script = r#"#!/bin/sh
if [ "$1" != "-t" ] || [ "$2" != "-c" ] || [ -z "$3" ]; then
  echo '{"error":"invalid arguments"}'
  exit 2
fi
if [ ! -f "$3" ]; then
  echo '{"error":"missing config file"}'
  exit 1
fi
echo '{"warnings":[{"level":"warn","code":"DEPRECATED_KEY","path":"dns","message":"fake-ip-filter uses legacy syntax"}]}'
exit 0
"#;
    fs::write(&script_path, script).expect("write fake concord script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
            .expect("chmod fake concord");
    }
    script_path
}

#[test]
fn config_loading_defaults_fallbacks_and_0600_persistence() {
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

    // 1. 无任何配置文件时回退安全默认值。
    let cli = Cli::try_parse_from(["cordtui"]).expect("parse cli");
    let default_cfg = load_config_with_env(&cli, &env, Some(&sys_cfg)).expect("load defaults");
    assert_eq!(default_cfg.config_path, None);
    assert_eq!(default_cfg.backend.controller, "http://127.0.0.1:9090");
    assert_eq!(default_cfg.backend.controller_addr, "127.0.0.1:9090");
    assert_eq!(default_cfg.backend.deployment, DeploymentMode::User);
    assert_eq!(
        default_cfg.logging.file,
        xdg_state.join("cordtui").join("cordtui.log")
    );

    // 2. 存在系统配置且用户配置缺失时自动回退系统配置。
    fs::write(
        &sys_cfg,
        r#"
[backend]
mode = "rest"
controller = "http://127.0.0.1:9191/"
secret = "sys-secret"
deployment = "system"

[ui]
mouse_enabled = false
delay_test_timeout_ms = 4200
"#,
    )
    .expect("write sys cfg");

    let fallback_cfg = load_config_with_env(&cli, &env, Some(&sys_cfg)).expect("load sys fallback");
    assert_eq!(fallback_cfg.config_path.as_deref(), Some(sys_cfg.as_path()));
    assert_eq!(fallback_cfg.backend.controller, "http://127.0.0.1:9191");
    assert_eq!(fallback_cfg.backend.controller_addr, "127.0.0.1:9191");
    assert_eq!(fallback_cfg.backend.deployment, DeploymentMode::System);
    assert_eq!(
        fallback_cfg.backend.store_paths.active_config_path,
        PathBuf::from("/etc/cordtui/active.yaml")
    );
    assert!(!fallback_cfg.ui.mouse_enabled);
    assert_eq!(fallback_cfg.ui.delay_test_timeout_ms, 4200);

    // 3. 保存配置为 0600 权限并验证往返一致与 ensure_config_file 幂等性。
    let user_cfg_path = xdg_cfg.join("cordtui").join("app.toml");
    let mut to_save = AppConfig::default_for_env(&env);
    to_save.backend.secret = Some("roundtrip-secret".to_owned());
    to_save.ui.delay_test_url = Some("https://example.com/generate_204".to_owned());

    assert!(ensure_config_file(&user_cfg_path, &to_save).expect("create config"));
    assert!(!ensure_config_file(&user_cfg_path, &to_save).expect("second ensure no-op"));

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
    assert_eq!(reloaded.backend.secret.as_deref(), Some("roundtrip-secret"));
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

    // 5. save_app_config 可安全覆盖已有普通文件。
    to_save.logging.level = "debug".to_owned();
    save_app_config(&user_cfg_path, &to_save).expect("overwrite config");
    let reloaded2 = load_config_with_env(&cli, &env, Some(&sys_cfg)).expect("reload overwritten");
    assert_eq!(reloaded2.logging.level, "debug");
}

#[tokio::test]
async fn end_to_end_cli_commands_and_redaction() {
    let secret = "ctrl-secret-do-not-leak-777";
    let server = MockHttpServer::start(secret);
    let tmp = TempDirGuard::new("e2e");
    let concord_bin = create_fake_concord_script(tmp.path());

    let config_dir = tmp.path().join("cfg");
    let state_dir = tmp.path().join("state");
    let active_yaml = config_dir.join("runtime").join("active.yaml");
    let app_toml_path = config_dir.join("app.toml");
    fs::create_dir_all(&config_dir).expect("mkdir cfg");

    fs::write(
        &app_toml_path,
        format!(
            r#"
[backend]
mode = "rest"
controller = "{}"
secret = "{secret}"
concord_bin = "{}"
config_dir = "{}"
state_dir = "{}"
active_config_path = "{}"
"#,
            server.base_url(),
            concord_bin.display(),
            config_dir.display(),
            state_dir.display(),
            active_yaml.display(),
        ),
    )
    .expect("write app.toml");

    let run_cmd = |args: &[&str]| {
        let mut full = vec!["cordtui", "--config", app_toml_path.to_str().expect("utf8")];
        full.extend_from_slice(args);
        let cli = Cli::try_parse_from(full).expect("parse cli");
        let cfg = load_config_with_env(&cli, &EnvVars::default(), None).expect("load cfg");
        async move {
            let mut buf = Vec::new();
            let res = run_with_config(&cli, &cfg, &mut buf).await;
            (res, String::from_utf8(buf).expect("utf8 stdout"))
        }
    };

    // 1. status（文本 & JSON）
    let (res, out) = run_cmd(&["status"]).await;
    res.expect("status ok");
    assert!(out.contains("concord-0.9.1"));
    assert!(out.contains("Mode:        rule"));
    assert!(out.contains("TUN:         off"));
    assert!(out.contains("Mixed Port:  7890"));
    assert!(out.contains("Connections: 1 active"));
    assert!(out.contains("Proxy [Selector] -> HK-01"));
    assert!(!out.contains(secret));

    let (res, json_out) = run_cmd(&["status", "--json"]).await;
    res.expect("status --json ok");
    assert!(json_out.contains("\"version\": \"concord-0.9.1\""));
    assert!(json_out.contains("\"mode\": \"rule\""));
    assert!(json_out.contains("\"mixed_port\": 7890"));
    assert!(json_out.contains("\"active\": 1"));
    assert!(json_out.contains("\"name\": \"Proxy\""));
    assert!(!json_out.contains(secret));

    // 2. mode / switch / tun
    let (res, out) = run_cmd(&["mode", "global"]).await;
    res.expect("mode global");
    assert!(out.contains("global"));

    let (res, out) = run_cmd(&["switch", "Proxy", "JP-01"]).await;
    res.expect("switch proxy");
    assert!(out.contains("JP-01"));

    let (res, out) = run_cmd(&["tun", "on"]).await;
    res.expect("tun on");
    assert!(out.contains("on"));

    let (res, out) = run_cmd(&["status"]).await;
    res.expect("status after mutations");
    assert!(out.contains("Mode:        global"));
    assert!(out.contains("TUN:         on"));
    assert!(out.contains("Proxy [Selector] -> JP-01"));

    // 3. 无激活配置时 profile reload 给出清晰提示
    let (res, _) = run_cmd(&["profile", "reload"]).await;
    let err = res.expect_err("reload without active should fail");
    assert!(err.to_string().contains("no active profile"));

    // 4. profile import-file -> list -> validate -> activate -> reload
    let local_yaml = tmp.path().join("local-sub.yaml");
    fs::write(&local_yaml, "mixed-port: 7890\nmode: rule\nproxies: []\n")
        .expect("write local yaml");
    let (res, out) = run_cmd(&[
        "profile",
        "import-file",
        "Local Office",
        local_yaml.to_str().expect("utf8"),
    ])
    .await;
    res.expect("import-file ok");
    assert!(out.contains("Local Office"));

    let local_id = extract_id_from_output(&out).expect("extract local profile id");

    let (res, out) = run_cmd(&["profile", "validate", &local_id]).await;
    res.expect("validate ok");
    assert!(out.contains("1 warning(s)"));
    assert!(out.contains("DEPRECATED_KEY"));

    let (res, out) = run_cmd(&["profile", "activate", &local_id]).await;
    res.expect("activate ok");
    assert!(out.contains("Activated and reloaded"));
    assert!(out.contains("DEPRECATED_KEY"));
    assert!(active_yaml.exists());

    // 确认落盘的 active.yaml 保护了本地 external-controller 与 secret。
    let active_content = fs::read_to_string(&active_yaml).expect("read active.yaml");
    assert!(active_content.contains(&server.addr.to_string()));
    assert!(active_content.contains(secret));
    assert_eq!(server.reloaded_bodies().len(), 1);

    // 无参 reload 重新构建并热重载当前激活配置。
    let (res, out) = run_cmd(&["profile", "reload"]).await;
    res.expect("reload active ok");
    assert!(out.contains(&local_id));
    assert_eq!(server.reloaded_bodies().len(), 2);

    // 5. profile import-url（含敏感 query token）与脱敏展示
    let ok_sub_token = "super-secret-sub-token-999";
    let ok_sub_url = format!(
        "{}/sub/ok?token={ok_sub_token}&flag=clash",
        server.base_url()
    );
    let (res, out) = run_cmd(&["profile", "import-url", "Primary Sub", &ok_sub_url]).await;
    res.expect("import-url ok");
    assert!(
        !out.contains(ok_sub_token),
        "import output leaked sub token"
    );
    assert!(out.contains("?<redacted>"));
    let ok_sub_id = extract_id_from_output(&out).expect("extract ok sub id");

    let flaky_token = "flaky-secret-token-888";
    let flaky_url = format!("{}/sub/flaky?token={flaky_token}", server.base_url());
    let (res, out) = run_cmd(&["profile", "import-url", "Backup Sub", &flaky_url]).await;
    res.expect("import-url flaky ok");
    assert!(!out.contains(flaky_token));
    let flaky_id = extract_id_from_output(&out).expect("extract flaky id");

    // 激活远端订阅 Primary Sub
    let (res, _) = run_cmd(&["profile", "activate", &ok_sub_id]).await;
    res.expect("activate remote sub");
    assert_eq!(server.reloaded_bodies().len(), 3);

    // list 展示中不得出现任何 token 明文
    let (res, list_out) = run_cmd(&["profile", "list"]).await;
    res.expect("profile list ok");
    assert!(list_out.contains(&format!("* {ok_sub_id}")));
    assert!(!list_out.contains(ok_sub_token));
    assert!(!list_out.contains(flaky_token));

    // 6. 批量 profile update：一个成功（且为激活项，触发自动 reload）、一个失败（不泄露 token 且汇总汇报）
    {
        let mut guard = server.state.lock().expect("lock state");
        guard.sub_version = 2;
        guard.fail_second_sub = true;
    }

    let (res, update_out) = run_cmd(&["profile", "update"]).await;
    let update_err = res.expect_err("partial failure should return non-zero error");
    assert!(update_out.contains("Updated profile 'Primary Sub'"));
    assert!(update_out.contains("Failed to update profile 'Backup Sub'"));
    assert!(update_out.contains("Rebuilt and reloaded active profile"));
    assert!(update_out.contains("Update summary: 1 succeeded, 1 failed"));
    assert!(!update_out.contains(flaky_token));
    assert!(!update_out.contains(ok_sub_token));
    assert!(!update_out.contains(secret));
    assert!(!update_err.to_string().contains(flaky_token));
    assert!(!update_err.to_string().contains(secret));
    assert_eq!(
        server.reloaded_bodies().len(),
        4,
        "updating active remote profile must trigger reload"
    );

    // 验证 active.yaml 已更新为 v2 且远端伪造的 external-controller/secret 已被覆盖保护。
    let updated_active = fs::read_to_string(&active_yaml).expect("read updated active.yaml");
    assert!(updated_active.contains("node-v2"));
    assert!(!updated_active.contains("remote-override-attempt"));
    assert!(updated_active.contains(secret));

    // 6b. 单条 profile update <id>（非激活远端订阅，默认不 reload；加 --reload 触发重载）
    {
        let mut guard = server.state.lock().expect("lock state");
        guard.fail_second_sub = false;
    }
    let reloads_before = server.reloaded_bodies().len();
    let (res, out) = run_cmd(&["profile", "update", &flaky_id]).await;
    res.expect("single inactive update ok");
    assert!(out.contains("Updated profile 'Backup Sub'"));
    assert_eq!(
        server.reloaded_bodies().len(),
        reloads_before,
        "updating inactive profile without --reload must not reload"
    );

    let (res, out) = run_cmd(&["profile", "update", &flaky_id, "--reload"]).await;
    res.expect("single update with --reload ok");
    assert!(out.contains("Rebuilt and reloaded"));
    assert_eq!(server.reloaded_bodies().len(), reloads_before + 1);

    // 7. profile delete
    let (res, out) = run_cmd(&["profile", "delete", &flaky_id]).await;
    res.expect("delete flaky ok");
    assert!(out.contains(&flaky_id));

    let (res, list_after) = run_cmd(&["profile", "list"]).await;
    res.expect("list after delete");
    assert!(!list_after.contains(&flaky_id));

    // 8. 服务端报错回显 secret 时，CLI 错误必须脱敏
    {
        let mut guard = server.state.lock().expect("lock state");
        guard.leak_secret_in_error = true;
    }
    let (res, _) = run_cmd(&["status"]).await;
    let err = res.expect_err("status should fail when server returns 500");
    assert!(
        !err.to_string().contains(secret),
        "error output leaked controller secret: {err}"
    );
    assert!(err.to_string().contains("<redacted>"));

    // 确认所有控制器请求都携带了 Bearer secret，且核心 REST 方法与请求体准确发送。
    let ctrl_requests: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| !r.target.starts_with("/sub/"))
        .collect();
    assert!(!ctrl_requests.is_empty());
    for req in &ctrl_requests {
        assert_eq!(
            req.authorization.as_deref(),
            Some(format!("Bearer {secret}").as_str())
        );
    }
    assert!(
        ctrl_requests
            .iter()
            .any(|r| r.method == "PATCH" && r.target == "/configs" && r.body.contains("global"))
    );
    assert!(ctrl_requests.iter().any(|r| {
        r.method == "PUT" && r.target == "/proxies/Proxy" && r.body.contains("JP-01")
    }));
    assert!(ctrl_requests.iter().any(|r| {
        r.method == "PUT" && r.target.starts_with("/configs") && r.body.contains("active.yaml")
    }));
}

#[test]
fn interactive_mode_writes_logs_to_file_without_polluting_stdout_or_stderr() {
    let tmp = TempDirGuard::new("tui-log");
    let log_file = tmp.path().join("state").join("cordtui.log");
    let bin = env!("CARGO_BIN_EXE_cordtui");

    // 显式关闭 stdin 并由 .output() 捕获 stdout/stderr 为管道，
    // 确保无论测试进程是否挂接控制终端 /dev/tty，子进程都处于明确的非 TTY 状态并快速退出。
    let output = Command::new(bin)
        .stdin(Stdio::null())
        .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
        .env("XDG_STATE_HOME", tmp.path().join("state-home"))
        .args([
            "--controller",
            "http://127.0.0.1:9090",
            "--secret",
            "interactive-secret-999",
            "--log-file",
            log_file.to_str().expect("utf8 log path"),
            "--log-level",
            "info",
        ])
        .output()
        .expect("run interactive binary");

    assert!(
        !output.status.success(),
        "interactive TUI must exit with error when stdin/stdout are not a TTY"
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !stdout.contains('\x1b'),
        "stdout must not receive terminal escape sequences in non-TTY mode: {stdout:?}"
    );
    assert!(
        stderr.contains("TTY"),
        "stderr should report missing TTY clearly: {stderr}"
    );

    assert!(
        !stdout.contains("starting cordtui interactive session")
            && !stdout.contains("cordtui_app")
            && !stdout.contains("INFO"),
        "stdout must not contain tracing logs in TUI mode: {stdout}"
    );
    assert!(
        !stderr.contains("starting cordtui interactive session")
            && !stderr.contains("cordtui_app")
            && !stderr.contains("INFO"),
        "stderr must not contain tracing logs in TUI mode: {stderr}"
    );
    assert!(
        !stdout.contains("interactive-secret-999") && !stderr.contains("interactive-secret-999"),
        "stdout/stderr must not leak secret"
    );

    let log_content = fs::read_to_string(&log_file).expect("read log file");
    assert!(log_content.contains("starting cordtui interactive session"));
    assert!(!log_content.contains("interactive-secret-999"));
    assert!(
        !log_content.contains('\x1b'),
        "log file must not contain ANSI escapes"
    );
}

#[test]
fn binary_entrypoint_respects_cli_over_env_and_redacts_errors() {
    let secret = "bin-secret-xyz-42";
    let server = MockHttpServer::start(secret);
    let bin = env!("CARGO_BIN_EXE_cordtui");

    // 环境变量中放错误 secret，命令行 --secret 传入正确 secret，验证 CLI > env。
    let output = Command::new(bin)
        .env("CORDTUI_CONTROLLER", "http://127.0.0.1:1")
        .env("CORDTUI_SECRET", "wrong-env-secret")
        .args([
            "--controller",
            &server.base_url(),
            "--secret",
            secret,
            "status",
            "--json",
        ])
        .output()
        .expect("run cordtui binary");

    assert!(
        output.status.success(),
        "binary failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    assert!(stdout.contains("\"version\": \"concord-0.9.1\""));
    assert!(!stdout.contains(secret));

    // 当鉴权失败且服务端回显错误时，验证 stderr 不泄露 secret。
    {
        let mut guard = server.state.lock().expect("lock state");
        guard.leak_secret_in_error = true;
    }
    let failed = Command::new(bin)
        .args([
            "--controller",
            &server.base_url(),
            "--secret",
            secret,
            "status",
        ])
        .output()
        .expect("run failing cordtui binary");
    assert!(!failed.status.success());
    let stderr = String::from_utf8(failed.stderr).expect("utf8 stderr");
    assert!(!stderr.contains(secret));
    assert!(stderr.contains("<redacted>"));
}

fn extract_id_from_output(output: &str) -> Option<String> {
    let marker = "(id=";
    let start = output.find(marker)? + marker.len();
    let rest = &output[start..];
    let end = rest.find([',', ')'])?;
    Some(rest[..end].to_owned())
}

#[tokio::test]
async fn daemon_mode_cli_status_and_profile_commands_via_unix_socket() {
    use cordtui_backend_daemon::frame::{CTL_WRITE_TIMEOUT, read_ctl_frame, write_ctl_frame};
    use cordtui_domain::{
        BackendCapabilities, CoreBackend, CtlEnvelope, CtlMessage, CtlRequest, CtlResponse,
        MockBackend, MockProfileStore, ProfileStore,
    };
    use tokio::net::UnixListener;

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
                        cordtui_domain::BackendError::Protocol {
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
        "--backend-mode",
        "daemon",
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
        "--backend-mode",
        "daemon",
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

    // 3. profile list 通过 DaemonProfileStore 走 ctl.sock 返回并保持脱敏
    let list_cli = Cli::try_parse_from([
        "cordtui",
        "--backend-mode",
        "daemon",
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
