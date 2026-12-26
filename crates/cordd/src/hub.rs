//! `cordd` 核心状态中心：
//! - 负责 Concord 标准启动链（`core.hello` → `core.init` → `config.apply` → `engine.start`）；
//! - 实现 `events.watch (state: true)` + `config.general` 的 `seq` 四步状态同步与 `Resync` 自动重建；
//! - 维护常驻状态镜像（24h 持久化 `TrafficLedger`、活跃连接表、最近 500 条 DNS 环形缓冲）与严格按需引用计数流扇出；
//! - 统一分发全部 `CtlRequest`（覆盖 `CoreBackend` 与 `ProfileStore`）。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use cordtui_concord_ipc::types as ipc;
use cordtui_concord_ipc::{IpcClient, IpcError, IpcStreamItem, RpcErrorData};
use cordtui_domain::{
    BackendCapabilities, BackendError, CaptureOverview, ConfigReloadSource, ConnectionItem,
    ConnectionSnapshot, CoreRuntimeInfo, CoreVersion, CtlRequest, CtlResponse, CtlStreamEvent,
    CtlStreamFrame, CtlStreamKind, DaemonSettings, DnsQueryRecord, GeneralConfig, GeoAssetInfo,
    GeoAssetKind, GeoStatus, LogEntry, LogLevel, MemorySample, MitmCaInfo, MitmStatus,
    ProfileStore, ProxyCatalog, RECENT_CONNECTION_LIMIT, RuleSetPreview, TailnetStatus,
    TrafficSample,
};
use cordtui_profile_store::{
    FileProfileStore, ProfileStoreConfig, apply_tailscale_overlay, compute_file_sha256_async,
};
use tokio::sync::{RwLock, broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::cli::CorddPaths;
use crate::convert::{
    apply_proxy_delta, catalog_from_ipc, connection_from_ipc, core_stats_to_memory_detail,
    derive_capabilities, dns_entry_to_record, dns_query_result_from_ipc, engine_state_label,
    format_fault, general_from_ipc, ipc_error_to_backend, log_entry_from_ipc, log_level_to_ipc,
    mesh_ping_from_ipc, mesh_status_to_tailnet, mitm_cert_to_ca_info, mitm_summary_from_ipc,
    patch_to_ipc, providers_from_ipc, rules_from_ipc, unix_now_secs,
};
use crate::ledger::{PersistentLedger, atomic_write_private_file};
use crate::probe::{ProbeService, detect_local_intranet_ip};
use crate::settings::PersistentSettings;
use crate::tailnet::{PersistentTailnetStore, redact_backend_error, redact_secret};

const RECENT_DNS_CAPACITY: usize = 500;
const BROADCAST_CAPACITY: usize = 128;
const CLIENT_STREAM_CAPACITY: usize = 128;
/// `config.apply` 上限（110s）：略小于 `backend-daemon` 默认慢操作超时（120s），
/// 既覆盖空 `state_dir` 冷下载 GeoIP（实测约 42.6s）并留足余量，又避免内核挂死时服务端无限占用任务。
const CONFIG_APPLY_TIMEOUT: Duration = Duration::from_secs(110);
/// `geo.update` 单项与总时长上限（55s / 110s）：防止单个数据库卡死阻断后续数据库且在客户端超时前返回明确错误。
const GEO_UPDATE_ITEM_TIMEOUT: Duration = Duration::from_secs(55);
const GEO_UPDATE_TOTAL_TIMEOUT: Duration = Duration::from_secs(110);
const STREAM_RETRY_BACKOFFS: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
];

#[derive(Default)]
struct CoreRuntimeMirror {
    version: CoreVersion,
    capabilities: BackendCapabilities,
    checks_profile_sha256: bool,
    engine_state: String,
    faults: Vec<String>,
    started_at_unix: Option<u64>,
    config_seq: u64,
    general: GeneralConfig,
    options: ipc::Options,
    mitm_capture_enabled: bool,
    last_applied_sha256: Option<String>,
    proxies: ProxyCatalog,
    tailnet: Option<TailnetStatus>,
}

#[derive(Default)]
struct ActiveConnectionsState {
    by_id: HashMap<u64, ipc::ConnectionInfo>,
    recent_closed: VecDeque<ConnectionItem>,
    closed_upload_bytes: u64,
    closed_download_bytes: u64,
    closed_count: u64,
    host_connections: u64,
    failed_requests: u64,
}

impl ActiveConnectionsState {
    fn reset_from_snapshot(&mut self, snapshot: ipc::ConnectionSnapshot) {
        let previous = std::mem::take(&mut self.by_id);
        for conn in snapshot.connections {
            let old = previous.get(&conn.id);
            self.insert_connection(conn, old);
        }
    }

    fn insert_connection(
        &mut self,
        conn: ipc::ConnectionInfo,
        previous: Option<&ipc::ConnectionInfo>,
    ) {
        let old = self
            .by_id
            .get(&conn.id)
            .or(previous)
            .filter(|old| old.start == conn.start);
        let has_host = |c: &ipc::ConnectionInfo| {
            c.mitm
                || c.host.as_deref().is_some_and(|h| !h.is_empty())
                || c.sniff_host.as_deref().is_some_and(|h| !h.is_empty())
        };
        if has_host(&conn) && !old.is_some_and(has_host) {
            self.host_connections = self.host_connections.saturating_add(1);
        }
        if conn.failure.is_some() && !old.is_some_and(|c| c.failure.is_some()) {
            self.failed_requests = self.failed_requests.saturating_add(1);
        }
        self.by_id.insert(conn.id, conn);
    }

    /// 第一阶段：合并新开连接与流量计数更新（在移除已结束连接前记账，避免短连接或临终增量漏计）。
    fn apply_open_and_counters(
        &mut self,
        opened: Vec<ipc::ConnectionInfo>,
        counters: Vec<ipc::ConnectionCounter>,
    ) {
        for conn in opened {
            self.insert_connection(conn, None);
        }

        for counter in counters {
            if let Some(conn) = self.by_id.get_mut(&counter.id) {
                conn.upload = counter.upload;
                conn.download = counter.download;
            }
        }
    }

    /// 第二阶段：结算并移除已结束/关闭的连接。
    fn apply_closed(&mut self, ended: Vec<ipc::ConnectionEnd>, closed: Vec<u64>) {
        for end in ended {
            let failed = matches!(
                end.reason,
                ipc::ConnectionEndReason::Failed
                    | ipc::ConnectionEndReason::Error
                    | ipc::ConnectionEndReason::Timeout
                    | ipc::ConnectionEndReason::Reset
            );
            self.close(end.id, failed);
        }
        for id in closed {
            self.close(id, false);
        }
    }

    fn close(&mut self, id: u64, failed: bool) {
        // 同一连接可能同时包含在 ended 与 closed，只有首次移除时才结算。
        let Some(removed) = self.by_id.remove(&id) else {
            return;
        };
        if failed && removed.failure.is_none() {
            self.failed_requests = self.failed_requests.saturating_add(1);
        }
        self.closed_upload_bytes = self.closed_upload_bytes.saturating_add(removed.upload);
        self.closed_download_bytes = self.closed_download_bytes.saturating_add(removed.download);
        self.closed_count = self.closed_count.saturating_add(1);
        if self.recent_closed.len() == RECENT_CONNECTION_LIMIT {
            self.recent_closed.pop_back();
        }
        self.recent_closed.push_front(connection_from_ipc(&removed));
    }

    fn client_snapshot(&self, limit: usize) -> ConnectionSnapshot {
        ConnectionSnapshot {
            recent_closed: self.recent_closed.iter().take(limit).cloned().collect(),
            ..self.to_snapshot()
        }
    }

    fn to_snapshot(&self) -> ConnectionSnapshot {
        let mut active_up = 0u64;
        let mut active_down = 0u64;
        let mut items = Vec::with_capacity(self.by_id.len());
        for conn in self.by_id.values() {
            active_up = active_up.saturating_add(conn.upload);
            active_down = active_down.saturating_add(conn.download);
            items.push(connection_from_ipc(conn));
        }
        ConnectionSnapshot {
            upload_total: self.closed_upload_bytes.saturating_add(active_up),
            download_total: self.closed_download_bytes.saturating_add(active_down),
            connections: items,
            recent_closed: Vec::new(),
        }
    }
}

/// 严格按需引用计数广播槽：首个订阅者到来时拉起上游任务，最后一个离开时立即取消。
struct OnDemandSlot<T: Clone> {
    tx: broadcast::Sender<CtlStreamEvent<T>>,
    state: StdMutex<OnDemandState>,
}

struct OnDemandState {
    refcount: usize,
    upstream_cancel: Option<CancellationToken>,
}

impl<T: Clone> OnDemandSlot<T> {
    fn new() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            tx,
            state: StdMutex::new(OnDemandState {
                refcount: 0,
                upstream_cancel: None,
            }),
        }
    }

    /// 递增引用计数；若由 0 → 1 则返回新的上游取消令牌，由调用方拉起上游任务。
    fn acquire(
        &self,
        session_token: &CancellationToken,
    ) -> (
        broadcast::Receiver<CtlStreamEvent<T>>,
        Option<CancellationToken>,
    ) {
        let rx = self.tx.subscribe();
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.refcount += 1;
        let start_token = if guard.refcount == 1 {
            let child = session_token.child_token();
            guard.upstream_cancel = Some(child.clone());
            Some(child)
        } else {
            None
        };
        (rx, start_token)
    }

    /// 递减引用计数；归零时立即取消上游任务并释放资源。
    fn release(&self) {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.refcount = guard.refcount.saturating_sub(1);
        if guard.refcount == 0
            && let Some(token) = guard.upstream_cancel.take()
        {
            token.cancel();
        }
    }

    /// 当内核重启产生新会话时，若仍有订阅者在线则重建上游令牌。
    fn rearm_if_active(&self, session_token: &CancellationToken) -> Option<CancellationToken> {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(old) = guard.upstream_cancel.take() {
            old.cancel();
        }
        if guard.refcount > 0 {
            let child = session_token.child_token();
            guard.upstream_cancel = Some(child.clone());
            Some(child)
        } else {
            None
        }
    }

    fn send(&self, event: CtlStreamEvent<T>) {
        let _ = self.tx.send(event);
    }

    fn active_subscribers(&self) -> usize {
        let guard = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.refcount
    }
}

/// 面向客户端连接的流订阅句柄：Drop 时自动释放引用计数与后台转发任务。
pub struct HubSubscription {
    pub rx: mpsc::Receiver<CtlStreamFrame>,
    cancel: CancellationToken,
    release_fn: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for HubSubscription {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(release) = self.release_fn.take() {
            release();
        }
    }
}

/// `cordd` 共享核心状态中心（可被多个控制面连接及 `CoreManager` 并发持有）。
pub struct DaemonHub {
    paths: CorddPaths,
    profile_store: FileProfileStore,
    ledger: PersistentLedger,
    settings: PersistentSettings,
    tailnet_store: PersistentTailnetStore,
    probes: ProbeService,
    preferences: std::sync::RwLock<cordtui_domain::GeneralOverrides>,
    override_write: tokio::sync::Mutex<()>,
    active_client: RwLock<Option<IpcClient>>,
    session_token: StdMutex<CancellationToken>,
    mirror: RwLock<CoreRuntimeMirror>,
    connections: RwLock<ActiveConnectionsState>,
    recent_dns: RwLock<VecDeque<DnsQueryRecord>>,

    // 常驻广播流
    traffic_tx: broadcast::Sender<CtlStreamEvent<TrafficSample>>,
    connections_tx: broadcast::Sender<CtlStreamEvent<ConnectionSnapshot>>,
    dns_tx: broadcast::Sender<CtlStreamEvent<DnsQueryRecord>>,

    // 严格按需引用计数广播流
    memory_slot: Arc<OnDemandSlot<MemorySample>>,
    proxies_slot: Arc<OnDemandSlot<ProxyCatalog>>,
    tailnet_slot: Arc<OnDemandSlot<TailnetStatus>>,
    log_slots: StdMutex<HashMap<LogLevel, Arc<OnDemandSlot<LogEntry>>>>,
}

impl DaemonHub {
    /// 创建守护进程状态中心并从磁盘恢复持久化 `TrafficLedger` 与 `DaemonSettings`。
    pub fn new(paths: CorddPaths, concord_bin: std::path::PathBuf) -> Arc<Self> {
        Self::new_with_default_interval(paths, concord_bin, 0)
    }

