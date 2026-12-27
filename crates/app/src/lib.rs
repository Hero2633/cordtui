//! `cordtui-app` 应用装配库：
//! 负责可选配置加载、文件日志初始化、`cordd` 后端装配以及交互式 TUI / 非交互 CLI 子命令调度。

mod authorize;
pub mod cli;
pub mod commands;
pub mod config;
pub mod logging;
pub mod manage;
mod release;
pub mod sanitize;
pub mod sysproxy;

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use cordtui_backend_daemon::DaemonBackend;
use cordtui_domain::{BackendError, CoreBackend, ProfileStore, SystemProxyController};

use crate::cli::{Cli, Command, SysProxyAction};
use crate::config::{AppConfig, EnvVars, SYSTEM_APP_CONFIG_PATH, load_config_with_env};
use crate::logging::init_tui_file_logging;
use crate::manage::ManageContext;
use crate::sanitize::redact_text;
use crate::sysproxy::{LinuxSystemProxy, SysProxyContext};

/// 将连接 `cordd` 控制面 Socket 的失败错误转化为带可操作排查提示的中英双语消息。
pub fn format_daemon_connect_error(socket: &Path, err: &BackendError) -> String {
    let raw = err.to_string();
    let lower = raw.to_ascii_lowercase();
    let hint = if lower.contains("permission denied") || lower.contains("eacces") {
        format!(
            "权限不足，无法连接 {}。请将当前用户加入 `cordtui` 组（sudo usermod -aG cordtui $USER）并重新登录。\n\
             Permission denied connecting to {}. Add your user to the `cordtui` group (sudo usermod -aG cordtui $USER) and re-login.",
            socket.display(),
            socket.display()
        )
    } else if lower.contains("not found")
        || lower.contains("no such file")
        || lower.contains("connection refused")
        || lower.contains("enoent")
        || lower.contains("econnrefused")
    {
        format!(
            "cordd 守护进程未运行或控制 Socket 不可达（{}）。请检查 `systemctl status cordd`。\n\
             cordd daemon is not running or socket {} is unreachable. Check `systemctl status cordd`.",
            socket.display(),
            socket.display()
        )
    } else {
        format!(
            "无法连接 cordd（{}）。请检查 `systemctl status cordd` 及当前用户是否在 `cordtui` 组中。\n\
             Failed to connect to cordd ({}). Check `systemctl status cordd` and `cordtui` group membership.",
            socket.display(),
            socket.display()
        )
    };
    format!("{raw}\n{hint}")
}

/// 根据解析后的 `Cli` 参数完成可选配置加载并执行交互 TUI 或非交互子命令。
pub async fn run(cli: Cli) -> Result<()> {
    // 自管理命令（upgrade / uninstall）不依赖 `cordd`；
    // 即使 app.toml 不存在或已损坏，也必须允许用户执行卸载或升级修复。
    match &cli.command {
        Some(Command::Uninstall(args)) => {
            let ctx = ManageContext::from_process();
            let mut stdout = std::io::stdout();
            let stdin = std::io::stdin();
            let mut stdin_lock = stdin.lock();
            return manage::execute_uninstall(args, &ctx, &mut stdout, &mut stdin_lock);
        }
        Some(Command::Upgrade(args)) => {
            let env = EnvVars::from_process();
            let cfg_concord_bin =
                load_config_with_env(&cli, &env, Some(Path::new(SYSTEM_APP_CONFIG_PATH)))
                    .ok()
                    .map(|c| c.backend.concord_bin)
                    .or_else(|| cli.concord_bin.clone())
                    .or(env.concord_bin);
            let ctx = ManageContext::from_process();
            let mut stdout = std::io::stdout();
            return manage::execute_upgrade(args, cfg_concord_bin.as_deref(), &ctx, &mut stdout);
        }
        Some(Command::Sysproxy { action })
            if !matches!(action, SysProxyAction::On { port: None }) =>
        {
            let ctx = SysProxyContext::from_process(None);
            let mut stdout = std::io::stdout();
            // 保留离线操作，成功改写本地代理后只做一次有时限的通知。
            let backend = load_config_with_env(
                &cli,
                &EnvVars::from_process(),
                Some(Path::new(SYSTEM_APP_CONFIG_PATH)),
            )
            .ok()
            .map(|config| DaemonBackend::new(config.to_daemon_backend_config()));
            return commands::execute_sysproxy_command(
                action,
                &ctx,
                backend.as_ref().map(|b| b as &dyn CoreBackend),
                &mut stdout,
            )
            .await;
        }
        Some(Command::ProxyEnv { port, unset }) if *unset || port.is_some() => {
            let ctx = SysProxyContext::from_process(None);
            let mut stdout = std::io::stdout();
            return commands::execute_proxy_env_command(*port, *unset, &ctx, None, &mut stdout)
                .await;
        }
        _ => {}
    }

    let env = EnvVars::from_process();
    let config = load_config_with_env(&cli, &env, Some(Path::new(SYSTEM_APP_CONFIG_PATH)))
        .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &[])))?;

    // 非交互命令使用未持锁的 Stdout，避免交互 TUI 启动时与 crossterm/ratatui 发生锁冲突。
    let mut stdout = std::io::stdout();
    run_with_config(&cli, &config, &mut stdout).await
}

/// 供主入口与集成测试复用的核心调度函数。
pub async fn run_with_config(cli: &Cli, config: &AppConfig, out: &mut dyn Write) -> Result<()> {
    match &cli.command {
        Some(Command::Uninstall(args)) => {
            let ctx = ManageContext::from_process();
            let mut empty = std::io::Cursor::new(Vec::<u8>::new());
            return manage::execute_uninstall(args, &ctx, out, &mut empty);
        }
        Some(Command::Upgrade(args)) => {
            let ctx = ManageContext::from_process();
            return manage::execute_upgrade(
                args,
                Some(config.backend.concord_bin.as_path()),
                &ctx,
                out,
            );
        }
        _ => {}
    }

    config.ensure_valid()?;

    let daemon_cfg = config.to_daemon_backend_config();
    let daemon_backend = if cli.command.is_some() {
        DaemonBackend::connect(daemon_cfg).await.map_err(|err| {
            let formatted = format_daemon_connect_error(&config.backend.socket, &err);
            anyhow::anyhow!("{}", redact_text(&formatted, &[]))
        })?
    } else {
        DaemonBackend::connect_or_fallback(daemon_cfg).await
    };
    let profile_store = daemon_backend.profile_store();
    let backend: Arc<dyn CoreBackend> = Arc::new(daemon_backend);
    let profiles: Arc<dyn ProfileStore> = Arc::new(profile_store);

    match &cli.command {
        Some(command) => {
            commands::execute_command(command, backend.as_ref(), profiles.as_ref(), out).await
        }
        None => {
            // 交互模式必须在启动 TUI 前初始化纯文件日志，禁止向 stdout/stderr 输出任何日志。
            let _destination = init_tui_file_logging(&config.logging.file, &config.logging.level);
            tracing::info!(
                socket = %config.backend.socket.display(),
                language = %config.ui.language,
                probe_exit_ip = config.ui.probe_exit_ip,
                "starting cordtui interactive session"
            );
            let tui_config = config.to_tui_config();
            let sysproxy: Arc<dyn SystemProxyController> =
                Arc::new(LinuxSystemProxy::from_process(None));
            let plan = cordtui_tui::run(backend, Some(profiles), Some(sysproxy), tui_config)
                .await
                .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &[])))?;
            if let Some(plan) = plan {
                authorize::execute(plan, &config.backend)?;
            }
            Ok(())
        }
    }
}
