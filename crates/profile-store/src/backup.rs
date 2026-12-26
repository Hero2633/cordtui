//! 本地备份与恢复归档模块（`cordtui-backup` v1）。
//!
//! 归档采用纯安全、无 `unsafe`、零新增依赖的确定性 JSON 信封格式：
//! - `format`：固定为 `"cordtui-backup"`；
//! - `version`：固定为 `1`；
//! - 每个文件条目均校验相对路径白名单、字节长度与 SHA-256；
//! - 顶层 `payload_sha256` 使用带长度前缀的规范摘要覆盖全部条目；
//! - 导出文件以 `0o600` 权限原子落盘，保护订阅链接与节点凭据；
//! - 恢复前先完成全量校验，再执行带内存快照回滚的原子写入。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

use cordtui_domain::{
    BackupExportReport, BackupExportRequest, BackupInspectReport, BackupRestoreReport,
    BackupRestoreRequest, BackupScope, DaemonSettings, ProfileEntry, RestoreStrategy,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::StorePaths;
use crate::error::ProfileStoreError;
use crate::fs_ops::{
    TempFileGuard, atomic_write_no_symlink, atomic_write_with_mode_no_symlink, compute_sha256_hex,
    read_optional_string_no_symlink, reject_if_symlink, remove_file_no_symlink,
    validate_profile_id,
};
use crate::merge::validate_profile_yaml;
use crate::store::{StoredProfileRecord, node_sync};
use crate::time::now_rfc3339_utc;

/// 归档格式魔数标识。
pub const BACKUP_FORMAT_MAGIC: &str = "cordtui-backup";
/// 归档格式版本号。
pub const BACKUP_FORMAT_VERSION: u32 = 1;

/// 归档文件最大允许体积（64 MiB，与控制面单帧上限一致）。
pub const MAX_BACKUP_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
/// 归档内单个文件最大允许体积（32 MiB，与订阅下载上限一致）。
pub const MAX_SINGLE_ENTRY_BYTES: usize = 32 * 1024 * 1024;
/// 归档内全部文件内容解包总上限（64 MiB）。
pub const MAX_TOTAL_CONTENT_BYTES: usize = 64 * 1024 * 1024;
/// 归档允许的最大源文件数量。
pub const MAX_SOURCE_FILES: usize = 256;
/// 归档允许的最大订阅条目数量。
pub const MAX_PROFILES: usize = 256;

const PATH_PROFILES_JSON: &str = "profiles.json";
const PATH_OVERRIDES_YAML: &str = "overrides.yaml";
const PATH_DAEMON_SETTINGS_JSON: &str = "cordd-settings.json";
const SOURCES_PREFIX: &str = "sources/";
const YAML_SUFFIX: &str = ".yaml";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupFileEntry {
    path: String,
    size_bytes: usize,
    sha256: String,
    content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct BackupPayload {
    #[serde(default)]
    profiles_json: Option<BackupFileEntry>,
    #[serde(default)]
    overrides_yaml: Option<BackupFileEntry>,
    #[serde(default)]
    daemon_settings_json: Option<BackupFileEntry>,
    #[serde(default)]
    sources: Vec<BackupFileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupArchive {
    format: String,
    version: u32,
    created_at_rfc3339: String,
    scope: BackupScope,
    payload_sha256: String,
    payload: BackupPayload,
}

/// 恢复事务内部结果，供 `cordd` 决定是否同步设置调度器及热重载运行配置。
#[derive(Debug, Clone)]
pub struct RestoreOutcome {
    pub report: BackupRestoreReport,
    pub needs_settings_sync: bool,
    pub reload_profile_id: Option<String>,
}

struct ValidatedArchive {
    archive: BackupArchive,
    archive_size_bytes: u64,
    archive_sha256: String,
    profiles: Option<Vec<StoredProfileRecord>>,
    warnings: Vec<String>,
}

/// 同步导出本地备份归档（原子写入，权限严格收紧为 `0o600`）。
pub fn export_backup_sync(
    paths: &StorePaths,
    settings_path: &Path,
    request: &BackupExportRequest,
) -> Result<BackupExportReport, ProfileStoreError> {
    if request.scope.is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: "backup scope must select at least one category".into(),
        });
    }
    validate_user_archive_path(&request.path)?;

    let mut total_content_bytes: usize = 0;
    let mut payload = BackupPayload::default();
    let mut profile_count = 0usize;

    if request.scope.profiles {
        if let Some(raw) =
            read_optional_string_no_symlink(&paths.config_dir, &paths.profiles_index_path())?
        {
            if !raw.trim().is_empty() {
                let entries: Vec<ProfileEntry> =
                    serde_json::from_str(&raw).map_err(|err| ProfileStoreError::Json {
                        message: format!(
                            "failed to parse '{}' for backup: {err}",
                            paths.profiles_index_path().display()
                        ),
                    })?;
                profile_count = entries.len();
            }
            payload.profiles_json = Some(make_entry(
                PATH_PROFILES_JSON,
                raw,
                &mut total_content_bytes,
            )?);
        }

        let sources = read_sources_for_export(paths, &mut total_content_bytes)?;
        payload.sources = sources;
    }

    if request.scope.overrides {
        if let Some(raw) =
            read_optional_string_no_symlink(&paths.config_dir, &paths.overrides_path())?
        {
            payload.overrides_yaml = Some(make_entry(
                PATH_OVERRIDES_YAML,
                raw,
                &mut total_content_bytes,
            )?);
        }
    }

    if request.scope.daemon_settings {
        let anchor = settings_path.parent().unwrap_or(&paths.state_dir);
        if let Some(raw) = read_optional_string_no_symlink(anchor, settings_path)? {
            payload.daemon_settings_json = Some(make_entry(
                PATH_DAEMON_SETTINGS_JSON,
                raw,
                &mut total_content_bytes,
            )?);
        }
    }

    let created_at_rfc3339 = now_rfc3339_utc();
    let payload_sha256 = compute_payload_sha256(&payload);
    let archive = BackupArchive {
        format: BACKUP_FORMAT_MAGIC.to_owned(),
        version: BACKUP_FORMAT_VERSION,
        created_at_rfc3339: created_at_rfc3339.clone(),
        scope: request.scope,
        payload_sha256,
        payload,
    };

    let encoded = serde_json::to_vec_pretty(&archive).map_err(|err| ProfileStoreError::Json {
        message: format!("failed to serialize backup archive: {err}"),
    })?;
    if encoded.len() as u64 > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "backup archive exceeds size limit ({} > {MAX_BACKUP_ARCHIVE_BYTES} bytes)",
                encoded.len()
            ),
        });
    }

    let archive_sha256 = compute_sha256_hex(&encoded);
    write_archive_private(&request.path, &encoded)?;

    Ok(BackupExportReport {
        path: request.path.clone(),
        created_at_rfc3339,
        scope: request.scope,
        profile_count,
        source_file_count: archive.payload.sources.len(),
        has_overrides: archive.payload.overrides_yaml.is_some(),
        has_daemon_settings: archive.payload.daemon_settings_json.is_some(),
        archive_size_bytes: encoded.len() as u64,
        sha256: archive_sha256,
    })
}