    /// 创建守护进程状态中心；仅在 `cordd-settings.json` 不存在或损坏时使用 `default_update_interval_secs`。
    pub fn new_with_default_interval(
        paths: CorddPaths,
        concord_bin: std::path::PathBuf,
        default_update_interval_secs: u64,
    ) -> Arc<Self> {
        let preferences =
            cordtui_profile_store::read_config_overrides_file(&paths.store.config_dir)
                .unwrap_or_default()
                .general;
        let profile_store =
            FileProfileStore::new(ProfileStoreConfig::new(paths.store.clone(), concord_bin));
        let ledger = PersistentLedger::load_or_new(paths.traffic_ledger_path.clone());
        let settings = PersistentSettings::load_or_default(
            paths.settings_path.clone(),
            default_update_interval_secs,
        );
        let tailnet_store =
            PersistentTailnetStore::load_or_default(paths.store.state_dir.join("tailnet.json"));
        let (traffic_tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let (connections_tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let (dns_tx, _) = broadcast::channel(BROADCAST_CAPACITY);

        Arc::new(Self {
            paths,
            profile_store,
            ledger,
            settings,
            tailnet_store,
            probes: ProbeService::new(),
            preferences: std::sync::RwLock::new(preferences),
            override_write: tokio::sync::Mutex::new(()),
            active_client: RwLock::new(None),
            session_token: StdMutex::new(CancellationToken::new()),
            mirror: RwLock::new(CoreRuntimeMirror {
                capabilities: BackendCapabilities::daemon_native(),
                engine_state: "created".to_string(),
                ..CoreRuntimeMirror::default()
            }),
            connections: RwLock::new(ActiveConnectionsState::default()),
            recent_dns: RwLock::new(VecDeque::with_capacity(RECENT_DNS_CAPACITY)),
            traffic_tx,
            connections_tx,
            dns_tx,
            memory_slot: Arc::new(OnDemandSlot::new()),
            proxies_slot: Arc::new(OnDemandSlot::new()),
            tailnet_slot: Arc::new(OnDemandSlot::new()),
            log_slots: StdMutex::new(HashMap::new()),
        })
    }

    pub fn paths(&self) -> &CorddPaths {
        &self.paths
    }

    pub fn profile_store(&self) -> &FileProfileStore {
        &self.profile_store
    }

    pub fn ledger(&self) -> &PersistentLedger {
        &self.ledger
    }

    pub fn settings(&self) -> &PersistentSettings {
        &self.settings
    }

    pub fn subscribe_update_interval(&self) -> tokio::sync::watch::Receiver<u64> {
        self.settings.subscribe_update_interval()
    }

    pub fn subscribe_settings(&self) -> tokio::sync::watch::Receiver<DaemonSettings> {
        self.settings.subscribe_settings()
    }

    /// 只读扫描 `<state_dir>` 下的 Geo 文件元数据与 `overrides.yaml` 中的 `geox-url` 覆写。
    pub fn geo_status_snapshot(&self) -> Result<GeoStatus, BackendError> {
        let settings = self.settings.get();
        let state_dir = &self.paths.store.state_dir;
        let overrides_path = self.paths.store.overrides_path();
        let custom_urls = cordtui_profile_store::read_geox_url_overrides_file(
            &self.paths.store.config_dir,
            &overrides_path,
        )
        .unwrap_or_default();

        let mut assets = Vec::with_capacity(GeoAssetKind::ALL.len());
        for kind in GeoAssetKind::ALL {
            let mut found_name: Option<String> = None;
            let mut size_bytes: Option<u64> = None;
            let mut updated_at_rfc3339: Option<String> = None;

            for candidate in kind.candidate_filenames() {
                let candidate_path = state_dir.join(candidate);
                match std::fs::symlink_metadata(&candidate_path) {
                    Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {
                        found_name = Some((*candidate).to_owned());
                        size_bytes = Some(meta.len());
                        if let Ok(mtime) = meta.modified()
                            && let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH)
                        {
                            updated_at_rfc3339 = Some(crate::convert::unix_millis_to_rfc3339(
                                i64::try_from(dur.as_millis()).unwrap_or(0),
                            ));
                        }
                        break;
                    }
                    _ => {}
                }
            }

            assets.push(GeoAssetInfo {
                kind,
                file_name: found_name,
                size_bytes,
                updated_at_rfc3339,
                custom_url: custom_urls.get(&kind).cloned(),
            });
        }

        Ok(GeoStatus {
            auto_update: settings.geo_auto_update,
            update_interval_hours: settings.geo_update_interval_hours,
            assets,
        })
    }

    /// 分项判断到期时间，避免一项刚更新就推迟其他缺失或过期的数据库。
    pub async fn run_scheduled_geo_update(&self) {
        let Ok(client) = self.require_client().await else {
            return;
        };
        for kind in GeoAssetKind::ALL {
            let settings = self.settings.get();
            if !settings.geo_auto_update {
                return;
            }
            let mtime = kind.candidate_filenames().iter().find_map(|name| {
                let meta = std::fs::symlink_metadata(self.paths.store.state_dir.join(name)).ok()?;
                if !meta.is_file() {
                    return None;
                }
                Some(
                    meta.modified()
                        .ok()?
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()?
                        .as_secs(),
                )
            });
            if !crate::core_manager::is_geo_update_due(
                mtime,
                settings.geo_auto_update,
                settings.geo_update_interval_hours,
                crate::convert::unix_now_secs(),
            ) {
                continue;
            }
            let geo_type = kind.as_ipc_type();
            match tokio::time::timeout(GEO_UPDATE_ITEM_TIMEOUT, client.geo_update(geo_type)).await {
                Ok(Ok(())) => info!(geo_type, "scheduled geo.update succeeded"),
                Ok(Err(err)) => {
                    warn!(geo_type, error = %err, "scheduled geo.update item failed");
                }
                Err(_) => {
                    warn!(geo_type, "scheduled geo.update item timed out");
                }
            }
        }
    }

    fn preferences(&self) -> std::sync::RwLockReadGuard<'_, cordtui_domain::GeneralOverrides> {
        self.preferences.read().unwrap_or_else(|e| e.into_inner())
    }
    fn record_snapshot(&self, snapshot: &ConnectionSnapshot, now: u64) {
        let prefs = self.preferences();
        self.ledger.record_filtered_snapshot(
            snapshot,
            now,
            prefs.traffic_statistics.unwrap_or(true),
            prefs.only_statistics_proxy.unwrap_or(false),
        );
    }
    fn delay_options(&self, url: String, timeout_ms: u32) -> (String, u32) {
        let prefs = self.preferences();
        (
            prefs
                .test_url
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or(url),
            prefs
                .delay_test_timeout
                .filter(|v| *v > 0)
                .unwrap_or(timeout_ms),
        )
    }
    /// 返回指定日志级别当前的按需订阅引用计数（供测试验证退订释放）。
    pub fn active_log_subscribers(&self, level: LogLevel) -> usize {
        let guard = match self.log_slots.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard
            .get(&level)
            .map_or(0, |slot| slot.active_subscribers())
    }

    /// 通知所有活跃订阅流内核正在重连。
    pub fn broadcast_reconnecting(&self, attempt: u32, reason: impl Into<String>) {
        let reason = reason.into();
        let _ = self.traffic_tx.send(CtlStreamEvent::Reconnecting {
            attempt,
            reason: reason.clone(),
        });
        let _ = self.connections_tx.send(CtlStreamEvent::Reconnecting {
            attempt,
            reason: reason.clone(),
        });
        let _ = self.dns_tx.send(CtlStreamEvent::Reconnecting {
            attempt,
            reason: reason.clone(),
        });
        self.memory_slot.send(CtlStreamEvent::Reconnecting {
            attempt,
            reason: reason.clone(),
        });
        self.proxies_slot.send(CtlStreamEvent::Reconnecting {
            attempt,
            reason: reason.clone(),
        });
        self.tailnet_slot.send(CtlStreamEvent::Reconnecting {
            attempt,
            reason: reason.clone(),
        });
        if let Ok(slots) = self.log_slots.lock() {
            for slot in slots.values() {
                slot.send(CtlStreamEvent::Reconnecting {
                    attempt,
                    reason: reason.clone(),
                });
            }
        }
    }

    /// 停止当前内核会话的所有后台流与按需上游任务。
    pub async fn detach_client(&self) {
        let old = {
            let mut guard = match self.session_token.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            std::mem::replace(&mut *guard, CancellationToken::new())
        };
        old.cancel();
        if let Some(client) = self.active_client.write().await.take() {
            client.close();
        }
    }

    /// 接入一个新的已握手 `IpcClient`，执行标准启动链并拉起后台流与 `seq` 四步同步。
    pub async fn attach_and_bootstrap(
        self: &Arc<Self>,
        client: IpcClient,
        started_at_unix: u64,
        prefer_replay: bool,
    ) -> Result<(), BackendError> {
        // 先取消旧会话的后台任务，开启新会话取消令牌。
        let session = {
            let mut guard = match self.session_token.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.cancel();
            let next = CancellationToken::new();
            *guard = next.clone();
            next
        };

        // 1. core.hello
        let hello = client
            .core_hello(&ipc::HelloParams {
                protocol: ipc::ProtocolRange {
                    min: cordtui_concord_ipc::PROTOCOL_VERSION,
                    max: cordtui_concord_ipc::PROTOCOL_VERSION,
                },
                client: ipc::ClientInfo {
                    name: "cordd".to_string(),
                    version: env!("CARGO_PKG_VERSION").to_string(),
                },
                capabilities: vec![],
            })
            .await
            .map_err(ipc_error_to_backend)?;

        let capabilities = derive_capabilities(&hello);
        let checks_sha256 = hello.features.checks_profile_sha256;

        // 2. core.init
        let home_dir = self.paths.store.state_dir.to_string_lossy().to_string();
        if !self.paths.store.state_dir.exists() {
            let _ = std::fs::create_dir_all(&self.paths.store.state_dir);
        }
        client
            .core_init(&ipc::CoreInitParams {
                home: home_dir,
                sdk_int: None,
            })
            .await
            .map_err(ipc_error_to_backend)?;

        // 3. config.apply（优先 replay 恢复 / whole 配置应用 / fallback 保底）
        let applied_sha = self
            .apply_startup_config(&client, checks_sha256, prefer_replay)
            .await?;

        // 4. engine.start（空参数 `{}` 兼容 v0.1.1+3 与 main）
        client.engine_start().await.map_err(ipc_error_to_backend)?;

        // 保存客户端与基础运行态
        *self.active_client.write().await = Some(client.clone());
        {
            let mut m = self.mirror.write().await;
            m.version = CoreVersion {
                version: hello.server.version.clone(),
                meta: true,
            };
            m.capabilities = capabilities;
            m.checks_profile_sha256 = checks_sha256;
            m.started_at_unix = Some(started_at_unix);
            m.engine_state = engine_state_label(hello.engine.state).to_string();
            m.faults = hello.engine.faults.iter().map(format_fault).collect();
            if applied_sha.is_some() {
                m.last_applied_sha256 = applied_sha;
            }
        }

        // 拉起 engine.state 流、seq 四步同步与常驻后台流（traffic / connections / dns）
        self.spawn_engine_state_loop(client.clone(), session.clone());
        self.start_events_sync_and_initial_state(client.clone(), session.clone())
            .await?;
        self.spawn_traffic_loop(client.clone(), session.clone());
        self.spawn_connections_loop(client.clone(), session.clone());
        if capabilities.supports_dns_watch {
            self.spawn_dns_loop(client.clone(), session.clone());
        }

        // 若重启前已有按需订阅客户端在线，自动为新会话续接对应上游流
        self.rearm_on_demand_streams(client, &session);

        info!(
            version = %hello.server.version,
            mitm = capabilities.supports_mitm,
            tailnet = capabilities.supports_tailnet,
            dns_watch = capabilities.supports_dns_watch,
            "concord IPC session bootstrapped"
        );
        Ok(())
    }

    async fn apply_startup_config(
        &self,
        client: &IpcClient,
        checks_sha256: bool,
        prefer_replay: bool,
    ) -> Result<Option<String>, BackendError> {
        let last_sha = self.mirror.read().await.last_applied_sha256.clone();
        let active_opt = self.profile_store.active_config_with_sha256().await.ok();

        // 若重启且磁盘配置摘要与上次成功摘要一致，先尝试秒级 replay 恢复。
        if prefer_replay
            && let (Some(prev), Some((_, cur))) = (&last_sha, &active_opt)
            && prev == cur
        {
            match run_config_apply(
                client,
                &ipc::ConfigApplyParams {
                    source: ipc::ApplySource::Replay(ipc::ReplaySource::default()),
                },
                CONFIG_APPLY_TIMEOUT,
            )
            .await
            {
                Ok(_) => {
                    info!("restored concord configuration via replay");
                    return Ok(Some(cur.clone()));
                }
                Err(err) => {
                    warn!(error = %err, "config.apply replay failed; falling back to whole");
                }
            }
        }

        let tailnet_cfg = self.tailnet_store.snapshot();
        let tailnet_inbound = tailnet_cfg.to_ipc_inbound();
        if let Some((path, digest)) = active_opt {
            let (staged_path, staged_digest) = self
                .stage_config_into_state_dir(&path, Some(digest.clone()))
                .await?;
            let whole = ipc::ApplyWholeSource {
                path: staged_path.to_string_lossy().to_string(),
                // 仅当内核声明 checksProfileSha256 时才携带 sha256，完全兼容远端 v0.1.1+3。
                sha256: checks_sha256.then(|| staged_digest.clone()).flatten(),
                tailscale_inbound: tailnet_inbound.clone(),
                ..ipc::ApplyWholeSource::default()
            };
            match run_config_apply(
                client,
                &ipc::ConfigApplyParams {
                    source: ipc::ApplySource::Whole(whole),
                },
                CONFIG_APPLY_TIMEOUT,
            )
            .await
            {
                Ok(res) => {
                    if !res.warnings.is_empty() {
                        debug!(count = res.warnings.len(), "config.apply returned warnings");
                    }
                    return Ok(Some(res.digest.or(staged_digest).unwrap_or(digest)));
                }
                Err(BackendError::Timeout { timeout_ms }) => {
                    // 超时多由冷下载 GeoIP/GeoSite 网络缓慢引起，返回错误交给 CoreManager 退避重试，避免误覆盖有效配置。
                    warn!(
                        timeout_ms,
                        "config.apply whole timed out during startup; aborting bootstrap for retry"
                    );
                    return Err(BackendError::Timeout { timeout_ms });
                }
                Err(err) => {
                    let safe_err = redact_secret(&err.to_string(), &tailnet_cfg.auth_key);
                    warn!(
                        error = %safe_err,
                        "config.apply whole rejected; falling back to built-in default"
                    );
                    let fallback = ipc::ApplyFallbackSource {
                        reason: format!("active profile apply failed: {safe_err}"),
                        tailscale_inbound: tailnet_inbound,
                        ..ipc::ApplyFallbackSource::default()
                    };
                    run_config_apply(
                        client,
                        &ipc::ConfigApplyParams {
                            source: ipc::ApplySource::Fallback(fallback),
                        },
                        CONFIG_APPLY_TIMEOUT,
                    )
                    .await
                    .map_err(|e| redact_backend_error(e, &tailnet_cfg.auth_key))?;
                    return Ok(None);
                }
            }
        }

        // 无 active.yaml 时使用内置 fallback，保证守护进程健康启动并可接受后续导入激活。
        let fallback = ipc::ApplyFallbackSource {
            reason: "no active profile yet".to_string(),
            tailscale_inbound: tailnet_inbound,
            ..ipc::ApplyFallbackSource::default()
        };
        run_config_apply(
            client,
            &ipc::ConfigApplyParams {
                source: ipc::ApplySource::Fallback(fallback),
            },
            CONFIG_APPLY_TIMEOUT,
        )
        .await
        .map_err(|e| redact_backend_error(e, &tailnet_cfg.auth_key))?;
        Ok(None)
    }

