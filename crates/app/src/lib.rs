//! `cordtui-app` 应用装配库：
//! 负责配置加载、文件日志初始化、依赖注入以及交互式 TUI / 非交互 CLI 子命令调度。

pub mod cli;
pub mod commands;
pub mod config;
pub mod logging;
pub mod manage;
pub mod sanitize;
pub mod sysproxy;

use std::io::Write;
use std::sync::Arc;

use anyhow::Result;
use cordtui_backend_daemon::DaemonBackend;
use cordtui_backend_rest::RestBackend;
use cordtui_domain::{CoreBackend, ProfileStore, SystemProxyController};
use cordtui_profile_store::FileProfileStore;

use crate::cli::{Cli, Command, SysProxyAction};
use crate::config::{
    AppConfig, BackendMode, DeploymentMode, EnvVars, SYSTEM_APP_CONFIG_PATH, load_config_with_env,
};
use crate::logging::init_tui_file_logging;
use crate::manage::ManageContext;
use crate::sanitize::redact_text;
use crate::sysproxy::{LinuxSystemProxy, SysProxyContext, SysProxyScope};

/// 根据解析后的 `Cli` 参数完成配置加载并执行交互 TUI 或非交互子命令。
pub async fn run(cli: Cli) -> Result<()> {
    // 自管理命令（upgrade / uninstall）不依赖控制面 REST 后端；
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
            let cfg_concord_bin = load_config_with_env(
                &cli,
                &env,
                Some(std::path::Path::new(SYSTEM_APP_CONFIG_PATH)),
            )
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
            return commands::execute_sysproxy_command(action, &ctx, None, &mut stdout).await;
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
    let mut pre_secrets: Vec<&str> = Vec::new();
    if let Some(s) = cli.secret.as_deref() {
        pre_secrets.push(s);
    }
    if let Some(s) = env.secret.as_deref() {
        pre_secrets.push(s);
    }

    let config = load_config_with_env(
        &cli,
        &env,
        Some(std::path::Path::new(SYSTEM_APP_CONFIG_PATH)),
    )
    .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &pre_secrets)))?;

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

    config.ensure_supported_backend()?;

    let secrets: Vec<&str> = config.backend.secret.as_deref().into_iter().collect();

    let (backend, profiles): (Arc<dyn CoreBackend>, Arc<dyn ProfileStore>) = match config
        .backend
        .mode
    {
        BackendMode::Rest => {
            let rest_backend = RestBackend::new(config.to_rest_backend_config())
                .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))?;
            let profile_store = FileProfileStore::new(config.to_profile_store_config());
            (Arc::new(rest_backend), Arc::new(profile_store))
        }
        BackendMode::Daemon => {
            let daemon_cfg = config.to_daemon_backend_config();
            let daemon_backend = if cli.command.is_some() {
                DaemonBackend::connect(daemon_cfg)
                    .await
                    .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))?
            } else {
                DaemonBackend::connect_or_fallback(daemon_cfg).await
            };
            let profile_store = daemon_backend.profile_store();
            (Arc::new(daemon_backend), Arc::new(profile_store))
        }
    };

    match &cli.command {
        Some(command) => {
            commands::execute_command(
                command,
                config.backend.mode,
                backend.as_ref(),
                profiles.as_ref(),
                config.backend.secret.as_deref(),
                out,
            )
            .await
        }
        None => {
            // 交互模式必须在启动 TUI 前初始化纯文件日志，禁止向 stdout/stderr 输出任何日志。
            let _destination = init_tui_file_logging(&config.logging.file, &config.logging.level);
            tracing::info!(
                backend_mode = %config.backend.mode.as_str(),
                controller = %sanitize::sanitize_url(&config.backend.controller),
                socket = %config.backend.socket.display(),
                deployment = %config.backend.deployment.as_str(),
                language = %config.ui.language,
                probe_exit_ip = config.ui.probe_exit_ip,
                "starting cordtui interactive session"
            );
            let tui_config = config.to_tui_config();
            let force_scope = match config.backend.deployment {
                DeploymentMode::User => Some(SysProxyScope::User),
                DeploymentMode::System => None,
            };
            let sysproxy: Arc<dyn SystemProxyController> =
                Arc::new(LinuxSystemProxy::from_process(force_scope));
            cordtui_tui::run(backend, Some(profiles), Some(sysproxy), tui_config)
                .await
                .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))
        }
    }
}
