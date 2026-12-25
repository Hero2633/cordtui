//! 24 小时持久化 `TrafficLedger` 存储封装（原子临时文件 + `rename` 落盘）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use cordtui_domain::{
    ConnectionSnapshot, TrafficLedger, TrafficRange, TrafficSample, TrafficStatsReport,
};
use tracing::{debug, warn};

use crate::convert::unix_now_secs;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

struct LedgerInner {
    ledger: TrafficLedger,
    dirty: bool,
}

/// 线程安全、支持周期性及退出前原子落盘的 24h 流量账本存储。
#[derive(Clone)]
pub struct PersistentLedger {
    path: PathBuf,
    inner: Arc<RwLock<LedgerInner>>,
}

impl PersistentLedger {
    /// 从指定路径加载已有账本；文件不存在或解析损坏时降级为空账本，确保守护进程可启动。
    pub fn load_or_new(path: PathBuf) -> Self {
        let ledger = match std::fs::read_to_string(&path) {
            Ok(raw) if !raw.trim().is_empty() => {
                match serde_json::from_str::<TrafficLedger>(&raw) {
                    Ok(parsed) => {
                        debug!(path = %path.display(), "loaded persisted traffic ledger");
                        parsed
                    }
                    Err(err) => {
                        warn!(
                            path = %path.display(),
                            error = %err,
                            "persisted traffic ledger corrupted; starting fresh"
                        );
                        TrafficLedger::new()
                    }
                }
            }
            Ok(_) => TrafficLedger::new(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => TrafficLedger::new(),
            Err(err) => {
                warn!(
                    path = %path.display(),
                    error = %err,
                    "failed to read persisted traffic ledger; starting fresh"
                );
                TrafficLedger::new()
            }
        };

        Self {
            path,
            inner: Arc::new(RwLock::new(LedgerInner {
                ledger,
                dirty: false,
            })),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 记入一次连接快照差分，标记账本为脏。
    pub fn record_snapshot(&self, snapshot: &ConnectionSnapshot, now_unix_secs: u64) {
        if let Ok(mut guard) = self.inner.write() {
            guard.ledger.record_snapshot(snapshot, now_unix_secs);
            guard.dirty = true;
        }
    }

    /// 记入一次每秒流量样本，标记账本为脏。
    pub fn record_traffic_sample(&self, sample: TrafficSample, now_unix_secs: u64) {
        if sample.up_bytes_per_sec == 0 && sample.down_bytes_per_sec == 0 {
            return;
        }
        if let Ok(mut guard) = self.inner.write() {
            guard.ledger.record_traffic_sample(sample, now_unix_secs);
            guard.dirty = true;
        }
    }

    /// 生成指定周期与翻页偏移的聚合统计报表。
    pub fn report(&self, range: TrafficRange, period_offset: i32) -> TrafficStatsReport {
        self.report_at(range, period_offset, unix_now_secs())
    }

    /// 以显式时间戳生成聚合报表（便于确定性单元测试）。
    pub fn report_at(
        &self,
        range: TrafficRange,
        period_offset: i32,
        now_unix_secs: u64,
    ) -> TrafficStatsReport {
        match self.inner.read() {
            Ok(guard) => guard.ledger.report(range, period_offset, now_unix_secs),
            Err(_) => TrafficLedger::new().report(range, period_offset, now_unix_secs),
        }
    }

    /// 返回累计已关闭连接数。
    pub fn closed_connections(&self) -> u64 {
        self.inner
            .read()
            .map_or(0, |guard| guard.ledger.closed_connections())
    }

    /// 仅当账本有未落盘改动时执行原子写盘。
    pub async fn flush_if_dirty(&self) -> std::io::Result<bool> {
        let payload = {
            let Ok(guard) = self.inner.read() else {
                return Ok(false);
            };
            if !guard.dirty {
                return Ok(false);
            }
            serde_json::to_vec(&guard.ledger)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?
        };

        let path = self.path.clone();
        tokio::task::spawn_blocking(move || atomic_write_file(&path, &payload))
            .await
            .map_err(std::io::Error::other)??;

        if let Ok(mut guard) = self.inner.write() {
            guard.dirty = false;
        }
        Ok(true)
    }

    /// 无论脏标记如何均强制原子落盘（用于优雅退出收尾）。
    pub async fn flush_now(&self) -> std::io::Result<()> {
        let payload = {
            let guard = self
                .inner
                .read()
                .map_err(|_| std::io::Error::other("traffic ledger lock poisoned"))?;
            serde_json::to_vec(&guard.ledger)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?
        };

        let path = self.path.clone();
        tokio::task::spawn_blocking(move || atomic_write_file(&path, &payload))
            .await
            .map_err(std::io::Error::other)??;

        if let Ok(mut guard) = self.inner.write() {
            guard.dirty = false;
        }
        Ok(())
    }
}

fn atomic_write_file(target: &Path, data: &[u8]) -> std::io::Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        std::fs::create_dir_all(parent)?;
    }

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("traffic_ledger.json");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp_path)?;
        #[cfg(unix)]
        {
            let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o640));
        }
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}
