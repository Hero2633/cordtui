pub(crate) mod node_sync;

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use cordtui_domain::{
    AgeKeyPatch, BackendError, BackupExportReport, BackupExportRequest, BackupInspectReport,
    BackupRestoreRequest, ConfigReloadSource, ProfileEntry, ProfileExportResult, ProfilePatch,
    ProfilePreview, ProfileStore, ProfileValidationReport, SubscriptionUserInfo,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tracing::{debug, warn};

use crate::StorePaths;
use crate::backup::{RestoreOutcome, export_backup_sync, inspect_backup_sync, restore_backup_sync};
use crate::error::ProfileStoreError;
use crate::fs_ops::{
    TempFileGuard, atomic_write_no_symlink, compute_file_sha256, compute_sha256_hex,
    ensure_dir_no_symlink, ensure_regular_target_no_symlink, read_optional_string_no_symlink,
    reject_if_symlink, remove_file_no_symlink, validate_profile_id,
};
use crate::merge::{merge_and_strip_external_controllers, validate_profile_yaml};
use crate::time::now_rfc3339_utc;
use crate::userinfo::parse_subscription_userinfo;
use crate::validator::run_concord_validate;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SUBSCRIPTION_BYTES: usize = 32 * 1024 * 1024;
const MAX_PREVIEW_BYTES: usize = 256 * 1024;
const MAX_AUTO_UPDATE_MINUTES: u32 = 43_200;
/// 部分订阅面板按 Clash Meta User-Agent 返回 YAML 配置，默认携带兼容标识。
const DEFAULT_SUBSCRIPTION_USER_AGENT: &str =
    concat!("clash.meta/1.18.0 cordtui/", env!("CARGO_PKG_VERSION"));
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 磁盘 `profiles.json` 私有记录结构：将可选 `age_key` 仅保留在 `0600`/`0660` 落盘文件中，
/// 转换为领域 `ProfileEntry` 时自动剥离明文，仅暴露 `has_age_key`。
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredProfileRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    node_sync: Option<cordtui_domain::NodeSync>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    selections: BTreeMap<String, ManualSelection>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    extension: String,
    #[serde(flatten)]
    entry: ProfileEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    age_key: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ManualSelection {
    kind: cordtui_domain::ProxyGroupType,
    member: String,
}

impl std::ops::Deref for StoredProfileRecord {
    type Target = ProfileEntry;
    fn deref(&self) -> &ProfileEntry {
        &self.entry
    }
}
impl std::ops::DerefMut for StoredProfileRecord {
    fn deref_mut(&mut self) -> &mut ProfileEntry {
        &mut self.entry
    }
}
impl StoredProfileRecord {
    fn from_entry(mut entry: ProfileEntry, age_key: Option<String>) -> Self {
        entry.has_age_key = age_key.as_deref().is_some_and(|k| !k.is_empty());
        Self {
            entry,
            age_key,
            node_sync: None,
            extension: String::new(),
            selections: BTreeMap::new(),
        }
    }

    fn into_public(mut self) -> ProfileEntry {
        self.entry.has_age_key = self.age_key.as_deref().is_some_and(|k| !k.is_empty());
        self.entry
    }

    fn to_public(&self) -> ProfileEntry {
        let mut out = self.entry.clone();
        out.has_age_key = self.age_key.as_deref().is_some_and(|k| !k.is_empty());
        out
    }
}

/// `FileProfileStore` 运行配置（宿主托管模式，始终剥离订阅中的外部控制器配置）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileStoreConfig {
    pub paths: StorePaths,
    pub concord_bin: PathBuf,
}

impl ProfileStoreConfig {
    pub fn new(paths: StorePaths, concord_bin: PathBuf) -> Self {
        Self { paths, concord_bin }
    }
}

/// 仅由当前进程构造，下载完成后在持有配置锁时核对订阅身份。
pub struct ProfileUpdate {
    id: String,
    url: String,
    downloaded: DownloadedSubscription,
}

pub struct PendingImport {
    name: String,
    url: String,
    downloaded: DownloadedSubscription,
}

struct DownloadedSubscription {
    body: String,
    userinfo: Option<SubscriptionUserInfo>,
}

struct StoreInner {
    config: ProfileStoreConfig,
    http_client: Result<Client, String>,
    /// 串行化对 `profiles.json` 与 `active.yaml` 的读写切换，防止并发任务导致元数据与落盘文件漂移。
    io_lock: Mutex<()>,
    allow_payload_fallback: bool,
}

/// 基于本地文件系统的多订阅配置仓库，实现 `cordtui_domain::ProfileStore`。
#[derive(Clone)]
pub struct FileProfileStore {
    inner: Arc<StoreInner>,
}

impl FileProfileStore {
    pub async fn prepare_update(&self, id: &str) -> Result<ProfileUpdate, BackendError> {
        validate_profile_id(id)?;

        // 先读取目标 URL，释放锁后再执行网络下载，避免慢速订阅阻塞其他读写操作。
        let url = {
            let _guard = self.inner.io_lock.lock().await;
            let entries = self.read_index_unlocked().await?;
            let entry = entries
                .iter()
                .find(|entry| entry.id == id)
                .ok_or_else(|| ProfileStoreError::NotFound { id: id.to_owned() })?;
            entry
                .source_url
                .clone()
                .ok_or_else(|| ProfileStoreError::LocalProfileNotUpdatable { id: id.to_owned() })?
        };

        let downloaded = self.fetch_subscription(&url).await?;
        Ok(ProfileUpdate {
            id: id.to_owned(),
            url,
            downloaded,
        })
    }

