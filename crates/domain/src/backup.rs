//! 本地备份与恢复领域模型（纯数据类型，零 I/O 与网络依赖）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 备份/恢复范围选择（可独立勾选任意组合）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupScope {
    /// 订阅元数据与原始配置（`profiles.json` + `sources/*.yaml`）。
    pub profiles: bool,
    /// 全局覆写文件（`overrides.yaml`）。
    pub overrides: bool,
    /// 守护进程运行设置（`cordd-settings.json`，含订阅自动更新间隔）。
    pub daemon_settings: bool,
}

impl Default for BackupScope {
    fn default() -> Self {
        Self {
            profiles: true,
            overrides: true,
            daemon_settings: true,
        }
    }
}

impl BackupScope {
    /// 全部范围均启用。
    pub const fn all() -> Self {
        Self {
            profiles: true,
            overrides: true,
            daemon_settings: true,
        }
    }

    /// 判断是否未勾选任何范围。
    pub const fn is_empty(self) -> bool {
        !self.profiles && !self.overrides && !self.daemon_settings
    }
}

/// 恢复策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStrategy {
    /// 覆盖模式：按所选范围完整替换为归档内容（含清理多余的旧 `sources/*.yaml`）。
    #[default]
    Replace,
    /// 合并模式：订阅列表按 `id` 合并覆盖/追加并保留其他本地订阅；覆写与设置按所选范围替换。
    Merge,
}

impl RestoreStrategy {
    pub const fn toggle(self) -> Self {
        match self {
            Self::Replace => Self::Merge,
            Self::Merge => Self::Replace,
        }
    }
}

/// 导出本地备份请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupExportRequest {
    pub path: PathBuf,
    pub scope: BackupScope,
}

/// 导出本地备份结果摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupExportReport {
    pub path: PathBuf,
    pub created_at_rfc3339: String,
    pub scope: BackupScope,
    pub profile_count: usize,
    pub source_file_count: usize,
    pub has_overrides: bool,
    pub has_daemon_settings: bool,
    pub archive_size_bytes: u64,
    pub sha256: String,
}

/// 恢复前归档校验/预览报告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInspectReport {
    pub path: PathBuf,
    pub format_version: u32,
    pub created_at_rfc3339: String,
    pub scope: BackupScope,
    pub profile_count: usize,
    pub source_file_count: usize,
    pub has_overrides: bool,
    pub has_daemon_settings: bool,
    pub archive_size_bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// 从本地备份恢复请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRestoreRequest {
    pub path: PathBuf,
    pub scope: BackupScope,
    pub strategy: RestoreStrategy,
}

/// 恢复执行结果摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRestoreReport {
    pub path: PathBuf,
    pub scope: BackupScope,
    pub strategy: RestoreStrategy,
    pub restored_profiles: usize,
    pub restored_sources: usize,
    pub restored_overrides: bool,
    pub restored_daemon_settings: bool,
    pub reloaded: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}
