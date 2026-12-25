use std::path::PathBuf;

use clap::Parser;
use cordtui_profile_store::StorePaths;

/// 系统级 `cordd` 默认配置目录。
pub const DEFAULT_CONFIG_DIR: &str = "/etc/cordtui";
/// 系统级 `cordd` 默认运行态持久化目录。
pub const DEFAULT_STATE_DIR: &str = "/var/lib/cordtui";
/// 系统级 `cordd` 默认控制面 Unix Socket 路径。
pub const DEFAULT_CTL_SOCKET: &str = "/run/cordtui/ctl.sock";

/// `cordd` 守护进程命令行参数（与 `packaging/systemd/cordd.service` 对齐）。
#[derive(Debug, Clone, Parser)]
#[command(
    name = "cordd",
    version,
    about = "Resident daemon for cordtui driving Concord over native IPC"
)]
pub struct Cli {
    /// 配置文件目录（含 `profiles.json`、`overrides.yaml` 及 `active.yaml`）。
    #[arg(long, env = "CORDD_CONFIG_DIR", default_value = DEFAULT_CONFIG_DIR)]
    pub config_dir: PathBuf,

    /// 运行态持久化目录（含 `sources/`、`traffic_ledger.json`、`cordd-settings.json` 及内核 home 目录）。
    #[arg(long, env = "CORDD_STATE_DIR", default_value = DEFAULT_STATE_DIR)]
    pub state_dir: PathBuf,

    /// 面向客户端（`cordtui`）监听的控制面 Unix Socket 路径。
    #[arg(long, env = "CORDD_SOCKET", default_value = DEFAULT_CTL_SOCKET)]
    pub socket: PathBuf,

    /// 与 Concord 内核反向通信的私有 IPC Unix Socket 路径（默认 `<state_dir>/ipc/core.sock`）。
    #[arg(long, env = "CORDD_CORE_SOCKET")]
    pub core_socket: Option<PathBuf>,

    /// Concord 内核可执行文件路径（默认从 PATH 查找 `concord`）。
    #[arg(long, env = "CORDD_CONCORD_BIN", default_value = "concord")]
    pub concord_bin: PathBuf,

    /// 首次无持久化设置文件时使用的订阅自动更新间隔秒数（0 表示关闭；已有 `cordd-settings.json` 时以文件为准）。
    #[arg(long, env = "CORDD_UPDATE_INTERVAL_SECS", default_value_t = 0)]
    pub update_interval_secs: u64,

    /// 守护进程日志级别（trace / debug / info / warn / error）。
    #[arg(long, env = "CORDD_LOG_LEVEL", default_value = "info")]
    pub log_level: String,
}

/// 归一化后的 `cordd` 目录与文件布局。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorddPaths {
    pub store: StorePaths,
    pub ctl_socket: PathBuf,
    pub core_socket: PathBuf,
    pub traffic_ledger_path: PathBuf,
    pub settings_path: PathBuf,
    pub last_apply_meta_path: PathBuf,
}

impl CorddPaths {
    /// 由 CLI 参数与环境变量推导最终系统级路径布局。
    pub fn from_cli(cli: &Cli) -> Self {
        let config_dir = cli.config_dir.clone();
        let state_dir = cli.state_dir.clone();
        let active_config_path = config_dir.join("active.yaml");

        let store = StorePaths {
            config_dir,
            state_dir: state_dir.clone(),
            active_config_path,
        };

        let ctl_socket = cli.socket.clone();
        let core_socket = cli
            .core_socket
            .clone()
            .unwrap_or_else(|| state_dir.join("ipc").join("core.sock"));
        let traffic_ledger_path = state_dir.join("traffic_ledger.json");
        let settings_path = state_dir.join("cordd-settings.json");
        let last_apply_meta_path = state_dir.join("last_apply.json");

        Self {
            store,
            ctl_socket,
            core_socket,
            traffic_ledger_path,
            settings_path,
            last_apply_meta_path,
        }
    }
}