    /// 四步状态同步法：
    /// 1. 先打开 `events.watch (state: true)`；
    /// 2. 再拉取 `config.general` 获得基准 `base_seq` 与完整配置；
    /// 3. 后台消费 `stateChanged` 时丢弃所有 `seq <= base_seq` 的旧事件并按序应用；
    /// 4. 收到 `Resync` 时循环重跑步骤 1~3。
    async fn start_events_sync_and_initial_state(
        self: &Arc<Self>,
        client: IpcClient,
        session: CancellationToken,
    ) -> Result<(), BackendError> {
        let (initial_stream, base_seq) = self.open_events_and_sync_baseline(&client).await?;

        // 同步拉取一次初始策略组缓存
        if let Ok(catalog) = fetch_proxy_catalog(&client).await {
            self.mirror.write().await.proxies = catalog;
        }

        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let mut stream = initial_stream;
            let mut watermark_seq = base_seq;
            let mut attempt: u32 = 0;

            loop {
                let next_item = tokio::select! {
                    biased;
                    () = session.cancelled() => return,
                    item = stream.next() => item,
                };

                match next_item {
                    Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                        attempt = 0;
                        for ev in events {
                            if let ipc::CoreEvent::StateChanged { seq, change, .. } = ev {
                                if seq <= watermark_seq {
                                    continue;
                                }
                                watermark_seq = seq;
                                hub.apply_state_change(seq, change, &client).await;
                            }
                        }
                    }
                    Ok(Some(IpcStreamItem::Resync { .. })) => {
                        warn!("events.watch requested resync; re-running 4-step seq sync");
                        attempt = 0;
                        loop {
                            if session.is_cancelled() || client.is_closed() {
                                return;
                            }
                            match hub.open_events_and_sync_baseline(&client).await {
                                Ok((fresh_stream, fresh_seq)) => {
                                    stream = fresh_stream;
                                    watermark_seq = fresh_seq;
                                    break;
                                }
                                Err(err) => {
                                    attempt = attempt.saturating_add(1);
                                    warn!(attempt, error = %err, "events.watch resync failed; retrying");
                                    if !sleep_stream_backoff(&session, attempt).await {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        if session.is_cancelled() || client.is_closed() {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        if !sleep_stream_backoff(&session, attempt).await {
                            return;
                        }
                        if let Ok((fresh_stream, fresh_seq)) =
                            hub.open_events_and_sync_baseline(&client).await
                        {
                            stream = fresh_stream;
                            watermark_seq = fresh_seq;
                            attempt = 0;
                        }
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            debug!(error = %err, "events.watch ended");
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        warn!(attempt, error = %err, "events.watch error; retrying 4-step sync");
                        if !sleep_stream_backoff(&session, attempt).await {
                            return;
                        }
                        if let Ok((fresh_stream, fresh_seq)) =
                            hub.open_events_and_sync_baseline(&client).await
                        {
                            stream = fresh_stream;
                            watermark_seq = fresh_seq;
                            attempt = 0;
                        }
                    }
                }
            }
        });

        Ok(())
    }

    async fn open_events_and_sync_baseline(
        &self,
        client: &IpcClient,
    ) -> Result<
        (
            cordtui_concord_ipc::IpcStream<ipc::CoreEvent, ipc::Empty>,
            u64,
        ),
        BackendError,
    > {
        let stream = client
            .events_watch(&ipc::EventsWatchParams {
                delays: false,
                state: true,
                watch: ipc::WatchOptions::default(),
            })
            .await
            .map_err(ipc_error_to_backend)?;

        let general = client
            .config_general()
            .await
            .map_err(ipc_error_to_backend)?;
        let base_seq = general.seq;
        {
            let mut m = self.mirror.write().await;
            m.config_seq = base_seq;
            m.general = general_from_ipc(&general);
        }
        Ok((stream, base_seq))
    }

    async fn apply_state_change(&self, seq: u64, change: ipc::StateChangeKind, client: &IpcClient) {
        match change {
            ipc::StateChangeKind::General(state) => {
                let mut m = self.mirror.write().await;
                m.config_seq = seq;
                let next = general_from_ipc(&state);
                let changed = next != m.general;
                m.general = next;
                drop(m);
                if changed {
                    self.probes.invalidate().await;
                }
            }
            ipc::StateChangeKind::Selected { group, proxy } => {
                let mut m = self.mirror.write().await;
                m.config_seq = seq;
                if let Some(g) = m.proxies.groups.iter_mut().find(|g| g.name == group) {
                    if proxy.is_empty() {
                        g.fixed = None;
                    } else {
                        g.now = Some(proxy.clone());
                        g.fixed = Some(proxy);
                    }
                }
                let updated = m.proxies.clone();
                drop(m);
                self.proxies_slot
                    .send(CtlStreamEvent::Data { payload: updated });
                self.probes.invalidate().await;
            }
            ipc::StateChangeKind::Applied => {
                self.mirror.write().await.config_seq = seq;
                if let Ok(general) = client.config_general().await {
                    let mut m = self.mirror.write().await;
                    m.config_seq = m.config_seq.max(general.seq);
                    m.general = general_from_ipc(&general);
                }
                if let Ok(catalog) = fetch_proxy_catalog(client).await {
                    self.mirror.write().await.proxies = catalog.clone();
                    self.proxies_slot
                        .send(CtlStreamEvent::Data { payload: catalog });
                }
                self.probes.invalidate().await;
            }
            ipc::StateChangeKind::Unknown => {
                self.mirror.write().await.config_seq = seq;
            }
        }
    }

    fn spawn_engine_state_loop(self: &Arc<Self>, client: IpcClient, session: CancellationToken) {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if session.is_cancelled() || client.is_closed() {
                    return;
                }
                let mut stream = match client
                    .engine_state(&ipc::EngineStateParams::default())
                    .await
                {
                    Ok(stream) => {
                        attempt = 0;
                        stream
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        debug!(attempt, error = %err, "engine.state subscribe failed; retrying");
                        if !sleep_stream_backoff(&session, attempt).await {
                            return;
                        }
                        continue;
                    }
                };
                if let Some(snap) = stream.take_snapshot() {
                    hub.update_engine_status(snap).await;
                }
                loop {
                    let next_item = tokio::select! {
                        biased;
                        () = session.cancelled() => return,
                        item = stream.next() => item,
                    };
                    match next_item {
                        Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                            if let Some(last) = events.into_iter().last() {
                                hub.update_engine_status(last).await;
                            }
                        }
                        Ok(Some(IpcStreamItem::Resync { .. })) => {
                            attempt = 0;
                            break;
                        }
                        Ok(None) => {
                            if client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                        Err(err) => {
                            if is_unrecoverable_stream_error(&err) || client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            debug!(attempt, error = %err, "engine.state stream error; re-subscribing");
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        });
    }

    async fn update_engine_status(&self, status: ipc::EngineStatus) {
        let mut m = self.mirror.write().await;
        m.engine_state = engine_state_label(status.state).to_string();
        if status.state == ipc::EngineState::Running {
            if m.started_at_unix.is_none() {
                m.started_at_unix = Some(unix_now_secs());
            }
        } else {
            m.started_at_unix = None;
        }
        m.faults = status.faults.iter().map(format_fault).collect();
    }

    fn spawn_traffic_loop(self: &Arc<Self>, client: IpcClient, session: CancellationToken) {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if session.is_cancelled() || client.is_closed() {
                    return;
                }
                let mut stream = match client
                    .traffic_watch(&ipc::TrafficWatchParams {
                        interval_ms: Some(1_000),
                        ..ipc::TrafficWatchParams::default()
                    })
                    .await
                {
                    Ok(stream) => {
                        attempt = 0;
                        stream
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        let _ = hub.traffic_tx.send(CtlStreamEvent::Reconnecting {
                            attempt,
                            reason: err.to_string(),
                        });
                        if !sleep_stream_backoff(&session, attempt).await {
                            return;
                        }
                        continue;
                    }
                };
                if let Some(snap) = stream.take_snapshot() {
                    hub.handle_traffic_sample(snap);
                }
                loop {
                    let next_item = tokio::select! {
                        biased;
                        () = session.cancelled() => return,
                        item = stream.next() => item,
                    };
                    match next_item {
                        Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                            for sample in events {
                                hub.handle_traffic_sample(sample);
                            }
                        }
                        Ok(Some(IpcStreamItem::Resync { .. })) => {
                            attempt = 0;
                            let _ = hub.traffic_tx.send(CtlStreamEvent::ResyncRequired);
                            break;
                        }
                        Ok(None) => {
                            if client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            let _ = hub.traffic_tx.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: "traffic stream ended".to_string(),
                            });
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                        Err(err) => {
                            if is_unrecoverable_stream_error(&err) || client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            let _ = hub.traffic_tx.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: err.to_string(),
                            });
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        });
    }

    fn handle_traffic_sample(&self, raw: ipc::Traffic) {
        let sample = TrafficSample {
            up_bytes_per_sec: raw.up,
            down_bytes_per_sec: raw.down,
        };
        let prefs = self.preferences();
        if prefs.traffic_statistics.unwrap_or(true) && !prefs.only_statistics_proxy.unwrap_or(false)
        {
            self.ledger.record_traffic_sample(sample, unix_now_secs());
        }
        let _ = self
            .traffic_tx
            .send(CtlStreamEvent::Data { payload: sample });
    }