/// 同步校验并预览本地备份归档（只读，不修改任何磁盘配置）。
pub fn inspect_backup_sync(path: &Path) -> Result<BackupInspectReport, ProfileStoreError> {
    let validated = read_and_validate_archive(path)?;
    Ok(BackupInspectReport {
        path: path.to_path_buf(),
        format_version: validated.archive.version,
        created_at_rfc3339: validated.archive.created_at_rfc3339,
        scope: validated.archive.scope,
        profile_count: validated.profiles.as_ref().map_or(0, Vec::len),
        source_file_count: validated.archive.payload.sources.len(),
        has_overrides: validated.archive.payload.overrides_yaml.is_some(),
        has_daemon_settings: validated.archive.payload.daemon_settings_json.is_some(),
        archive_size_bytes: validated.archive_size_bytes,
        sha256: validated.archive_sha256,
        warnings: validated.warnings,
    })
}

/// 同步执行本地备份恢复：先完成全量校验，再拍摄内存回滚快照，失败时自动回滚所有文件。
pub fn restore_backup_sync(
    paths: &StorePaths,
    settings_path: &Path,
    request: &BackupRestoreRequest,
) -> Result<RestoreOutcome, ProfileStoreError> {
    if request.scope.is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: "restore scope must select at least one category".into(),
        });
    }

    let validated = read_and_validate_archive(&request.path)?;
    let archive = validated.archive;
    let mut warnings = validated.warnings;

    let restore_profiles = request.scope.profiles && archive.scope.profiles;
    let restore_overrides = request.scope.overrides && archive.scope.overrides;
    let restore_settings = request.scope.daemon_settings && archive.scope.daemon_settings;

    if request.scope.profiles && !archive.scope.profiles {
        warnings.push("backup archive does not include profiles; skipped profiles".into());
    }
    if request.scope.overrides && !archive.scope.overrides {
        warnings.push("backup archive does not include overrides; skipped overrides".into());
    }
    if request.scope.daemon_settings && !archive.scope.daemon_settings {
        warnings.push(
            "backup archive does not include daemon settings; skipped daemon settings".into(),
        );
    }

    if !restore_profiles && !restore_overrides && !restore_settings {
        return Err(ProfileStoreError::InvalidInput {
            message: "backup archive does not contain any of the selected restore scopes".into(),
        });
    }

    let settings_anchor = settings_path.parent().unwrap_or(&paths.state_dir);

    // 1) 在修改任何文件之前，先计算最终待写入/删除计划并保存原始文件回滚快照。
    let mut rollback = RollbackPlan::default();
    let mut restored_profiles_count = 0usize;
    let mut restored_sources_count = 0usize;
    let mut restored_overrides = false;
    let mut restored_daemon_settings = false;
    let mut active_profile_id_after: Option<String> = None;

    let mut pending_profiles_json: Option<Option<Vec<u8>>> = None;
    let mut pending_sources: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut pending_remove_sources: Vec<PathBuf> = Vec::new();
    let mut pending_overrides: Option<Option<Vec<u8>>> = None;
    let mut pending_settings: Option<Option<Vec<u8>>> = None;

    if restore_profiles {
        let index_path = paths.profiles_index_path();
        let existing_index_raw = read_optional_string_no_symlink(&paths.config_dir, &index_path)?;
        rollback.record_file(
            &paths.config_dir,
            &index_path,
            existing_index_raw.clone().map(String::into_bytes),
            None,
        );

        let existing_entries: Vec<StoredProfileRecord> = match existing_index_raw.as_deref() {
            Some(raw) if !raw.trim().is_empty() => {
                serde_json::from_str(raw).map_err(|err| ProfileStoreError::Json {
                    message: format!("existing '{}' is corrupted: {err}", index_path.display()),
                })?
            }
            _ => Vec::new(),
        };

        let archive_entries = validated.profiles.unwrap_or_default();
        let mut merged_entries = match request.strategy {
            RestoreStrategy::Replace => {
                restored_profiles_count = archive_entries.len();
                archive_entries
            }
            RestoreStrategy::Merge => {
                let (merged, added_or_updated) = merge_profiles(existing_entries, archive_entries);
                restored_profiles_count = added_or_updated;
                merged
            }
        };

        let sources_dir = paths.sources_dir();
        let existing_sources = list_existing_source_files(paths, &sources_dir)?;
        let mut available = archive
            .payload
            .sources
            .iter()
            .map(|s| extract_source_id(&s.path).map(str::to_owned))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if request.strategy == RestoreStrategy::Merge {
            available.extend(
                existing_sources
                    .iter()
                    .filter_map(|(name, _)| name.strip_suffix(YAML_SUFFIX).map(str::to_owned)),
            );
        }
        node_sync::repair_restored_index(&mut merged_entries, &available, &mut warnings)?;

        active_profile_id_after = merged_entries
            .iter()
            .find(|entry| entry.active)
            .map(|entry| entry.id.clone());

        let index_bytes =
            serde_json::to_vec_pretty(&merged_entries).map_err(|err| ProfileStoreError::Json {
                message: format!("failed to encode merged profiles index: {err}"),
            })?;
        pending_profiles_json = Some(Some(index_bytes));

        let mut archive_source_names = BTreeSet::new();

        for src in &archive.payload.sources {
            let id = extract_source_id(&src.path)?;
            let filename = format!("{id}{YAML_SUFFIX}");
            let target = sources_dir.join(&filename);
            let prev = read_optional_string_no_symlink(&paths.state_dir, &target)?;
            rollback.record_file(
                &paths.state_dir,
                &target,
                prev.map(String::into_bytes),
                None,
            );
            pending_sources.insert(filename.clone(), src.content.as_bytes().to_vec());
            archive_source_names.insert(filename);
            restored_sources_count += 1;
        }

        if request.strategy == RestoreStrategy::Replace {
            for (filename, full_path) in existing_sources {
                if !archive_source_names.contains(&filename) {
                    let prev = read_optional_string_no_symlink(&paths.state_dir, &full_path)?;
                    rollback.record_file(
                        &paths.state_dir,
                        &full_path,
                        prev.map(String::into_bytes),
                        None,
                    );
                    pending_remove_sources.push(full_path);
                }
            }
        }
    }

    if restore_overrides {
        let overrides_path = paths.overrides_path();
        let prev = read_optional_string_no_symlink(&paths.config_dir, &overrides_path)?;
        rollback.record_file(
            &paths.config_dir,
            &overrides_path,
            prev.map(String::into_bytes),
            None,
        );
        match &archive.payload.overrides_yaml {
            Some(entry) => {
                pending_overrides = Some(Some(entry.content.as_bytes().to_vec()));
                restored_overrides = true;
            }
            None if request.strategy == RestoreStrategy::Replace => {
                pending_overrides = Some(None);
            }
            None => {}
        }
    }

    if restore_settings {
        let prev = read_optional_string_no_symlink(settings_anchor, settings_path)?;
        rollback.record_file(
            settings_anchor,
            settings_path,
            prev.map(String::into_bytes),
            Some(0o640),
        );
        if let Some(entry) = &archive.payload.daemon_settings_json {
            pending_settings = Some(Some(entry.content.as_bytes().to_vec()));
            restored_daemon_settings = true;
        }
    }

    // 2) 按事务写入；任何一步失败立即执行回滚，确保原有配置不被损坏。
    let apply_res = (|| -> Result<(), ProfileStoreError> {
        if let Some(opt_bytes) = pending_overrides {
            let target = paths.overrides_path();
            match opt_bytes {
                Some(bytes) => atomic_write_no_symlink(&paths.config_dir, &target, &bytes)?,
                None => remove_file_no_symlink(&paths.config_dir, &target)?,
            }
        }

        for (filename, bytes) in pending_sources {
            let target = paths.sources_dir().join(filename);
            atomic_write_no_symlink(&paths.state_dir, &target, &bytes)?;
        }

        for stale_path in pending_remove_sources {
            remove_file_no_symlink(&paths.state_dir, &stale_path)?;
        }

        if let Some(Some(bytes)) = pending_profiles_json {
            let target = paths.profiles_index_path();
            atomic_write_no_symlink(&paths.config_dir, &target, &bytes)?;
        }

        if let Some(Some(bytes)) = pending_settings {
            atomic_write_with_mode_no_symlink(settings_anchor, settings_path, &bytes, 0o640)?;
        }

        Ok(())
    })();

    if let Err(err) = apply_res {
        rollback.execute();
        return Err(err);
    }

    // 若仅恢复了 overrides.yaml 而未恢复 profiles，仍需触发当前激活配置重载。
    let reload_profile_id = if restore_profiles {
        active_profile_id_after
    } else if restore_overrides {
        read_optional_string_no_symlink(&paths.config_dir, &paths.profiles_index_path())
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Vec<ProfileEntry>>(&raw).ok())
            .and_then(|entries| entries.into_iter().find(|e| e.active).map(|e| e.id))
    } else {
        None
    };

    Ok(RestoreOutcome {
        report: BackupRestoreReport {
            path: request.path.clone(),
            scope: request.scope,
            strategy: request.strategy,
            restored_profiles: restored_profiles_count,
            restored_sources: restored_sources_count,
            restored_overrides,
            restored_daemon_settings,
            reloaded: false,
            warnings,
        },
        needs_settings_sync: restored_daemon_settings,
        reload_profile_id,
    })
}

