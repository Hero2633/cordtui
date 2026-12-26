//! 系统代理隔离集成测试（全部操作限定在临时目录内，绝不触碰真实 `/etc` 或用户 `~/.bashrc`）。

use std::fs;
use std::io::Cursor;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use cordtui_app::cli::{SysProxyAction, UninstallArgs};
use cordtui_app::commands::{execute_proxy_env_command, execute_sysproxy_command};
use cordtui_app::manage::{ManageContext, execute_uninstall};
use cordtui_app::sysproxy::{
    self, DEFAULT_NO_PROXY, HOOK_BEGIN_MARKER, HOOK_END_MARKER, SysProxyContext, SysProxyScope,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(name: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cordtui-sysproxy-test-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp root");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn system_ctx(root: &Path) -> SysProxyContext {
    fs::create_dir_all(root.join("etc/profile.d")).expect("profile.d");
    fs::create_dir_all(root.join("etc/apt/apt.conf.d")).expect("apt.conf.d");
    fs::create_dir_all(root.join("etc/cordtui")).expect("etc/cordtui");
    let home = root.join("home/tester");
    fs::create_dir_all(&home).expect("home");
    SysProxyContext {
        root: root.to_path_buf(),
        home: Some(home),
        xdg_config_home: Some(root.join("xdg")),
        euid: 0,
        force_scope: Some(SysProxyScope::System),
        sync_desktop_proxy: false,
    }
}

fn user_ctx(root: &Path) -> SysProxyContext {
    let home = root.join("home/tester");
    fs::create_dir_all(&home).expect("home");
    SysProxyContext {
        root: root.to_path_buf(),
        home: Some(home),
        xdg_config_home: Some(root.join("xdg")),
        euid: 1000,
        force_scope: Some(SysProxyScope::User),
        sync_desktop_proxy: false,
    }
}

#[test]
fn system_scope_on_status_off_and_port_zero_rejected() {
    let tmp = TempRoot::new("system");
    let ctx = system_ctx(tmp.path());

    // 端口 0 必须拒绝且不生成任何文件
    let err = sysproxy::apply_enabled(&ctx, true, 0).expect_err("port 0 must fail");
    assert!(err.to_string().contains('0') || err.to_string().contains("1..=65535"));
    assert!(!ctx.profile_d_file().exists());
    assert!(!ctx.apt_conf_file().exists());
    assert!(!ctx.system_env_file().exists());

    // 开启 7890
    let st = sysproxy::apply_enabled(&ctx, true, 7890).expect("enable system proxy");
    assert!(st.enabled);
    assert_eq!(st.port, 7890);
    assert_eq!(st.scope, "system");
    assert_eq!(st.no_proxy, DEFAULT_NO_PROXY);

    for file in [
        ctx.profile_d_file(),
        ctx.apt_conf_file(),
        ctx.system_env_file(),
    ] {
        assert!(file.exists(), "expected {} to exist", file.display());
        let mode = fs::metadata(&file).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o644, "expected 0644 on {}", file.display());
    }

    let profile_content = fs::read_to_string(ctx.profile_d_file()).expect("read profile.d");
    assert!(profile_content.contains("export http_proxy='http://127.0.0.1:7890'"));
    assert!(profile_content.contains("export https_proxy='http://127.0.0.1:7890'"));
    assert!(profile_content.contains("export all_proxy='socks5h://127.0.0.1:7890'"));
    assert!(profile_content.contains("export HTTP_PROXY='http://127.0.0.1:7890'"));
    assert!(profile_content.contains(
        "export NO_PROXY='127.0.0.1,localhost,::1,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16'"
    ));
    assert!(profile_content.contains("export CORDTUI_PROXY_ACTIVE='1'"));
    assert!(!profile_content.to_lowercase().contains("secret"));

    let apt_content = fs::read_to_string(ctx.apt_conf_file()).expect("read apt conf");
    assert!(apt_content.contains("Acquire::http::Proxy \"http://127.0.0.1:7890/\";"));
    assert!(apt_content.contains("Acquire::https::Proxy \"http://127.0.0.1:7890/\";"));

    // 关闭后全部安全移除
    let st_off = sysproxy::apply_enabled(&ctx, false, 0).expect("disable system proxy");
    assert!(!st_off.enabled);
    assert_eq!(st_off.port, 0);
    assert!(!ctx.profile_d_file().exists());
    assert!(!ctx.apt_conf_file().exists());
    assert!(!ctx.system_env_file().exists());
}