    pub async fn commit_update(&self, update: ProfileUpdate) -> Result<ProfileEntry, BackendError> {
        let ProfileUpdate {
            id,
            url,
            downloaded,
        } = update;
        let id = id.as_str();

        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        let Some(pos) = records.iter().position(|rec| rec.entry.id == id) else {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        };

        if records[pos].entry.source_url.as_deref() != Some(url.as_str()) {
            return Err(ProfileStoreError::InvalidInput {
                message: "Subscription changed during download, retry the update".into(),
            }
            .into());
        }
        node_sync::validate_feed(&records, id, &downloaded.body)?;
        let source_path = self.source_path(id)?;
        let state_dir = self.paths().state_dir.clone();
        let body_bytes = downloaded.body.into_bytes();

        tokio::task::spawn_blocking(move || {
            atomic_write_no_symlink(&state_dir, &source_path, &body_bytes)
        })
        .await
        .map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("source update task panicked: {err}"),
        })??;

        let rec = &mut records[pos];
        rec.entry.updated_at_rfc3339 = Some(now_rfc3339_utc());
        if downloaded.userinfo.is_some() {
            rec.entry.subscription_info = downloaded.userinfo;
        }
        let updated = rec.to_public();
        self.write_records_unlocked(&records).await?;
        debug!(profile_id = %updated.id, "updated remote subscription profile");
        Ok(updated)
    }

    pub async fn prepare_import(
        &self,
        name: &str,
        url: &str,
    ) -> Result<PendingImport, BackendError> {
        let trimmed_name = validate_profile_name(name)?;
        let trimmed_url = url.trim();
        let downloaded = self.fetch_subscription(trimmed_url).await?;
        Ok(PendingImport {
            name: trimmed_name,
            url: trimmed_url.to_owned(),
            downloaded,
        })
    }

    pub async fn commit_import(&self, import: PendingImport) -> Result<ProfileEntry, BackendError> {
        let PendingImport {
            name: trimmed_name,
            url: trimmed_url,
            downloaded,
        } = import;

        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        let entries_snapshot: Vec<ProfileEntry> = records.iter().map(|r| r.to_public()).collect();
        let id = allocate_profile_id(
            &trimmed_name,
            &entries_snapshot,
            &self.paths().sources_dir(),
        );
        let source_path = self.source_path(&id)?;
        let state_dir = self.paths().state_dir.clone();
        let body_bytes = downloaded.body.into_bytes();

        let cleanup_path = source_path.clone();
        let cleanup_root = state_dir.clone();
        tokio::task::spawn_blocking(move || {
            atomic_write_no_symlink(&state_dir, &source_path, &body_bytes)
        })
        .await
        .map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("source write task panicked: {err}"),
        })??;

        let entry = ProfileEntry {
            id,
            name: trimmed_name,
            source_url: Some(trimmed_url),
            updated_at_rfc3339: Some(now_rfc3339_utc()),
            active: false,
            subscription_info: downloaded.userinfo,
            auto_update: None,
            auto_update_interval_minutes: None,
            has_age_key: false,
        };
        records.push(StoredProfileRecord::from_entry(entry.clone(), None));
        if let Err(err) = self.write_records_unlocked(&records).await {
            let _ = tokio::task::spawn_blocking(move || {
                remove_file_no_symlink(&cleanup_root, &cleanup_path)
            })
            .await;
            return Err(err.into());
        }
        debug!(profile_id = %entry.id, "imported remote subscription profile");
        Ok(entry)
    }

    pub fn new(config: ProfileStoreConfig) -> Self {
        let http_client = Client::builder()
            .timeout(HTTP_TIMEOUT)
            .user_agent(DEFAULT_SUBSCRIPTION_USER_AGENT)
            .build()
            .map_err(|err| err.to_string());

        Self {
            inner: Arc::new(StoreInner {
                config,
                http_client,
                io_lock: Mutex::new(()),
                allow_payload_fallback: false,
            }),
        }
    }

    /// 显式开启无写权限时的安全降级：当 `active_config_path` 所在目录报 `PermissionDenied` 时，
    /// 仍先在临时目录完成 `concord -t` 校验，再返回仅对当前运行态生效的 `ConfigReloadSource::Payload`。
    pub fn with_payload_fallback(mut self, enabled: bool) -> Self {
        let inner = Arc::make_mut(&mut self.inner);
        inner.allow_payload_fallback = enabled;
        self
    }

    pub fn config(&self) -> &ProfileStoreConfig {
        &self.inner.config
    }

    /// 只接受用户发起、内核确认的选择。自动策略的当前最优节点不属于这里。
    pub async fn save_selection(
        &self,
        group: &str,
        kind: cordtui_domain::ProxyGroupType,
        member: &str,
    ) -> Result<(), BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        let Some(active) = records.iter_mut().find(|r| r.active) else {
            return Err(BackendError::Rejected {
                status: Some(409),
                code: Some("no_active_profile".into()),
                message: "Activate a profile before selecting a proxy".into(),
            });
        };
        if member.is_empty() {
            active.selections.remove(group);
        } else {
            active.selections.insert(
                group.into(),
                ManualSelection {
                    kind,
                    member: member.into(),
                },
            );
        }
        self.write_records_unlocked(&records).await?;
        Ok(())
    }

    /// 同名组在更新后可能从手选变成自动。按新配置的类型和静态成员校验，动态集合交给内核。
    pub async fn active_selections(&self) -> Result<BTreeMap<String, String>, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let choices = self
            .read_records_unlocked()
            .await?
            .into_iter()
            .find(|r| r.active)
            .map(|r| r.selections)
            .unwrap_or_default();
        if choices.is_empty() {
            return Ok(BTreeMap::new());
        }
        let paths = self.paths().clone();
        tokio::task::spawn_blocking(move || {
            let yaml =
                read_optional_string_no_symlink(&paths.config_dir, &paths.active_config_path)?;
            valid_selections(yaml.as_deref().unwrap_or_default(), choices)
        })
        .await
        .map_err(|_| BackendError::Internal {
            message: "selection validation task failed".into(),
        })?
        .map_err(Into::into)
    }

    /// 读取已落盘的 `active_config_path` 并返回 `(path, sha256_hex)`，供 `cordd` 启动时传给 `config.apply`。
    pub async fn active_config_with_sha256(&self) -> Result<(PathBuf, String), ProfileStoreError> {
        let active_path = self.paths().active_config_path.clone();
        let config_dir = self.paths().config_dir.clone();
        tokio::task::spawn_blocking(move || {
            reject_if_symlink(&config_dir)?;
            let digest = compute_file_sha256(&active_path)?;
            Ok((active_path, digest))
        })
        .await
        .map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("active config sha256 task panicked: {err}"),
        })?
    }

    /// 合并、校验并原子落盘指定配置，返回 `(active_config_path, sha256_hex, validation_report)`，
    /// 供 `cordd` 直接调用 Concord `config.apply` 的 `whole { path, sha256 }`。
    pub async fn build_active_config_with_sha256(
        &self,
        id: &str,
    ) -> Result<(PathBuf, String, ProfileValidationReport), BackendError> {
        let (source, report) = self.build_active_config(id).await?;
        match source {
            ConfigReloadSource::Path(path) => {
                let digest = tokio::task::spawn_blocking({
                    let path_clone = path.clone();
                    move || compute_file_sha256(&path_clone)
                })
                .await
                .map_err(|err| ProfileStoreError::InvalidYaml {
                    message: format!("active config sha256 task panicked: {err}"),
                })??;
                Ok((path, digest, report))
            }
            ConfigReloadSource::Payload(payload) => {
                let digest = compute_sha256_hex(payload.as_bytes());
                Ok((self.paths().active_config_path.clone(), digest, report))
            }
        }
    }

    /// 在持有仓库 `io_lock` 的前提下导出本地备份归档，避免与并发订阅写入冲突。
    pub async fn export_backup(
        &self,
        settings_path: &Path,
        request: &BackupExportRequest,
    ) -> Result<BackupExportReport, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let paths = self.paths().clone();
        let settings_path = settings_path.to_path_buf();
        let req = request.clone();
        tokio::task::spawn_blocking(move || export_backup_sync(&paths, &settings_path, &req))
            .await
            .map_err(|err| ProfileStoreError::Io {
                path: None,
                source: std::io::Error::other(format!("backup export task panicked: {err}")),
            })?
            .map_err(Into::into)
    }

    /// 校验并预览本地备份归档（只读，无需写锁）。
    pub async fn inspect_backup(&self, path: &Path) -> Result<BackupInspectReport, BackendError> {
        let target = path.to_path_buf();
        tokio::task::spawn_blocking(move || inspect_backup_sync(&target))
            .await
            .map_err(|err| ProfileStoreError::Io {
                path: None,
                source: std::io::Error::other(format!("backup inspect task panicked: {err}")),
            })?
            .map_err(Into::into)
    }

    /// 在持有仓库 `io_lock` 的前提下执行带回滚保护的本地备份恢复。
    pub async fn restore_backup(
        &self,
        settings_path: &Path,
        request: &BackupRestoreRequest,
    ) -> Result<RestoreOutcome, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let paths = self.paths().clone();
        let settings_path = settings_path.to_path_buf();
        let req = request.clone();
        tokio::task::spawn_blocking(move || restore_backup_sync(&paths, &settings_path, &req))
            .await
            .map_err(|err| ProfileStoreError::Io {
                path: None,
                source: std::io::Error::other(format!("backup restore task panicked: {err}")),
            })?
            .map_err(Into::into)
    }

    fn paths(&self) -> &StorePaths {
        &self.inner.config.paths
    }

    fn source_path(&self, id: &str) -> Result<PathBuf, ProfileStoreError> {
        validate_profile_id(id)?;
        Ok(self.paths().sources_dir().join(format!("{id}.yaml")))
    }

    async fn read_records_unlocked(&self) -> Result<Vec<StoredProfileRecord>, ProfileStoreError> {
        let config_dir = self.paths().config_dir.clone();
        let index_path = self.paths().profiles_index_path();
        tokio::task::spawn_blocking(move || read_records_sync(&config_dir, &index_path))
            .await
            .map_err(|err| ProfileStoreError::Json {
                message: format!("index read task panicked: {err}"),
            })?
    }

    async fn write_records_unlocked(
        &self,
        records: &[StoredProfileRecord],
    ) -> Result<(), ProfileStoreError> {
        let config_dir = self.paths().config_dir.clone();
        let index_path = self.paths().profiles_index_path();
        node_sync::validate_index(records, false)?;
        let payload =
            serde_json::to_vec_pretty(records).map_err(|err| ProfileStoreError::Json {
                message: err.to_string(),
            })?;
        tokio::task::spawn_blocking(move || {
            atomic_write_no_symlink(&config_dir, &index_path, &payload)
        })
        .await
        .map_err(|err| ProfileStoreError::Json {
            message: format!("index write task panicked: {err}"),
        })?
    }

    async fn read_index_unlocked(&self) -> Result<Vec<ProfileEntry>, ProfileStoreError> {
        Ok(self
            .read_records_unlocked()
            .await?
            .into_iter()
            .map(StoredProfileRecord::into_public)
            .collect())
    }

    async fn fetch_subscription(
        &self,
        url: &str,
    ) -> Result<DownloadedSubscription, ProfileStoreError> {
        validate_remote_url(url)?;
        let client =
            self.inner
                .http_client
                .as_ref()
                .map_err(|msg| ProfileStoreError::HttpUnreachable {
                    message: format!("HTTP client unavailable: {msg}"),
                })?;

        let dir = self.paths().config_dir.clone();
        let prefs = tokio::task::spawn_blocking(move || crate::read_config_overrides_file(&dir))
            .await
            .map_err(|_| ProfileStoreError::InvalidInput {
                message: "cannot load download settings".into(),
            })??
            .general;
        let custom;
        let client = if prefs.check_certificate == Some(false) || prefs.global_ua.is_some() {
            custom = Client::builder()
                .timeout(HTTP_TIMEOUT)
                .user_agent(
                    prefs
                        .global_ua
                        .as_deref()
                        .unwrap_or(DEFAULT_SUBSCRIPTION_USER_AGENT),
                )
                .danger_accept_invalid_certs(prefs.check_certificate == Some(false))
                .build()
                .map_err(|_| ProfileStoreError::InvalidInput {
                    message: "invalid subscription request settings".into(),
                })?;
            &custom
        } else {
            client
        };
        let mut response = client.get(url).send().await.map_err(download_error)?;
        let status = response.status();
        // 订阅错误页、URL 和附加头参数都可能回显凭据，错误会进入定时任务日志。
        if !status.is_success() {
            return Err(ProfileStoreError::HttpStatus {
                status: status.as_u16(),
                message: format!("Subscription server returned {status}"),
            });
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .filter(|v| v.eq_ignore_ascii_case("text/html"))
            .map(|_| "text/html");
        let userinfo = response
            .headers()
            .get("subscription-userinfo")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_subscription_userinfo);

        if let Some(len) = response.content_length() {
            if len > MAX_SUBSCRIPTION_BYTES as u64 {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!(
                        "subscription response too large ({len} bytes, limit {MAX_SUBSCRIPTION_BYTES})"
                    ),
                });
            }
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(download_error)? {
            if chunk.len() > MAX_SUBSCRIPTION_BYTES - bytes.len() {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!(
                        "subscription response exceeded {MAX_SUBSCRIPTION_BYTES} byte limit"
                    ),
                });
            }
            bytes.extend_from_slice(&chunk);
        }
        let body = String::from_utf8(bytes).map_err(|_| ProfileStoreError::NonYamlResponse {
            content_type: None,
            message: "subscription response is not valid UTF-8 text".into(),
        })?;
        validate_profile_yaml(&body, content_type).map_err(|err| match err {
            ProfileStoreError::NonYamlResponse { .. } => ProfileStoreError::NonYamlResponse {
                content_type: None,
                message: "Subscription did not return a YAML configuration".into(),
            },
            _ => ProfileStoreError::InvalidYaml {
                message: "Subscription returned invalid YAML".into(),
            },
        })?;
        Ok(DownloadedSubscription { body, userinfo })
    }

    async fn render_merged_yaml(&self, id: &str) -> Result<String, ProfileStoreError> {
        let raw = self
            .read_records_unlocked()
            .await?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| ProfileStoreError::NotFound { id: id.to_string() })?
            .extension;
        self.render_extension(id, raw).await
    }
    async fn render_extension(&self, id: &str, raw: String) -> Result<String, ProfileStoreError> {
        let source_path = self.source_path(id)?;
        let state_dir = self.paths().state_dir.clone();
        let config_dir = self.paths().config_dir.clone();
        let overrides_path = self.paths().overrides_path();
        let id_owned = id.to_owned();

        tokio::task::spawn_blocking(move || {
            let source_yaml = read_optional_string_no_symlink(&state_dir, &source_path)?
                .ok_or(ProfileStoreError::NotFound { id: id_owned })?;
            let overrides_yaml = read_optional_string_no_symlink(&config_dir, &overrides_path)?;
            let extended = crate::extension::apply(&source_yaml, &raw)?;
            let merged =
                merge_and_strip_external_controllers(&extended, overrides_yaml.as_deref())?;
            if !raw.trim().is_empty() {
                crate::extension::check_merged(&merged)?;
            }
            Ok(merged)
        })
        .await
        .map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("config merge task panicked: {err}"),
        })?
    }
}

