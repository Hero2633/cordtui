use std::path::Path;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::BackendError;
use crate::model::{ConfigReloadSource, SubscriptionUserInfo};

/// 单份订阅或本地配置文件的元信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileEntry {
    pub id: String,
    pub name: String,
    pub source_url: Option<String>,
    pub updated_at_rfc3339: Option<String>,
    pub active: bool,
    #[serde(default)]
    pub subscription_info: Option<SubscriptionUserInfo>,
}

/// `concord -t` 输出的单条校验告警。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationWarning {
    pub level: String,
    pub code: String,
    pub path: String,
    pub message: String,
}

/// 配置预校验结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileValidationReport {
    pub warnings: Vec<ValidationWarning>,
}

impl ProfileValidationReport {
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    pub fn warning_count(&self) -> usize {
        self.warnings.len()
    }
}

/// 配置与订阅存储端口：由 `crates/profile-store` 实现，经 `crates/app` 注入至 `crates/tui`。
/// 保证 `crates/tui` 仅依赖 `crates/domain`，不违反依赖边界矩阵。
#[async_trait]
pub trait ProfileStore: Send + Sync {
    async fn list_profiles(&self) -> Result<Vec<ProfileEntry>, BackendError>;
    async fn import_url(&self, name: &str, url: &str) -> Result<ProfileEntry, BackendError>;
    async fn import_local_file(
        &self,
        name: &str,
        path: &Path,
    ) -> Result<ProfileEntry, BackendError>;
    async fn update_profile(&self, id: &str) -> Result<ProfileEntry, BackendError>;
    async fn delete_profile(&self, id: &str) -> Result<(), BackendError>;
    async fn validate_profile(&self, id: &str) -> Result<ProfileValidationReport, BackendError>;
    /// 合并全局覆写并通过 `concord -t` 预校验后，返回可直接交给 `CoreBackend::reload_config` 的配置源。
    async fn build_active_config(
        &self,
        id: &str,
    ) -> Result<(ConfigReloadSource, ProfileValidationReport), BackendError>;
}
