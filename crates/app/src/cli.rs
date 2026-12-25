//! CLI 参数与非交互子命令定义。
//! 环境变量由 `config::EnvVars` 统一按 `CLI > env > app.toml > default` 合并，
//! 避免单元测试受宿主环境变量污染。

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use cordtui_domain::TunnelMode;

#[derive(Debug, Clone, Parser)]
#[command(
    name = "cordtui",
    version,
    about = "Modern Linux TUI client for Concord"
)]
pub struct Cli {
    /// Path to app.toml configuration file [env: CORDTUI_CONFIG]
    #[arg(short, long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Controller base URL (e.g. http://127.0.0.1:9090) [env: CORDTUI_CONTROLLER]
    #[arg(long, global = true, value_name = "URL")]
    pub controller: Option<String>,

    /// Controller bearer secret [env: CORDTUI_SECRET]
    #[arg(long, global = true, value_name = "SECRET")]
    pub secret: Option<String>,

    /// Path to concord executable for config validation [env: CORDTUI_CONCORD_BIN]
    #[arg(long, global = true, value_name = "PATH")]
    pub concord_bin: Option<PathBuf>,

    /// Log file path used in interactive TUI mode [env: CORDTUI_LOG_FILE]
    #[arg(long, global = true, value_name = "PATH")]
    pub log_file: Option<PathBuf>,

    /// Log level filter for TUI file logging [env: CORDTUI_LOG_LEVEL]
    #[arg(long, global = true, value_name = "LEVEL")]
    pub log_level: Option<String>,

    /// Disable terminal mouse capture in interactive TUI mode
    #[arg(long, global = true)]
    pub no_mouse: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Print core version, mode, TUN state, active connections, and proxy groups
    Status {
        /// Render status output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Switch tunnel mode: rule | global | direct
    Mode {
        #[arg(value_enum, ignore_case = true)]
        value: ModeArg,
    },
    /// Switch selected proxy in a group
    Switch { group: String, proxy: String },
    /// Toggle TUN enable state: on | off
    Tun {
        #[arg(value_enum, ignore_case = true)]
        state: TunStateArg,
    },
    /// Manage profiles and subscriptions
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ModeArg {
    Rule,
    Global,
    Direct,
}

impl From<ModeArg> for TunnelMode {
    fn from(value: ModeArg) -> Self {
        match value {
            ModeArg::Rule => Self::Rule,
            ModeArg::Global => Self::Global,
            ModeArg::Direct => Self::Direct,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TunStateArg {
    On,
    Off,
}

impl TunStateArg {
    pub fn is_enabled(self) -> bool {
        matches!(self, Self::On)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

#[derive(Debug, Clone, Subcommand)]
pub enum ProfileAction {
    /// List imported profiles and activation status
    List,
    /// Import a remote subscription URL
    ImportUrl { name: String, url: String },
    /// Import a local YAML configuration file
    ImportFile { name: String, path: PathBuf },
    /// Update one profile by ID or all remote subscriptions
    Update {
        /// Profile ID to update; omit to update all remote subscriptions
        id: Option<String>,
        /// Force rebuild and reload after update even if the updated profile is inactive
        #[arg(long)]
        reload: bool,
    },
    /// Validate a profile with `concord -t` and display warnings
    Validate { id: String },
    /// Build, validate, persist active config, and reload into running core
    Activate { id: String },
    /// Rebuild and reload the specified profile or the currently active profile
    Reload {
        /// Profile ID to reload; omit to reload the active profile
        id: Option<String>,
    },
    /// Delete a profile by ID
    Delete { id: String },
}
