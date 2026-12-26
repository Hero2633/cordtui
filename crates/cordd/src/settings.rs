//! `cordd` 运行设置持久化封装（`<state_dir>/cordd-settings.json`）。
//! 复用 `ledger::atomic_write_private_file` 实现防符号链接、原子替换落盘，
//! 并通过 `tokio::sync::watch` 实时通知内置订阅更新调度器重设周期。

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use cordtui_domain::DaemonSettings;
use tokio::sync::watch;
use tracing::{debug, warn};

use crate::ledger::atomic_write_private_file;

/// 线程安全、支持原子落盘与实时变更通知的守护进程设置存储。
#[derive(Clone)]
pub struct PersistentSettings {
    path: PathBuf,
    inner: Arc<RwLock<DaemonSettings>>,
    interval_tx: Arc<watch::Sender<u64>>,
    settings_tx: Arc<watch::Sender<DaemonSettings>>,
}

fn sanitize_settings(mut settings: DaemonSettings) -> DaemonSettings {
    settings.geo_update_interval_hours = settings.geo_update_interval_hours.clamp(1, 720);
    settings
}

impl PersistentSettings {
    /// 从磁盘加载 `cordd-settings.json`；若文件不存在、为符号链接或解析失败，
    /// 则回退到以 `default_update_interval_secs` 初始化的默认设置。
    pub fn load_or_default(path: PathBuf, default_update_interval_secs: u64) -> Self {
        let fallback = DaemonSettings {
            subscription_update_interval_secs: default_update_interval_secs,
            ..DaemonSettings::default()
        };
        let loaded = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() || meta.is_dir() => {
                warn!(
                    path = %path.display(),
                    "refusing symlink or directory cordd settings path; using defaults"
                );
                fallback
            }
            Ok(_) => match std::fs::read_to_string(&path) {
                Ok(raw) if !raw.trim().is_empty() => {
                    match serde_json::from_str::<DaemonSettings>(&raw) {
                        Ok(parsed) => {
                            debug!(path = %path.display(), "loaded persisted cordd settings");
                            parsed
                        }
                        Err(err) => {
                            warn!(
                                path = %path.display(),
                                error = %err,
                                "persisted cordd settings corrupted; using defaults"
                            );
                            fallback
                        }
                    }
                }
                Ok(_) => fallback,
                Err(err) => {
                    warn!(
                        path = %path.display(),
                        error = %err,
                        "failed to read persisted cordd settings; using defaults"
                    );
                    fallback
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => fallback,
            Err(err) => {
                warn!(
                    path = %path.display(),
                    error = %err,
                    "failed to stat persisted cordd settings; using defaults"
                );
                fallback
            }
        };

        let loaded = sanitize_settings(loaded);
        let (interval_tx, _) = watch::channel(loaded.subscription_update_interval_secs);
        let (settings_tx, _) = watch::channel(loaded);
        Self {
            path,
            inner: Arc::new(RwLock::new(loaded)),
            interval_tx: Arc::new(interval_tx),
            settings_tx: Arc::new(settings_tx),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> DaemonSettings {
        self.inner
            .read()
            .map(|guard| *guard)
            .unwrap_or_else(|poisoned| *poisoned.into_inner())
    }

    /// 订阅自动更新间隔变更通道（值 `0` 表示关闭自动更新）。
    pub fn subscribe_update_interval(&self) -> watch::Receiver<u64> {
        self.interval_tx.subscribe()
    }

    /// 订阅完整守护进程设置变更（含 Geo 自动更新开关与间隔）。
    pub fn subscribe_settings(&self) -> watch::Receiver<DaemonSettings> {
        self.settings_tx.subscribe()
    }

    /// 原子落盘并刷新内存状态与调度器通知。
    pub async fn set(&self, settings: DaemonSettings) -> std::io::Result<()> {
        let settings = sanitize_settings(settings);
        let payload = serde_json::to_vec_pretty(&settings)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || atomic_write_private_file(&path, &payload, 0o640))
            .await
            .map_err(std::io::Error::other)??;

        if let Ok(mut guard) = self.inner.write() {
            *guard = settings;
        }
        let _ = self
            .interval_tx
            .send(settings.subscription_update_interval_secs);
        let _ = self.settings_tx.send(settings);
        Ok(())
    }

    /// 备份恢复写入 `cordd-settings.json` 后，拒绝符号链接地重新读取磁盘文件并同步内存状态与调度器通知。
    pub async fn sync_from_disk(&self) -> std::io::Result<DaemonSettings> {
        let path = self.path.clone();
        let parsed = tokio::task::spawn_blocking(move || -> std::io::Result<DaemonSettings> {
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "refusing symlink or non-regular cordd settings path {}",
                        path.display()
                    ),
                ));
            }
            let raw = std::fs::read_to_string(&path)?;
            serde_json::from_str::<DaemonSettings>(&raw)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
        })
        .await
        .map_err(std::io::Error::other)??;

        let parsed = sanitize_settings(parsed);
        if let Ok(mut guard) = self.inner.write() {
            *guard = parsed;
        }
        let _ = self
            .interval_tx
            .send(parsed.subscription_update_interval_secs);
        let _ = self.settings_tx.send(parsed);
        Ok(parsed)
    }
}