impl Clone for StoreInner {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            http_client: self.http_client.clone(),
            io_lock: Mutex::new(()),
            allow_payload_fallback: self.allow_payload_fallback,
        }
    }
}

#[async_trait]
impl ProfileStore for FileProfileStore {
    async fn list_profiles(&self) -> Result<Vec<ProfileEntry>, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        self.read_index_unlocked().await.map_err(Into::into)
    }

    async fn import_url(&self, name: &str, url: &str) -> Result<ProfileEntry, BackendError> {
        self.commit_import(self.prepare_import(name, url).await?)
            .await
    }

    async fn import_local_file(
        &self,
        name: &str,
        path: &Path,
    ) -> Result<ProfileEntry, BackendError> {
        let trimmed_name = validate_profile_name(name)?;
        let input_path = path.to_path_buf();
        let content = tokio::task::spawn_blocking(move || -> Result<String, ProfileStoreError> {
            let raw = std::fs::read_to_string(&input_path)
                .map_err(|err| ProfileStoreError::from_io(&input_path, err))?;
            let _ = validate_profile_yaml(&raw, None)?;
            Ok(raw)
        })
        .await
        .map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("local import task panicked: {err}"),
        })??;

        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        let entries_snapshot: Vec<ProfileEntry> = records.iter().map(|r| r.to_public()).collect();
        let id = allocate_profile_id(
            &trimmed_name,
            &entries_snapshot,
            &self.paths().sources_dir(),
        );
        let source_path = self.source_path(&id)?;
        let state_dir = self.paths().state_dir.clone();
        let body_bytes = content.into_bytes();

        let cleanup_path = source_path.clone();
        let cleanup_root = state_dir.clone();
        tokio::task::spawn_blocking(move || {
            atomic_write_no_symlink(&state_dir, &source_path, &body_bytes)
        })
        .await
        .map_err(|err| ProfileStoreError::InvalidYaml {
            message: format!("source copy task panicked: {err}"),
        })??;

        let entry = ProfileEntry {
            id,
            name: trimmed_name,
            source_url: None,
            updated_at_rfc3339: Some(now_rfc3339_utc()),
            active: false,
            subscription_info: None,
            auto_update: None,
            auto_update_interval_minutes: None,
            has_age_key: false,
        };
        records.push(StoredProfileRecord::from_entry(entry.clone(), None));
        if let Err(err) = self.write_records_unlocked(&records).await {
            let _ = tokio::task::spawn_blocking(move || {
                remove_file_no_symlink(&cleanup_root, &cleanup_path)
            })
            .await;
            return Err(err.into());
        }
        debug!(profile_id = %entry.id, "imported local YAML profile");
        Ok(entry)
    }

    async fn update_profile(&self, id: &str) -> Result<ProfileEntry, BackendError> {
        self.commit_update(self.prepare_update(id).await?).await
    }

    async fn deletion_impact(
        &self,
        id: &str,
    ) -> Result<Option<cordtui_domain::NodeSyncImpact>, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        Ok(node_sync::deletion_impact(
            &self.read_records_unlocked().await?,
            id,
        )?)
    }

    async fn delete_profile(&self, id: &str) -> Result<(), BackendError> {
        self.delete_profile_checked(id, None).await
    }

    async fn delete_profile_checked(
        &self,
        id: &str,
        version: Option<String>,
    ) -> Result<(), BackendError> {
        validate_profile_id(id)?;
        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        let Some(pos) = records.iter().position(|rec| rec.entry.id == id) else {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        };

        node_sync::unlink_for_deletion(&mut records, id, version)?;
        let source_path = self.source_path(id)?;
        let state_dir = self.paths().state_dir.clone();
        tokio::task::spawn_blocking(move || remove_file_no_symlink(&state_dir, &source_path))
            .await
            .map_err(|err| ProfileStoreError::InvalidYaml {
                message: format!("source delete task panicked: {err}"),
            })??;

        if records[pos].active {
            let paths = self.paths().clone();
            tokio::task::spawn_blocking(move || {
                remove_file_no_symlink(&paths.config_dir, &paths.active_config_path)
            })
            .await
            .map_err(|_| BackendError::Internal {
                message: "Active configuration cleanup failed".into(),
            })??;
        }
        records.remove(pos);
        self.write_records_unlocked(&records).await?;
        debug!(profile_id = %id, "deleted profile");
        Ok(())
    }

    async fn validate_profile(&self, id: &str) -> Result<ProfileValidationReport, BackendError> {
        validate_profile_id(id)?;
        let _guard = self.inner.io_lock.lock().await;
        let entries = self.read_index_unlocked().await?;
        if !entries.iter().any(|entry| entry.id == id) {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        }

        let merged_yaml = self.render_merged_yaml(id).await?;
        let sources_dir = self.paths().sources_dir();
        let state_dir = self.paths().state_dir.clone();
        let prefix = format!("validate-{id}");
        let bytes = merged_yaml.into_bytes();

        let temp_guard =
            tokio::task::spawn_blocking(move || -> Result<TempFileGuard, ProfileStoreError> {
                ensure_dir_no_symlink(&state_dir, &sources_dir)?;
                TempFileGuard::create_private_in(&sources_dir, &prefix, &bytes)
            })
            .await
            .map_err(|err| ProfileStoreError::InvalidYaml {
                message: format!("temp validation file task panicked: {err}"),
            })??;

        let report = run_concord_validate(&self.inner.config.concord_bin, temp_guard.path()).await;
        drop(temp_guard);
        report.map_err(Into::into)
    }

    async fn build_active_config(
        &self,
        id: &str,
    ) -> Result<(ConfigReloadSource, ProfileValidationReport), BackendError> {
        validate_profile_id(id)?;
        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        if !records.iter().any(|rec| rec.entry.id == id) {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        }

        let merged_yaml = self.render_merged_yaml(id).await?;
        let active_path = self.paths().active_config_path.clone();
        let config_dir = self.paths().config_dir.clone();
        let merged_bytes = merged_yaml.as_bytes().to_vec();

        // 在 active_config_path 同级目录创建临时文件，并预先拦截任何符号链接。
        let temp_result =
            tokio::task::spawn_blocking(move || -> Result<TempFileGuard, ProfileStoreError> {
                let parent = ensure_regular_target_no_symlink(&config_dir, &active_path)?;
                let prefix = active_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("active.yaml");
                TempFileGuard::create_in(&parent, prefix, &merged_bytes)
            })
            .await
            .map_err(|err| ProfileStoreError::InvalidYaml {
                message: format!("active temp file task panicked: {err}"),
            })?;

        match temp_result {
            Ok(temp_guard) => {
                let report =
                    run_concord_validate(&self.inner.config.concord_bin, temp_guard.path()).await?;

                let active_target = self.paths().active_config_path.clone();
                let persist_res =
                    tokio::task::spawn_blocking(move || temp_guard.persist_to(&active_target))
                        .await
                        .map_err(|err| ProfileStoreError::InvalidYaml {
                            message: format!("active config persist task panicked: {err}"),
                        })?;

                match persist_res {
                    Ok(()) => {
                        for rec in &mut records {
                            rec.entry.active = rec.entry.id == id;
                        }
                        self.write_records_unlocked(&records).await?;
                        Ok((
                            ConfigReloadSource::Path(self.paths().active_config_path.clone()),
                            report,
                        ))
                    }
                    Err(err @ ProfileStoreError::PermissionDenied { .. })
                        if self.inner.allow_payload_fallback =>
                    {
                        warn!(
                            profile_id = %id,
                            error = %err,
                            "active config target not writable; falling back to transient Payload reload"
                        );
                        Ok((ConfigReloadSource::Payload(merged_yaml), report))
                    }
                    Err(err) => Err(err.into()),
                }
            }
            Err(err @ ProfileStoreError::PermissionDenied { .. })
                if self.inner.allow_payload_fallback =>
            {
                // 仅当调用方显式允许降级时，仍在临时目录完成 concord -t 校验后再返回临时 Payload。
                warn!(
                    profile_id = %id,
                    error = %err,
                    "active config directory not writable; validating in temp dir for transient Payload reload"
                );
                let bytes = merged_yaml.as_bytes().to_vec();
                let temp_guard = tokio::task::spawn_blocking(
                    move || -> Result<TempFileGuard, ProfileStoreError> {
                        let tmp_dir = std::env::temp_dir();
                        TempFileGuard::create_private_in(&tmp_dir, "cordtui-payload", &bytes)
                    },
                )
                .await
                .map_err(|join_err| ProfileStoreError::InvalidYaml {
                    message: format!("fallback temp file task panicked: {join_err}"),
                })??;
                let report =
                    run_concord_validate(&self.inner.config.concord_bin, temp_guard.path()).await;
                drop(temp_guard);
                let report = report?;
                Ok((ConfigReloadSource::Payload(merged_yaml), report))
            }
            Err(err) => Err(err.into()),
        }
    }

    async fn update_profile_meta(
        &self,
        id: &str,
        patch: ProfilePatch,
    ) -> Result<ProfileEntry, BackendError> {
        validate_profile_id(id)?;
        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        let Some(pos) = records.iter().position(|rec| rec.entry.id == id) else {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        };

        let rec = &mut records[pos];
        if let Some(name) = patch.name {
            rec.entry.name = validate_profile_name(&name)?;
        }
        if let Some(url) = patch.source_url {
            let trimmed = url.trim();
            validate_remote_url(trimmed)?;
            rec.entry.source_url = Some(trimmed.to_owned());
        }
        if let Some(auto) = patch.auto_update {
            rec.entry.auto_update = auto;
        }
        if let Some(mins) = patch.auto_update_interval_minutes {
            if let Some(m) = mins
                && (m == 0 || m > MAX_AUTO_UPDATE_MINUTES)
            {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!(
                        "auto_update_interval_minutes must be in 1..={MAX_AUTO_UPDATE_MINUTES}"
                    ),
                }
                .into());
            }
            rec.entry.auto_update_interval_minutes = mins;
        }
        match patch.age_key {
            AgeKeyPatch::Keep => {}
            AgeKeyPatch::Clear => rec.age_key = None,
            AgeKeyPatch::Set(raw_key) => {
                let trimmed = raw_key.trim();
                if trimmed.is_empty() {
                    rec.age_key = None;
                } else {
                    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
                        return Err(ProfileStoreError::InvalidInput {
                            message:
                                "Age private key must not contain whitespace or control characters"
                                    .into(),
                        }
                        .into());
                    }
                    rec.age_key = Some(trimmed.to_owned());
                }
            }
        }
        rec.entry.has_age_key = rec.age_key.as_deref().is_some_and(|k| !k.is_empty());
        let updated = rec.to_public();
        self.write_records_unlocked(&records).await?;
        debug!(profile_id = %updated.id, has_age_key = updated.has_age_key, "updated profile metadata");
        Ok(updated)
    }

    async fn reorder_profiles(
        &self,
        ordered_ids: &[String],
    ) -> Result<Vec<ProfileEntry>, BackendError> {
        let _guard = self.inner.io_lock.lock().await;
        let records = self.read_records_unlocked().await?;
        if ordered_ids.len() != records.len() {
            return Err(ProfileStoreError::InvalidInput {
                message: format!(
                    "ordered_ids length ({}) does not match stored profiles count ({})",
                    ordered_ids.len(),
                    records.len()
                ),
            }
            .into());
        }

        let mut seen = BTreeSet::new();
        let mut reordered = Vec::with_capacity(records.len());
        for id in ordered_ids {
            validate_profile_id(id)?;
            if !seen.insert(id.as_str()) {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!("duplicate profile id '{id}' in reorder request"),
                }
                .into());
            }
            let Some(rec) = records.iter().find(|r| r.entry.id == *id) else {
                return Err(ProfileStoreError::NotFound { id: id.clone() }.into());
            };
            reordered.push(rec.clone());
        }

        self.write_records_unlocked(&reordered).await?;
        Ok(reordered
            .into_iter()
            .map(StoredProfileRecord::into_public)
            .collect())
    }

    async fn profile_extension(
        &self,
        id: &str,
        content: Option<String>,
    ) -> Result<String, BackendError> {
        validate_profile_id(id)?;
        let _guard = self.inner.io_lock.lock().await;
        let mut records = self.read_records_unlocked().await?;
        let rec = records
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| ProfileStoreError::NotFound { id: id.into() })?;
        if let Some(raw) = content {
            let merged = self.render_extension(id, raw.clone()).await?;
            let state = self.paths().state_dir.clone();
            let sources = self.paths().sources_dir();
            let temp = tokio::task::spawn_blocking(move || {
                ensure_dir_no_symlink(&state, &sources)?;
                TempFileGuard::create_private_in(&sources, "extension", merged.as_bytes())
            })
            .await
            .map_err(|_| BackendError::Internal {
                message: "extension validation task failed".into(),
            })??;
            run_concord_validate(&self.inner.config.concord_bin, temp.path()).await?;
            rec.extension = raw.clone();
            self.write_records_unlocked(&records).await?;
            Ok(raw)
        } else {
            Ok(rec.extension.clone())
        }
    }
    async fn preview_profile(&self, id: &str) -> Result<ProfilePreview, BackendError> {
        validate_profile_id(id)?;
        let _guard = self.inner.io_lock.lock().await;
        let records = self.read_records_unlocked().await?;
        let Some(rec) = records.iter().find(|r| r.entry.id == id) else {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        };
        let name = rec.entry.name.clone();
        let merged = self.render_merged_yaml(id).await?;
        let byte_len = merged.len();
        let line_count = merged.lines().count();
        let (preview_text, truncated) = if byte_len > MAX_PREVIEW_BYTES {
            let mut end = MAX_PREVIEW_BYTES;
            while end > 0 && !merged.is_char_boundary(end) {
                end -= 1;
            }
            (merged[..end].to_owned(), true)
        } else {
            (merged, false)
        };

        Ok(ProfilePreview {
            id: id.to_owned(),
            name,
            merged_yaml: preview_text,
            line_count,
            byte_len,
            truncated,
        })
    }

    async fn export_profile_yaml(
        &self,
        id: &str,
        dest_path: &Path,
    ) -> Result<ProfileExportResult, BackendError> {
        validate_profile_id(id)?;
        if dest_path.as_os_str().is_empty() {
            return Err(ProfileStoreError::InvalidInput {
                message: "export path must not be empty".into(),
            }
            .into());
        }
        if dest_path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(ProfileStoreError::InvalidInput {
                message: format!(
                    "export path '{}' must not contain '..'",
                    dest_path.display()
                ),
            }
            .into());
        }

        let _guard = self.inner.io_lock.lock().await;
        let records = self.read_records_unlocked().await?;
        let Some(rec) = records.iter().find(|r| r.entry.id == id) else {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        };
        let name = rec.entry.name.clone();
        let merged = self.render_merged_yaml(id).await?;
        let byte_len = merged.len();
        let sha256 = compute_sha256_hex(merged.as_bytes());
        let target = dest_path.to_path_buf();
        let bytes = merged.into_bytes();

        tokio::task::spawn_blocking(move || write_private_export_file(&target, &bytes))
            .await
            .map_err(|err| ProfileStoreError::Io {
                path: None,
                source: std::io::Error::other(format!("profile export task panicked: {err}")),
            })??;

        Ok(ProfileExportResult {
            id: id.to_owned(),
            name,
            path: dest_path.to_path_buf(),
            byte_len,
            sha256,
        })
    }
}

