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
pub fn spawn_subscription_updater(
    hub: Arc<DaemonHub>,
    mut interval_rx: tokio::sync::watch::Receiver<u64>,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let interval_secs = *interval_rx.borrow_and_update();
            if interval_secs == 0 {
                tokio::select! {
                    biased;
                    () = shutdown.cancelled() => return,
                    res = interval_rx.changed() => {
                        if res.is_err() {
                            return;
                        }
                    }
                }
                continue;
            }

            let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // 跳过启动或重设瞬间，待首个完整周期后再执行远端拉取。
            ticker.tick().await;

            loop {
                tokio::select! {
                    biased;
                    () = shutdown.cancelled() => return,
                    res = interval_rx.changed() => {
                        if res.is_err() {
                            return;
                        }
                        break;
                    }
                    _ = ticker.tick() => {
                        run_scheduled_subscription_update(&hub).await;
                    }
                }
            }
        }
    })
}

async fn run_scheduled_subscription_update(hub: &Arc<DaemonHub>) {
    let entries = match hub.profile_store().list_profiles().await {
        Ok(list) => list,
        Err(err) => {
            warn!(error = %err, "scheduled update failed to list profiles");
            return;
        }
    };

    let mut active_updated_id: Option<String> = None;
    for entry in entries {
        if entry.source_url.is_none() {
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