    fn spawn_connections_loop(self: &Arc<Self>, client: IpcClient, session: CancellationToken) {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if session.is_cancelled() || client.is_closed() {
                    return;
                }
                let mut stream = match client
                    .connection_watch(&ipc::ConnectionWatchParams {
                        counters: Some(true),
                        watch: ipc::WatchOptions::default(),
                    })
                    .await
                {
                    Ok(stream) => {
                        attempt = 0;
                        stream
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        let _ = hub.connections_tx.send(CtlStreamEvent::Reconnecting {
                            attempt,
                            reason: err.to_string(),
                        });
                        if !sleep_stream_backoff(&session, attempt).await {
                            return;
                        }
                        continue;
                    }
                };

                if let Some(snap) = stream.take_snapshot() {
                    let dom_snap = {
                        let mut guard = hub.connections.write().await;
                        guard.reset_from_snapshot(snap);
                        guard.to_snapshot()
                    };
                    hub.record_snapshot(&dom_snap, unix_now_secs());
                    let _ = hub
                        .connections_tx
                        .send(CtlStreamEvent::Data { payload: dom_snap });
                }

                loop {
                    let next_item = tokio::select! {
                        biased;
                        () = session.cancelled() => return,
                        item = stream.next() => item,
                    };
                    match next_item {
                        Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                            let now = unix_now_secs();
                            if events.is_empty() {
                                continue;
                            }
                            let mut closed = 0usize;
                            for delta in events {
                                let mut guard = hub.connections.write().await;
                                guard.apply_open_and_counters(delta.opened, delta.counters);
                                if !delta.ended.is_empty() || !delta.closed.is_empty() {
                                    let mid = guard.to_snapshot();
                                    let before = guard.closed_count;
                                    guard.apply_closed(delta.ended, delta.closed);
                                    closed += (guard.closed_count - before) as usize;
                                    drop(guard);
                                    hub.record_snapshot(&mid, now);
                                }
                            }
                            let final_snap = hub.connections.read().await.client_snapshot(closed);
                            hub.record_snapshot(&final_snap, now);
                            let _ = hub.connections_tx.send(CtlStreamEvent::Data {
                                payload: final_snap,
                            });
                        }
                        Ok(Some(IpcStreamItem::Resync { .. })) => {
                            attempt = 0;
                            let _ = hub.connections_tx.send(CtlStreamEvent::ResyncRequired);
                            // 立即跳出内层循环重新订阅以恢复完整快照
                            break;
                        }
                        Ok(None) => {
                            if client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            let _ = hub.connections_tx.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: "connection stream ended".to_string(),
                            });
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                        Err(err) => {
                            if is_unrecoverable_stream_error(&err) || client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            let _ = hub.connections_tx.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: err.to_string(),
                            });
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        });
    }

    fn spawn_dns_loop(self: &Arc<Self>, client: IpcClient, session: CancellationToken) {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if session.is_cancelled() || client.is_closed() {
                    return;
                }
                let mut stream = match client.dns_watch(&ipc::DnsWatchParams::default()).await {
                    Ok(stream) => {
                        attempt = 0;
                        stream
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        let _ = hub.dns_tx.send(CtlStreamEvent::Reconnecting {
                            attempt,
                            reason: err.to_string(),
                        });
                        if !sleep_stream_backoff(&session, attempt).await {
                            return;
                        }
                        continue;
                    }
                };
                loop {
                    let next_item = tokio::select! {
                        biased;
                        () = session.cancelled() => return,
                        item = stream.next() => item,
                    };
                    match next_item {
                        Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                            for entry in events {
                                let record = dns_entry_to_record(&entry);
                                {
                                    let mut ring = hub.recent_dns.write().await;
                                    if ring.len() >= RECENT_DNS_CAPACITY {
                                        ring.pop_back();
                                    }
                                    ring.push_front(record.clone());
                                }
                                let _ = hub.dns_tx.send(CtlStreamEvent::Data { payload: record });
                            }
                        }
                        Ok(Some(IpcStreamItem::Resync { .. })) => {
                            attempt = 0;
                            let _ = hub.dns_tx.send(CtlStreamEvent::ResyncRequired);
                            break;
                        }
                        Ok(None) => {
                            if client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            let _ = hub.dns_tx.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: "dns stream ended".to_string(),
                            });
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                        Err(err) => {
                            if is_unrecoverable_stream_error(&err) || client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            let _ = hub.dns_tx.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: err.to_string(),
                            });
                            if !sleep_stream_backoff(&session, attempt).await {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        });
    }

    fn rearm_on_demand_streams(self: &Arc<Self>, client: IpcClient, session: &CancellationToken) {
        if let Some(tok) = self.memory_slot.rearm_if_active(session) {
            self.spawn_memory_upstream(client.clone(), tok);
        }
        if let Some(tok) = self.proxies_slot.rearm_if_active(session) {
            self.spawn_proxies_upstream(client.clone(), tok);
        }
        if let Some(tok) = self.tailnet_slot.rearm_if_active(session) {
            self.spawn_tailnet_upstream(client.clone(), tok);
        }
        let log_levels: Vec<(LogLevel, Arc<OnDemandSlot<LogEntry>>)> = {
            let guard = match self.log_slots.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard
                .iter()
                .map(|(&lvl, slot)| (lvl, Arc::clone(slot)))
                .collect()
        };
        for (level, slot) in log_levels {
            if let Some(tok) = slot.rearm_if_active(session) {
                self.spawn_log_upstream(client.clone(), level, slot, tok);
            }
        }
    }

    fn spawn_memory_upstream(self: &Arc<Self>, client: IpcClient, cancel: CancellationToken) {
        let slot = Arc::clone(&self.memory_slot);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return,
                    _ = ticker.tick() => {
                        match client.core_stats(&ipc::CoreStatsParams { view: Some(ipc::StatsView::Summary) }).await {
                            Ok(stats) => {
                                let os_limit = stats
                                    .process
                                    .as_ref()
                                    .and_then(|p| p.physical_footprint_bytes)
                                    .unwrap_or(0);
                                slot.send(CtlStreamEvent::Data {
                                    payload: MemorySample {
                                        in_use_bytes: stats.rss,
                                        os_limit_bytes: os_limit,
                                    },
                                });
                            }
                            Err(IpcError::Closed) => return,
                            Err(err) => {
                                debug!(error = %err, "core.stats memory poll failed");
                            }
                        }
                    }
                }
            }
        });
    }

    fn spawn_proxies_upstream(self: &Arc<Self>, client: IpcClient, cancel: CancellationToken) {
        let hub = Arc::clone(self);
        let slot = Arc::clone(&self.proxies_slot);
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if cancel.is_cancelled() || client.is_closed() || slot.active_subscribers() == 0 {
                    return;
                }
                let mut stream = match client.proxy_watch(&ipc::ProxyWatchParams::default()).await {
                    Ok(stream) => {
                        attempt = 0;
                        stream
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            slot.send(CtlStreamEvent::Closed {
                                error: Some(err.to_string()),
                            });
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        slot.send(CtlStreamEvent::Reconnecting {
                            attempt,
                            reason: err.to_string(),
                        });
                        if !sleep_stream_backoff(&cancel, attempt).await {
                            return;
                        }
                        continue;
                    }
                };
                if let Some(snap) = stream.take_snapshot() {
                    let states = client
                        .proxy_states(&ipc::ProxyStatesParams::default())
                        .await
                        .ok();
                    let catalog = catalog_from_ipc(&snap, states.as_ref());
                    hub.mirror.write().await.proxies = catalog.clone();
                    slot.send(CtlStreamEvent::Data { payload: catalog });
                }
                loop {
                    let next_item = tokio::select! {
                        biased;
                        () = cancel.cancelled() => return,
                        item = stream.next() => item,
                    };
                    match next_item {
                        Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                            let updated = {
                                let mut m = hub.mirror.write().await;
                                for delta in events {
                                    apply_proxy_delta(&mut m.proxies, &delta);
                                }
                                m.proxies.clone()
                            };
                            slot.send(CtlStreamEvent::Data { payload: updated });
                        }
                        Ok(Some(IpcStreamItem::Resync { .. })) => {
                            attempt = 0;
                            slot.send(CtlStreamEvent::ResyncRequired);
                            break;
                        }
                        Ok(None) => {
                            if client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            slot.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: "proxy stream ended".to_string(),
                            });
                            if !sleep_stream_backoff(&cancel, attempt).await {
                                return;
                            }
                            break;
                        }
                        Err(err) => {
                            if is_unrecoverable_stream_error(&err) || client.is_closed() {
                                slot.send(CtlStreamEvent::Closed {
                                    error: Some(err.to_string()),
                                });
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            slot.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: err.to_string(),
                            });
                            if !sleep_stream_backoff(&cancel, attempt).await {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        });
    }

    fn spawn_tailnet_upstream(self: &Arc<Self>, client: IpcClient, cancel: CancellationToken) {
        let hub = Arc::clone(self);
        let slot = Arc::clone(&self.tailnet_slot);
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if cancel.is_cancelled() || client.is_closed() || slot.active_subscribers() == 0 {
                    return;
                }
                let mut stream = match client
                    .mesh_watch(&ipc::MeshWatchParams {
                        network: ipc::MeshNetwork::Tailscale,
                        watch: ipc::WatchOptions::default(),
                    })
                    .await
                {
                    Ok(stream) => {
                        attempt = 0;
                        stream
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            slot.send(CtlStreamEvent::Closed {
                                error: Some(err.to_string()),
                            });
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        slot.send(CtlStreamEvent::Reconnecting {
                            attempt,
                            reason: err.to_string(),
                        });
                        if !sleep_stream_backoff(&cancel, attempt).await {
                            return;
                        }
                        continue;
                    }
                };
                if let Some(snap) = stream.take_snapshot() {
                    let status = mesh_status_to_tailnet(&snap);
                    hub.mirror.write().await.tailnet = Some(status.clone());
                    slot.send(CtlStreamEvent::Data { payload: status });
                }
                loop {
                    let next_item = tokio::select! {
                        biased;
                        () = cancel.cancelled() => return,
                        item = stream.next() => item,
                    };
                    match next_item {
                        Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                            if let Some(last) = events.into_iter().last() {
                                let status = mesh_status_to_tailnet(&last);
                                hub.mirror.write().await.tailnet = Some(status.clone());
                                slot.send(CtlStreamEvent::Data { payload: status });
                            }
                        }
                        Ok(Some(IpcStreamItem::Resync { .. })) => {
                            attempt = 0;
                            slot.send(CtlStreamEvent::ResyncRequired);
                            break;
                        }
                        Ok(None) => {
                            if client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            slot.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: "tailnet stream ended".to_string(),
                            });
                            if !sleep_stream_backoff(&cancel, attempt).await {
                                return;
                            }
                            break;
                        }
                        Err(err) => {
                            if is_unrecoverable_stream_error(&err) || client.is_closed() {
                                slot.send(CtlStreamEvent::Closed {
                                    error: Some(err.to_string()),
                                });
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            slot.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: err.to_string(),
                            });
                            if !sleep_stream_backoff(&cancel, attempt).await {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        });
    }

    fn spawn_log_upstream(
        self: &Arc<Self>,
        client: IpcClient,
        level: LogLevel,
        slot: Arc<OnDemandSlot<LogEntry>>,
        cancel: CancellationToken,
    ) {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if cancel.is_cancelled() || client.is_closed() || slot.active_subscribers() == 0 {
                    return;
                }
                let mut stream = match client
                    .log_watch(&ipc::LogWatchParams {
                        level: Some(log_level_to_ipc(level)),
                        ignore_log_level: true,
                        watch: ipc::WatchOptions::default(),
                    })
                    .await
                {
                    Ok(stream) => {
                        attempt = 0;
                        stream
                    }
                    Err(err) => {
                        if is_unrecoverable_stream_error(&err) || client.is_closed() {
                            slot.send(CtlStreamEvent::Closed {
                                error: Some(err.to_string()),
                            });
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                        slot.send(CtlStreamEvent::Reconnecting {
                            attempt,
                            reason: err.to_string(),
                        });
                        if !sleep_stream_backoff(&cancel, attempt).await {
                            return;
                        }
                        continue;
                    }
                };
                loop {
                    let next_item = tokio::select! {
                        biased;
                        () = cancel.cancelled() => return,
                        item = stream.next() => item,
                    };
                    match next_item {
                        Ok(Some(IpcStreamItem::Batch { events, .. })) => {
                            for ev in events {
                                if hub.preferences().open_logs == Some(false) {
                                    break;
                                }
                                slot.send(CtlStreamEvent::Data {
                                    payload: log_entry_from_ipc(&ev),
                                });
                            }
                        }
                        Ok(Some(IpcStreamItem::Resync { .. })) => {
                            attempt = 0;
                            slot.send(CtlStreamEvent::ResyncRequired);
                            break;
                        }
                        Ok(None) => {
                            if client.is_closed() {
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            slot.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: "log stream ended".to_string(),
                            });
                            if !sleep_stream_backoff(&cancel, attempt).await {
                                return;
                            }
                            break;
                        }
                        Err(err) => {
                            if is_unrecoverable_stream_error(&err) || client.is_closed() {
                                slot.send(CtlStreamEvent::Closed {
                                    error: Some(err.to_string()),
                                });
                                return;
                            }
                            attempt = attempt.saturating_add(1);
                            slot.send(CtlStreamEvent::Reconnecting {
                                attempt,
                                reason: err.to_string(),
                            });
                            if !sleep_stream_backoff(&cancel, attempt).await {
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        });
    }

    fn current_session_token(&self) -> CancellationToken {
        match self.session_token.lock() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    async fn require_client(&self) -> Result<IpcClient, BackendError> {
        self.active_client
            .read()
            .await
            .clone()
            .ok_or_else(|| BackendError::Unreachable {
                message: "concord core is not connected".to_string(),
            })
    }

    /// 订阅一条控制面流；返回带 RAII 引用计数回收保护的 [`HubSubscription`]。
    pub async fn subscribe(
        self: &Arc<Self>,
        kind: CtlStreamKind,
    ) -> Result<HubSubscription, BackendError> {
        let caps = self.mirror.read().await.capabilities;
        let (tx, rx) = mpsc::channel(CLIENT_STREAM_CAPACITY);
        let cancel = CancellationToken::new();

        match kind {
            CtlStreamKind::Traffic => {
                let bcast = self.traffic_tx.subscribe();
                spawn_broadcast_forwarder(bcast, tx, cancel.clone(), CtlStreamFrame::Traffic);
                Ok(HubSubscription {
                    rx,
                    cancel,
                    release_fn: None,
                })
            }
            CtlStreamKind::Connections => {
                let guard = self.connections.read().await;
                let bcast = self.connections_tx.subscribe();
                let initial = guard.client_snapshot(RECENT_CONNECTION_LIMIT);
                drop(guard);
                let _ = tx.try_send(CtlStreamFrame::Connections(CtlStreamEvent::Data {
                    payload: initial,
                }));
                spawn_broadcast_forwarder(bcast, tx, cancel.clone(), CtlStreamFrame::Connections);
                Ok(HubSubscription {
                    rx,
                    cancel,
                    release_fn: None,
                })
            }
            CtlStreamKind::Dns => {
                if !caps.supports_dns_watch {
                    return Err(BackendError::Unsupported("dns watch"));
                }
                let bcast = self.dns_tx.subscribe();
                spawn_broadcast_forwarder(bcast, tx, cancel.clone(), CtlStreamFrame::Dns);
                Ok(HubSubscription {
                    rx,
                    cancel,
                    release_fn: None,
                })
            }
            CtlStreamKind::Memory => {
                let session = self.current_session_token();
                let (bcast, start_tok) = self.memory_slot.acquire(&session);
                if let Some(tok) = start_tok
                    && let Some(client) = self.active_client.read().await.clone()
                {
                    self.spawn_memory_upstream(client, tok);
                }
                spawn_broadcast_forwarder(bcast, tx, cancel.clone(), CtlStreamFrame::Memory);
                let slot = Arc::clone(&self.memory_slot);
                Ok(HubSubscription {
                    rx,
                    cancel,
                    release_fn: Some(Box::new(move || slot.release())),
                })
            }
            CtlStreamKind::Proxies => {
                let cached = self.mirror.read().await.proxies.clone();
                if !cached.groups.is_empty() || !cached.nodes.is_empty() {
                    let _ = tx.try_send(CtlStreamFrame::Proxies(CtlStreamEvent::Data {
                        payload: cached,
                    }));
                }
                let session = self.current_session_token();
                let (bcast, start_tok) = self.proxies_slot.acquire(&session);
                if let Some(tok) = start_tok
                    && let Some(client) = self.active_client.read().await.clone()
                {
                    self.spawn_proxies_upstream(client, tok);
                }
                spawn_broadcast_forwarder(bcast, tx, cancel.clone(), CtlStreamFrame::Proxies);
                let slot = Arc::clone(&self.proxies_slot);
                Ok(HubSubscription {
                    rx,
                    cancel,
                    release_fn: Some(Box::new(move || slot.release())),
                })
            }
            CtlStreamKind::Tailnet => {
                if !caps.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet watch"));
                }
                if let Some(cached) = self.mirror.read().await.tailnet.clone() {
                    let _ = tx.try_send(CtlStreamFrame::Tailnet(CtlStreamEvent::Data {
                        payload: cached,
                    }));
                }
                let session = self.current_session_token();
                let (bcast, start_tok) = self.tailnet_slot.acquire(&session);
                if let Some(tok) = start_tok
                    && let Some(client) = self.active_client.read().await.clone()
                {
                    self.spawn_tailnet_upstream(client, tok);
                }
                spawn_broadcast_forwarder(bcast, tx, cancel.clone(), CtlStreamFrame::Tailnet);
                let slot = Arc::clone(&self.tailnet_slot);
                Ok(HubSubscription {
                    rx,
                    cancel,
                    release_fn: Some(Box::new(move || slot.release())),
                })
            }
            CtlStreamKind::Logs { level } => {
                let slot = {
                    let mut guard = match self.log_slots.lock() {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    Arc::clone(
                        guard
                            .entry(level)
                            .or_insert_with(|| Arc::new(OnDemandSlot::new())),
                    )
                };
                let session = self.current_session_token();
                let (bcast, start_tok) = slot.acquire(&session);
                if let Some(tok) = start_tok
                    && let Some(client) = self.active_client.read().await.clone()
                {
                    self.spawn_log_upstream(client, level, Arc::clone(&slot), tok);
                }
                spawn_broadcast_forwarder(bcast, tx, cancel.clone(), CtlStreamFrame::Logs);
                Ok(HubSubscription {
                    rx,
                    cancel,
                    release_fn: Some(Box::new(move || slot.release())),
                })
            }
        }
    }

    /// 确保传给 `config.apply(whole)` 的配置文件严格位于 `core.init` 的 `home`（即 `state_dir`）内：
    /// 若已持久化 Tailscale 覆写，始终合入 `mesh.tailscale` 并写入 `<state_dir>/runtime/active.yaml`
    /// （包含 `auth-key` 时收紧权限为 `0600`）；否则在源路径位于外部时原子同步至运行目录。
    async fn stage_config_into_state_dir(
        &self,
        source: &Path,
        provided_sha256: Option<String>,
    ) -> Result<(PathBuf, Option<String>), BackendError> {
        let source_buf = source.to_path_buf();
        let state_dir = self.paths.store.state_dir.clone();
        let tailnet_cfg = self.tailnet_store.snapshot();
        let overlay_active = tailnet_cfg.configured;
        let secret = tailnet_cfg.auth_key.clone();
        let overlay_json = overlay_active.then(|| tailnet_cfg.to_yaml_section_json());

        let (staged_path, overlaid) =
            tokio::task::spawn_blocking(move || -> std::io::Result<(PathBuf, bool)> {
                let meta = std::fs::symlink_metadata(&source_buf)?;
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!(
                            "refusing symlink or non-regular config source {}",
                            source_buf.display()
                        ),
                    ));
                }
                if !state_dir.exists() {
                    std::fs::create_dir_all(&state_dir)?;
                }
                let canon_source = std::fs::canonicalize(&source_buf)?;
                let canon_state = std::fs::canonicalize(&state_dir)?;

                if let Some(ts_json) = overlay_json {
                    let raw = std::fs::read_to_string(&canon_source)?;
                    let merged = apply_tailscale_overlay(&raw, &ts_json).map_err(|err| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            redact_secret(&err.to_string(), &secret),
                        )
                    })?;
                    let mode = if secret.is_empty() { 0o640 } else { 0o600 };
                    let staged = canon_state.join("runtime").join("active.yaml");
                    atomic_write_private_file(&staged, merged.as_bytes(), mode)?;
                    return Ok((staged, true));
                }

                if canon_source.starts_with(&canon_state) {
                    return Ok((canon_source, false));
                }
                let payload = std::fs::read(&canon_source)?;
                let staged = canon_state.join("runtime").join("active.yaml");
                atomic_write_private_file(&staged, &payload, 0o640)?;
                Ok((staged, false))
            })
            .await
            .map_err(|err| BackendError::Internal {
                message: format!("stage active config task panicked: {err}"),
            })?
            .map_err(|err| BackendError::Internal {
                message: format!("failed to stage active config into state_dir: {err}"),
            })?;

        let digest = if overlaid {
            compute_file_sha256_async(&staged_path).await.ok()
        } else {
            match provided_sha256 {
                Some(d) => Some(d),
                None => compute_file_sha256_async(&staged_path).await.ok(),
            }
        };
        Ok((staged_path, digest))
    }

    /// 将指定路径配置文件通过 `config.apply` 热生效至内核。
    pub async fn apply_active_config_path(
        &self,
        path: &Path,
        sha256: Option<String>,
    ) -> Result<(), BackendError> {
        let client = self.require_client().await?;
        let checks_sha = self.mirror.read().await.checks_profile_sha256;
        let tailnet_cfg = self.tailnet_store.snapshot();
        let (staged_path, digest) = self.stage_config_into_state_dir(path, sha256).await?;
        let whole = ipc::ApplyWholeSource {
            path: staged_path.to_string_lossy().to_string(),
            sha256: if checks_sha { digest.clone() } else { None },
            tailscale_inbound: tailnet_cfg.to_ipc_inbound(),
            ..ipc::ApplyWholeSource::default()
        };
        let res = run_config_apply(
            &client,
            &ipc::ConfigApplyParams {
                source: ipc::ApplySource::Whole(whole),
            },
            CONFIG_APPLY_TIMEOUT,
        )
        .await
        .map_err(|e| redact_backend_error(e, &tailnet_cfg.auth_key))?;
        self.mirror.write().await.last_applied_sha256 = res.digest.or(digest);
        self.probes.invalidate().await;
        Ok(())
    }

    /// 覆写配置原子落盘后尝试重建 `active.yaml` 并热重载内核；
    /// 若重建或重载失败，返回脱敏告警而不丢弃已落盘的 `overrides.yaml`。
    async fn reload_active_after_override_save(
        &self,
        auth_entries: Option<&[String]>,
    ) -> (bool, Option<String>) {
        let active_id = match self.profile_store.list_profiles().await {
            Ok(profiles) => profiles.into_iter().find(|p| p.active).map(|p| p.id),
            Err(err) => {
                let msg = cordtui_domain::redact_auth_secrets(&err.to_string(), auth_entries);
                warn!(error = %msg, "overrides saved, but listing profiles failed");
                return (false, Some(format!("failed to list profiles: {msg}")));
            }
        };

        let Some(active_id) = active_id else {
            return (
                false,
                Some("no active profile; saved to overrides.yaml for next activation".into()),
            );
        };

        let path = match self.profile_store.build_active_config(&active_id).await {
            Ok((cordtui_domain::ConfigReloadSource::Path(path), _)) => path,
            Ok(_) => {
                return (
                    false,
                    Some("active profile did not produce a file path".into()),
                );
            }
            Err(err) => {
                let msg = cordtui_domain::redact_auth_secrets(&err.to_string(), auth_entries);
                warn!(error = %msg, "overrides saved, but rebuilding active.yaml failed");
                return (false, Some(format!("rebuild active.yaml failed: {msg}")));
            }
        };

        if self.mirror.read().await.engine_state == "stopped" {
            return (
                false,
                Some("engine is stopped; saved to overrides.yaml and active.yaml".into()),
            );
        }

        match self.apply_active_config_path(&path, None).await {
            Ok(()) => (true, None),
            Err(err) => {
                let msg = cordtui_domain::redact_auth_secrets(&err.to_string(), auth_entries);
                warn!(error = %msg, "overrides saved, but live reload failed");
                (false, Some(format!("live reload failed: {msg}")))
            }
        }
    }

    /// 处理全部控制面 unary 请求并映射为 `CtlResponse`。
    pub async fn handle_request(&self, request: CtlRequest) -> CtlResponse {
        match self.dispatch_request(request).await {
            Ok(resp) => resp,
            Err(err) => CtlResponse::Error(err.into()),
        }
    }

    async fn probe_route(&self, client: &IpcClient) -> Result<(u16, Option<String>), BackendError> {
        let (port, mode) = {
            let mirror = self.mirror.read().await;
            (mirror.general.mixed_port, mirror.general.mode)
        };
        // 指定任意策略组都会绕过规则匹配。仅在没有本地入口时使用原生指定出站探针。
        if port != 0 {
            return Ok((port, None));
        }
        let rules = if mode == cordtui_domain::TunnelMode::Rule {
            rules_from_ipc(&client.rule_list().await.map_err(ipc_error_to_backend)?)
        } else {
            Vec::new()
        };
        let name = mode
            .default_target(&rules)
            .ok_or(BackendError::Unsupported("no mixed-port or default route"))?;
        Ok((0, Some(name.to_owned())))
    }

    async fn dispatch_request(&self, request: CtlRequest) -> Result<CtlResponse, BackendError> {
        match request {
            CtlRequest::GetCapabilities => Ok(CtlResponse::Capabilities(
                self.mirror.read().await.capabilities,
            )),
            CtlRequest::Version => {
                let v = self.mirror.read().await.version.clone();
                if !v.version.is_empty() {
                    return Ok(CtlResponse::Version(v));
                }
                let client = self.require_client().await?;
                let cap = client
                    .core_capabilities()
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Version(CoreVersion {
                    version: cap.version,
                    meta: true,
                }))
            }
            CtlRequest::RuntimeInfo => {
                let has_active_profile = match self.profile_store.list_profiles().await {
                    Ok(entries) => entries.iter().any(|e| e.active),
                    Err(_) => self.paths.store.active_config_path.is_file(),
                };
                let m = self.mirror.read().await;
                Ok(CtlResponse::RuntimeInfo(CoreRuntimeInfo {
                    engine_state: m.engine_state.clone(),
                    started_at_unix: m.started_at_unix,
                    faults: m.faults.clone(),
                    config_seq: m.config_seq,
                    backend_mode: "daemon".to_string(),
                    capabilities: m.capabilities,
                    has_active_profile,
                }))
            }
            CtlRequest::GetDaemonSettings => Ok(CtlResponse::DaemonSettings(self.settings.get())),
            CtlRequest::SetDaemonSettings { settings } => {
                self.settings
                    .set(settings)
                    .await
                    .map_err(|err| BackendError::Internal {
                        message: format!("failed to persist cordd settings: {err}"),
                    })?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::CoreMemoryDetail => {
                let client = self.require_client().await?;
                let stats = client
                    .core_stats(&ipc::CoreStatsParams {
                        view: Some(ipc::StatsView::Detail),
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::CoreMemoryDetail(Box::new(
                    core_stats_to_memory_detail(&stats),
                )))
            }
            CtlRequest::ReleaseCoreMemory => {
                let client = self.require_client().await?;
                client
                    .core_release_memory()
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::BackupExport { request } => {
                let report = self
                    .profile_store
                    .export_backup(self.settings.path(), &request)
                    .await?;
                Ok(CtlResponse::BackupExported(report))
            }
            CtlRequest::BackupInspect { path } => {
                let report = self.profile_store.inspect_backup(&path).await?;
                Ok(CtlResponse::BackupInspected(report))
            }
            CtlRequest::BackupRestore { request } => {
                let _guard = self.override_write.lock().await;
                let mut outcome = self
                    .profile_store
                    .restore_backup(self.settings.path(), &request)
                    .await?;

                let dir = self.paths.store.config_dir.clone();
                match tokio::task::spawn_blocking(move || {
                    cordtui_profile_store::read_config_overrides_file(&dir)
                })
                .await
                {
                    Ok(Ok(cfg)) => {
                        *self.preferences.write().unwrap_or_else(|e| e.into_inner()) = cfg.general
                    }
                    _ => outcome
                        .report
                        .warnings
                        .push("Cannot refresh general settings after restore".into()),
                }
                if outcome.needs_settings_sync {
                    if let Err(err) = self.settings.sync_from_disk().await {
                        outcome
                            .report
                            .warnings
                            .push(format!("failed to sync restored daemon settings: {err}"));
                    }
                }

                if let Some(active_id) = outcome.reload_profile_id {
                    if self.active_client.read().await.is_some() {
                        match self.profile_store.build_active_config(&active_id).await {
                            Ok((ConfigReloadSource::Path(path), _)) => {
                                match self.apply_active_config_path(&path, None).await {
                                    Ok(()) => outcome.report.reloaded = true,
                                    Err(err) => outcome
                                        .report
                                        .warnings
                                        .push(format!("live reload after restore failed: {err}")),
                                }
                            }
                            Ok((ConfigReloadSource::Payload(payload), _)) => {
                                let target = self
                                    .paths
                                    .store
                                    .state_dir
                                    .join("runtime")
                                    .join("transient-reload.yaml");
                                let bytes = payload.into_bytes();
                                let target_clone = target.clone();
                                let write_res = tokio::task::spawn_blocking(move || {
                                    atomic_write_private_file(&target_clone, &bytes, 0o600)
                                })
                                .await;
                                match write_res {
                                    Ok(Ok(())) => {
                                        match self.apply_active_config_path(&target, None).await {
                                            Ok(()) => outcome.report.reloaded = true,
                                            Err(err) => outcome.report.warnings.push(format!(
                                                "live reload after restore failed: {err}"
                                            )),
                                        }
                                    }
                                    Ok(Err(err)) => outcome
                                        .report
                                        .warnings
                                        .push(format!("failed to stage restored payload: {err}")),
                                    Err(err) => outcome.report.warnings.push(format!(
                                        "stage restored payload task panicked: {err}"
                                    )),
                                }
                            }
                            Err(err) => outcome.report.warnings.push(format!(
                                "failed to rebuild active profile '{active_id}': {err}"
                            )),
                        }
                    } else {
                        outcome.report.warnings.push(
                            "core is currently offline; restored config will apply on next start"
                                .into(),
                        );
                    }
                }

                Ok(CtlResponse::BackupRestored(outcome.report))
            }
            CtlRequest::General => {
                let client = self.require_client().await?;
                let state = client
                    .config_general()
                    .await
                    .map_err(ipc_error_to_backend)?;
                let cfg = general_from_ipc(&state);
                let mut m = self.mirror.write().await;
                m.config_seq = m.config_seq.max(state.seq);
                m.general = cfg.clone();
                Ok(CtlResponse::General(cfg))
            }
            CtlRequest::PatchGeneral { patch } => {
                let client = self.require_client().await?;
                let current_tun_enable = self.mirror.read().await.general.tun.enable;
                let seq = client
                    .config_patch(&patch_to_ipc(&patch, current_tun_enable))
                    .await
                    .map_err(ipc_error_to_backend)?;
                {
                    let mut m = self.mirror.write().await;
                    m.config_seq = m.config_seq.max(seq.seq);
                    m.general.apply_patch(&patch);
                }
                self.probes.invalidate().await;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::ReloadConfig { source } => {
                match source {
                    ConfigReloadSource::Path(path) => {
                        self.apply_active_config_path(&path, None).await?;
                    }
                    ConfigReloadSource::Payload(payload) => {
                        // 原生 `config.apply` 要求文件位于内核可读路径，先以 0600 防 symlink 原子写到 `<state_dir>/runtime/` 再 apply。
                        let target = self
                            .paths
                            .store
                            .state_dir
                            .join("runtime")
                            .join("transient-reload.yaml");
                        let payload_bytes = payload.into_bytes();
                        let target_clone = target.clone();
                        tokio::task::spawn_blocking(move || {
                            atomic_write_private_file(&target_clone, &payload_bytes, 0o600)
                        })
                        .await
                        .map_err(|err| BackendError::Internal {
                            message: format!("write reload payload task panicked: {err}"),
                        })?
                        .map_err(|err| BackendError::Internal {
                            message: format!("failed to write reload payload: {err}"),
                        })?;
                        self.apply_active_config_path(&target, None).await?;
                    }
                }
                Ok(CtlResponse::Ack)
            }
            CtlRequest::StartEngine => {
                let client = self.require_client().await?;
                client
                    .engine_start_with(&ipc::EngineStartParams::default())
                    .await
                    .map_err(ipc_error_to_backend)?;
                let now = unix_now_secs();
                {
                    let mut m = self.mirror.write().await;
                    m.engine_state = "running".to_string();
                    m.started_at_unix = Some(now);
                }
                self.probes.invalidate().await;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::StopEngine => {
                let client = self.require_client().await?;
                client.engine_stop().await.map_err(ipc_error_to_backend)?;
                {
                    let mut m = self.mirror.write().await;
                    m.engine_state = "stopped".to_string();
                    m.started_at_unix = None;
                }
                self.probes.invalidate().await;
                Ok(CtlResponse::Ack)
            }

            // 策略组与延迟测速
            CtlRequest::Proxies => {
                let client = self.require_client().await?;
                let catalog = fetch_proxy_catalog(&client).await?;
                self.mirror.write().await.proxies = catalog.clone();
                Ok(CtlResponse::Proxies(catalog))
            }
            CtlRequest::SelectProxy { group, proxy } => {
                let client = self.require_client().await?;
                let res = client
                    .proxy_select(&ipc::ProxySelectParams {
                        group: group.clone(),
                        proxy: proxy.clone(),
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                {
                    let mut m = self.mirror.write().await;
                    m.config_seq = m.config_seq.max(res.seq);
                    if let Some(g) = m.proxies.groups.iter_mut().find(|g| g.name == group) {
                        if proxy.is_empty() {
                            g.fixed = None;
                        } else {
                            g.now = Some(proxy.clone());
                            g.fixed = Some(proxy);
                        }
                    }
                }
                if self.preferences().close_connections == Some(true) {
                    client
                        .connection_close(&ipc::ConnectionCloseParams {
                            ids: None,
                            all: true,
                        })
                        .await
                        .map_err(ipc_error_to_backend)?;
                }
                self.probes.invalidate().await;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::UnfixProxy { group } => {
                let client = self.require_client().await?;
                // 上游约定：`proxy.select` 传入空字符串 `proxy: ""` 清除固定节点。
                let res = client
                    .proxy_select(&ipc::ProxySelectParams {
                        group: group.clone(),
                        proxy: String::new(),
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                {
                    let mut m = self.mirror.write().await;
                    m.config_seq = m.config_seq.max(res.seq);
                    if let Some(g) = m.proxies.groups.iter_mut().find(|g| g.name == group) {
                        g.fixed = None;
                    }
                }
                self.probes.invalidate().await;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::TestProxyDelay {
                proxy,
                url,
                timeout_ms,
            } => {
                let (url, timeout_ms) = self.delay_options(url, timeout_ms);
                let client = self.require_client().await?;
                let res = client
                    .delay_test(&ipc::DelayTestParams {
                        proxy,
                        url: (!url.is_empty()).then_some(url),
                        timeout: Some(timeout_ms),
                        expected: None,
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                if res.value <= 0 {
                    return Err(BackendError::Timeout {
                        timeout_ms: u64::from(timeout_ms),
                    });
                }
                Ok(CtlResponse::ProxyDelay {
                    delay_ms: u32::try_from(res.value).unwrap_or(u32::MAX),
                })
            }
            CtlRequest::TestGroupDelay {
                group,
                url,
                timeout_ms,
            } => {
                let (url, timeout_ms) = self.delay_options(url, timeout_ms);
                let client = self.require_client().await?;
                let catalog = fetch_proxy_catalog(&client).await?;
                let members = catalog
                    .group(&group)
                    .map(|g| g.members.clone())
                    .ok_or_else(|| BackendError::Rejected {
                        status: None,
                        code: Some("not_found".to_string()),
                        message: format!("proxy group not found: {group}"),
                    })?;

                let mut delays = HashMap::new();
                if members.is_empty() {
                    return Ok(CtlResponse::GroupDelays { delays });
                }

                let mut stream = client
                    .delay_run(&ipc::DelayRunParams {
                        proxies: members,
                        url: (!url.is_empty()).then_some(url),
                        timeout: Some(timeout_ms),
                        concurrency: Some(16),
                        expected: None,
                        watch: ipc::WatchOptions::default(),
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;

                while let Some(item) = stream.next().await.map_err(ipc_error_to_backend)? {
                    match item {
                        IpcStreamItem::Batch { events, .. } => {
                            for ev in events {
                                match ev {
                                    ipc::DelayRunEvent::Result { name, value, .. } => {
                                        if value > 0 {
                                            delays.insert(
                                                name,
                                                u32::try_from(value).unwrap_or(u32::MAX),
                                            );
                                        }
                                    }
                                    ipc::DelayRunEvent::Done => {
                                        return Ok(CtlResponse::GroupDelays { delays });
                                    }
                                    ipc::DelayRunEvent::Unknown => {}
                                }
                            }
                        }
                        IpcStreamItem::Resync { .. } => break,
                    }
                }
                Ok(CtlResponse::GroupDelays { delays })
            }

            // 连接、规则、资源与 DNS
            CtlRequest::ConnectionsSnapshot => Ok(CtlResponse::Connections(
                self.connections
                    .read()
                    .await
                    .client_snapshot(RECENT_CONNECTION_LIMIT),
            )),
            CtlRequest::CloseConnection { id } => {
                let client = self.require_client().await?;
                let numeric_id = id.parse::<u64>().map_err(|_| BackendError::Rejected {
                    status: None,
                    code: Some("invalid_params".to_string()),
                    message: format!("invalid connection id: {id}"),
                })?;
                client
                    .connection_close(&ipc::ConnectionCloseParams {
                        ids: Some(vec![numeric_id]),
                        all: false,
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::CloseAllConnections => {
                let client = self.require_client().await?;
                client
                    .connection_close(&ipc::ConnectionCloseParams {
                        ids: None,
                        all: true,
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::Rules => {
                let client = self.require_client().await?;
                let list = client.rule_list().await.map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Rules(rules_from_ipc(&list)))
            }
            CtlRequest::SetRulesDisabled { .. } => {
                // 上游原生 IPC 协议不提供 `rule.disable`，返回明确不支持能力标签。
                Err(BackendError::Unsupported("rule disable"))
            }
            CtlRequest::Providers => {
                let client = self.require_client().await?;
                let list = client.provider_list().await.map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Providers(providers_from_ipc(&list)))
            }
            CtlRequest::UpdateProxyProvider { name } | CtlRequest::UpdateRuleProvider { name } => {
                let client = self.require_client().await?;
                client
                    .provider_update(name)
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::PreviewRuleProvider { name } => {
                let client = self.require_client().await?;
                let list = client.provider_list().await.map_err(ipc_error_to_backend)?;
                let provider = list
                    .providers
                    .into_iter()
                    .find(|p| p.kind == ipc::ProviderKind::Rule && p.name == name)
                    .ok_or_else(|| BackendError::Rejected {
                        status: Some(404),
                        code: Some("not_found".into()),
                        message: format!("rule provider '{name}' not found"),
                    })?;
                let is_mrs = provider
                    .format
                    .as_deref()
                    .is_some_and(|f| f.eq_ignore_ascii_case("mrs"))
                    || provider.path.to_ascii_lowercase().ends_with(".mrs");
                let raw_text = if is_mrs {
                    let dumped = client
                        .rule_set_dump(&ipc::RuleSetDumpParams {
                            profile: ipc::ProfileRef {
                                path: provider.path.clone(),
                            },
                            output: ipc::RuleSetOutput::Inline { inline: true },
                        })
                        .await
                        .map_err(ipc_error_to_backend)?;
                    dumped.text.unwrap_or_default()
                } else {
                    read_provider_text_inside_state_dir(
                        &self.paths.store.state_dir,
                        &provider.path,
                    )?
                };
                let (preview_text, total_lines, truncated) = truncate_rule_preview(&raw_text);
                Ok(CtlResponse::RuleSetPreview(RuleSetPreview {
                    provider_name: provider.name,
                    format: provider.format,
                    path: provider.path,
                    text: preview_text,
                    truncated,
                    total_lines,
                }))
            }
            CtlRequest::HealthcheckProxyProvider { name } => {
                let client = self.require_client().await?;
                client
                    .provider_health_check(name)
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::GeoStatus => Ok(CtlResponse::GeoStatus(self.geo_status_snapshot()?)),
            CtlRequest::UpdateGeoItem { kind } => {
                let client = self.require_client().await?;
                let geo_type = kind.as_ipc_type();
                match tokio::time::timeout(GEO_UPDATE_ITEM_TIMEOUT, client.geo_update(geo_type))
                    .await
                {
                    Ok(Ok(())) => Ok(CtlResponse::Ack),
                    Ok(Err(err)) => Err(ipc_error_to_backend(err)),
                    Err(_) => Err(BackendError::Timeout {
                        timeout_ms: duration_timeout_ms(GEO_UPDATE_ITEM_TIMEOUT),
                    }),
                }
            }
            CtlRequest::SetGeoUrlOverride { kind, url } => {
                let _guard = self.override_write.lock().await;
                let overrides_path = self.paths.store.overrides_path();
                let anchor_root = self.paths.store.config_dir.clone();
                let url_for_store = url.clone();
                let updated_map = tokio::task::spawn_blocking(move || {
                    cordtui_profile_store::write_geox_url_override_file(
                        &anchor_root,
                        &overrides_path,
                        kind,
                        url_for_store.as_deref(),
                    )
                })
                .await
                .map_err(|err| BackendError::Internal {
                    message: format!("geo url override task join error: {err}"),
                })?
                .map_err(|err| BackendError::Rejected {
                    status: Some(400),
                    code: Some("invalid_geo_url".into()),
                    message: err.to_string(),
                })?;

                // 上游忽略空链接，清除覆写时必须从当前订阅重建配置。
                if url.as_deref().is_none_or(|u| u.trim().is_empty()) {
                    self.reload_active_after_override_save(None).await;
                } else if let Ok(client) = self.require_client().await {
                    let patch = ipc::ConfigPatchParams {
                        geox_url: Some(
                            updated_map
                                .into_iter()
                                .map(|(k, v)| (k.override_key().to_owned(), v))
                                .collect(),
                        ),
                        ..Default::default()
                    };
                    client
                        .config_patch(&patch)
                        .await
                        .map_err(ipc_error_to_backend)?;
                }
                Ok(CtlResponse::GeoStatus(self.geo_status_snapshot()?))
            }
            CtlRequest::UpdateGeo => {
                let client = self.require_client().await?;
                let started = tokio::time::Instant::now();
                let mut succeeded = 0usize;
                let mut last_err: Option<BackendError> = None;
                for geo_type in ["MMDB", "ASN", "GEOSITE"] {
                    let elapsed = started.elapsed();
                    let Some(remaining) = GEO_UPDATE_TOTAL_TIMEOUT.checked_sub(elapsed) else {
                        let timeout_ms = duration_timeout_ms(GEO_UPDATE_TOTAL_TIMEOUT);
                        warn!(
                            geo_type,
                            timeout_ms, "geo.update total budget exhausted before item started"
                        );
                        last_err = Some(BackendError::Timeout { timeout_ms });
                        break;
                    };
                    if remaining.is_zero() {
                        let timeout_ms = duration_timeout_ms(GEO_UPDATE_TOTAL_TIMEOUT);
                        warn!(
                            geo_type,
                            timeout_ms, "geo.update total budget exhausted before item started"
                        );
                        last_err = Some(BackendError::Timeout { timeout_ms });
                        break;
                    }
                    let budget = remaining.min(GEO_UPDATE_ITEM_TIMEOUT);
                    match tokio::time::timeout(budget, client.geo_update(geo_type)).await {
                        Ok(Ok(())) => succeeded += 1,
                        Ok(Err(err)) => {
                            debug!(geo_type, error = %err, "geo.update item skipped or failed");
                            last_err = Some(ipc_error_to_backend(err));
                        }
                        Err(_) => {
                            let timeout_ms = duration_timeout_ms(budget);
                            warn!(geo_type, timeout_ms, "geo.update item timed out");
                            last_err = Some(BackendError::Timeout { timeout_ms });
                        }
                    }
                }
                if succeeded == 0
                    && let Some(err) = last_err
                {
                    return Err(err);
                }
                Ok(CtlResponse::Ack)
            }
            CtlRequest::DnsQuery { name, record_type } => {
                let client = self.require_client().await?;
                let res = client
                    .dns_query(&ipc::DnsQueryParams {
                        name,
                        qtype: (!record_type.is_empty()).then_some(record_type),
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::DnsQuery(dns_query_result_from_ipc(&res)))
            }
            CtlRequest::FlushDnsCache => {
                let client = self.require_client().await?;
                client
                    .dns_clear_cache()
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::FlushFakeipCache => {
                let client = self.require_client().await?;
                client
                    .dns_flush_fake_ip()
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }

            // 探针与扩展能力
            CtlRequest::ProbeExitIp | CtlRequest::RefreshExitIp => {
                if matches!(request, CtlRequest::RefreshExitIp) {
                    self.probes.invalidate().await;
                }
                let client = self.require_client().await?;
                let (mixed_port, proxy_name) = self.probe_route(&client).await?;
                let info = self
                    .probes
                    .probe_exit_ip(Some(&client), proxy_name.as_deref(), mixed_port)
                    .await?;
                Ok(CtlResponse::ExitIp(info))
            }
            CtlRequest::ProbeServiceDelay { target, timeout_ms } => {
                let client = self.require_client().await?;
                let (mixed_port, proxy_name) = self.probe_route(&client).await?;
                let res = self
                    .probes
                    .probe_service_delay(
                        Some(&client),
                        proxy_name.as_deref(),
                        mixed_port,
                        &target,
                        timeout_ms,
                    )
                    .await;
                Ok(CtlResponse::ServiceProbe(res))
            }
            CtlRequest::LocalIntranetIp => Ok(CtlResponse::IntranetIp {
                ip: tokio::task::spawn_blocking(detect_local_intranet_ip)
                    .await
                    .unwrap_or_default(),
            }),
            CtlRequest::CaptureOverview => {
                let (mitm_enabled, http_conn, failed_conn, closed_conn) = {
                    let m = self.mirror.read().await;
                    let c = self.connections.read().await;
                    (
                        m.capabilities.supports_mitm && m.mitm_capture_enabled,
                        c.host_connections,
                        c.failed_requests,
                        c.closed_count.max(self.ledger.closed_connections()),
                    )
                };
                Ok(CtlResponse::CaptureOverview(CaptureOverview {
                    http_requests: http_conn,
                    failed_requests: failed_conn,
                    total_closed_connections: closed_conn,
                    mitm_enabled,
                }))
            }
            CtlRequest::RecentDnsQueries { limit } => {
                let ring = self.recent_dns.read().await;
                let items: Vec<DnsQueryRecord> = ring.iter().take(limit).cloned().collect();
                Ok(CtlResponse::RecentDnsQueries(items))
            }
            CtlRequest::TrafficReport {
                range,
                period_offset,
                bucket_index,
            } => Ok(CtlResponse::TrafficReport(self.ledger.report_for_bucket(
                range,
                period_offset,
                bucket_index,
            ))),
            CtlRequest::TrafficItemDetail {
                dimension,
                name,
                range,
                period_offset,
                bucket_index,
            } => Ok(CtlResponse::TrafficItemDetail(self.ledger.detail_report(
                dimension,
                &name,
                range,
                period_offset,
                bucket_index,
            ))),
            CtlRequest::TailnetStatus => {
                if !self.mirror.read().await.capabilities.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet"));
                }
                let secret = self.tailnet_store.snapshot().auth_key;
                let client = self.require_client().await?;
                let raw = client
                    .mesh_status(&ipc::MeshParams {
                        network: ipc::MeshNetwork::Tailscale,
                    })
                    .await
                    .map_err(|e| redact_backend_error(ipc_error_to_backend(e), &secret))?;
                let status = mesh_status_to_tailnet(&raw);
                self.mirror.write().await.tailnet = Some(status.clone());
                Ok(CtlResponse::TailnetStatus(status))
            }
            CtlRequest::SetTailnetExitNode { node } => {
                if !self.mirror.read().await.capabilities.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet exit node"));
                }
                let target = node.unwrap_or_default();
                let client = self.require_client().await?;
                let secret = self.tailnet_store.snapshot().auth_key;
                match client
                    .mesh_set_exit_node(&ipc::MeshExitNodeParams {
                        network: ipc::MeshNetwork::Tailscale,
                        exit_node: target.clone(),
                    })
                    .await
                {
                    Ok(()) => Ok(CtlResponse::Ack),
                    // 宿主托管模式下上游 `mesh.setExitNode` 返回 unsupported(exit_node_live)，
                    // 需通过更新 `mesh.tailscale.exit-node` 并重应用配置生效。
                    Err(IpcError::Rpc(rpc))
                        if matches!(
                            &rpc.data,
                            Some(RpcErrorData::Unsupported { capability, .. })
                                if capability.as_deref() == Some("exit_node_live")
                        ) =>
                    {
                        let prev = self.tailnet_store.snapshot();
                        let mut next = prev.clone();
                        next.configured = true;
                        next.exit_node = target;
                        self.tailnet_store.save(next.clone()).await.map_err(|err| {
                            BackendError::Internal {
                                message: format!("failed to persist tailnet exit node: {err}"),
                            }
                        })?;
                        if let Ok((active_path, digest)) =
                            self.profile_store.active_config_with_sha256().await
                            && let Err(err) = self
                                .apply_active_config_path(&active_path, Some(digest))
                                .await
                        {
                            let _ = self.tailnet_store.save(prev).await;
                            return Err(redact_backend_error(err, &next.auth_key));
                        }
                        Ok(CtlResponse::Ack)
                    }
                    Err(err) => Err(redact_backend_error(ipc_error_to_backend(err), &secret)),
                }
            }
            CtlRequest::TailnetConfig => {
                if !self.mirror.read().await.capabilities.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet config"));
                }
                Ok(CtlResponse::TailnetConfig(
                    self.tailnet_store.public_config(),
                ))
            }
            CtlRequest::UpdateTailnetConfig { update } => {
                if !self.mirror.read().await.capabilities.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet config"));
                }
                let prev = self.tailnet_store.snapshot();
                let mut next = prev.clone();
                next.apply_update(update)?;
                let active_secret = if next.auth_key.is_empty() {
                    prev.auth_key.clone()
                } else {
                    next.auth_key.clone()
                };
                self.tailnet_store.save(next.clone()).await.map_err(|err| {
                    BackendError::Internal {
                        message: redact_secret(
                            &format!("failed to persist tailnet config: {err}"),
                            &active_secret,
                        ),
                    }
                })?;

                // 若当前已存在激活配置且内核会话在线，立即重应用配置；失败则回滚持久化状态。
                if self.active_client.read().await.is_some()
                    && let Ok((active_path, digest)) =
                        self.profile_store.active_config_with_sha256().await
                    && let Err(err) = self
                        .apply_active_config_path(&active_path, Some(digest))
                        .await
                {
                    let _ = self.tailnet_store.save(prev).await;
                    return Err(redact_backend_error(err, &active_secret));
                }

                Ok(CtlResponse::TailnetConfig(next.to_public()))
            }
            CtlRequest::TailnetLogin => {
                if !self.mirror.read().await.capabilities.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet login"));
                }
                let secret = self.tailnet_store.snapshot().auth_key;
                let client = self.require_client().await?;
                client
                    .mesh_login(&ipc::MeshParams {
                        network: ipc::MeshNetwork::Tailscale,
                    })
                    .await
                    .map_err(|e| redact_backend_error(ipc_error_to_backend(e), &secret))?;
                if let Ok(raw) = client
                    .mesh_status(&ipc::MeshParams {
                        network: ipc::MeshNetwork::Tailscale,
                    })
                    .await
                {
                    let status = mesh_status_to_tailnet(&raw);
                    self.mirror.write().await.tailnet = Some(status);
                }
                Ok(CtlResponse::Ack)
            }
            CtlRequest::TailnetLogout => {
                if !self.mirror.read().await.capabilities.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet logout"));
                }
                let secret = self.tailnet_store.snapshot().auth_key;
                let client = self.require_client().await?;
                client
                    .mesh_logout(&ipc::MeshParams {
                        network: ipc::MeshNetwork::Tailscale,
                    })
                    .await
                    .map_err(|e| redact_backend_error(ipc_error_to_backend(e), &secret))?;
                if let Ok(raw) = client
                    .mesh_status(&ipc::MeshParams {
                        network: ipc::MeshNetwork::Tailscale,
                    })
                    .await
                {
                    let status = mesh_status_to_tailnet(&raw);
                    self.mirror.write().await.tailnet = Some(status);
                }
                Ok(CtlResponse::Ack)
            }
            CtlRequest::TailnetPing { addr, timeout_ms } => {
                if !self.mirror.read().await.capabilities.supports_tailnet {
                    return Err(BackendError::Unsupported("tailnet ping"));
                }
                let trimmed = addr.trim();
                if trimmed.parse::<std::net::IpAddr>().is_err() {
                    return Err(BackendError::Rejected {
                        status: None,
                        code: Some("invalid_params".to_owned()),
                        message: "peer address must be a valid IP address".to_owned(),
                    });
                }
                let clamped_timeout = if timeout_ms == 0 {
                    5_000
                } else {
                    timeout_ms.min(30_000)
                };
                let secret = self.tailnet_store.snapshot().auth_key;
                let client = self.require_client().await?;
                let res = client
                    .mesh_ping(&ipc::MeshPingParams {
                        network: ipc::MeshNetwork::Tailscale,
                        addr: trimmed.to_owned(),
                        timeout_ms: clamped_timeout,
                    })
                    .await
                    .map_err(|e| redact_backend_error(ipc_error_to_backend(e), &secret))?;
                Ok(CtlResponse::TailnetPing(mesh_ping_from_ipc(
                    trimmed.to_owned(),
                    &res,
                )))
            }
            CtlRequest::MitmStatus => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm"));
                }
                let client = self.require_client().await?;
                let cert = client
                    .mitm_certificate()
                    .await
                    .map_err(ipc_error_to_backend)?;
                let query = client
                    .mitm_query(&ipc::MitmQueryParams {
                        limit: Some(50),
                        ..ipc::MitmQueryParams::default()
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                self.mirror.write().await.mitm_capture_enabled = query.capturing;

                let recent_exchanges: Vec<_> =
                    query.exchanges.iter().map(mitm_summary_from_ipc).collect();
                let failed_exchanges = query
                    .exchanges
                    .iter()
                    .filter(|e| {
                        matches!(e.status_class, ipc::MitmStatus::Failed) || !e.error.is_empty()
                    })
                    .count() as u64;

                Ok(CtlResponse::MitmStatus(MitmStatus {
                    capture_enabled: query.capturing,
                    total_exchanges: query.held.max(query.matched),
                    failed_exchanges,
                    ca: mitm_cert_to_ca_info(&cert),
                    recent_exchanges,
                }))
            }
            CtlRequest::SetMitmCapture { enabled } => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm capture"));
                }
                let client = self.require_client().await?;
                // 基于镜像缓存的 Options 增量更新，避免覆盖此前保留的 skipCertVerify / testUrl 等选项。
                let mut next_options = self.mirror.read().await.options.clone();
                next_options.mitm_capture = enabled;
                let seq = client
                    .config_patch(&ipc::ConfigPatchParams {
                        options: Some(next_options.clone()),
                        ..ipc::ConfigPatchParams::default()
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                {
                    let mut m = self.mirror.write().await;
                    m.config_seq = m.config_seq.max(seq.seq);
                    m.options = next_options;
                    m.mitm_capture_enabled = enabled;
                }
                Ok(CtlResponse::Ack)
            }
            CtlRequest::MitmGenerateCa => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm ca generation"));
                }
                let client = self.require_client().await?;
                let cert = client
                    .mitm_generate_certificate()
                    .await
                    .map_err(ipc_error_to_backend)?;
                let ca = mitm_cert_to_ca_info(&cert).unwrap_or(MitmCaInfo {
                    installed: true,
                    ..MitmCaInfo::default()
                });
                Ok(CtlResponse::MitmCa(ca))
            }
            CtlRequest::MitmConfig => {
                let config_dir = self.paths.store.config_dir.clone();
                let cfg = tokio::task::spawn_blocking(move || {
                    cordtui_profile_store::read_mitm_override_file(&config_dir)
                })
                .await
                .map_err(|err| BackendError::Internal {
                    message: format!("read mitm config task panicked: {err}"),
                })?
                .map_err(BackendError::from)?;
                Ok(CtlResponse::MitmConfig(cfg))
            }
            CtlRequest::UpdateMitmConfig { config } => {
                let trusted_fp = {
                    let m = self.mirror.read().await;
                    m.options
                        .mitm_trusted_ca
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                };
                let config_dir = self.paths.store.config_dir.clone();
                let cfg_for_write = config.clone();
                let fp_for_write = trusted_fp.clone();
                tokio::task::spawn_blocking(move || {
                    cordtui_profile_store::write_mitm_override_file(
                        &config_dir,
                        &cfg_for_write,
                        fp_for_write.as_deref(),
                    )
                })
                .await
                .map_err(|err| BackendError::Internal {
                    message: format!("write mitm config task panicked: {err}"),
                })?
                .map_err(BackendError::from)?;

                // 若当前已有激活订阅，自动重建 active.yaml 并热重载使其立即生效。
                if let Ok(profiles) = self.profile_store.list_profiles().await
                    && let Some(active) = profiles.into_iter().find(|p| p.active)
                    && let Ok((cordtui_domain::ConfigReloadSource::Path(path), _)) =
                        self.profile_store.build_active_config(&active.id).await
                    && self.mirror.read().await.engine_state != "stopped"
                    && let Err(err) = self.apply_active_config_path(&path, None).await
                {
                    tracing::warn!(
                        error = %err,
                        "mitm config saved to overrides.yaml, but live reload failed"
                    );
                }
                Ok(CtlResponse::MitmConfig(config))
            }
            CtlRequest::MitmValidateHostnames { hostnames } => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm validate"));
                }
                let client = self.require_client().await?;
                let res = client
                    .mitm_validate(&ipc::MitmValidateParams {
                        config: serde_json::json!({ "hostname": hostnames }),
                    })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::MitmValidationIssues(
                    crate::mitm::validate_result_to_domain(&res),
                ))
            }
            CtlRequest::MitmTrustCheck => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm trust check"));
                }
                let client = self.require_client().await?;
                let cert = client
                    .mitm_certificate()
                    .await
                    .map_err(ipc_error_to_backend)?;
                let ca = mitm_cert_to_ca_info(&cert);
                let ca_clone = ca.clone();
                let check = tokio::task::spawn_blocking(move || {
                    crate::mitm::check_linux_ca_trust(ca_clone.as_ref())
                })
                .await
                .map_err(|err| BackendError::Internal {
                    message: format!("mitm trust check task panicked: {err}"),
                })?;
                // 若检测为已信任，同步回写 `options.mitmTrustedCa` 供内核放行固定指纹的 TLS 解密。
                if let (cordtui_domain::MitmTrustState::Trusted, Some(fp)) = (
                    check.state,
                    ca.as_ref().and_then(|c| c.fingerprint.as_deref()),
                ) {
                    let mut next_options = self.mirror.read().await.options.clone();
                    if next_options.mitm_trusted_ca.as_deref() != Some(fp) {
                        next_options.mitm_trusted_ca = Some(fp.to_owned());
                        if let Ok(seq) = client
                            .config_patch(&ipc::ConfigPatchParams {
                                options: Some(next_options.clone()),
                                ..ipc::ConfigPatchParams::default()
                            })
                            .await
                        {
                            let mut m = self.mirror.write().await;
                            m.config_seq = m.config_seq.max(seq.seq);
                            m.options = next_options;
                        }
                    }
                }
                Ok(CtlResponse::MitmTrustCheck(check))
            }
            CtlRequest::MitmExportCa { path } => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm export ca"));
                }
                let client = self.require_client().await?;
                let cert = client
                    .mitm_certificate()
                    .await
                    .map_err(ipc_error_to_backend)?;
                let pem = cert
                    .certificate
                    .map(|c| c.pem)
                    .filter(|p| !p.trim().is_empty())
                    .ok_or_else(|| BackendError::Rejected {
                        status: Some(400),
                        code: None,
                        message: "no MITM CA certificate generated".into(),
                    })?;
                let exported =
                    tokio::task::spawn_blocking(move || crate::mitm::export_ca_pem(&path, &pem))
                        .await
                        .map_err(|err| BackendError::Internal {
                            message: format!("mitm export ca task panicked: {err}"),
                        })??;
                Ok(CtlResponse::MitmExportedCa {
                    path: exported.to_string_lossy().to_string(),
                })
            }
            CtlRequest::MitmModules => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm modules"));
                }
                let client = self.require_client().await?;
                let list = client
                    .mitm_module_status()
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::MitmModules(
                    crate::mitm::module_status_from_ipc(&list),
                ))
            }
            CtlRequest::MitmFetchModule { name } => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm fetch module"));
                }
                let client = self.require_client().await?;
                client
                    .mitm_fetch_module(&ipc::MitmFetchModuleParams { name })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::MitmRunScript { name } => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm run script"));
                }
                let client = self.require_client().await?;
                let res = client
                    .mitm_run_script(&ipc::MitmScriptParams { name: name.clone() })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::MitmScriptOutput(
                    crate::mitm::script_result_from_ipc(&name, &res),
                ))
            }
            CtlRequest::MitmExchangeDetail { id } => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm exchange detail"));
                }
                let client = self.require_client().await?;
                let res = client
                    .mitm_exchange(&ipc::MitmExchangeParams { id })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::MitmExchangeDetail(res.result.as_ref().map(
                    |ex| Box::new(crate::mitm::exchange_detail_from_ipc(ex)),
                )))
            }
            CtlRequest::MitmExchangeBody { id, response } => {
                if !self.mirror.read().await.capabilities.supports_mitm {
                    return Err(BackendError::Unsupported("mitm exchange body"));
                }
                let client = self.require_client().await?;
                let res = client
                    .mitm_body(&ipc::MitmBodyParams { id, response })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::MitmExchangeBody(
                    res.result.as_ref().map(crate::mitm::body_preview_from_ipc),
                ))
            }

            // 核心配置覆写（General / Network / TUN / DNS / Sniffer / NTP + 原始 YAML）
            CtlRequest::GetConfigOverrides => {
                let config_dir = self.paths.store.config_dir.clone();
                let cfg = tokio::task::spawn_blocking(move || {
                    cordtui_profile_store::read_config_overrides_file(&config_dir)
                })
                .await
                .map_err(|err| BackendError::Internal {
                    message: format!("read config overrides task panicked: {err}"),
                })?
                .map_err(BackendError::from)?;
                Ok(CtlResponse::ConfigOverrides(Box::new(cfg)))
            }
            CtlRequest::SaveConfigOverrides { overrides } => {
                let _guard = self.override_write.lock().await;
                let conflicts = cordtui_domain::validate_port_conflicts(&overrides.general);
                if !conflicts.is_empty() {
                    return Err(BackendError::Rejected {
                        status: Some(400),
                        code: Some("port_conflict".into()),
                        message: conflicts.join("; "),
                    });
                }
                let config_dir = self.paths.store.config_dir.clone();
                let to_write = *overrides;
                let auth_entries = to_write.general.authentication.clone();
                let saved = tokio::task::spawn_blocking(move || {
                    cordtui_profile_store::write_config_overrides_file(&config_dir, &to_write)
                })
                .await
                .map_err(|err| BackendError::Internal {
                    message: format!("write config overrides task panicked: {err}"),
                })?
                .map_err(|err| {
                    let msg = cordtui_domain::redact_auth_secrets(
                        &err.to_string(),
                        auth_entries.as_deref(),
                    );
                    BackendError::Rejected {
                        status: Some(400),
                        code: Some("invalid_override".into()),
                        message: msg,
                    }
                })?;

                *self.preferences.write().unwrap_or_else(|e| e.into_inner()) =
                    saved.general.clone();
                let (reload_applied, reload_warning) = self
                    .reload_active_after_override_save(saved.general.authentication.as_deref())
                    .await;
                Ok(CtlResponse::ConfigOverrideSaved(Box::new(
                    cordtui_domain::ConfigOverrideSaveResult {
                        overrides: saved,
                        reload_applied,
                        reload_warning,
                    },
                )))
            }
            req @ (CtlRequest::SaveRawOverridesYaml { .. }
            | CtlRequest::ImportProviderYaml { .. }) => {
                let _guard = self.override_write.lock().await;
                let config_dir = self.paths.store.config_dir.clone();
                let saved = tokio::task::spawn_blocking(move || match req {
                    CtlRequest::ImportProviderYaml { raw_yaml } => {
                        cordtui_profile_store::import_provider_yaml(&config_dir, &raw_yaml)
                    }
                    CtlRequest::SaveRawOverridesYaml { raw_yaml } => {
                        cordtui_profile_store::write_raw_overrides_yaml_file(&config_dir, &raw_yaml)
                    }
                    _ => unreachable!("matched YAML requests only"),
                })
                .await
                .map_err(|err| BackendError::Internal {
                    message: format!("write raw overrides yaml task panicked: {err}"),
                })?
                .map_err(|err| BackendError::Rejected {
                    status: Some(400),
                    code: Some("invalid_yaml".into()),
                    message: err.to_string(),
                })?;

                *self.preferences.write().unwrap_or_else(|e| e.into_inner()) =
                    saved.general.clone();
                let (reload_applied, reload_warning) = self
                    .reload_active_after_override_save(saved.general.authentication.as_deref())
                    .await;
                Ok(CtlResponse::ConfigOverrideSaved(Box::new(
                    cordtui_domain::ConfigOverrideSaveResult {
                        overrides: saved,
                        reload_applied,
                        reload_warning,
                    },
                )))
            }

            // ProfileStore 远程串行代理
            CtlRequest::ProfileList => Ok(CtlResponse::Profiles(
                self.profile_store.list_profiles().await?,
            )),
            CtlRequest::ProfileImportUrl { name, url } => Ok(CtlResponse::Profile(
                self.profile_store.import_url(&name, &url).await?,
            )),
            CtlRequest::ProfileImportLocalFile { name, path } => Ok(CtlResponse::Profile(
                self.profile_store.import_local_file(&name, &path).await?,
            )),
            CtlRequest::ProfileUpdate { id } => Ok(CtlResponse::Profile(
                self.profile_store.update_profile(&id).await?,
            )),
            CtlRequest::ProfileDelete { id } => {
                self.profile_store.delete_profile(&id).await?;
                Ok(CtlResponse::Ack)
            }
            CtlRequest::ProfileValidate { id } => Ok(CtlResponse::ProfileValidation(
                self.profile_store.validate_profile(&id).await?,
            )),
            CtlRequest::ProfileBuildActiveConfig { id } => {
                // 保持纯构建落盘职责，由调用方随后的 `ReloadConfig` 统一执行一次 `config.apply`，避免双重热重载。
                let (source, report) = self.profile_store.build_active_config(&id).await?;
                Ok(CtlResponse::ActiveConfig { source, report })
            }
            CtlRequest::ProfileUpdateMeta { id, patch } => Ok(CtlResponse::Profile(
                self.profile_store.update_profile_meta(&id, patch).await?,
            )),
            CtlRequest::ProfileReorder { ordered_ids } => Ok(CtlResponse::Profiles(
                self.profile_store.reorder_profiles(&ordered_ids).await?,
            )),
            CtlRequest::ProfileExtension { id, content } => {
                let Some(mut raw) = content else {
                    return Ok(CtlResponse::ProfileText(
                        self.profile_store.profile_extension(&id, None).await?,
                    ));
                };
                if !raw.trim().is_empty() {
                    let (lines, _) = cordtui_profile_store::extension::link_inputs(&raw)?;
                    if !lines.is_empty() {
                        let decoded = self
                            .require_client()
                            .await?
                            .decode_links(&ipc::DecodeLinksParams { lines })
                            .await
                            .map_err(ipc_error_to_backend)?;
                        raw =
                            cordtui_profile_store::extension::expand_links(&raw, decoded.results)?;
                    }
                }
                let text = self.profile_store.profile_extension(&id, Some(raw)).await?;
                Ok(CtlResponse::ProfileText(text))
            }
            CtlRequest::ProfileLinks { id } => {
                let raw = self.profile_store.profile_extension(&id, None).await?;
                let (_, proxies) = cordtui_profile_store::extension::link_inputs(&raw)?;
                if proxies.is_empty() {
                    return Err(BackendError::Rejected {
                        status: Some(400),
                        code: None,
                        message: "no saved custom proxies".into(),
                    });
                }
                let result = self
                    .require_client()
                    .await?
                    .encode_links(&ipc::EncodeLinksParams { proxies })
                    .await
                    .map_err(ipc_error_to_backend)?;
                Ok(CtlResponse::ProfileText(result.links.join("\n")))
            }
            CtlRequest::ProfilePreview { id } => Ok(CtlResponse::ProfilePreview(
                self.profile_store.preview_profile(&id).await?,
            )),
            CtlRequest::ProfileExportYaml { id, path } => Ok(CtlResponse::ProfileExported(
                self.profile_store.export_profile_yaml(&id, &path).await?,
            )),

            // 流订阅/退订由连接层 `server.rs` 直接处理
            CtlRequest::Subscribe { .. } | CtlRequest::Unsubscribe { .. } => {
                Err(BackendError::Protocol {
                    message: "stream control requests must be handled by socket session"
                        .to_string(),
                })
            }
        }
    }
}

