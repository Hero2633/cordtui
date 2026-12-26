//! Concord 子进程托管、崩溃自动退避重启、账本周期落盘与可选定时订阅更新。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cordtui_concord_ipc::{ConcordProcess, generate_session_token};
use cordtui_domain::ProfileStore;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::convert::unix_now_secs;
use crate::hub::DaemonHub;

// 仅覆盖子进程拉起与 IPC 双向握手；后续 `config.apply` 冷启动受 `hub.rs` 独立慢超时控制。
const SPAWN_TIMEOUT: Duration = Duration::from_secs(10);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
const STABLE_RUN_RESET_SECS: u64 = 30;
const BACKOFF_SCHEDULE_MS: &[u64] = &[500, 1_000, 2_000, 5_000];
const LEDGER_FLUSH_INTERVAL: Duration = Duration::from_secs(30);

/// 管理受托管 Concord 子进程全生命周期的常驻监管器。
pub struct CoreManager {
    concord_bin: PathBuf,
    hub: Arc<DaemonHub>,
    shutdown: CancellationToken,
}

impl CoreManager {
    pub fn new(concord_bin: PathBuf, hub: Arc<DaemonHub>, shutdown: CancellationToken) -> Self {
        Self {
            concord_bin,
            hub,
            shutdown,
        }
    }

    /// 启动子进程托管主循环：负责首次拉起、异常退避重启（优先 `replay`）及优雅停止。
    pub async fn run(self) {
        let mut attempt: u32 = 0;
        let mut prefer_replay = false;

        loop {
            if self.shutdown.is_cancelled() {
                break;
            }

            let token = generate_session_token();
            let core_socket = self.hub.paths().core_socket.clone();
            info!(
                bin = %self.concord_bin.display(),
                socket = %core_socket.display(),
                attempt,
                "spawning managed concord core"
            );

            let spawned =
                ConcordProcess::spawn(&self.concord_bin, &core_socket, &token, SPAWN_TIMEOUT).await;
            let (client, mut proc) = match spawned {
                Ok(pair) => pair,
                Err(err) => {
                    attempt = attempt.saturating_add(1);
                    error!(attempt, error = %err, "failed to spawn concord core");
                    self.hub
                        .broadcast_reconnecting(attempt, format!("spawn failed: {err}"));
                    if !self.sleep_backoff(attempt).await {
                        break;
                    }
                    continue;
                }
            };

            let started_at_unix = unix_now_secs();
            let started_instant = Instant::now();

            if let Err(err) = self
                .hub
                .attach_and_bootstrap(client.clone(), started_at_unix, prefer_replay)
                .await
            {
                attempt = attempt.saturating_add(1);
                error!(attempt, error = %err, "concord IPC bootstrap failed");
                let _ = proc.shutdown(&client, SHUTDOWN_GRACE).await;
                self.hub.detach_client().await;
                self.hub
                    .broadcast_reconnecting(attempt, format!("bootstrap failed: {err}"));
                if !self.sleep_backoff(attempt).await {
                    break;
                }
                continue;
            }

            // 成功启动后进入运行监控，等待优雅退出或子进程意外崩溃。
            tokio::select! {
                biased;
                () = self.shutdown.cancelled() => {
                    info!("shutdown requested; stopping managed concord core");
                    self.hub.detach_client().await;
                    if let Err(err) = proc.shutdown(&client, SHUTDOWN_GRACE).await {
                        warn!(error = %err, "error during managed concord shutdown");
                    }
                    break;
                }
                exit = proc.wait() => {
                    let reason = match exit {
                        Ok(status) => format!("concord exited unexpectedly ({status})"),
                        Err(err) => format!("failed waiting on concord process: {err}"),
                    };
                    warn!("{reason}");
                    self.hub.detach_client().await;

                    if started_instant.elapsed() >= Duration::from_secs(STABLE_RUN_RESET_SECS) {
                        attempt = 0;
                    }
                    attempt = attempt.saturating_add(1);
                    prefer_replay = true;
                    self.hub.broadcast_reconnecting(attempt, reason);

                    if !self.sleep_backoff(attempt).await {
                        break;
                    }
                }
            }
        }
    }

    async fn sleep_backoff(&self, attempt: u32) -> bool {
        let idx = usize::try_from(attempt.saturating_sub(1))
            .unwrap_or(BACKOFF_SCHEDULE_MS.len() - 1)
            .min(BACKOFF_SCHEDULE_MS.len() - 1);
        let delay = Duration::from_millis(BACKOFF_SCHEDULE_MS[idx]);
        tokio::select! {
            biased;
            () = self.shutdown.cancelled() => false,
            () = tokio::time::sleep(delay) => true,
        }
    }
}