fn valid_selections(
    yaml: &str,
    choices: BTreeMap<String, ManualSelection>,
) -> Result<BTreeMap<String, String>, ProfileStoreError> {
    use cordtui_domain::ProxyGroupType;
    let config = validate_profile_yaml(yaml, None)?;
    let groups: BTreeMap<_, _> = config["proxy-groups"]
        .as_sequence()
        .into_iter()
        .flatten()
        .filter_map(|g| Some((g["name"].as_str()?, g)))
        .collect();
    Ok(choices
        .into_iter()
        .filter_map(|(name, choice)| {
            if choice.member.is_empty() || !choice.kind.supports_manual_select() {
                return None;
            }
            if let Some(group) = groups.get(name.as_str()) {
                if ProxyGroupType::from_raw(group["type"].as_str()?) != choice.kind {
                    return None;
                }
                let dynamic = group["use"].is_sequence()
                    || [
                        "include-all",
                        "include-all-proxies",
                        "include-all-providers",
                    ]
                    .iter()
                    .any(|k| group[*k].as_bool() == Some(true));
                if !dynamic
                    && !group["proxies"]
                        .as_sequence()?
                        .iter()
                        .any(|p| p.as_str() == Some(&choice.member))
                {
                    return None;
                }
            } else if name != "GLOBAL" || choice.kind != ProxyGroupType::Selector {
                return None;
            }
            Some((name, choice.member))
        })
        .collect())
}