struct RollbackItem {
    anchor: PathBuf,
    path: PathBuf,
    previous: Option<Vec<u8>>,
    mode: Option<u32>,
}

#[derive(Default)]
struct RollbackPlan {
    items: Vec<RollbackItem>,
}

impl RollbackPlan {
    fn record_file(
        &mut self,
        anchor: &Path,
        path: &Path,
        previous: Option<Vec<u8>>,
        mode: Option<u32>,
    ) {
        self.items.push(RollbackItem {
            anchor: anchor.to_path_buf(),
            path: path.to_path_buf(),
            previous,
            mode,
        });
    }

    fn execute(self) {
        for item in self.items.into_iter().rev() {
            match item.previous {
                Some(bytes) => {
                    let _ = match item.mode {
                        Some(mode) => atomic_write_with_mode_no_symlink(
                            &item.anchor,
                            &item.path,
                            &bytes,
                            mode,
                        ),
                        None => atomic_write_no_symlink(&item.anchor, &item.path, &bytes),
                    };
                }
                None => {
                    let _ = remove_file_no_symlink(&item.anchor, &item.path);
                }
            }
        }
    }
}

fn merge_profiles(
    mut existing: Vec<StoredProfileRecord>,
    incoming: Vec<StoredProfileRecord>,
) -> (Vec<StoredProfileRecord>, usize) {
    let has_existing_active = existing.iter().any(|e| e.active);
    let mut updated_or_added = 0usize;
    let mut assigned_incoming_active = false;

    for mut entry in incoming {
        if has_existing_active {
            // 合并模式下保留当前正在运行的配置，避免意外切换代理。
            if let Some(slot) = existing.iter_mut().find(|e| e.id == entry.id) {
                let keep_active = slot.active;
                entry.active = keep_active;
                *slot = entry;
            } else {
                entry.active = false;
                existing.push(entry);
            }
        } else {
            if entry.active {
                if assigned_incoming_active {
                    entry.active = false;
                } else {
                    assigned_incoming_active = true;
                }
            }
            if let Some(slot) = existing.iter_mut().find(|e| e.id == entry.id) {
                *slot = entry;
            } else {
                existing.push(entry);
            }
        }
        updated_or_added += 1;
    }

    (existing, updated_or_added)
}