fn duration_timeout_ms(duration: Duration) -> u64 {
    duration.as_millis().min(u128::from(u64::MAX)) as u64
}

async fn run_with_timeout<T, F>(timeout_duration: Duration, fut: F) -> Result<T, BackendError>
where
    F: std::future::Future<Output = Result<T, IpcError>>,
{
    tokio::time::timeout(timeout_duration, fut)
        .await
        .map_err(|_| BackendError::Timeout {
            timeout_ms: duration_timeout_ms(timeout_duration),
        })?
        .map_err(ipc_error_to_backend)
}

async fn run_config_apply(
    client: &IpcClient,
    params: &ipc::ConfigApplyParams,
    timeout_duration: Duration,
) -> Result<ipc::ConfigApplyResult, BackendError> {
    let result = run_with_timeout(timeout_duration, client.config_apply(params)).await;
    if let Err(BackendError::Timeout { timeout_ms }) = &result {
        warn!(
            timeout_ms,
            "config.apply timed out (cold GeoIP/GeoSite download may be slow or blocked)"
        );
    }
    result
}

fn is_unrecoverable_stream_error(err: &IpcError) -> bool {
    matches!(
        err,
        IpcError::Closed
            | IpcError::Rpc(cordtui_concord_ipc::RpcError {
                data: Some(RpcErrorData::Unsupported { .. }),
                ..
            })
    )
}