/// 启动 30 秒周期性账本原子落盘后台任务（仅在有新流量写入时落盘）。
pub fn spawn_ledger_flusher(
    hub: Arc<DaemonHub>,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(LEDGER_FLUSH_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // 跳过首次立即触发
        ticker.tick().await;

        loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {
                    match hub.ledger().flush_if_dirty().await {
                        Ok(true) => debug!("flushed dirty traffic ledger to disk"),
                        Ok(false) => {}
                        Err(err) => warn!(error = %err, "periodic traffic ledger flush failed"),
                    }
                }
            }
        }
    })
}

/// 启动支持动态重设间隔的后台定时订阅更新任务（`interval_secs == 0` 时暂停等待变更）。
/// 后台订阅定时更新调度器：支持全局间隔与单条订阅的 `auto_update` / 分钟级间隔覆写。
pub fn spawn_subscription_updater(
    hub: Arc<DaemonHub>,
    mut interval_rx: tokio::sync::watch::Receiver<u64>,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // 跳过启动瞬间，待首个完整分钟周期后再评估各订阅到期状态。
        ticker.tick().await;

        loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                res = interval_rx.changed() => {
                    if res.is_err() {
                        return;
                    }
                    // 全局间隔变化后等待下一次 tick 统一评估到期订阅，避免保存瞬间抖动拉取。
                }
                _ = ticker.tick() => {
                    let global_interval_secs = *interval_rx.borrow_and_update();
                    let now_unix = crate::convert::unix_now_secs();
                    run_scheduled_subscription_update(&hub, global_interval_secs, now_unix).await;
                }
            }
        }
    })
}

/// 判断单份订阅在给定全局间隔与当前 UTC 时间戳下是否已到期需要更新。
pub fn is_profile_update_due(
    entry: &cordtui_domain::ProfileEntry,
    global_interval_secs: u64,
    now_unix: u64,
) -> bool {
    if entry.source_url.is_none() || entry.auto_update == Some(false) {
        return false;
    }
    let effective_interval = entry
        .auto_update_interval_minutes
        .map(|m| u64::from(m).saturating_mul(60))
        .unwrap_or(global_interval_secs);
    if effective_interval == 0 {
        return false;
    }
    let Some(last_rfc) = entry.updated_at_rfc3339.as_deref() else {
        return true;
    };
    let Some(last_unix) = parse_rfc3339_utc_secs(last_rfc) else {
        return true;
    };
    now_unix.saturating_sub(last_unix) >= effective_interval
}

/// 解析 `YYYY-MM-DDTHH:MM:SSZ` UTC 时间戳为 Unix 秒数（纯标准库计算，无额外依赖）。
fn parse_rfc3339_utc_secs(s: &str) -> Option<u64> {
    let bytes = s.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    let hour: u64 = s.get(11..13)?.parse().ok()?;
    let minute: u64 = s.get(14..16)?.parse().ok()?;
    let second: u64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // Howard Hinnant 的 days_from_civil 逆算法
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    if days < 0 {
        return None;
    }
    Some((days as u64) * 86_400 + hour * 3600 + minute * 60 + second)
}

async fn run_scheduled_subscription_update(
    hub: &Arc<DaemonHub>,
    global_interval_secs: u64,
    now_unix: u64,
) {
    let entries = match hub.profile_store().list_profiles().await {
        Ok(list) => list,
        Err(err) => {
            warn!(error = %err, "scheduled update failed to list profiles");
            return;
        }
    };

    let mut active_updated_id: Option<String> = None;
    for entry in entries {
        if !is_profile_update_due(&entry, global_interval_secs, now_unix) {
            continue;
        }
        match hub.profile_store().update_profile(&entry.id).await {
            Ok(updated) => {
                info!(profile_id = %updated.id, "scheduled subscription update succeeded");
                if updated.active {
                    active_updated_id = Some(updated.id);
                }
            }
            Err(err) => {
                warn!(profile_id = %entry.id, error = %err, "scheduled subscription update failed");
            }
        }
    }

    if let Some(active_id) = active_updated_id {
        match hub
            .profile_store()
            .build_active_config_with_sha256(&active_id)
            .await
        {
            Ok((path, sha256, _)) => {
                if let Err(err) = hub.apply_active_config_path(&path, Some(sha256)).await {
                    warn!(profile_id = %active_id, error = %err, "hot-apply after scheduled update failed");
                } else {
                    info!(profile_id = %active_id, "hot-applied updated active subscription");
                }
            }
            Err(err) => {
                warn!(profile_id = %active_id, error = %err, "failed to rebuild active profile after update");
            }
        }
    }
}