fn make_entry(
    relative_path: &str,
    content: String,
    total_content_bytes: &mut usize,
) -> Result<BackupFileEntry, ProfileStoreError> {
    let size_bytes = content.len();
    if size_bytes > MAX_SINGLE_ENTRY_BYTES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "backup entry '{relative_path}' exceeds single-file limit ({size_bytes} > {MAX_SINGLE_ENTRY_BYTES})"
            ),
        });
    }
    *total_content_bytes = total_content_bytes.saturating_add(size_bytes);
    if *total_content_bytes > MAX_TOTAL_CONTENT_BYTES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "backup total content exceeds size limit ({} > {MAX_TOTAL_CONTENT_BYTES})",
                *total_content_bytes
            ),
        });
    }
    let sha256 = compute_sha256_hex(content.as_bytes());
    Ok(BackupFileEntry {
        path: relative_path.to_owned(),
        size_bytes,
        sha256,
        content,
    })
}

fn compute_payload_sha256(payload: &BackupPayload) -> String {
    let mut hasher = Sha256::new();
    let feed = |h: &mut Sha256, tag: &str, entry: &BackupFileEntry| {
        h.update((tag.len() as u64).to_be_bytes());
        h.update(tag.as_bytes());
        h.update((entry.path.len() as u64).to_be_bytes());
        h.update(entry.path.as_bytes());
        h.update((entry.size_bytes as u64).to_be_bytes());
        h.update(entry.sha256.as_bytes());
    };
    if let Some(entry) = &payload.profiles_json {
        feed(&mut hasher, "profiles", entry);
    }
    if let Some(entry) = &payload.overrides_yaml {
        feed(&mut hasher, "overrides", entry);
    }
    if let Some(entry) = &payload.daemon_settings_json {
        feed(&mut hasher, "daemon_settings", entry);
    }
    hasher.update((payload.sources.len() as u64).to_be_bytes());
    for src in &payload.sources {
        feed(&mut hasher, "source", src);
    }
    hex::encode(hasher.finalize())
}

fn read_sources_for_export(
    paths: &StorePaths,
    total_content_bytes: &mut usize,
) -> Result<Vec<BackupFileEntry>, ProfileStoreError> {
    let sources_dir = paths.sources_dir();
    reject_if_symlink(&paths.state_dir)?;
    reject_if_symlink(&sources_dir)?;

    let read_dir = match fs::read_dir(&sources_dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(ProfileStoreError::from_io(&sources_dir, err)),
    };

    let mut filenames = Vec::new();
    for entry_res in read_dir {
        let entry = entry_res.map_err(|err| ProfileStoreError::from_io(&sources_dir, err))?;
        let path = entry.path();
        let meta =
            fs::symlink_metadata(&path).map_err(|err| ProfileStoreError::from_io(&path, err))?;
        if meta.file_type().is_symlink() {
            return Err(ProfileStoreError::SymlinkRejected { path });
        }
        if !meta.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(YAML_SUFFIX) else {
            continue;
        };
        if validate_profile_id(stem).is_err() {
            continue;
        }
        filenames.push(name);
    }

    filenames.sort();
    if filenames.len() > MAX_SOURCE_FILES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "source file count ({}) exceeds limit ({MAX_SOURCE_FILES})",
                filenames.len()
            ),
        });
    }

    let mut out = Vec::with_capacity(filenames.len());
    for name in filenames {
        let full_path = sources_dir.join(&name);
        if let Some(content) = read_optional_string_no_symlink(&paths.state_dir, &full_path)? {
            let rel = format!("{SOURCES_PREFIX}{name}");
            out.push(make_entry(&rel, content, total_content_bytes)?);
        }
    }
    Ok(out)
}

