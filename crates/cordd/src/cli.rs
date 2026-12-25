use std::path::PathBuf;

use clap::Parser;
use cordtui_profile_store::StorePaths;

/// `cordd` 守护进程命令行参数（与 `packaging/systemd/cordd.service` 精确对齐）。
#[derive(Debug, Clone, Parser)]
#[command(
    name = "cordd",
    version,
    about = "Route 2 resident daemon for cordtui driving Concord over native IPC"
)]
pub struct Cli {
    /// 配置文件目录（含 `profiles.json`、`overrides.yaml` 及系统级 `active.yaml`）。
    #[arg(long, env = "CORDD_CONFIG_DIR")]
    pub config_dir: Option<PathBuf>,

    /// 运行态持久化目录（含 `sources/`、`traffic_ledger.json` 及内核 home 目录）。
    #[arg(long, env = "CORDD_STATE_DIR")]
    pub state_dir: Option<PathBuf>,

    /// 面向客户端（`cordtui`）监听的控制面 Unix Socket 路径。
    #[arg(long, env = "CORDD_SOCKET")]
    pub socket: Option<PathBuf>,

    /// 与 Concord 内核反向通信的私有 IPC Unix Socket 路径（目录 0700、文件 0600）。
    #[arg(long, env = "CORDD_CORE_SOCKET")]
    pub core_socket: Option<PathBuf>,

    /// Concord 内核可执行文件路径（默认从 PATH 查找 `concord`）。
    #[arg(long, env = "CORDD_CONCORD_BIN", default_value = "concord")]
    pub concord_bin: PathBuf,

    /// 后台定时更新远端订阅的间隔秒数（0 表示关闭定时更新）。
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
    pub last_apply_meta_path: PathBuf,
}

impl CorddPaths {
    /// 由 CLI 参数与环境变量推导最终路径布局。
    pub fn from_cli(cli: &Cli) -> Self {
        let user_defaults = StorePaths::user_default();
        let config_dir = cli
            .config_dir
            .clone()
            .unwrap_or_else(|| user_defaults.config_dir.clone());
        let state_dir = cli
            .state_dir
            .clone()
            .unwrap_or_else(|| match &cli.config_dir {
                // 系统级 `/etc/cordtui` 缺省配合 `/var/lib/cordtui`；其他自定义目录与 config_dir 一致。
                Some(dir) if dir == std::path::Path::new("/etc/cordtui") => {
                    PathBuf::from("/var/lib/cordtui")
                }
                Some(dir) => dir.clone(),
                None => user_defaults.state_dir.clone(),
            });

        let active_config_path = if config_dir == std::path::Path::new("/etc/cordtui") {
            config_dir.join("active.yaml")
        } else {
            config_dir.join("runtime").join("active.yaml")
        };

        let store = StorePaths {
            config_dir: config_dir.clone(),
            state_dir: state_dir.clone(),
            active_config_path,
        };

        let ctl_socket = cli
            .socket
            .clone()
            .unwrap_or_else(|| default_ctl_socket(&config_dir, &state_dir));
        let core_socket = cli
            .core_socket
            .clone()
            .unwrap_or_else(|| state_dir.join("ipc").join("core.sock"));
        let traffic_ledger_path = state_dir.join("traffic_ledger.json");
        let last_apply_meta_path = state_dir.join("last_apply.json");

        Self {
            store,
            ctl_socket,
            core_socket,
            traffic_ledger_path,
            last_apply_meta_path,
        }
    }
}

/// 统一单用户/系统级默认 `ctl.sock` 推导规则（与 `cordtui` 和 `scripts/install.sh` 严格对齐）：
/// - 系统级（`/etc/cordtui` 或 `/var/lib/cordtui`）→ `/run/cordtui/ctl.sock`；
/// - 单用户优先 `$XDG_RUNTIME_DIR/cordtui/ctl.sock`，未设置时回退 `<config_dir>/ctl.sock`。
pub fn default_ctl_socket_with_runtime(
    config_dir: &std::path::Path,
    state_dir: &std::path::Path,
    xdg_runtime_dir: Option<&std::ffi::OsStr>,
) -> PathBuf {
    if state_dir == std::path::Path::new("/var/lib/cordtui")
        || config_dir == std::path::Path::new("/etc/cordtui")
    {
        return PathBuf::from("/run/cordtui/ctl.sock");
    }
    if let Some(runtime_dir) = xdg_runtime_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(runtime_dir).join("cordtui").join("ctl.sock");
    }
    config_dir.join("ctl.sock")
}

fn default_ctl_socket(config_dir: &std::path::Path, state_dir: &std::path::Path) -> PathBuf {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR");
    default_ctl_socket_with_runtime(config_dir, state_dir, runtime_dir.as_deref())
}