async fn sleep_stream_backoff(cancel: &CancellationToken, attempt: u32) -> bool {
    let idx = usize::try_from(attempt.saturating_sub(1))
        .unwrap_or(STREAM_RETRY_BACKOFFS.len() - 1)
        .min(STREAM_RETRY_BACKOFFS.len() - 1);
    let delay = STREAM_RETRY_BACKOFFS[idx];
    tokio::select! {
        biased;
        () = cancel.cancelled() => false,
        () = tokio::time::sleep(delay) => true,
    }
}

async fn fetch_proxy_catalog(client: &IpcClient) -> Result<ProxyCatalog, BackendError> {
    let groups = client.proxy_groups().await.map_err(ipc_error_to_backend)?;
    let states = client
        .proxy_states(&ipc::ProxyStatesParams::default())
        .await
        .ok();
    Ok(catalog_from_ipc(&groups, states.as_ref()))
}

fn spawn_broadcast_forwarder<T, F>(
    mut bcast: broadcast::Receiver<CtlStreamEvent<T>>,
    tx: mpsc::Sender<CtlStreamFrame>,
    cancel: CancellationToken,
    wrap: F,
) where
    T: Clone + Send + 'static,
    F: Fn(CtlStreamEvent<T>) -> CtlStreamFrame + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let received = tokio::select! {
                biased;
                () = cancel.cancelled() => return,
                res = bcast.recv() => res,
            };
            let frame = match received {
                Ok(ev) => wrap(ev),
                Err(broadcast::error::RecvError::Lagged(_)) => wrap(CtlStreamEvent::ResyncRequired),
                Err(broadcast::error::RecvError::Closed) => {
                    let _ = tx
                        .send(wrap(CtlStreamEvent::Closed {
                            error: Some("daemon stream closed".to_string()),
                        }))
                        .await;
                    return;
                }
            };
            if tx.send(frame).await.is_err() {
                return;
            }
        }
    });
}

