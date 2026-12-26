//! 24 小时持久化 `TrafficLedger` 存储封装（防符号链接、原子临时文件 + `rename` 落盘）。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use cordtui_domain::{
    ConnectionSnapshot, TrafficDetailReport, TrafficDimension, TrafficLedger, TrafficRange,
    TrafficSample, TrafficStatsReport,
};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{debug, warn};

use crate::convert::unix_now_secs;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct LedgerInner {
    ledger: TrafficLedger,
    dirty: bool,
    generation: u64,
}

/// 线程安全、支持周期性及退出前原子落盘的 24h 流量账本存储。
#[derive(Clone)]
pub struct PersistentLedger {
    path: PathBuf,
    inner: Arc<RwLock<LedgerInner>>,
    /// 串行化并发落盘，避免定时 flush 与优雅退出 flush 同时写盘引发竞态。
    flush_lock: Arc<AsyncMutex<()>>,
}

impl PersistentLedger {
    /// 从指定路径加载已有账本；文件不存在、符号链接或解析损坏时降级为空账本，确保守护进程可启动。
    pub fn load_or_new(path: PathBuf) -> Self {
        let ledger = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() || meta.is_dir() => {
                warn!(
                    path = %path.display(),
                    "refusing symlink or directory traffic ledger path; starting fresh"
                );
                TrafficLedger::new()
            }
            Ok(_) => match std::fs::read_to_string(&path) {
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
                Err(err) => {
                    warn!(
                        path = %path.display(),
                        error = %err,
                        "failed to read persisted traffic ledger; starting fresh"
                    );
                    TrafficLedger::new()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => TrafficLedger::new(),
            Err(err) => {
                warn!(
                    path = %path.display(),
                    error = %err,
                    "failed to stat persisted traffic ledger; starting fresh"
                );
                TrafficLedger::new()
            }
        };

        Self {
            path,
            inner: Arc::new(RwLock::new(LedgerInner {
                ledger,
                dirty: false,
                generation: 0,
            })),
            flush_lock: Arc::new(AsyncMutex::new(())),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 记入一次连接快照差分，标记账本为脏。
    pub fn record_snapshot(&self, snapshot: &ConnectionSnapshot, now_unix_secs: u64) {
        self.record_filtered_snapshot(snapshot, now_unix_secs, true, false);
    }
    pub fn record_filtered_snapshot(
        &self,
        snapshot: &ConnectionSnapshot,
        now_unix_secs: u64,
        enabled: bool,
        proxy_only: bool,
    ) {
        if let Ok(mut guard) = self.inner.write() {
            guard
                .ledger
                .record_filtered_snapshot(snapshot, now_unix_secs, enabled, proxy_only);
            guard.dirty = true;
            guard.generation = guard.generation.wrapping_add(1);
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
            guard.generation = guard.generation.wrapping_add(1);
        }
    }

    /// 生成指定周期与翻页偏移的聚合统计报表。
    pub fn report(&self, range: TrafficRange, period_offset: i32) -> TrafficStatsReport {
        self.report_for_bucket_at(range, period_offset, None, unix_now_secs())
    }

    /// 生成指定周期与可选单柱下钻的聚合统计报表。
    pub fn report_for_bucket(
        &self,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) -> TrafficStatsReport {
        self.report_for_bucket_at(range, period_offset, bucket_index, unix_now_secs())
    }

    /// 以显式时间戳生成聚合报表（便于确定性单元测试）。
    pub fn report_at(
        &self,
        range: TrafficRange,
        period_offset: i32,
        now_unix_secs: u64,
    ) -> TrafficStatsReport {
        self.report_for_bucket_at(range, period_offset, None, now_unix_secs)
    }

    /// 以显式时间戳生成支持单柱下钻的聚合报表。
    pub fn report_for_bucket_at(
        &self,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
        now_unix_secs: u64,
    ) -> TrafficStatsReport {
        match self.inner.read() {
            Ok(guard) => {
                guard
                    .ledger
                    .report_for_bucket(range, period_offset, bucket_index, now_unix_secs)
            }
            Err(_) => TrafficLedger::new().report_for_bucket(
                range,
                period_offset,
                bucket_index,
                now_unix_secs,
            ),
        }
    }

    /// 生成单项（应用 / 域名 / 节点）交叉维度下钻报表。
    pub fn detail_report(
        &self,
        dimension: TrafficDimension,
        name: &str,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) -> TrafficDetailReport {
        self.detail_report_at(
            dimension,
            name,
            range,
            period_offset,
            bucket_index,
            unix_now_secs(),
        )
    }

    /// 以显式时间戳生成交叉维度下钻报表（便于测试）。
    pub fn detail_report_at(
        &self,
        dimension: TrafficDimension,
        name: &str,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
        now_unix_secs: u64,
    ) -> TrafficDetailReport {
        match self.inner.read() {
            Ok(guard) => guard.ledger.detail_report(
                dimension,
                name,
                range,
                period_offset,
                bucket_index,
                now_unix_secs,
            ),
            Err(_) => TrafficLedger::new().detail_report(
                dimension,
                name,
                range,
                period_offset,
                bucket_index,
                now_unix_secs,
            ),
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
        let _flush_guard = self.flush_lock.lock().await;
        let (payload, written_gen) = {
            let Ok(guard) = self.inner.read() else {
                return Ok(false);
            };
            if !guard.dirty {
                return Ok(false);
            }
            let bytes = serde_json::to_vec(&guard.ledger)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
            (bytes, guard.generation)
        };

        let path = self.path.clone();
        tokio::task::spawn_blocking(move || atomic_write_private_file(&path, &payload, 0o640))
            .await
            .map_err(std::io::Error::other)??;

        // 仅当写盘期间没有更新的新样本写入时才清除脏标记，避免丢更新。
        if let Ok(mut guard) = self.inner.write()
            && guard.generation == written_gen
        {
            guard.dirty = false;
        }
        Ok(true)
    }

    /// 无论脏标记如何均强制原子落盘（用于优雅退出收尾）。
    pub async fn flush_now(&self) -> std::io::Result<()> {
        let _flush_guard = self.flush_lock.lock().await;
        let (payload, written_gen) = {
            let guard = self
                .inner
                .read()
                .map_err(|_| std::io::Error::other("traffic ledger lock poisoned"))?;
            let bytes = serde_json::to_vec(&guard.ledger)
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
            (bytes, guard.generation)
        };

        let path = self.path.clone();
        tokio::task::spawn_blocking(move || atomic_write_private_file(&path, &payload, 0o640))
            .await
            .map_err(std::io::Error::other)??;

        if let Ok(mut guard) = self.inner.write()
            && guard.generation == written_gen
        {
            guard.dirty = false;
        }
        Ok(())
    }
}

/// 防符号链接原子写盘辅助（校验父目录/目标文件非 symlink、唯一临时后缀、`create_new` 建文件并校准权限、`sync_all` + `rename`）。
pub(crate) fn atomic_write_private_file(
    target: &Path,
    data: &[u8],
    mode: u32,
) -> std::io::Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        match std::fs::symlink_metadata(parent) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!(
                            "refusing non-directory or symlink parent {}",
                            parent.display()
                        ),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(parent)?;
            }
            Err(err) => return Err(err),
        }
    }

    match std::fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("refusing symlink or directory target {}", target.display()),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("cordd-data");
    let pid = std::process::id();
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.{pid}.{seq}.tmp"));

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(mode);
        }
        let mut file = opts.open(&tmp_path)?;
        #[cfg(unix)]
        {
            // 对已打开 fd 显式校准权限，规避进程 umask 导致的权限偏差且避免路径 TOCTOU。
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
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
    if !parent.as_os_str().is_empty() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}
