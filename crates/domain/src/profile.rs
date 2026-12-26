use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::BackendError;
use crate::model::{ConfigReloadSource, SubscriptionUserInfo};

/// 单份订阅或本地配置文件的元信息（不包含原始 Age 私钥明文，避免经日志/Debug 泄露）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileEntry {
    pub id: String,
    pub name: String,
    pub source_url: Option<String>,
    pub updated_at_rfc3339: Option<String>,
    pub active: bool,
    #[serde(default)]
    pub subscription_info: Option<SubscriptionUserInfo>,
    /// 按订阅自动更新开关：`None` 跟随全局间隔，`Some(true)` 启用，`Some(false)` 禁用。
    #[serde(default)]
    pub auto_update: Option<bool>,
    /// 按订阅自动更新间隔（分钟，`1..=43200`）；`None` 跟随全局间隔。
    #[serde(default)]
    pub auto_update_interval_minutes: Option<u32>,
    /// 是否已保存可选 Age 私钥（明文仅存于本地 `0600`/`0660` 存储中，不回传至客户端）。
    #[serde(default)]
    pub has_age_key: bool,
}

/// 只记录显式关联。暂停时沿用上次检查状态，真实测速结果仍由内核维护。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeSync {
    pub enabled: bool,
    pub sources: Vec<String>,
    pub bindings: BTreeMap<String, NodeBinding>,
    pub checked_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeBinding {
    pub source_id: String,
    pub upstream: String,
    pub enabled: bool,
    #[serde(default)]
    pub status: NodeMatch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeMatch {
    #[default]
    Pending,
    Matched,
    Missing,
}

impl NodeBinding {
    pub fn new(source_id: String, upstream: String) -> Self {
        Self {
            source_id,
            upstream,
            enabled: true,
            status: NodeMatch::Pending,
        }
    }
}

/// 只包含显示所需的名称与标识。完整订阅地址和节点参数留在守护进程。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSource {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSourcePage {
    pub sources: Vec<NodeSource>,
    pub nodes: Vec<String>,
    pub offset: usize,
    pub total: usize,
}

/// 预览也使用同一视图。新增和移除在明确保存前仅存在于草稿中。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSyncView {
    pub id: String,
    pub local_nodes: Vec<String>,
    pub version: String,
    pub sync: NodeSync,
    pub suggested: Vec<String>,
    pub unlinked: Vec<String>,
}

