//! `cordtui` 可执行文件入口：负责解析 CLI 参数、按 `CLI > env > file > default` 加载配置并装配后端与 TUI。
//! 具体实现计划见 `docs/roadmap.md`（Phase 1 T6 & Phase 2 T11）。

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "cordtui",
    version,
    about = "Modern Linux TUI client for Concord"
)]
struct Cli {
    /// Path to app.toml configuration file
    #[arg(short, long, env = "CORDTUI_CONFIG")]
    config: Option<PathBuf>,

    /// Controller base URL (e.g. http://127.0.0.1:9090)
    #[arg(long, env = "CORDTUI_CONTROLLER")]
    controller: Option<String>,

    /// Controller bearer secret
    #[arg(long, env = "CORDTUI_SECRET")]
    secret: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print core connection status and active mode (Phase 2 T11)
    Status,
    /// Switch tunnel mode: rule | global | direct (Phase 2 T11)
    Mode { value: String },
    /// Switch selected proxy in a group (Phase 2 T11)
    Switch { group: String, proxy: String },
    /// Toggle TUN enable state: on | off (Phase 2 T11)
    Tun { state: String },
    /// Manage profiles and subscriptions (Phase 2 T11)
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
}

#[derive(Debug, Subcommand)]
enum ProfileAction {
    /// Update one profile by ID or all remote subscriptions
    Update { id: Option<String> },
    /// Reload active configuration into running core
    Reload,
}

#[tokio::main]
async fn main() -> Result<()> {
    let _cli = Cli::parse();
    anyhow::bail!(
        "cordtui is currently in Phase 0 (architecture & workspace scaffold); command is not implemented yet. See docs/roadmap.md."
    );
}
