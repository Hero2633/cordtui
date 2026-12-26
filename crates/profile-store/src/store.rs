use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use cordtui_domain::{
    BackendError, BackupExportReport, BackupExportRequest, BackupInspectReport,
    BackupRestoreRequest, ConfigReloadSource, ProfileEntry, ProfileStore, ProfileValidationReport,
    SubscriptionUserInfo,
};
use reqwest::Client;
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
/// 部分订阅面板按 Clash Meta User-Agent 返回 YAML 配置，默认携带兼容标识。
const DEFAULT_SUBSCRIPTION_USER_AGENT: &str =
    concat!("clash.meta/1.18.0 cordtui/", env!("CARGO_PKG_VERSION"));
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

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

    async fn read_index_unlocked(&self) -> Result<Vec<ProfileEntry>, ProfileStoreError> {
        let config_dir = self.paths().config_dir.clone();
        let index_path = self.paths().profiles_index_path();
        tokio::task::spawn_blocking(move || read_index_sync(&config_dir, &index_path))
            .await
            .map_err(|err| ProfileStoreError::Json {
                message: format!("index read task panicked: {err}"),
            })?
    }

    async fn write_index_unlocked(
        &self,
        entries: &[ProfileEntry],
    ) -> Result<(), ProfileStoreError> {
        let config_dir = self.paths().config_dir.clone();
        let index_path = self.paths().profiles_index_path();
        let payload =
            serde_json::to_vec_pretty(entries).map_err(|err| ProfileStoreError::Json {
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

        let response = client.get(url).send().await.map_err(|err| {
            if err.is_timeout() {
                ProfileStoreError::HttpTimeout {
                    timeout_ms: HTTP_TIMEOUT.as_millis() as u64,
                }
            } else {
                ProfileStoreError::HttpUnreachable {
                    message: err.to_string(),
                }
            }
        })?;

        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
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

        let bytes = response.bytes().await.map_err(|err| {
            if err.is_timeout() {
                ProfileStoreError::HttpTimeout {
                    timeout_ms: HTTP_TIMEOUT.as_millis() as u64,
                }
            } else {
                ProfileStoreError::HttpUnreachable {
                    message: err.to_string(),
                }
            }
        })?;

        if bytes.len() > MAX_SUBSCRIPTION_BYTES {
            return Err(ProfileStoreError::InvalidInput {
                message: format!(
                    "subscription response exceeded {MAX_SUBSCRIPTION_BYTES} byte limit"
                ),
            });
        }

        let body =
            String::from_utf8(bytes.to_vec()).map_err(|_| ProfileStoreError::NonYamlResponse {
                content_type: content_type.clone(),
                message: "subscription response is not valid UTF-8 text".into(),
            })?;

        if !status.is_success() {
            let preview: String = body.trim().chars().take(160).collect();
            let message = if preview.is_empty() {
                status.to_string()
            } else {
                preview
            };
            return Err(ProfileStoreError::HttpStatus {
                status: status.as_u16(),
                message,
            });
        }

        let _ = validate_profile_yaml(&body, content_type.as_deref())?;
        Ok(DownloadedSubscription { body, userinfo })
    }

    async fn render_merged_yaml(&self, id: &str) -> Result<String, ProfileStoreError> {
        let source_path = self.source_path(id)?;
        let state_dir = self.paths().state_dir.clone();
        let config_dir = self.paths().config_dir.clone();
        let overrides_path = self.paths().overrides_path();
        let id_owned = id.to_owned();

        tokio::task::spawn_blocking(move || {
            let source_yaml = read_optional_string_no_symlink(&state_dir, &source_path)?
                .ok_or(ProfileStoreError::NotFound { id: id_owned })?;
            let overrides_yaml = read_optional_string_no_symlink(&config_dir, &overrides_path)?;
            merge_and_strip_external_controllers(&source_yaml, overrides_yaml.as_deref())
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
        let trimmed_name = validate_profile_name(name)?;
        let trimmed_url = url.trim();
        let downloaded = self.fetch_subscription(trimmed_url).await?;

        let _guard = self.inner.io_lock.lock().await;
        let mut entries = self.read_index_unlocked().await?;
        let id = allocate_profile_id(&trimmed_name, &entries, &self.paths().sources_dir());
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
            source_url: Some(trimmed_url.to_owned()),
            updated_at_rfc3339: Some(now_rfc3339_utc()),
            active: false,
            subscription_info: downloaded.userinfo,
        };
        entries.push(entry.clone());
        if let Err(err) = self.write_index_unlocked(&entries).await {
            let _ = tokio::task::spawn_blocking(move || {
                remove_file_no_symlink(&cleanup_root, &cleanup_path)
            })
            .await;
            return Err(err.into());
        }
        debug!(profile_id = %entry.id, "imported remote subscription profile");
        Ok(entry)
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
        let mut entries = self.read_index_unlocked().await?;
        let id = allocate_profile_id(&trimmed_name, &entries, &self.paths().sources_dir());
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
        };
        entries.push(entry.clone());
        if let Err(err) = self.write_index_unlocked(&entries).await {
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

        let _guard = self.inner.io_lock.lock().await;
        let mut entries = self.read_index_unlocked().await?;
        let Some(pos) = entries.iter().position(|entry| entry.id == id) else {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        };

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

        let entry = &mut entries[pos];
        entry.updated_at_rfc3339 = Some(now_rfc3339_utc());
        if downloaded.userinfo.is_some() {
            entry.subscription_info = downloaded.userinfo;
        }
        let updated = entry.clone();
        self.write_index_unlocked(&entries).await?;
        debug!(profile_id = %updated.id, "updated remote subscription profile");
        Ok(updated)
    }

    async fn delete_profile(&self, id: &str) -> Result<(), BackendError> {
        validate_profile_id(id)?;
        let _guard = self.inner.io_lock.lock().await;
        let mut entries = self.read_index_unlocked().await?;
        let Some(pos) = entries.iter().position(|entry| entry.id == id) else {
            return Err(ProfileStoreError::NotFound { id: id.to_owned() }.into());
        };

        let source_path = self.source_path(id)?;
        let state_dir = self.paths().state_dir.clone();
        tokio::task::spawn_blocking(move || remove_file_no_symlink(&state_dir, &source_path))
            .await
            .map_err(|err| ProfileStoreError::InvalidYaml {
                message: format!("source delete task panicked: {err}"),
            })??;

        entries.remove(pos);
        self.write_index_unlocked(&entries).await?;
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
        let mut entries = self.read_index_unlocked().await?;
        if !entries.iter().any(|entry| entry.id == id) {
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
                        for entry in &mut entries {
                            entry.active = entry.id == id;
                        }
                        self.write_index_unlocked(&entries).await?;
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
}

fn read_index_sync(
    config_dir: &Path,
    index_path: &Path,
) -> Result<Vec<ProfileEntry>, ProfileStoreError> {
    reject_if_symlink(config_dir)?;
    let Some(raw) = read_optional_string_no_symlink(config_dir, index_path)? else {
        return Ok(Vec::new());
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&raw).map_err(|err| ProfileStoreError::Json {
        message: format!("failed to parse '{}': {err}", index_path.display()),
    })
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