impl NodeSyncView {
    pub fn edit_binding(&mut self, local: &str, choice: Option<NodeBinding>) {
        self.suggested.retain(|name| name != local);
        if let Some(binding) = choice {
            self.sync.bindings.insert(local.to_owned(), binding);
        } else {
            self.sync.bindings.remove(local);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSyncEdit {
    pub version: String,
    pub sync: NodeSync,
    #[serde(default)]
    pub confirm_unlink: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSyncStats {
    pub updated: usize,
    pub unchanged: usize,
    pub missing: usize,
    pub skipped: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSyncResult {
    pub view: NodeSyncView,
    pub stats: NodeSyncStats,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileUpdateResult {
    pub id: String,
    pub active: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSyncReport {
    pub id: String,
    pub active: bool,
    pub stats: NodeSyncStats,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileUpdateBatch {
    pub sources: Vec<ProfileUpdateResult>,
    pub targets: Vec<NodeSyncReport>,
}

impl ProfileUpdateBatch {
    /// 兼容旧服务。在探测到缺少批量能力时使用，写请求发送后绝不盲目重试。
    pub async fn sequential(store: &(impl ProfileStore + ?Sized), ids: &[String]) -> Self {
        let mut seen = std::collections::BTreeSet::new();
        let mut batch = Self::default();
        for id in ids {
            if seen.insert(id) {
                let result = store.update_profile(id).await;
                batch.sources.push(ProfileUpdateResult {
                    id: id.clone(),
                    active: result.as_ref().is_ok_and(|p| p.active),
                    error: result.err().map(|e| e.to_string()),
                });
            }
        }
        batch
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSyncImpact {
    pub version: String,
    pub targets: Vec<BindingImpact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingImpact {
    pub id: String,
    pub name: String,
    pub bindings: usize,
}

/// 可选 Age 私钥更新意图，自定义 `Debug` 确保密钥永远不会进入日志。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "value", rename_all = "snake_case")]
pub enum AgeKeyPatch {
    #[default]
    Keep,
    Clear,
    Set(String),
}

impl fmt::Debug for AgeKeyPatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Keep => f.write_str("Keep"),
            Self::Clear => f.write_str("Clear"),
            Self::Set(_) => f.write_str("Set([REDACTED])"),
        }
    }
}

// 旧客户端把「不修改」编码为 null。恢复继承必须与其区分，避免重命名等操作意外清空定时设置。
mod schedule_patch {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Reset {
        Inherit,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Change<T> {
        Set(T),
        Reset(Reset),
    }

    pub fn serialize<T: Serialize, S: Serializer>(
        value: &Option<Option<T>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            None => serializer.serialize_none(),
            Some(None) => serializer.serialize_str("inherit"),
            Some(Some(v)) => v.serialize(serializer),
        }
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Ok(
            Option::<Change<T>>::deserialize(deserializer)?.map(|change| match change {
                Change::Set(v) => Some(v),
                Change::Reset(Reset::Inherit) => None,
            }),
        )
    }
}

/// 单条配置元数据编辑补丁。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilePatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    /// `None` 不修改；`Some(None)` 清除以跟随全局；`Some(Some(bool))` 显式开关。
    #[serde(
        default,
        with = "schedule_patch",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_update: Option<Option<bool>>,
    /// `None` 不修改；`Some(None)` 清除以跟随全局；`Some(Some(minutes))` 设定分钟数。
    #[serde(
        default,
        with = "schedule_patch",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_update_interval_minutes: Option<Option<u32>>,
    #[serde(default)]
    pub age_key: AgeKeyPatch,
}

/// 单条配置合并覆写并剥离外部控制器后的只读 YAML 预览。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilePreview {
    pub id: String,
    pub name: String,
    pub merged_yaml: String,
    pub line_count: usize,
    pub byte_len: usize,
    pub truncated: bool,
}

/// 单条配置导出本地 YAML 文件结果摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileExportResult {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub byte_len: usize,
    pub sha256: String,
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
    /// 更新源。托管运行时若目标仍是激活配置，须在返回成功前完成重载。
    async fn update_profile(&self, id: &str) -> Result<ProfileEntry, BackendError>;
    async fn update_profiles(&self, ids: &[String]) -> Result<ProfileUpdateBatch, BackendError> {
        Ok(ProfileUpdateBatch::sequential(self, ids).await)
    }
    async fn node_sync_view(
        &self,
        _id: &str,
        _preview: Option<Vec<String>>,
    ) -> Result<NodeSyncView, BackendError> {
        Err(BackendError::Unsupported("node sync"))
    }
    async fn node_sync_sources(
        &self,
        _source: Option<String>,
        _offset: usize,
        _limit: usize,
    ) -> Result<NodeSourcePage, BackendError> {
        Err(BackendError::Unsupported("node sync"))
    }
    async fn save_node_sync(
        &self,
        _id: &str,
        _edit: NodeSyncEdit,
    ) -> Result<NodeSyncResult, BackendError> {
        Err(BackendError::Unsupported("node sync"))
    }
    async fn run_node_sync(
        &self,
        _id: &str,
        _local: Option<String>,
    ) -> Result<NodeSyncResult, BackendError> {
        Err(BackendError::Unsupported("node sync"))
    }
    async fn deletion_impact(&self, _id: &str) -> Result<Option<NodeSyncImpact>, BackendError> {
        Ok(None)
    }
    async fn delete_profile_checked(
        &self,
        id: &str,
        version: Option<String>,
    ) -> Result<(), BackendError> {
        if version.is_some() {
            return Err(BackendError::Unsupported("node sync"));
        }
        self.delete_profile(id).await
    }
    async fn delete_profile(&self, id: &str) -> Result<(), BackendError>;
    async fn validate_profile(&self, id: &str) -> Result<ProfileValidationReport, BackendError>;
    /// 合并全局覆写并通过 `concord -t` 预校验后，返回可直接交给 `CoreBackend::reload_config` 的配置源。
    async fn build_active_config(
        &self,
        id: &str,
    ) -> Result<(ConfigReloadSource, ProfileValidationReport), BackendError>;

    /// 守护进程实现必须在同一个写事务内完成构建与应用。
    async fn activate_profile(
        &self,
        id: &str,
        backend: &dyn crate::CoreBackend,
    ) -> Result<(ConfigReloadSource, ProfileValidationReport), BackendError> {
        let (source, report) = self.build_active_config(id).await?;
        backend.reload_config(source.clone()).await?;
        Ok((source, report))
    }

    async fn update_profile_meta(
        &self,
        _id: &str,
        _patch: ProfilePatch,
    ) -> Result<ProfileEntry, BackendError> {
        Err(BackendError::Unsupported("profile edit"))
    }

    async fn reorder_profiles(
        &self,
        _ordered_ids: &[String],
    ) -> Result<Vec<ProfileEntry>, BackendError> {
        Err(BackendError::Unsupported("profile reorder"))
    }

    async fn profile_extension(
        &self,
        _id: &str,
        _content: Option<String>,
    ) -> Result<String, BackendError> {
        Err(BackendError::Unsupported("profile extension"))
    }
    async fn save_profile_extension_checked(
        &self,
        _id: &str,
        _expected: String,
        _content: String,
    ) -> Result<String, BackendError> {
        Err(BackendError::Unsupported("checked extension save"))
    }
    async fn profile_links(&self, _id: &str) -> Result<String, BackendError> {
        Err(BackendError::Unsupported("profile links"))
    }
    async fn preview_profile(&self, _id: &str) -> Result<ProfilePreview, BackendError> {
        Err(BackendError::Unsupported("profile preview"))
    }

    async fn export_profile_yaml(
        &self,
        _id: &str,
        _dest_path: &Path,
    ) -> Result<ProfileExportResult, BackendError> {
        Err(BackendError::Unsupported("profile export"))
    }
}