/// 判断 Geo 数据库是否满足自动更新条件。
pub fn is_geo_update_due(
    latest_mtime_unix: Option<u64>,
    auto_update: bool,
    interval_hours: u32,
    now_unix: u64,
) -> bool {
    if !auto_update || interval_hours == 0 {
        return false;
    }
    let interval_secs = u64::from(interval_hours).saturating_mul(3600);
    match latest_mtime_unix {
        Some(mtime) => now_unix.saturating_sub(mtime) >= interval_secs,
        None => true,
    }
}

/// 后台 Geo 数据库定时更新调度器：监听 `DaemonSettings` 变更并按小时级间隔自动触发更新。
pub fn spawn_geo_updater(
    hub: Arc<DaemonHub>,
    mut settings_rx: tokio::sync::watch::Receiver<cordtui_domain::DaemonSettings>,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(600));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // 跳过启动瞬间，待首个周期后再检查，避免阻塞冷启动。
        ticker.tick().await;

        loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                res = settings_rx.changed() => {
                    if res.is_err() { return; }
                }
                _ = ticker.tick() => {
                    let settings = *settings_rx.borrow_and_update();
                    if settings.geo_auto_update {
                        tokio::select! {
                            () = shutdown.cancelled() => return,
                            () = hub.run_scheduled_geo_update() => {}
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cordtui_domain::ProfileEntry;

    #[test]
    fn geo_schedule_respects_disabled_missing_and_expiry() {
        assert!(!is_geo_update_due(None, false, 24, 3600));
        assert!(is_geo_update_due(None, true, 24, 3600));
        assert!(!is_geo_update_due(Some(1), true, 1, 3600));
        assert!(is_geo_update_due(Some(1), true, 1, 3601));
        assert!(!is_geo_update_due(Some(3602), true, 1, 3601));
    }

    fn sample_entry(
        source_url: Option<&str>,
        updated_at: Option<&str>,
        auto_update: Option<bool>,
        interval_mins: Option<u32>,
    ) -> ProfileEntry {
        ProfileEntry {
            id: "p1".into(),
            name: "Demo".into(),
            source_url: source_url.map(ToOwned::to_owned),
            updated_at_rfc3339: updated_at.map(ToOwned::to_owned),
            active: false,
            subscription_info: None,
            auto_update,
            auto_update_interval_minutes: interval_mins,
            has_age_key: false,
        }
    }

    #[test]
    fn parses_utc_rfc3339_and_evaluates_per_profile_schedule() {
        assert_eq!(parse_rfc3339_utc_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_utc_secs("2025-01-01T00:00:00Z"),
            Some(1_735_689_600)
        );
        assert_eq!(parse_rfc3339_utc_secs("bad"), None);

        let now = 1_735_689_600 + 600; // 10 minutes after 2025-01-01T00:00:00Z
        // 本地配置永不更新
        assert!(!is_profile_update_due(
            &sample_entry(None, None, Some(true), Some(1)),
            60,
            now
        ));
        // 显式关闭即使全局开启也不更新
        assert!(!is_profile_update_due(
            &sample_entry(
                Some("https://example.com/a.yaml"),
                Some("2025-01-01T00:00:00Z"),
                Some(false),
                Some(1)
            ),
            60,
            now
        ));
        // 分钟级覆写到期触发
        assert!(is_profile_update_due(
            &sample_entry(
                Some("https://example.com/a.yaml"),
                Some("2025-01-01T00:00:00Z"),
                Some(true),
                Some(10)
            ),
            0,
            now
        ));
        // 未到期不触发
        assert!(!is_profile_update_due(
            &sample_entry(
                Some("https://example.com/a.yaml"),
                Some("2025-01-01T00:00:00Z"),
                Some(true),
                Some(15)
            ),
            0,
            now
        ));
        // 跟随全局：全局为 0 不触发，全局 300s 到期触发
        let follow = sample_entry(
            Some("https://example.com/a.yaml"),
            Some("2025-01-01T00:00:00Z"),
            None,
            None,
        );
        assert!(!is_profile_update_due(&follow, 0, now));
        assert!(is_profile_update_due(&follow, 300, now));
    }
}