fn list_existing_source_files(
    paths: &StorePaths,
    sources_dir: &Path,
) -> Result<Vec<(String, PathBuf)>, ProfileStoreError> {
    reject_if_symlink(&paths.state_dir)?;
    reject_if_symlink(sources_dir)?;
    let read_dir = match fs::read_dir(sources_dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(ProfileStoreError::from_io(sources_dir, err)),
    };

    let mut files = Vec::new();
    for entry_res in read_dir {
        let entry = entry_res.map_err(|err| ProfileStoreError::from_io(sources_dir, err))?;
        let path = entry.path();
        let meta =
            fs::symlink_metadata(&path).map_err(|err| ProfileStoreError::from_io(&path, err))?;
        if meta.file_type().is_symlink() {
            return Err(ProfileStoreError::SymlinkRejected { path });
        }
        if !meta.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(YAML_SUFFIX) else {
            continue;
        };
        if validate_profile_id(stem).is_ok() {
            files.push((name, path));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn read_and_validate_archive(path: &Path) -> Result<ValidatedArchive, ProfileStoreError> {
    validate_user_archive_path(path)?;
    let meta = fs::symlink_metadata(path).map_err(|err| ProfileStoreError::from_io(path, err))?;
    if meta.file_type().is_symlink() {
        return Err(ProfileStoreError::SymlinkRejected {
            path: path.to_path_buf(),
        });
    }
    if !meta.is_file() {
        return Err(ProfileStoreError::InvalidInput {
            message: format!("backup path '{}' is not a regular file", path.display()),
        });
    }
    if meta.len() > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "backup archive too large ({} bytes, limit {MAX_BACKUP_ARCHIVE_BYTES})",
                meta.len()
            ),
        });
    }

    let file = File::open(path).map_err(|err| ProfileStoreError::from_io(path, err))?;
    let mut raw = Vec::new();
    file.take(MAX_BACKUP_ARCHIVE_BYTES.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(|err| ProfileStoreError::from_io(path, err))?;

    if raw.len() as u64 > MAX_BACKUP_ARCHIVE_BYTES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!("backup archive exceeded {MAX_BACKUP_ARCHIVE_BYTES} byte limit"),
        });
    }

    let archive_sha256 = compute_sha256_hex(&raw);
    let archive_size_bytes = raw.len() as u64;

    let archive: BackupArchive =
        serde_json::from_slice(&raw).map_err(|err| ProfileStoreError::Json {
            message: format!("invalid backup archive JSON: {err}"),
        })?;

    if archive.format != BACKUP_FORMAT_MAGIC {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "unsupported backup format '{}' (expected '{BACKUP_FORMAT_MAGIC}')",
                archive.format
            ),
        });
    }
    if archive.version != BACKUP_FORMAT_VERSION {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "unsupported backup version {} (expected {BACKUP_FORMAT_VERSION})",
                archive.version
            ),
        });
    }
    if archive.scope.is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: "backup archive declares an empty scope".into(),
        });
    }

    if archive.payload.sources.len() > MAX_SOURCE_FILES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "backup archive contains too many source files ({} > {MAX_SOURCE_FILES})",
                archive.payload.sources.len()
            ),
        });
    }

    let mut total_bytes: usize = 0;
    let mut warnings = Vec::new();

    // 校验所有条目的白名单路径、体积与 SHA-256。
    let mut parsed_profiles: Option<Vec<StoredProfileRecord>> = None;
    if let Some(entry) = &archive.payload.profiles_json {
        validate_exact_entry(entry, PATH_PROFILES_JSON, &mut total_bytes)?;
        let entries: Vec<StoredProfileRecord> = if entry.content.trim().is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(&entry.content).map_err(|err| ProfileStoreError::Json {
                message: format!("invalid profiles.json inside backup: {err}"),
            })?
        };
        if entries.len() > MAX_PROFILES {
            return Err(ProfileStoreError::InvalidInput {
                message: format!(
                    "backup contains too many profiles ({} > {MAX_PROFILES})",
                    entries.len()
                ),
            });
        }
        let mut seen_ids = BTreeSet::new();
        for p in &entries {
            validate_profile_id(&p.id)?;
            if !seen_ids.insert(p.id.as_str()) {
                return Err(ProfileStoreError::InvalidInput {
                    message: format!("duplicate profile id '{}' inside backup", p.id),
                });
            }
        }
        node_sync::validate_index(&entries, true)?;
        parsed_profiles = Some(entries);
    }

    if let Some(entry) = &archive.payload.overrides_yaml {
        validate_exact_entry(entry, PATH_OVERRIDES_YAML, &mut total_bytes)?;
        if !entry.content.trim().is_empty() {
            let val: serde_yaml_ng::Value =
                serde_yaml_ng::from_str(&entry.content).map_err(|err| {
                    ProfileStoreError::InvalidYaml {
                        message: format!("invalid overrides.yaml inside backup: {err}"),
                    }
                })?;
            if !matches!(
                val,
                serde_yaml_ng::Value::Mapping(_) | serde_yaml_ng::Value::Null
            ) {
                return Err(ProfileStoreError::InvalidYaml {
                    message: "overrides.yaml inside backup must be a YAML mapping".into(),
                });
            }
        }
    }

    if let Some(entry) = &archive.payload.daemon_settings_json {
        validate_exact_entry(entry, PATH_DAEMON_SETTINGS_JSON, &mut total_bytes)?;
        let _settings: DaemonSettings =
            serde_json::from_str(&entry.content).map_err(|err| ProfileStoreError::Json {
                message: format!("invalid cordd-settings.json inside backup: {err}"),
            })?;
    }

    let mut seen_source_ids = BTreeSet::new();
    for src in &archive.payload.sources {
        let id = extract_source_id(&src.path)?;
        if !seen_source_ids.insert(id.to_owned()) {
            return Err(ProfileStoreError::InvalidInput {
                message: format!("duplicate source entry '{}' inside backup", src.path),
            });
        }
        validate_entry_integrity(src, &mut total_bytes)?;
        let _ = validate_profile_yaml(&src.content, None)?;
    }

    let expected_payload_sha = compute_payload_sha256(&archive.payload);
    if archive.payload_sha256 != expected_payload_sha {
        return Err(ProfileStoreError::InvalidInput {
            message: "backup payload SHA-256 mismatch (archive may be corrupted or tampered)"
                .into(),
        });
    }

    if let Some(entries) = &parsed_profiles {
        for p in entries {
            if !seen_source_ids.contains(&p.id) {
                warnings.push(format!(
                    "profile '{}' is missing source file sources/{}.yaml in archive",
                    p.name, p.id
                ));
            }
        }
        let indexed: BTreeSet<&str> = entries.iter().map(|p| p.id.as_str()).collect();
        for sid in &seen_source_ids {
            if !indexed.contains(sid.as_str()) {
                warnings.push(format!(
                    "orphan source file sources/{sid}.yaml has no matching entry in profiles.json"
                ));
            }
        }
    } else if !seen_source_ids.is_empty() {
        warnings.push("archive contains source YAML files without profiles.json".into());
    }

    Ok(ValidatedArchive {
        archive,
        archive_size_bytes,
        archive_sha256,
        profiles: parsed_profiles,
        warnings,
    })
}

fn validate_exact_entry(
    entry: &BackupFileEntry,
    expected_path: &str,
    total_bytes: &mut usize,
) -> Result<(), ProfileStoreError> {
    if entry.path != expected_path {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "disallowed archive entry path '{}' (expected '{expected_path}')",
                entry.path
            ),
        });
    }
    validate_entry_integrity(entry, total_bytes)
}

fn validate_entry_integrity(
    entry: &BackupFileEntry,
    total_bytes: &mut usize,
) -> Result<(), ProfileStoreError> {
    let actual_size = entry.content.len();
    if actual_size > MAX_SINGLE_ENTRY_BYTES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "archive entry '{}' exceeds single-file limit ({actual_size} > {MAX_SINGLE_ENTRY_BYTES})",
                entry.path
            ),
        });
    }
    if entry.size_bytes != actual_size {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "archive entry '{}' size mismatch (declared {}, actual {actual_size})",
                entry.path, entry.size_bytes
            ),
        });
    }
    *total_bytes = total_bytes.saturating_add(actual_size);
    if *total_bytes > MAX_TOTAL_CONTENT_BYTES {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "archive decompressed size exceeds limit ({} > {MAX_TOTAL_CONTENT_BYTES})",
                *total_bytes
            ),
        });
    }
    let actual_sha = compute_sha256_hex(entry.content.as_bytes());
    if actual_sha != entry.sha256 {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "SHA-256 mismatch for archive entry '{}' (file may be tampered)",
                entry.path
            ),
        });
    }
    Ok(())
}

fn extract_source_id(rel_path: &str) -> Result<&str, ProfileStoreError> {
    if rel_path.contains('\\') || rel_path.contains('\0') || rel_path.starts_with('/') {
        return Err(ProfileStoreError::InvalidInput {
            message: format!("disallowed source path '{rel_path}' in backup archive"),
        });
    }
    let Some(rest) = rel_path.strip_prefix(SOURCES_PREFIX) else {
        return Err(ProfileStoreError::InvalidInput {
            message: format!("source path '{rel_path}' must start with '{SOURCES_PREFIX}'"),
        });
    };
    if rest.contains('/') || rest.contains("..") {
        return Err(ProfileStoreError::InvalidInput {
            message: format!("path traversal rejected in source path '{rel_path}'"),
        });
    }
    let Some(id) = rest.strip_suffix(YAML_SUFFIX) else {
        return Err(ProfileStoreError::InvalidInput {
            message: format!("source path '{rel_path}' must end with '{YAML_SUFFIX}'"),
        });
    };
    validate_profile_id(id)?;
    Ok(id)
}