#[test]
fn user_scope_and_symlink_protection() {
    let tmp = TempRoot::new("symlink");
    let ctx = user_ctx(tmp.path());
    let user_env = ctx.user_env_file().expect("user env path");
    fs::create_dir_all(user_env.parent().expect("parent")).expect("mkdir");

    let secret_target = tmp.path().join("outside-secret.txt");
    fs::write(&secret_target, "do-not-touch").expect("write target");
    symlink(&secret_target, &user_env).expect("create symlink");

    // 写、读、删都必须拒绝符号链接且不破坏目标文件
    assert!(sysproxy::apply_enabled(&ctx, true, 7890).is_err());
    assert!(sysproxy::inspect_status(&ctx).is_err());
    assert!(sysproxy::apply_enabled(&ctx, false, 0).is_err());
    assert_eq!(
        fs::read_to_string(&secret_target).expect("read target"),
        "do-not-touch"
    );

    // 移除符号链接后正常开启/关闭
    fs::remove_file(&user_env).expect("unlink");
    let st = sysproxy::apply_enabled(&ctx, true, 10808).expect("enable user proxy");
    assert!(st.enabled);
    assert_eq!(st.port, 10808);
    assert_eq!(st.scope, "user");
    assert!(user_env.exists());

    // .bashrc 为符号链接时也必须拒绝安装钩子
    let bashrc = ctx.bashrc_path().expect("bashrc path");
    symlink(&secret_target, &bashrc).expect("symlink bashrc");
    assert!(sysproxy::install_shell_hook(&ctx).is_err());
    assert_eq!(
        fs::read_to_string(&secret_target).expect("read target"),
        "do-not-touch"
    );
}

#[test]
fn bash_hook_idempotent_install_live_sync_and_uninstall() {
    let tmp = TempRoot::new("hook");
    let ctx = user_ctx(tmp.path());
    let bashrc = ctx.bashrc_path().expect("bashrc");
    let original = "export CUSTOM_KEEP='hello-cordtui'\n";
    fs::write(&bashrc, original).expect("seed bashrc");

    // 幂等安装两次，仅保留一个标记区块
    sysproxy::install_shell_hook(&ctx).expect("install hook 1");
    sysproxy::install_shell_hook(&ctx).expect("install hook 2");
    let installed = fs::read_to_string(&bashrc).expect("read bashrc");
    assert!(installed.contains("export CUSTOM_KEEP='hello-cordtui'"));
    assert_eq!(installed.matches(HOOK_BEGIN_MARKER).count(), 1);
    assert_eq!(installed.matches(HOOK_END_MARKER).count(), 1);
    assert!(sysproxy::detect_shell_hook(&ctx));

    // 开启代理（7890）-> 在真实 bash 中 source .bashrc 后模拟提示符触发
    sysproxy::apply_enabled(&ctx, true, 7890).expect("enable 7890");
    let out_on = Command::new("bash")
        .env_remove("PROMPT_COMMAND")
        .args([
            "-c",
            &format!(
                "source {} && eval \"$PROMPT_COMMAND\" && printf '%s|%s|%s' \"$http_proxy\" \"$CORDTUI_PROXY_ACTIVE\" \"$CUSTOM_KEEP\"",
                shell_quote(&bashrc.to_string_lossy())
            ),
        ])
        .output()
        .expect("run bash hook on");
    assert!(out_on.status.success(), "{out_on:?}");
    assert_eq!(
        String::from_utf8_lossy(&out_on.stdout),
        "http://127.0.0.1:7890|1|hello-cordtui"
    );

    // 同一 shell 内切换到 7891 再关闭，验证提示符自动更新和自动 unset
    let script = format!(
        "source {rc}\n\
printf 'ON1:%s\\n' \"$http_proxy\"\n\
sed -i 's/7890/7891/g' {env}\n\
eval \"$PROMPT_COMMAND\"\n\
printf 'ON2:%s\\n' \"$http_proxy\"\n\
rm -f {env}\n\
eval \"$PROMPT_COMMAND\"\n\
printf 'OFF:%s|%s\\n' \"${{http_proxy:-EMPTY}}\" \"${{CORDTUI_PROXY_ACTIVE:-EMPTY}}\"",
        rc = shell_quote(&bashrc.to_string_lossy()),
        env = shell_quote(&ctx.user_env_file().expect("user env").to_string_lossy()),
    );
    let out_cycle = Command::new("bash")
        .env_remove("PROMPT_COMMAND")
        .args(["-c", &script])
        .output()
        .expect("run bash full cycle");
    assert!(out_cycle.status.success(), "{out_cycle:?}");
    let text = String::from_utf8_lossy(&out_cycle.stdout);
    assert!(text.contains("ON1:http://127.0.0.1:7890"), "got:\n{text}");
    assert!(text.contains("ON2:http://127.0.0.1:7891"), "got:\n{text}");
    assert!(text.contains("OFF:EMPTY|EMPTY"), "got:\n{text}");

    // 卸载钩子后完整保留原有内容且幂等
    let (_, removed_first) = sysproxy::uninstall_shell_hook(&ctx).expect("uninstall 1");
    let (_, removed_second) = sysproxy::uninstall_shell_hook(&ctx).expect("uninstall 2");
    assert!(removed_first);
    assert!(!removed_second);
    let after = fs::read_to_string(&bashrc).expect("read after uninstall");
    assert_eq!(after, original);
    assert!(!sysproxy::detect_shell_hook(&ctx));
}