fn read_records_sync(
    config_dir: &Path,
    index_path: &Path,
) -> Result<Vec<StoredProfileRecord>, ProfileStoreError> {
    reject_if_symlink(config_dir)?;
    let Some(raw) = read_optional_string_no_symlink(config_dir, index_path)? else {
        return Ok(Vec::new());
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let records: Vec<StoredProfileRecord> =
        serde_json::from_str(&raw).map_err(|err| ProfileStoreError::Json {
            message: format!("failed to parse '{}': {err}", index_path.display()),
        })?;
    node_sync::validate_index(&records, false)?;
    Ok(records)
}

fn write_private_export_file(target: &Path, bytes: &[u8]) -> Result<(), ProfileStoreError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    reject_if_symlink(parent)?;
    match std::fs::symlink_metadata(parent) {
        Ok(meta) if !meta.is_dir() => {
            return Err(ProfileStoreError::InvalidInput {
                message: format!("export parent '{}' is not a directory", parent.display()),
            });
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.recursive(true).mode(0o700);
                builder
                    .create(parent)
                    .map_err(|io_err| ProfileStoreError::from_io(parent, io_err))?;
            }
            #[cfg(not(unix))]
            {
                std::fs::create_dir_all(parent)
                    .map_err(|io_err| ProfileStoreError::from_io(parent, io_err))?;
            }
            reject_if_symlink(parent)?;
        }
        Err(err) => return Err(ProfileStoreError::from_io(parent, err)),
    }

    match std::fs::symlink_metadata(target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ProfileStoreError::SymlinkRejected {
                path: target.to_path_buf(),
            });
        }
        Ok(meta) if meta.is_dir() => {
            return Err(ProfileStoreError::InvalidInput {
                message: format!("export target '{}' is a directory", target.display()),
            });
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(ProfileStoreError::from_io(target, err)),
    }

    let prefix = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("profile");
    let guard = TempFileGuard::create_private_in(parent, prefix, bytes)?;
    guard.persist_to(target)
}

fn validate_profile_name(name: &str) -> Result<String, ProfileStoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: "profile name must not be empty".into(),
        });
    }
    Ok(trimmed.to_owned())
}

fn download_error(error: reqwest::Error) -> ProfileStoreError {
    if error.is_timeout() {
        ProfileStoreError::HttpTimeout {
            timeout_ms: HTTP_TIMEOUT.as_millis() as u64,
        }
    } else {
        ProfileStoreError::HttpUnreachable {
            message: error.without_url().to_string(),
        }
    }
}

fn validate_remote_url(url: &str) -> Result<(), ProfileStoreError> {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(ProfileStoreError::InvalidInput {
            message: "subscription URL must use http:// or https:// scheme".into(),
        });
    }
    Ok(())
}

fn allocate_profile_id(name: &str, existing: &[ProfileEntry], sources_dir: &Path) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 24 {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    let prefix = if slug.is_empty() { "profile" } else { slug };

    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);

    loop {
        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!("{prefix}-{millis:x}-{seq:x}");
        let exists_in_index = existing.iter().any(|entry| entry.id == candidate);
        let exists_on_disk = sources_dir.join(format!("{candidate}.yaml")).exists();
        if !exists_in_index && !exists_on_disk {
            return candidate;
        }
    }
}