fn validate_user_archive_path(path: &Path) -> Result<(), ProfileStoreError> {
    if path.as_os_str().is_empty() {
        return Err(ProfileStoreError::InvalidInput {
            message: "backup archive path must not be empty".into(),
        });
    }
    if path
        .components()
        .any(|comp| matches!(comp, Component::ParentDir))
    {
        return Err(ProfileStoreError::InvalidInput {
            message: format!(
                "backup archive path '{}' must not contain '..'",
                path.display()
            ),
        });
    }
    Ok(())
}

fn write_archive_private(target: &Path, bytes: &[u8]) -> Result<(), ProfileStoreError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    reject_if_symlink(parent)?;
    match fs::symlink_metadata(parent) {
        Ok(meta) if !meta.is_dir() => {
            return Err(ProfileStoreError::InvalidInput {
                message: format!("backup parent '{}' is not a directory", parent.display()),
            });
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {
            create_private_dir_all(parent)?;
            reject_if_symlink(parent)?;
        }
        Err(err) => return Err(ProfileStoreError::from_io(parent, err)),
    }

    match fs::symlink_metadata(target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ProfileStoreError::SymlinkRejected {
                path: target.to_path_buf(),
            });
        }
        Ok(meta) if meta.is_dir() => {
            return Err(ProfileStoreError::InvalidInput {
                message: format!("backup target '{}' is a directory", target.display()),
            });
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(ProfileStoreError::from_io(target, err)),
    }

    let prefix = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("cordtui-backup");
    let guard = TempFileGuard::create_private_in(parent, prefix, bytes)?;
    guard.persist_to(target)
}