#[tokio::test]
async fn cli_commands_proxy_env_and_uninstall_cleanup() {
    let tmp = TempRoot::new("cli");
    let ctx = system_ctx(tmp.path());

    // sysproxy on --port 7895
    let mut buf = Vec::new();
    execute_sysproxy_command(
        &SysProxyAction::On { port: Some(7895) },
        &ctx,
        None,
        &mut buf,
    )
    .await
    .expect("cli on");
    assert!(String::from_utf8_lossy(&buf).contains("127.0.0.1:7895"));

    // sysproxy status --json
    buf.clear();
    execute_sysproxy_command(&SysProxyAction::Status { json: true }, &ctx, None, &mut buf)
        .await
        .expect("cli status json");
    let json = String::from_utf8_lossy(&buf);
    assert!(json.contains("\"enabled\": true"));
    assert!(json.contains("\"port\": 7895"));
    assert!(json.contains("\"scope\": \"system\""));

    // proxy-env 与 proxy-env --unset
    buf.clear();
    execute_proxy_env_command(None, false, &ctx, None, &mut buf)
        .await
        .expect("proxy-env");
    let exp = String::from_utf8_lossy(&buf);
    assert!(exp.contains("export http_proxy='http://127.0.0.1:7895'"));
    assert!(exp.contains("export NO_PROXY="));

    buf.clear();
    execute_proxy_env_command(None, true, &ctx, None, &mut buf)
        .await
        .expect("proxy-env --unset");
    let unset = String::from_utf8_lossy(&buf);
    assert!(unset.contains("unset http_proxy https_proxy"));
    assert!(unset.contains("CORDTUI_PROXY_ACTIVE"));

    // 安装钩子后执行 system uninstall --purge --yes，验证全部代理文件与钩子被清理
    sysproxy::install_shell_hook(&ctx).expect("install hook");
    let manage_ctx = ManageContext {
        root: tmp.path().to_path_buf(),
        home: ctx.home.clone(),
        xdg_config_home: ctx.xdg_config_home.clone(),
        xdg_state_home: Some(tmp.path().join("state")),
        xdg_data_home: Some(tmp.path().join("data")),
        current_exe: None,
        euid: 0,
        arch: "x86_64".into(),
        cordtui_version: "0.1.0".into(),
        cordtui_repo_env: None,
        concord_repo_env: None,
        cordtui_release_base_url: None,
        concord_release_base_url: None,
        alpine_mirror: "https://example.com".into(),
        alpine_branch: "v3.21".into(),
        github_token: None,
        stdin_is_tty: false,
    };
    let mut out = Vec::new();
    let mut empty = Cursor::new(Vec::<u8>::new());
    execute_uninstall(
        &UninstallArgs {
            purge: true,
            keep_concord: true,
            yes: true,
            dry_run: false,
        },
        &manage_ctx,
        &mut out,
        &mut empty,
    )
    .expect("uninstall system");
    assert!(!ctx.profile_d_file().exists());
    assert!(!ctx.apt_conf_file().exists());
    assert!(!ctx.system_env_file().exists());
    assert!(!sysproxy::detect_shell_hook(&ctx));
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[test]
fn user_scope_off_refuses_to_claim_success_when_system_proxy_remains_active() {
    let tmp = TempRoot::new("cross-scope");
    let sys_ctx = system_ctx(tmp.path());
    let usr_ctx = user_ctx(tmp.path());

    sysproxy::apply_enabled(&sys_ctx, true, 7890).expect("enable system proxy");
    let err = sysproxy::apply_enabled(&usr_ctx, false, 0)
        .expect_err("user off must fail when system proxy files remain active");
    assert!(
        err.to_string().contains("sudo cordtui sysproxy off"),
        "unexpected error: {err}"
    );
    assert!(sys_ctx.profile_d_file().exists());
    assert!(sys_ctx.system_env_file().exists());

    // system scope 可以正常关闭
    let off = sysproxy::apply_enabled(&sys_ctx, false, 0).expect("system off succeeds");
    assert!(!off.enabled);
}

#[test]
fn system_scope_rejects_partial_multi_file_updates_and_user_scope_masking() {
    let root = TempRoot::new("split");
    let ctx = system_ctx(root.path());
    sysproxy::apply_enabled(&ctx, true, 8010).unwrap();
    let user = user_ctx(root.path());
    assert!(sysproxy::apply_enabled(&user, true, 8011).is_err());
    assert!(!user.user_env_file().unwrap().exists());
    let before = fs::read(ctx.profile_d_file()).unwrap();
    fs::remove_file(ctx.apt_conf_file()).unwrap();
    fs::create_dir(ctx.apt_conf_file()).unwrap();
    for enabled in [true, false] {
        assert!(sysproxy::apply_enabled(&ctx, enabled, 8020).is_err());
        assert_eq!(fs::read(ctx.profile_d_file()).unwrap(), before);
        assert_eq!(sysproxy::inspect_status(&ctx).unwrap().port, 8010);
    }
}