/// 只读读取 `<state_dir>` 内的文本规则集文件（拒绝目录穿越、符号链接与超大文件）。
fn read_provider_text_inside_state_dir(
    state_dir: &std::path::Path,
    provider_path: &str,
) -> Result<String, BackendError> {
    let raw_path = std::path::Path::new(provider_path);
    if raw_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(BackendError::Rejected {
            status: Some(400),
            code: Some("invalid_path".into()),
            message: "rule provider path must not contain '..'".into(),
        });
    }
    let resolved = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        state_dir.join(raw_path)
    };
    let meta = std::fs::symlink_metadata(&resolved).map_err(|err| BackendError::Internal {
        message: format!("failed to stat rule provider file: {err}"),
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(BackendError::Rejected {
            status: Some(403),
            code: Some("symlink_rejected".into()),
            message: "refusing symlink or non-regular rule provider file".into(),
        });
    }
    let canon_state = std::fs::canonicalize(state_dir).map_err(|err| BackendError::Internal {
        message: format!("failed to canonicalize state_dir: {err}"),
    })?;
    let canon_file = std::fs::canonicalize(&resolved).map_err(|err| BackendError::Internal {
        message: format!("failed to canonicalize rule provider file: {err}"),
    })?;
    if !canon_file.starts_with(&canon_state) {
        return Err(BackendError::Rejected {
            status: Some(403),
            code: Some("path_outside_state_dir".into()),
            message: "rule provider file is outside state_dir".into(),
        });
    }
    use std::io::Read;
    let mut file = std::fs::File::open(&canon_file).map_err(|err| BackendError::Internal {
        message: format!("failed to open rule provider file: {err}"),
    })?;
    // 最多读取 128KB，避免极大规则文件占用过多内存。
    const MAX_READ_BYTES: u64 = 128 * 1024;
    let mut buf = Vec::new();
    file.by_ref()
        .take(MAX_READ_BYTES)
        .read_to_end(&mut buf)
        .map_err(|err| BackendError::Internal {
            message: format!("failed to read rule provider file: {err}"),
        })?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 将规则集文本安全截断至最多 500 行 / 64KB，返回 `(preview, total_lines, truncated)`。
fn truncate_rule_preview(raw: &str) -> (String, usize, bool) {
    const MAX_LINES: usize = 500;
    const MAX_BYTES: usize = 64 * 1024;
    let total_lines = raw.lines().count();
    let mut out = String::new();
    let mut truncated = false;
    for (idx, line) in raw.lines().enumerate() {
        if idx >= MAX_LINES || out.len().saturating_add(line.len()).saturating_add(1) > MAX_BYTES {
            truncated = true;
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    (out, total_lines, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_connections_are_retained_once_without_double_counting() {
        let mut state = ActiveConnectionsState::default();
        let item = |id| ipc::ConnectionInfo {
            id,
            host: Some("example.com".into()),
            ..Default::default()
        };
        for id in 0..=RECENT_CONNECTION_LIMIT as u64 {
            state.apply_open_and_counters(
                vec![item(id)],
                vec![ipc::ConnectionCounter {
                    id,
                    upload: 2,
                    download: 7,
                }],
            );
            state.apply_closed(
                vec![ipc::ConnectionEnd {
                    id,
                    reason: ipc::ConnectionEndReason::Failed,
                    ..Default::default()
                }],
                vec![id],
            );
        }
        let count = RECENT_CONNECTION_LIMIT as u64 + 1;
        assert_eq!(state.failed_requests, count);
        assert_eq!(state.closed_count, count);
        let history = state.client_snapshot(RECENT_CONNECTION_LIMIT);
        assert!(history.connections.is_empty());
        assert_eq!(history.recent_closed.len(), RECENT_CONNECTION_LIMIT);
        assert_eq!(history.recent_closed[0].id, (count - 1).to_string());
        assert_eq!(history.recent_closed[0].download_bytes, 7);
        assert_eq!(history.download_total, 7 * count);
        assert_eq!(state.client_snapshot(1).recent_closed.len(), 1);
        assert!(state.to_snapshot().recent_closed.is_empty());
        let reset = ipc::ConnectionSnapshot {
            connections: vec![item(count)],
        };
        state.reset_from_snapshot(reset.clone());
        state.reset_from_snapshot(reset);
        assert_eq!(state.host_connections, count + 1);
    }

    #[tokio::test]
    async fn slow_rpc_timeout_helper_allows_slow_completion_and_bounds_hangs() {
        let ok = run_with_timeout(Duration::from_millis(200), async {
            tokio::time::sleep(Duration::from_millis(40)).await;
            Ok::<_, IpcError>(42u32)
        })
        .await
        .expect("should finish within timeout");
        assert_eq!(ok, 42);

        let err = run_with_timeout(Duration::from_millis(50), async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok::<_, IpcError>(42u32)
        })
        .await
        .expect_err("should time out when future exceeds budget");
        assert_eq!(err, BackendError::Timeout { timeout_ms: 50 });
    }

    #[test]
    fn slow_timeout_constants_leave_margin_under_client_budget() {
        assert!(CONFIG_APPLY_TIMEOUT >= Duration::from_secs(90));
        assert!(CONFIG_APPLY_TIMEOUT < Duration::from_secs(120));
        assert!(GEO_UPDATE_ITEM_TIMEOUT <= GEO_UPDATE_TOTAL_TIMEOUT);
        assert!(GEO_UPDATE_TOTAL_TIMEOUT < Duration::from_secs(120));
    }
}
