//! 跨配置文件与 IPC 的写入由 cordd 串行化。最后删除日志作为提交点，异常退出后可重复回滚。
use cordtui_domain::BackendError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::fs_ops::{
    atomic_write_no_symlink, atomic_write_with_mode_no_symlink, read_optional_string_no_symlink,
    remove_file_no_symlink, validate_profile_id,
};
use crate::{ProfileStoreError, StorePaths};

/// 限定恢复范围，不从日志接受任意路径。
#[derive(Serialize, Deserialize)]
pub enum ConfigFile {
    Active,
    Index,
    Overrides,
    Tailnet,
    Source(String),
}

impl ConfigFile {
    fn location<'a>(
        &self,
        paths: &'a StorePaths,
    ) -> Result<(&'a Path, PathBuf), ProfileStoreError> {
        Ok(match self {
            Self::Active => (&paths.config_dir, paths.active_config_path.clone()),
            Self::Index => (&paths.config_dir, paths.profiles_index_path()),
            Self::Tailnet => (&paths.state_dir, paths.state_dir.join("tailnet.json")),
            Self::Overrides => (&paths.config_dir, paths.overrides_path()),
            Self::Source(id) => {
                validate_profile_id(id)?;
                (
                    &paths.state_dir,
                    paths.sources_dir().join(format!("{id}.yaml")),
                )
            }
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Journal(Vec<(ConfigFile, Option<String>)>);

#[must_use]
pub struct ConfigTransaction(StorePaths);

impl ConfigTransaction {
    fn file(paths: &StorePaths) -> PathBuf {
        paths.state_dir.join("pending-config.json")
    }

    pub async fn begin(paths: StorePaths, files: Vec<ConfigFile>) -> Result<Self, BackendError> {
        blocking(move || {
            let path = Self::file(&paths);
            if read_optional_string_no_symlink(&paths.state_dir, &path)?.is_some() {
                return Err(ProfileStoreError::InvalidInput {
                    message: "Unfinished configuration change. Restart cordd to recover".into(),
                });
            }
            let mut journal = Journal(Vec::new());
            for file in files {
                let (root, target) = file.location(&paths)?;
                let data = read_optional_string_no_symlink(root, &target)?;
                journal.0.push((file, data));
            }
            let data = serde_json::to_vec(&journal).map_err(|e| ProfileStoreError::Json {
                message: e.to_string(),
            })?;
            atomic_write_with_mode_no_symlink(&paths.state_dir, &path, &data, 0o600)?;
            Ok(Self(paths))
        })
        .await
    }

    pub async fn commit(self) -> Result<(), BackendError> {
        blocking(move || remove_file_no_symlink(&self.0.state_dir, &Self::file(&self.0))).await
    }

    /// 失败时留下日志，后续启动可再次恢复。未变化的文件不重写。
    pub async fn recover(paths: StorePaths) -> Result<bool, BackendError> {
        blocking(move || {
            let path = Self::file(&paths);
            let Some(raw) = read_optional_string_no_symlink(&paths.state_dir, &path)? else {
                return Ok(false);
            };
            let journal: Journal =
                serde_json::from_str(&raw).map_err(|e| ProfileStoreError::Json {
                    message: e.to_string(),
                })?;
            for (file, data) in journal.0 {
                let (root, target) = file.location(&paths)?;
                if read_optional_string_no_symlink(root, &target)? == data {
                    continue;
                }
                match data {
                    Some(text) if matches!(file, ConfigFile::Tailnet) => {
                        atomic_write_with_mode_no_symlink(root, &target, text.as_bytes(), 0o600)?
                    }
                    Some(text) => atomic_write_no_symlink(root, &target, text.as_bytes())?,
                    None => remove_file_no_symlink(root, &target)?,
                }
            }
            remove_file_no_symlink(&paths.state_dir, &path)?;
            Ok(true)
        })
        .await
    }
}

async fn blocking<T: Send + 'static>(
    op: impl FnOnce() -> Result<T, ProfileStoreError> + Send + 'static,
) -> Result<T, BackendError> {
    tokio::task::spawn_blocking(op)
        .await
        .map_err(|_| BackendError::Internal {
            message: "configuration transaction worker failed".into(),
        })?
        .map_err(Into::into)
}
