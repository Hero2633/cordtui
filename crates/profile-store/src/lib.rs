//! 本地多订阅配置仓库、覆写合并与 `concord -t` 预校验模块。
//! 实现 `cordtui_domain::ProfileStore`，具体实现计划见 `docs/roadmap.md`（Phase 2 T8）。

mod backup;
mod config_override;
mod error;
pub mod extension;
mod fs_ops;
mod geo_override;
mod merge;
mod mitm_override;
mod store;
mod time;
mod transaction;
pub use transaction::{ConfigFile, ConfigTransaction};
mod userinfo;
mod validator;

use std::path::PathBuf;

pub use backup::{
    BACKUP_FORMAT_MAGIC, BACKUP_FORMAT_VERSION, MAX_BACKUP_ARCHIVE_BYTES, RestoreOutcome,
    export_backup_sync, inspect_backup_sync, restore_backup_sync,
};
pub use config_override::{
    apply_config_overrides_yaml, import_provider_yaml, parse_config_overrides_yaml,
    persist_general_patch, read_config_overrides_file, sanitize_raw_overrides_yaml,
    write_config_overrides_file, write_raw_overrides_yaml_file,
};
pub use error::ProfileStoreError;
pub use fs_ops::{compute_file_sha256, compute_file_sha256_async, compute_sha256_hex};
pub use geo_override::{
    apply_geox_url_override_yaml, parse_geox_url_override_yaml, read_geox_url_overrides_file,
    validate_geo_url, write_geox_url_override_file,
};
pub use merge::apply_tailscale_overlay;
pub use mitm_override::{
    apply_mitm_override_yaml, parse_mitm_override_yaml, read_mitm_override_file,
    write_mitm_override_file,
};
pub use store::node_sync::{NodeSyncChange, NodeSyncOperation};
pub use store::{FileProfileStore, PendingImport, ProfileStoreConfig, ProfileUpdate};
pub use userinfo::parse_subscription_userinfo;

/// 配置与运行态路径布局：
/// - 用户级部署：全部位于 `$XDG_CONFIG_HOME/cordtui/`（回退 `$HOME/.config/cordtui/`）
/// - 系统级 systemd 部署：`config_dir` 对应 `/etc/cordtui`，`state_dir` 对应 `/var/lib/cordtui`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePaths {
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    pub active_config_path: PathBuf,
}

impl StorePaths {
    /// 用户级默认路径布局：遵循 `$XDG_CONFIG_HOME/cordtui`，未设置或为空时回退 `$HOME/.config/cordtui`。
    pub fn user_default() -> Self {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty());
        let home = std::env::var_os("HOME").filter(|v| !v.is_empty());
        Self::user_from_env(xdg.map(PathBuf::from), home.map(PathBuf::from))
    }

    /// 供内部与测试使用的确定性环境路径构造，避免测试中修改全局进程环境变量。
    pub fn user_from_env(xdg_config_home: Option<PathBuf>, home: Option<PathBuf>) -> Self {
        let config_dir = match (xdg_config_home, home) {
            (Some(xdg), _) if !xdg.as_os_str().is_empty() => xdg.join("cordtui"),
            (_, Some(home)) if !home.as_os_str().is_empty() => home.join(".config").join("cordtui"),
            _ => PathBuf::from(".config").join("cordtui"),
        };
        let active_config_path = config_dir.join("runtime").join("active.yaml");
        Self {
            state_dir: config_dir.clone(),
            config_dir,
            active_config_path,
        }
    }

    /// 系统级 systemd 默认路径布局（`/etc/cordtui`、`/var/lib/cordtui`、`/etc/cordtui/active.yaml`）。
    pub fn system_default() -> Self {
        Self {
            config_dir: PathBuf::from("/etc/cordtui"),
            state_dir: PathBuf::from("/var/lib/cordtui"),
            active_config_path: PathBuf::from("/etc/cordtui/active.yaml"),
        }
    }

    /// 原始订阅 YAML 存放目录（用户级与 `config_dir/sources` 一致，系统级位于 `state_dir/sources`）。
    pub fn sources_dir(&self) -> PathBuf {
        self.state_dir.join("sources")
    }

    /// 多订阅元数据索引文件路径（`profiles.json`）。
    pub fn profiles_index_path(&self) -> PathBuf {
        self.config_dir.join("profiles.json")
    }

    /// 全局覆写补丁文件路径（`overrides.yaml`）。
    pub fn overrides_path(&self) -> PathBuf {
        self.config_dir.join("overrides.yaml")
    }
}
