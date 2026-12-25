//! `cordtui-app` 应用装配库：
//! 负责配置加载、文件日志初始化、依赖注入以及交互式 TUI / 非交互 CLI 子命令调度。

pub mod cli;
pub mod commands;
pub mod config;
pub mod logging;
pub mod sanitize;

use std::io::Write;
use std::sync::Arc;

use anyhow::Result;
use cordtui_backend_rest::RestBackend;
use cordtui_domain::{CoreBackend, ProfileStore};
use cordtui_profile_store::FileProfileStore;

use crate::cli::Cli;
use crate::config::{AppConfig, EnvVars, SYSTEM_APP_CONFIG_PATH, load_config_with_env};
use crate::logging::init_tui_file_logging;
use crate::sanitize::redact_text;

/// 根据解析后的 `Cli` 参数完成配置加载并执行交互 TUI 或非交互子命令。
pub async fn run(cli: Cli) -> Result<()> {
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
    config.ensure_supported_backend()?;

    let secrets: Vec<&str> = config.backend.secret.as_deref().into_iter().collect();

    let rest_backend = RestBackend::new(config.to_rest_backend_config())
        .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))?;
    let backend: Arc<dyn CoreBackend> = Arc::new(rest_backend);

    let profile_store = FileProfileStore::new(config.to_profile_store_config());
    let profiles: Arc<dyn ProfileStore> = Arc::new(profile_store);

    match &cli.command {
        Some(command) => {
            commands::execute_command(
                command,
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
                controller = %sanitize::sanitize_url(&config.backend.controller),
                deployment = %config.backend.deployment.as_str(),
                language = %config.ui.language,
                probe_exit_ip = config.ui.probe_exit_ip,
                "starting cordtui interactive session"
            );
            let tui_config = config.to_tui_config();
            cordtui_tui::run(backend, Some(profiles), tui_config)
                .await
                .map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))
        }
    }
}
