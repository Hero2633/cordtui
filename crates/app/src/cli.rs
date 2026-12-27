//! CLI 参数与非交互子命令定义。
//! 环境变量由 `config::EnvVars` 统一按 `CLI > env > app.toml > default` 合并，
//! 避免单元测试受宿主环境变量污染。

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use cordtui_domain::TunnelMode;

#[derive(Debug, Clone, Parser)]
#[command(
    name = "cordtui",
    version,
    about = "Modern Linux TUI client for Concord (powered by cordd)"
)]
pub struct Cli {
    /// Path to optional app.toml UI preference file [env: CORDTUI_CONFIG]
    #[arg(short, long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Path to cordd Unix Domain Socket [env: CORDTUI_SOCKET]
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,

    /// Path to concord executable for `upgrade` [env: CORDTUI_CONCORD_BIN]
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
    /// Manage Linux system proxy env files and Bash auto-sync hook
    Sysproxy {
        #[command(subcommand)]
        action: SysProxyAction,
    },
    /// Print shell export/unset statements for current proxy port (use with eval)
    ProxyEnv {
        /// Override local mixed proxy port (1..=65535)
        #[arg(long, value_name = "PORT")]
        port: Option<u16>,
        /// Print `unset` statements instead of `export`
        #[arg(long)]
        unset: bool,
    },
    /// Manage profiles and subscriptions via cordd
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// Upgrade cordtui, cordd, and/or upstream concord kernel in place
    Upgrade(UpgradeArgs),
    /// Uninstall system cordtui, cordd, concord kernel, and cordd.service
    Uninstall(UninstallArgs),
}

#[derive(Debug, Clone, Args, Default)]
pub struct UpgradeArgs {
    /// 发起确认的客户端版本。拒绝过期界面在新安装上重放旧目标。
    #[arg(long, hide = true)]
    pub from_ui: Option<String>,

    /// Target cordtui release tag (e.g. v0.2.0); defaults to latest GitHub release
    #[arg(long, value_name = "TAG")]
    pub version: Option<String>,

    /// Target upstream concord release tag; defaults to latest GitHub release
    #[arg(long, value_name = "TAG")]
    pub concord_version: Option<String>,

    /// Upgrade cordtui/cordd only (skip concord)
    #[arg(long, conflicts_with = "concord_only")]
    pub cordtui_only: bool,

    /// Upgrade upstream concord kernel only (skip cordtui/cordd)
    #[arg(long, conflicts_with = "cordtui_only")]
    pub concord_only: bool,

    /// Override path to concord executable
    #[arg(long = "concord-bin", value_name = "PATH")]
    pub concord_bin: Option<PathBuf>,

    /// Override cordtui GitHub repository (owner/name) [env: CORDTUI_REPO]
    #[arg(long, value_name = "OWNER/NAME")]
    pub repo: Option<String>,

    /// Override concord GitHub repository (owner/name) [env: CONCORD_REPO]
    #[arg(long, value_name = "OWNER/NAME")]
    pub concord_repo: Option<String>,

    /// Do not restart cordd.service automatically after upgrading
    #[arg(long)]
    pub skip_restart: bool,

    /// Print planned upgrade actions without modifying any files
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Args, Default)]
pub struct UninstallArgs {
    /// Permanently remove configuration, subscription data, logs, and cordtui system user/group
    #[arg(long)]
    pub purge: bool,

    /// Keep concord executable and runtime directory
    #[arg(long)]
    pub keep_concord: bool,

    /// Skip interactive confirmation prompt for --purge
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// Print planned removal actions without deleting any files
    #[arg(long)]
    pub dry_run: bool,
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
pub enum SysProxyAction {
    /// Enable system proxy env files (profile.d / APT / proxy.env)
    On {
        /// Override local mixed proxy port (default: query running core)
        #[arg(long, value_name = "PORT")]
        port: Option<u16>,
    },
    /// Disable system proxy and remove generated proxy files
    Off,
    /// Show current system proxy and shell hook status
    Status {
        /// Render status output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Install idempotent PROMPT_COMMAND auto-sync hook into ~/.bashrc
    InstallHook,
    /// Remove cordtui auto-sync hook block from ~/.bashrc
    UninstallHook,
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
    Delete {
        id: String,
        /// Also unlink dependent local node bindings, keeping the local nodes
        #[arg(long)]
        unlink: bool,
    },
}