fn create_private_dir_all(dir: &Path) -> Result<(), ProfileStoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(dir)
            .map_err(|err| ProfileStoreError::from_io(dir, err))
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir).map_err(|err| ProfileStoreError::from_io(dir, err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempEnv {
        root: PathBuf,
        paths: StorePaths,
        settings_path: PathBuf,
    }

    impl TempEnv {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "cordtui-backup-test-{label}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            let config_dir = root.join("etc");
            let state_dir = root.join("var");
            fs::create_dir_all(&config_dir).expect("mkdir config");
            fs::create_dir_all(state_dir.join("sources")).expect("mkdir sources");
            let paths = StorePaths {
                active_config_path: config_dir.join("active.yaml"),
                config_dir,
                state_dir: state_dir.clone(),
            };
            let settings_path = state_dir.join("cordd-settings.json");
            Self {
                root,
                paths,
                settings_path,
            }
        }

        fn seed_sample(&self) {
            let profiles = vec![ProfileEntry {
                id: "alpha-1".into(),
                name: "Alpha".into(),
                source_url: Some("https://example.com/sub.yaml".into()),
                updated_at_rfc3339: Some("2025-01-01T00:00:00Z".into()),
                active: true,
                subscription_info: None,
                auto_update: None,
                auto_update_interval_minutes: None,
                has_age_key: false,
            }];
            fs::write(
                self.paths.profiles_index_path(),
                serde_json::to_vec_pretty(&profiles).expect("ser profiles"),
            )
            .expect("write profiles");
            fs::write(
                self.paths.sources_dir().join("alpha-1.yaml"),
                "mixed-port: 7890\nproxies: []\n",
            )
            .expect("write source");
            fs::write(self.paths.overrides_path(), "allow-lan: true\n").expect("write overrides");
            let settings = DaemonSettings {
                subscription_update_interval_secs: 21_600,
                ..DaemonSettings::default()
            };
            fs::write(
                &self.settings_path,
                serde_json::to_vec_pretty(&settings).expect("ser settings"),
            )
            .expect("write settings");
        }
    }

    impl Drop for TempEnv {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn node_sync_fixture() -> serde_json::Value {
        serde_json::json!({
            "id": "handmade", "name": "Local", "active": false,
            "node_sync": {
                "enabled": true, "sources": ["alpha-1"],
                "bindings": {
                    "港 🚀": {"source_id":"alpha-1", "upstream":"Node 01", "enabled":false, "status":"missing"}
                },
                "checked_at": "2026-01-02T03:04:05Z"
            }
        })
    }

    #[test]
    fn node_sync_index_roundtrip_keeps_legacy_indexes_unchanged() {
        let old = serde_json::json!({"id":"local", "name":"Local", "active":true});
        let decoded: StoredProfileRecord = serde_json::from_value(old).expect("old index");
        assert!(
            serde_json::to_value(decoded)
                .expect("encode")
                .get("node_sync")
                .is_none()
        );
        let local = node_sync_fixture();
        let decoded: StoredProfileRecord =
            serde_json::from_value(local.clone()).expect("new index");
        let saved = serde_json::to_vec(&decoded).expect("save");
        let restarted: StoredProfileRecord = serde_json::from_slice(&saved).expect("reopen");
        assert_eq!(
            serde_json::to_value(restarted).expect("encode")["node_sync"],
            local["node_sync"]
        );
    }

    #[test]
    fn node_sync_restore_resolves_only_by_id_and_requires_a_managed_copy() {
        for (strategy, remote_id, remove_file, retained) in [
            (RestoreStrategy::Replace, "alpha-1", false, true),
            (RestoreStrategy::Merge, "alpha-1", false, true),
            (RestoreStrategy::Replace, "different", false, false),
            (RestoreStrategy::Merge, "different", false, true),
            (RestoreStrategy::Replace, "alpha-1", true, false),
        ] {
            let src = TempEnv::new("sync-src");
            src.seed_sample();
            let mut index: Vec<serde_json::Value> =
                serde_json::from_slice(&fs::read(src.paths.profiles_index_path()).expect("read"))
                    .expect("index");
            index[0]["id"] = remote_id.into();
            index.push(node_sync_fixture());
            fs::write(
                src.paths.profiles_index_path(),
                serde_json::to_vec(&index).expect("encode"),
            )
            .expect("index");
            let source = src.paths.sources_dir().join("alpha-1.yaml");
            if remove_file {
                fs::remove_file(source).expect("remove");
            } else if remote_id != "alpha-1" {
                fs::rename(
                    source,
                    src.paths.sources_dir().join(format!("{remote_id}.yaml")),
                )
                .expect("rename");
            }
            fs::write(
                src.paths.sources_dir().join("handmade.yaml"),
                "proxies: [{name: 港 🚀, type: direct}]\n",
            )
            .expect("local");
            let path = src.root.join("snapshot.json");
            export_backup_sync(
                &src.paths,
                &src.settings_path,
                &BackupExportRequest {
                    path: path.clone(),
                    scope: BackupScope::all(),
                },
            )
            .expect("export");
            let dst = TempEnv::new("sync-dst");
            dst.seed_sample();
            let result = restore_backup_sync(
                &dst.paths,
                &dst.settings_path,
                &BackupRestoreRequest {
                    path,
                    scope: BackupScope::all(),
                    strategy,
                },
            )
            .expect("restore");
            let restored: Vec<serde_json::Value> = serde_json::from_slice(
                &fs::read(dst.paths.profiles_index_path()).expect("read restored"),
            )
            .expect("restored index");
            let sync = &restored
                .iter()
                .find(|p| p["id"] == "handmade")
                .expect("local")["node_sync"];
            if retained {
                assert_eq!(sync, &node_sync_fixture()["node_sync"]);
            } else {
                assert_eq!(sync["sources"], serde_json::json!([]));
                assert_eq!(sync["bindings"], serde_json::json!({}));
            }
            assert_eq!(
                result
                    .report
                    .warnings
                    .iter()
                    .any(|w| w.contains("1 binding")),
                !retained
            );
        }
    }

    #[test]
    fn roundtrip_export_inspect_and_replace_restore() {
        let src = TempEnv::new("roundtrip-src");
        src.seed_sample();
        let archive_path = src.root.join("backups").join("full.json");

        let export_report = export_backup_sync(
            &src.paths,
            &src.settings_path,
            &BackupExportRequest {
                path: archive_path.clone(),
                scope: BackupScope::all(),
            },
        )
        .expect("export succeeds");
        assert_eq!(export_report.profile_count, 1);
        assert_eq!(export_report.source_file_count, 1);
        assert!(export_report.has_overrides);
        assert!(export_report.has_daemon_settings);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&archive_path)
                .expect("meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "exported backup must be 0600");
        }

        let inspect = inspect_backup_sync(&archive_path).expect("inspect succeeds");
        assert_eq!(inspect.format_version, BACKUP_FORMAT_VERSION);
        assert_eq!(inspect.sha256, export_report.sha256);
        assert!(inspect.warnings.is_empty());

        let dst = TempEnv::new("roundtrip-dst");
        fs::write(
            dst.paths.sources_dir().join("stale-99.yaml"),
            "mixed-port: 9000\n",
        )
        .expect("write stale");

        let outcome = restore_backup_sync(
            &dst.paths,
            &dst.settings_path,
            &BackupRestoreRequest {
                path: archive_path,
                scope: BackupScope::all(),
                strategy: RestoreStrategy::Replace,
            },
        )
        .expect("restore succeeds");

        assert_eq!(outcome.report.restored_profiles, 1);
        assert_eq!(outcome.report.restored_sources, 1);
        assert!(outcome.report.restored_overrides);
        assert!(outcome.report.restored_daemon_settings);
        assert!(outcome.needs_settings_sync);
        assert_eq!(outcome.reload_profile_id.as_deref(), Some("alpha-1"));
        assert!(!dst.paths.sources_dir().join("stale-99.yaml").exists());
        assert!(dst.paths.sources_dir().join("alpha-1.yaml").exists());
        assert_eq!(
            fs::read_to_string(dst.paths.overrides_path()).expect("read overrides"),
            "allow-lan: true\n"
        );
        let restored_settings: DaemonSettings =
            serde_json::from_str(&fs::read_to_string(&dst.settings_path).expect("read settings"))
                .expect("parse settings");
        assert_eq!(restored_settings.subscription_update_interval_secs, 21_600);
    }

    #[test]
    fn selective_scope_and_merge_strategy_preserve_existing_data() {
        let src = TempEnv::new("merge-src");
        src.seed_sample();
        let archive_path = src.root.join("profiles-only.json");

        export_backup_sync(
            &src.paths,
            &src.settings_path,
            &BackupExportRequest {
                path: archive_path.clone(),
                scope: BackupScope {
                    profiles: true,
                    overrides: false,
                    daemon_settings: false,
                },
            },
        )
        .expect("export profiles only");

        let dst = TempEnv::new("merge-dst");
        let local_profiles = vec![ProfileEntry {
            id: "local-1".into(),
            name: "Local".into(),
            source_url: None,
            updated_at_rfc3339: None,
            active: true,
            subscription_info: None,
            auto_update: None,
            auto_update_interval_minutes: None,
            has_age_key: false,
        }];
        fs::write(
            dst.paths.profiles_index_path(),
            serde_json::to_vec_pretty(&local_profiles).expect("ser"),
        )
        .expect("write local");
        fs::write(
            dst.paths.sources_dir().join("local-1.yaml"),
            "mixed-port: 7891\n",
        )
        .expect("write local yaml");
        fs::write(dst.paths.overrides_path(), "log-level: debug\n").expect("write dst overrides");
        fs::write(
            &dst.settings_path,
            r#"{"subscription_update_interval_secs":43200}"#,
        )
        .expect("write dst settings");

        let outcome = restore_backup_sync(
            &dst.paths,
            &dst.settings_path,
            &BackupRestoreRequest {
                path: archive_path,
                scope: BackupScope::all(),
                strategy: RestoreStrategy::Merge,
            },
        )
        .expect("merge restore");

        assert!(!outcome.report.restored_overrides);
        assert!(!outcome.report.restored_daemon_settings);
        assert!(!outcome.needs_settings_sync);
        assert_eq!(outcome.report.warnings.len(), 2);

        // 原有本地配置、覆写与设置均保持不变，当前活跃配置仍为 local-1。
        let merged: Vec<ProfileEntry> = serde_json::from_str(
            &fs::read_to_string(dst.paths.profiles_index_path()).expect("read"),
        )
        .expect("parse");
        assert_eq!(merged.len(), 2);
        assert!(merged.iter().any(|p| p.id == "local-1" && p.active));
        assert!(merged.iter().any(|p| p.id == "alpha-1" && !p.active));
        assert!(dst.paths.sources_dir().join("local-1.yaml").exists());
        assert!(dst.paths.sources_dir().join("alpha-1.yaml").exists());
        assert_eq!(
            fs::read_to_string(dst.paths.overrides_path()).expect("read"),
            "log-level: debug\n"
        );
    }

    #[test]
    fn rejects_tampered_checksum_and_leaves_existing_config_intact() {
        let src = TempEnv::new("tamper-src");
        src.seed_sample();
        let archive_path = src.root.join("backup.json");
        export_backup_sync(
            &src.paths,
            &src.settings_path,
            &BackupExportRequest {
                path: archive_path.clone(),
                scope: BackupScope::all(),
            },
        )
        .expect("export");

        let mut val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&archive_path).expect("read")).expect("json");
        // 保持字节长度不变（16 字节），确认能够精准触发 SHA-256 校验拒绝。
        val["payload"]["overrides_yaml"]["content"] =
            serde_json::Value::String("allow-lan: 1234\n".into());
        fs::write(&archive_path, serde_json::to_vec(&val).expect("ser")).expect("tamper");

        let dst = TempEnv::new("tamper-dst");
        fs::write(dst.paths.overrides_path(), "log-level: info\n").expect("seed dst");

        let err = restore_backup_sync(
            &dst.paths,
            &dst.settings_path,
            &BackupRestoreRequest {
                path: archive_path.clone(),
                scope: BackupScope::all(),
                strategy: RestoreStrategy::Replace,
            },
        )
        .expect_err("tampered archive must be rejected");
        assert!(err.to_string().contains("SHA-256"), "err={err}");
        assert_eq!(
            fs::read_to_string(dst.paths.overrides_path()).expect("read"),
            "log-level: info\n"
        );

        // 篡改长度也必须被 size mismatch 拒绝。
        val["payload"]["overrides_yaml"]["content"] =
            serde_json::Value::String("allow-lan: false\n".into());
        fs::write(&archive_path, serde_json::to_vec(&val).expect("ser")).expect("tamper len");
        let err = inspect_backup_sync(&archive_path).expect_err("length mismatch must be rejected");
        assert!(err.to_string().contains("size mismatch"), "err={err}");
    }

    #[test]
    fn rejects_path_traversal_and_invalid_source_entries() {
        let env = TempEnv::new("traversal");
        for bad_path in [
            "../escape.yaml",
            "/etc/passwd",
            "sources/../escape.yaml",
            "sources/sub/dir.yaml",
            "sources/bad$name.yaml",
            "sources/id.json",
        ] {
            let content = "mixed-port: 7890\n".to_owned();
            let entry = BackupFileEntry {
                path: bad_path.into(),
                size_bytes: content.len(),
                sha256: compute_sha256_hex(content.as_bytes()),
                content,
            };
            let payload = BackupPayload {
                sources: vec![entry],
                ..BackupPayload::default()
            };
            let archive = BackupArchive {
                format: BACKUP_FORMAT_MAGIC.into(),
                version: BACKUP_FORMAT_VERSION,
                created_at_rfc3339: "2025-01-01T00:00:00Z".into(),
                scope: BackupScope::all(),
                payload_sha256: compute_payload_sha256(&payload),
                payload,
            };
            let file_path = env.root.join("bad.json");
            fs::write(&file_path, serde_json::to_vec(&archive).expect("ser")).expect("write");
            let err = inspect_backup_sync(&file_path).expect_err("must reject bad path");
            assert!(matches!(err, ProfileStoreError::InvalidInput { .. }));
        }

        // 用户传入含 `..` 的归档路径也必须拒绝
        let err = inspect_backup_sync(Path::new("dir/../backup.json"))
            .expect_err("must reject parent dir in archive path");
        assert!(matches!(err, ProfileStoreError::InvalidInput { .. }));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_on_export_and_inspect() {
        use std::os::unix::fs::symlink;

        let env = TempEnv::new("symlink");
        env.seed_sample();
        let outside = env.root.join("outside.yaml");
        fs::write(&outside, "mixed-port: 1234\n").expect("write outside");
        let sym_source = env.paths.sources_dir().join("evil.yaml");
        symlink(&outside, &sym_source).expect("symlink");

        let archive_path = env.root.join("out.json");
        let err = export_backup_sync(
            &env.paths,
            &env.settings_path,
            &BackupExportRequest {
                path: archive_path.clone(),
                scope: BackupScope::all(),
            },
        )
        .expect_err("symlink source must be rejected");
        assert!(matches!(err, ProfileStoreError::SymlinkRejected { .. }));

        // 符号链接归档文件在 inspect 时也必须拒绝
        let real_archive = env.root.join("real.json");
        fs::write(&real_archive, "{}").expect("write real");
        let sym_archive = env.root.join("link.json");
        symlink(&real_archive, &sym_archive).expect("symlink archive");
        let err = inspect_backup_sync(&sym_archive).expect_err("symlink archive rejected");
        assert!(matches!(err, ProfileStoreError::SymlinkRejected { .. }));
    }

    #[test]
    fn rejects_corrupt_json_and_oversized_entry_declaration() {
        let env = TempEnv::new("corrupt");
        let corrupt = env.root.join("corrupt.json");
        fs::write(&corrupt, "{not valid json").expect("write");
        assert!(inspect_backup_sync(&corrupt).is_err());

        let oversized_decl = env.root.join("oversized.json");
        let content = "allow-lan: true\n".to_owned();
        let payload = BackupPayload {
            overrides_yaml: Some(BackupFileEntry {
                path: PATH_OVERRIDES_YAML.into(),
                size_bytes: MAX_SINGLE_ENTRY_BYTES + 1,
                sha256: compute_sha256_hex(content.as_bytes()),
                content,
            }),
            ..BackupPayload::default()
        };
        let archive = BackupArchive {
            format: BACKUP_FORMAT_MAGIC.into(),
            version: BACKUP_FORMAT_VERSION,
            created_at_rfc3339: "2025-01-01T00:00:00Z".into(),
            scope: BackupScope::all(),
            payload_sha256: compute_payload_sha256(&payload),
            payload,
        };
        fs::write(&oversized_decl, serde_json::to_vec(&archive).expect("ser")).expect("write");
        assert!(matches!(
            inspect_backup_sync(&oversized_decl),
            Err(ProfileStoreError::InvalidInput { .. })
        ));
    }
}
