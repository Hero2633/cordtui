//! 纯内存测试替身。克隆后共享状态，可从测试端观察界面发出的调用。

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::backend::{BackendCapabilities, CoreBackend, StreamEvent, StreamSubscription};
use crate::backup::{
    BackupExportReport, BackupExportRequest, BackupInspectReport, BackupRestoreReport,
    BackupRestoreRequest, BackupScope, RestoreStrategy,
};
use crate::config_override::{ConfigOverrideSaveResult, ConfigOverrides, validate_port_conflicts};
use crate::error::BackendError;
use crate::model::*;
use crate::profile::{
    AgeKeyPatch, NodeBinding, NodeMatch, NodeSource, NodeSourcePage, NodeSyncEdit, NodeSyncResult,
    NodeSyncStats, NodeSyncView, ProfileEntry, ProfileExportResult, ProfilePatch, ProfilePreview,
    ProfileStore, ProfileValidationReport, ValidationWarning,
};
use crate::stats::{
    DnsQueryRecord, TrafficDetailReport, TrafficDimension, TrafficRange, TrafficStatsReport,
};
use crate::sysproxy::{SystemProxyController, SystemProxyStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockCall {
    Version,
    General,
    PatchGeneral(GeneralPatch),
    ReloadConfig(ConfigReloadSource),
    Proxies,
    SelectProxy(String, String),
    UnfixProxy(String),
    TestProxyDelay(String, String, u32),
    TestGroupDelay(String, String, u32),
    ConnectionsSnapshot,
    CloseConnection(String),
    CloseAllConnections,
    Rules,
    SetRulesDisabled(HashMap<usize, bool>),
    Providers,
    UpdateProxyProvider(String),
    HealthcheckProxyProvider(String),
    UpdateRuleProvider(String),
    PreviewRuleProvider(String),
    UpdateGeo,
    GeoStatus,
    UpdateGeoItem(GeoAssetKind),
    SetGeoUrlOverride(GeoAssetKind, Option<String>),
    DnsQuery(String, String),
    FlushDnsCache,
    FlushFakeipCache,
    SubscribeTraffic,
    SubscribeMemory,
    SubscribeConnections,
    SubscribeLogs(LogLevel),
    ProbeExitIp,
    ProbeServiceDelay(String, String, u32),
    LocalIntranetIp,
    RuntimeInfo,
    CaptureOverview,
    SubscribeDns,
    RecentDnsQueries(usize),
    SubscribeProxies,
    TrafficReport(TrafficRange, i32),
    TrafficReportBucket(TrafficRange, i32, Option<usize>),
    TrafficItemDetail(TrafficDimension, String, TrafficRange, i32, Option<usize>),
    TailnetStatus,
    SubscribeTailnet,
    SetTailnetExitNode(Option<String>),
    TailnetConfig,
    UpdateTailnetConfig(TailnetConfigUpdate),
    TailnetLogin,
    TailnetLogout,
    TailnetPing(String, u32),
    MitmStatus,
    SetMitmCapture(bool),
    MitmGenerateCa,
    MitmConfig,
    UpdateMitmConfig(MitmConfig),
    MitmValidateHostnames(Vec<String>),
    MitmTrustCheck,
    MitmExportCa(String),
    MitmModules,
    MitmFetchModule(Option<String>),
    MitmRunScript(String),
    MitmExchangeDetail(i64),
    MitmExchangeBody(i64, bool),
    StartEngine,
    StopEngine,
    DaemonSettings,
    SetDaemonSettings(DaemonSettings),
    CoreMemoryDetail,
    ReleaseCoreMemory,
    BackupExport(BackupExportRequest),
    BackupInspect(std::path::PathBuf),
    BackupRestore(BackupRestoreRequest),
    ConfigOverrides,
    SaveConfigOverrides(Box<ConfigOverrides>),
    SaveRawOverridesYaml(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MockSnapshot {
    pub version: CoreVersion,
    pub general: GeneralConfig,
    pub last_reload: Option<ConfigReloadSource>,
    pub proxies: ProxyCatalog,
    pub connections: ConnectionSnapshot,
    pub rules: Vec<RuleItem>,
    pub providers: ProviderCatalog,
    pub exit_ip: Option<ExitIpInfo>,
    pub intranet_ip: Option<String>,
    pub service_probes: HashMap<String, u32>,
    pub runtime_info: Option<CoreRuntimeInfo>,
    pub capture_overview: Option<CaptureOverview>,
    pub recent_dns: Vec<DnsQueryRecord>,
    pub traffic_report: Option<TrafficStatsReport>,
    pub traffic_detail_report: Option<TrafficDetailReport>,
    pub geo_status: Option<GeoStatus>,
    pub rule_set_previews: HashMap<String, RuleSetPreview>,
    pub tailnet: Option<TailnetStatus>,
    pub tailnet_config: TailnetConfig,
    pub tailnet_has_auth_key: bool,
    pub tailnet_ping_result: Option<TailnetPingResult>,
    pub mitm: Option<MitmStatus>,
    pub mitm_config: MitmConfig,
    pub mitm_trust: Option<MitmTrustCheck>,
    pub mitm_modules: Vec<MitmModuleStatus>,
    pub mitm_validation_issues: Vec<MitmValidationIssue>,
    pub daemon_settings: DaemonSettings,
    pub core_memory_detail: Option<CoreMemoryDetail>,
    pub backup_export_report: Option<BackupExportReport>,
    pub backup_inspect_report: Option<BackupInspectReport>,
    pub backup_restore_report: Option<BackupRestoreReport>,
    pub config_overrides: ConfigOverrides,
    pub config_override_reload_warning: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

fn missing(kind: &str) -> BackendError {
    BackendError::from_http_status(404, None, format!("unknown {kind}"))
}

#[derive(Clone)]
struct Listener<T> {
    tx: mpsc::Sender<StreamEvent<T>>,
    cancel: CancellationToken,
    min_level: Option<LogLevel>,
}

fn subscribe<T>(
    listeners: &mut Vec<Listener<T>>,
    min_level: Option<LogLevel>,
) -> StreamSubscription<T> {
    let (tx, rx) = mpsc::channel(64);
    let cancel = CancellationToken::new();
    prune(listeners);
    listeners.push(Listener {
        tx,
        cancel: cancel.clone(),
        min_level,
    });
    StreamSubscription::new(rx, cancel)
}

fn active<T>(listener: &Listener<T>) -> bool {
    !listener.cancel.is_cancelled() && !listener.tx.is_closed()
}

fn prune<T>(listeners: &mut Vec<Listener<T>>) -> usize {
    listeners.retain(active);
    listeners.len()
}

fn recipients<T: Clone>(
    listeners: &mut Vec<Listener<T>>,
    event: &StreamEvent<T>,
) -> Vec<Listener<T>> {
    // 终止帧移交发送端所有权，发送完成后通道自然断开。
    if matches!(event, StreamEvent::Closed { .. }) {
        return listeners.drain(..).filter(active).collect();
    }
    prune(listeners);
    listeners.clone()
}

// 发送时仅持有通道副本，慢消费者取消后即使队列已满也能退出。
async fn publish<T: Clone>(listeners: Vec<Listener<T>>, event: StreamEvent<T>) {
    for listener in listeners {
        let _ = listener
            .cancel
            .run_until_cancelled(listener.tx.send(event.clone()))
            .await;
    }
}

struct State {
    capabilities: BackendCapabilities,
    snapshot: MockSnapshot,
    calls: Vec<MockCall>,
    errors: VecDeque<BackendError>,
    delays: HashMap<String, u32>,
    traffic: Vec<Listener<TrafficSample>>,
    memory: Vec<Listener<MemorySample>>,
    connections: Vec<Listener<ConnectionSnapshot>>,
    logs: Vec<Listener<LogEntry>>,
    dns: Vec<Listener<DnsQueryRecord>>,
    proxies: Vec<Listener<ProxyCatalog>>,
    tailnet: Vec<Listener<TailnetStatus>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            capabilities: BackendCapabilities::daemon_native(),
            snapshot: MockSnapshot::default(),
            calls: Vec::new(),
            errors: VecDeque::new(),
            delays: HashMap::new(),
            traffic: Vec::new(),
            memory: Vec::new(),
            connections: Vec::new(),
            logs: Vec::new(),
            dns: Vec::new(),
            proxies: Vec::new(),
            tailnet: Vec::new(),
        }
    }
}

impl State {
    fn delay(&self, name: &str) -> Option<u32> {
        self.delays.get(name).copied().or_else(|| {
            self.snapshot
                .proxies
                .node(name)
                .filter(|node| node.alive)
                .and_then(|node| node.delay_ms)
        })
    }
}

// 同一条流从选择订阅者到发送完成都要串行，避免队列满时终止帧越过数据帧。
#[derive(Default)]
struct PublishLocks {
    traffic: AsyncMutex<()>,
    memory: AsyncMutex<()>,
    connections: AsyncMutex<()>,
    logs: AsyncMutex<()>,
    dns: AsyncMutex<()>,
    proxies: AsyncMutex<()>,
    tailnet: AsyncMutex<()>,
}

#[derive(Clone, Default)]
pub struct MockBackend {
    state: Arc<Mutex<State>>,
    publish_locks: Arc<PublishLocks>,
}

impl MockBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_snapshot(snapshot: MockSnapshot) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                snapshot,
                ..State::default()
            })),
            publish_locks: Arc::default(),
        }
    }

    pub fn with_capabilities(self, capabilities: BackendCapabilities) -> Self {
        lock(&self.state).capabilities = capabilities;
        self
    }

    pub fn set_capabilities(&self, capabilities: BackendCapabilities) {
        lock(&self.state).capabilities = capabilities;
    }

    pub fn with_daemon_sample_data() -> Self {
        let backend =
            Self::with_sample_data().with_capabilities(BackendCapabilities::daemon_native());
        {
            let mut state = lock(&backend.state);
            state.snapshot.runtime_info = Some(CoreRuntimeInfo {
                engine_state: "running".into(),
                started_at_unix: Some(1_700_000_000),
                faults: Vec::new(),
                config_seq: 1,
                backend_mode: "daemon".into(),
                capabilities: BackendCapabilities::daemon_native(),
                has_active_profile: true,
                ..Default::default()
            });
            state.snapshot.capture_overview = Some(CaptureOverview {
                http_requests: 12,
                failed_requests: 1,
                total_closed_connections: 8,
                mitm_enabled: false,
            });
            state.snapshot.recent_dns = vec![DnsQueryRecord {
                id: 1,
                domain: "example.com".into(),
                record_type: "A".into(),
                answers: vec!["192.0.2.1".into()],
                delay_ms: 14,
                cached: false,
                route_tag: "DIRECT".into(),
                timestamp_rfc3339: "2025-01-01T00:00:00Z".into(),
            }];
            state.snapshot.traffic_report = Some(TrafficStatsReport {
                range: TrafficRange::Day,
                period_label: "2025-01-01".into(),
                total_bytes: 3072,
                download_bytes: 2048,
                upload_bytes: 1024,
                proxy_bytes: 2560,
                direct_bytes: 512,
                proxy_ratio_percent: 83,
                ..TrafficStatsReport::default()
            });
            state.snapshot.tailnet = Some(TailnetStatus {
                network: "tailscale".into(),
                state: TailnetState::Running,
                login_state: TailnetLoginState::Idle,
                login_url: None,
                login_error: None,
                error: None,
                name: Some("cordtui-node".into()),
                own_ips: vec!["100.64.0.10".into()],
                exit_node: None,
                peers: vec![TailnetPeer {
                    id: "peer-1".into(),
                    name: "exit-sg".into(),
                    dns_name: "exit-sg.example.ts.net".into(),
                    ips: vec!["100.64.0.20".into()],
                    os: "linux".into(),
                    online: true,
                    active: true,
                    direct: true,
                    relay: None,
                    exit_node: false,
                    exit_node_option: true,
                    last_seen: 0,
                    key_expiry: 0,
                    routes: vec!["10.0.0.0/24".into()],
                    rx_bytes: 4096,
                    tx_bytes: 2048,
                }],
            });
            state.snapshot.tailnet_config = TailnetConfig {
                enable: true,
                hostname: "cordtui-node".into(),
                configured: true,
                ..TailnetConfig::default()
            };
            state.snapshot.mitm = Some(MitmStatus {
                capture_enabled: false,
                total_exchanges: 12,
                failed_exchanges: 1,
                ca: Some(MitmCaInfo {
                    installed: true,
                    subject: Some("CN=cordtui-mitm".into()),
                    fingerprint: Some("00:11:22:33".into()),
                    not_before: Some("2025-01-01T00:00:00Z".into()),
                    not_after: Some("2030-01-01T00:00:00Z".into()),
                    pem: Some(
                        "-----BEGIN CERTIFICATE-----\nMOCK\n-----END CERTIFICATE-----\n".into(),
                    ),
                }),
                recent_exchanges: vec![MitmExchangeSummary {
                    id: "1".into(),
                    method: "GET".into(),
                    host: "example.com".into(),
                    path: "/health".into(),
                    status: Some(200),
                    duration_ms: Some(18),
                    timestamp: Some("2025-01-01T00:00:00Z".into()),
                    error: None,
                    connection_id: Some(1),
                    rewritten: false,
                    content_type: Some("application/json".into()),
                    request_size: 120,
                    response_size: 256,
                }],
            });
        }
        backend
    }

    pub fn with_sample_data() -> Self {
        let group = |name: &str, group_type| ProxyGroup {
            name: name.into(),
            group_type,
            now: Some("HK-01".into()),
            fixed: None,
            members: vec!["HK-01".into(), "JP-01".into(), "DIRECT".into()],
        };
        let node = |name: &str, kind: &str, delay_ms| ProxyNode {
            name: name.into(),
            node_type: kind.into(),
            udp: true,
            alive: true,
            delay_ms,
        };
        let provider = |name: &str, count| ProviderItem {
            name: name.into(),
            vehicle_type: "HTTP".into(),
            count,
            updated_at_rfc3339: None,
            behavior: None,
            format: Some("mrs".into()),
            path: Some(format!("rules/{name}.mrs")),
            subscription_info: None,
        };
        let mut selector = group("PROXY", ProxyGroupType::Selector);
        selector.members.push("AUTO".into());
        Self::from_snapshot(MockSnapshot {
            version: CoreVersion {
                version: "mock".into(),
                meta: true,
            },
            general: GeneralConfig {
                mixed_port: 7890,
                ..GeneralConfig::default()
            },
            proxies: ProxyCatalog {
                missing_nodes: Default::default(),
                groups: vec![selector, group("AUTO", ProxyGroupType::Fallback)],
                nodes: vec![
                    node("HK-01", "Mock", Some(32)),
                    node("JP-01", "Mock", Some(18)),
                    node("DIRECT", "Direct", None),
                ],
            },
            connections: ConnectionSnapshot {
                connections: vec![ConnectionItem {
                    id: "conn-1".into(),
                    host: "example.com".into(),
                    destination_port: "443".into(),
                    network: "tcp".into(),
                    chains: vec!["HK-01".into(), "PROXY".into()],
                    start_rfc3339: "2025-01-01T00:00:00Z".into(),
                    ..ConnectionItem::default()
                }],
                ..ConnectionSnapshot::default()
            },
            rules: vec![RuleItem {
                index: 0,
                rule_type: "DOMAIN".into(),
                payload: "example.com".into(),
                proxy: "PROXY".into(),
                disabled: false,
            }],
            providers: ProviderCatalog {
                proxies: vec![provider("sample-proxies", 2)],
                rules: vec![provider("sample-rules", 1)],
            },
            last_reload: None,
            exit_ip: Some(ExitIpInfo {
                ip: "203.0.113.42".into(),
                country_code: Some("KR".into()),
                country: Some("South Korea".into()),
                city: Some("Seoul".into()),
                org: Some("Example Networks".into()),
                asn: Some("AS64512".into()),
            }),
            intranet_ip: Some("192.0.2.10".into()),
            service_probes: HashMap::from([
                ("Google".into(), 42),
                ("GitHub".into(), 68),
                ("YouTube".into(), 55),
                ("OpenAI".into(), 95),
            ]),
            ..MockSnapshot::default()
        })
    }

    pub fn snapshot(&self) -> MockSnapshot {
        lock(&self.state).snapshot.clone()
    }

    pub fn set_proxy_delay(&self, name: &str, delay_ms: u32) {
        lock(&self.state).delays.insert(name.into(), delay_ms);
    }

    pub fn set_exit_ip(&self, info: Option<ExitIpInfo>) {
        lock(&self.state).snapshot.exit_ip = info;
    }

    pub fn set_intranet_ip(&self, ip: Option<String>) {
        lock(&self.state).snapshot.intranet_ip = ip;
    }

    pub fn set_service_probe_delay(&self, name: &str, delay_ms: u32) {
        lock(&self.state)
            .snapshot
            .service_probes
            .insert(name.into(), delay_ms);
    }

    pub fn set_runtime_info(&self, info: Option<CoreRuntimeInfo>) {
        lock(&self.state).snapshot.runtime_info = info;
    }

    pub fn set_capture_overview(&self, overview: Option<CaptureOverview>) {
        lock(&self.state).snapshot.capture_overview = overview;
    }

    pub fn set_recent_dns(&self, records: Vec<DnsQueryRecord>) {
        lock(&self.state).snapshot.recent_dns = records;
    }

    pub fn set_traffic_report(&self, report: Option<TrafficStatsReport>) {
        lock(&self.state).snapshot.traffic_report = report;
    }

    pub fn set_traffic_detail_report(&self, report: Option<TrafficDetailReport>) {
        lock(&self.state).snapshot.traffic_detail_report = report;
    }

    pub fn set_geo_status(&self, status: Option<GeoStatus>) {
        lock(&self.state).snapshot.geo_status = status;
    }

    pub fn set_rule_set_preview(&self, name: impl Into<String>, preview: RuleSetPreview) {
        lock(&self.state)
            .snapshot
            .rule_set_previews
            .insert(name.into(), preview);
    }

    pub fn set_tailnet_status(&self, status: Option<TailnetStatus>) {
        lock(&self.state).snapshot.tailnet = status;
    }

    pub fn set_mitm_status(&self, status: Option<MitmStatus>) {
        lock(&self.state).snapshot.mitm = status;
    }

    pub fn queue_error(&self, error: BackendError) {
        lock(&self.state).errors.push_back(error);
    }

    pub fn recorded_calls(&self) -> Vec<MockCall> {
        lock(&self.state).calls.clone()
    }

    pub fn clear_recorded_calls(&self) {
        lock(&self.state).calls.clear();
    }

    // 失败的调用也进入审计记录，且在任何业务写入之前消耗一次预设错误。
    fn begin(&self, call: MockCall) -> Result<MutexGuard<'_, State>, BackendError> {
        let mut state = lock(&self.state);
        state.calls.push(call);
        if let Some(error) = state.errors.pop_front() {
            return Err(error);
        }
        Ok(state)
    }

    pub fn active_traffic_subscriptions(&self) -> usize {
        prune(&mut lock(&self.state).traffic)
    }

    pub fn active_memory_subscriptions(&self) -> usize {
        prune(&mut lock(&self.state).memory)
    }

    pub fn active_connections_subscriptions(&self) -> usize {
        prune(&mut lock(&self.state).connections)
    }

    pub fn active_logs_subscriptions(&self) -> usize {
        prune(&mut lock(&self.state).logs)
    }

    pub fn active_dns_subscriptions(&self) -> usize {
        prune(&mut lock(&self.state).dns)
    }

    pub fn active_proxies_subscriptions(&self) -> usize {
        prune(&mut lock(&self.state).proxies)
    }

    pub fn active_tailnet_subscriptions(&self) -> usize {
        prune(&mut lock(&self.state).tailnet)
    }

    pub async fn push_traffic(&self, event: impl Into<StreamEvent<TrafficSample>>) {
        let _guard = self.publish_locks.traffic.lock().await;
        let event = event.into();
        let listeners = recipients(&mut lock(&self.state).traffic, &event);
        publish(listeners, event).await;
    }

    pub async fn push_memory(&self, event: impl Into<StreamEvent<MemorySample>>) {
        let _guard = self.publish_locks.memory.lock().await;
        let event = event.into();
        let listeners = recipients(&mut lock(&self.state).memory, &event);
        publish(listeners, event).await;
    }

    pub async fn push_connections(&self, event: impl Into<StreamEvent<ConnectionSnapshot>>) {
        let _guard = self.publish_locks.connections.lock().await;
        let event = event.into();
        let listeners = {
            let mut state = lock(&self.state);
            if let StreamEvent::Data(snapshot) = &event {
                state.snapshot.connections.clone_from(snapshot);
            }
            recipients(&mut state.connections, &event)
        };
        publish(listeners, event).await;
    }

    pub async fn push_log(&self, event: impl Into<StreamEvent<LogEntry>>) {
        let _guard = self.publish_locks.logs.lock().await;
        let event = event.into();
        let mut listeners = recipients(&mut lock(&self.state).logs, &event);
        if let StreamEvent::Data(entry) = &event {
            let accepts = |min| entry.level.matches_min_level(min);
            listeners.retain(|l| l.min_level.is_none_or(accepts));
        }
        publish(listeners, event).await;
    }

    pub async fn push_dns(&self, event: impl Into<StreamEvent<DnsQueryRecord>>) {
        let _guard = self.publish_locks.dns.lock().await;
        let event = event.into();
        let listeners = {
            let mut state = lock(&self.state);
            if let StreamEvent::Data(record) = &event {
                state.snapshot.recent_dns.insert(0, record.clone());
            }
            recipients(&mut state.dns, &event)
        };
        publish(listeners, event).await;
    }

    pub async fn push_proxies(&self, event: impl Into<StreamEvent<ProxyCatalog>>) {
        let _guard = self.publish_locks.proxies.lock().await;
        let event = event.into();
        let listeners = {
            let mut state = lock(&self.state);
            if let StreamEvent::Data(catalog) = &event {
                state.snapshot.proxies.clone_from(catalog);
            }
            recipients(&mut state.proxies, &event)
        };
        publish(listeners, event).await;
    }

    pub async fn push_tailnet(&self, event: impl Into<StreamEvent<TailnetStatus>>) {
        let _guard = self.publish_locks.tailnet.lock().await;
        let event = event.into();
        let listeners = {
            let mut state = lock(&self.state);
            if let StreamEvent::Data(status) = &event {
                state.snapshot.tailnet = Some(status.clone());
            }
            recipients(&mut state.tailnet, &event)
        };
        publish(listeners, event).await;
    }
}

#[async_trait]
impl CoreBackend for MockBackend {
    fn capabilities(&self) -> BackendCapabilities {
        lock(&self.state).capabilities
    }

    async fn version(&self) -> Result<CoreVersion, BackendError> {
        Ok(self.begin(MockCall::Version)?.snapshot.version.clone())
    }

    async fn general(&self) -> Result<GeneralConfig, BackendError> {
        Ok(self.begin(MockCall::General)?.snapshot.general.clone())
    }

    async fn patch_general(&self, patch: GeneralPatch) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::PatchGeneral(patch.clone()))?;
        state.snapshot.general.apply_patch(&patch);
        Ok(())
    }

    async fn reload_config(&self, source: ConfigReloadSource) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::ReloadConfig(source.clone()))?;
        state.snapshot.last_reload = Some(source);
        Ok(())
    }

    async fn proxies(&self) -> Result<ProxyCatalog, BackendError> {
        Ok(self.begin(MockCall::Proxies)?.snapshot.proxies.clone())
    }

    async fn select_proxy(&self, group: &str, proxy: &str) -> Result<(), BackendError> {
        let call = MockCall::SelectProxy(group.into(), proxy.into());
        let mut state = self.begin(call)?;
        let catalog = &mut state.snapshot.proxies;
        if catalog.node(proxy).is_none() && !catalog.is_group(proxy) {
            return Err(missing("proxy"));
        }
        let target = catalog
            .groups
            .iter_mut()
            .find(|g| g.name == group)
            .ok_or_else(|| missing("group"))?;
        if !target.group_type.supports_manual_select() {
            return Err(BackendError::Unsupported("manual selection"));
        }
        if !target.members.iter().any(|member| member == proxy) {
            return Err(missing("group member"));
        }
        target.now = Some(proxy.into());
        target.fixed = target.group_type.supports_unfix().then(|| proxy.into());
        Ok(())
    }

    async fn unfix_proxy(&self, group: &str) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::UnfixProxy(group.into()))?;
        let target = state
            .snapshot
            .proxies
            .groups
            .iter_mut()
            .find(|g| g.name == group)
            .ok_or_else(|| missing("group"))?;
        if !target.group_type.supports_unfix() {
            return Err(BackendError::Unsupported("unfix"));
        }
        target.fixed = None;
        Ok(())
    }

    async fn test_proxy_delay(
        &self,
        proxy: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<u32, BackendError> {
        let call = MockCall::TestProxyDelay(proxy.into(), url.into(), timeout_ms);
        let state = self.begin(call)?;
        state
            .delay(proxy)
            .filter(|&ms| ms > 0 && ms <= timeout_ms)
            .ok_or(BackendError::Timeout {
                timeout_ms: timeout_ms.into(),
            })
    }

    async fn test_group_delay(
        &self,
        group: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<HashMap<String, u32>, BackendError> {
        let call = MockCall::TestGroupDelay(group.into(), url.into(), timeout_ms);
        let state = self.begin(call)?;
        let catalog = &state.snapshot.proxies;
        let target = catalog.group(group).ok_or_else(|| missing("group"))?;
        Ok(target
            .members
            .iter()
            .filter_map(|name| {
                state
                    .delay(name)
                    .filter(|&ms| ms > 0 && ms <= timeout_ms)
                    .map(|ms| (name.clone(), ms))
            })
            .collect())
    }

    async fn connections_snapshot(&self) -> Result<ConnectionSnapshot, BackendError> {
        let state = self.begin(MockCall::ConnectionsSnapshot)?;
        Ok(state.snapshot.connections.clone())
    }

    async fn close_connection(&self, id: &str) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::CloseConnection(id.into()))?;
        let connections = &mut state.snapshot.connections.connections;
        let index = connections
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| missing("connection"))?;
        connections.remove(index);
        Ok(())
    }

    async fn close_all_connections(&self) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::CloseAllConnections)?;
        state.snapshot.connections.connections.clear();
        Ok(())
    }

    async fn rules(&self) -> Result<Vec<RuleItem>, BackendError> {
        Ok(self.begin(MockCall::Rules)?.snapshot.rules.clone())
    }

    async fn set_rules_disabled(&self, toggles: HashMap<usize, bool>) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::SetRulesDisabled(toggles.clone()))?;
        let rules = &mut state.snapshot.rules;
        // 先校验整个批次，避免无效索引导致部分生效。
        if toggles.keys().any(|i| !rules.iter().any(|r| r.index == *i)) {
            return Err(missing("rule"));
        }
        for rule in rules {
            if let Some(&disabled) = toggles.get(&rule.index) {
                rule.disabled = disabled;
            }
        }
        Ok(())
    }

    async fn providers(&self) -> Result<ProviderCatalog, BackendError> {
        Ok(self.begin(MockCall::Providers)?.snapshot.providers.clone())
    }

    async fn update_proxy_provider(&self, name: &str) -> Result<(), BackendError> {
        let state = self.begin(MockCall::UpdateProxyProvider(name.into()))?;
        check_provider(&state.snapshot.providers.proxies, name)
    }

    async fn healthcheck_proxy_provider(&self, name: &str) -> Result<(), BackendError> {
        let state = self.begin(MockCall::HealthcheckProxyProvider(name.into()))?;
        check_provider(&state.snapshot.providers.proxies, name)
    }

    async fn update_rule_provider(&self, name: &str) -> Result<(), BackendError> {
        let state = self.begin(MockCall::UpdateRuleProvider(name.into()))?;
        check_provider(&state.snapshot.providers.rules, name)
    }

    async fn update_geo(&self) -> Result<(), BackendError> {
        drop(self.begin(MockCall::UpdateGeo)?);
        Ok(())
    }

    async fn dns_query(
        &self,
        name: &str,
        record_type: &str,
    ) -> Result<DnsQueryResult, BackendError> {
        let call = MockCall::DnsQuery(name.into(), record_type.into());
        drop(self.begin(call)?);
        let (record_type, data) = match record_type.to_ascii_uppercase().as_str() {
            "A" => (1, "192.0.2.1"),
            "AAAA" => (28, "2001:db8::1"),
            _ => return Ok(DnsQueryResult::default()),
        };
        Ok(DnsQueryResult {
            status: 0,
            answers: vec![DnsAnswer {
                name: name.into(),
                record_type,
                ttl: 60,
                data: data.into(),
            }],
        })
    }

    async fn flush_dns_cache(&self) -> Result<(), BackendError> {
        drop(self.begin(MockCall::FlushDnsCache)?);
        Ok(())
    }

    async fn flush_fakeip_cache(&self) -> Result<(), BackendError> {
        drop(self.begin(MockCall::FlushFakeipCache)?);
        Ok(())
    }

    async fn subscribe_traffic(&self) -> Result<StreamSubscription<TrafficSample>, BackendError> {
        let mut state = self.begin(MockCall::SubscribeTraffic)?;
        Ok(subscribe(&mut state.traffic, None))
    }

    async fn subscribe_memory(&self) -> Result<StreamSubscription<MemorySample>, BackendError> {
        let mut state = self.begin(MockCall::SubscribeMemory)?;
        Ok(subscribe(&mut state.memory, None))
    }

    async fn subscribe_connections(
        &self,
    ) -> Result<StreamSubscription<ConnectionSnapshot>, BackendError> {
        let mut state = self.begin(MockCall::SubscribeConnections)?;
        Ok(subscribe(&mut state.connections, None))
    }

    async fn subscribe_logs(
        &self,
        level: LogLevel,
    ) -> Result<StreamSubscription<LogEntry>, BackendError> {
        let mut state = self.begin(MockCall::SubscribeLogs(level))?;
        Ok(subscribe(&mut state.logs, Some(level)))
    }

    async fn probe_exit_ip(&self) -> Result<ExitIpInfo, BackendError> {
        let state = self.begin(MockCall::ProbeExitIp)?;
        state
            .snapshot
            .exit_ip
            .clone()
            .ok_or(BackendError::Unsupported("exit ip probe"))
    }

    async fn probe_service_delay(
        &self,
        target: &ServiceProbeTarget,
        timeout_ms: u32,
    ) -> ServiceProbeResult {
        let call = MockCall::ProbeServiceDelay(target.name.clone(), target.url.clone(), timeout_ms);
        let Ok(state) = self.begin(call) else {
            return ServiceProbeResult {
                name: target.name.clone(),
                url: target.url.clone(),
                delay_ms: None,
                ok: false,
            };
        };
        let delay = state
            .snapshot
            .service_probes
            .get(&target.name)
            .or_else(|| state.snapshot.service_probes.get(&target.url))
            .copied()
            .filter(|&ms| ms > 0 && ms <= timeout_ms);
        ServiceProbeResult {
            name: target.name.clone(),
            url: target.url.clone(),
            delay_ms: delay,
            ok: delay.is_some(),
        }
    }

    async fn local_intranet_ip(&self) -> Option<String> {
        let Ok(state) = self.begin(MockCall::LocalIntranetIp) else {
            return None;
        };
        state.snapshot.intranet_ip.clone()
    }

    async fn runtime_info(&self) -> Result<CoreRuntimeInfo, BackendError> {
        let state = self.begin(MockCall::RuntimeInfo)?;
        if !state.capabilities.supports_core_uptime && state.snapshot.runtime_info.is_none() {
            return Err(BackendError::Unsupported("core runtime info"));
        }
        Ok(state
            .snapshot
            .runtime_info
            .clone()
            .unwrap_or_else(|| CoreRuntimeInfo {
                engine_state: "running".into(),
                started_at_unix: Some(1_700_000_000),
                faults: Vec::new(),
                config_seq: 0,
                backend_mode: "daemon".into(),
                capabilities: state.capabilities,
                has_active_profile: true,
                ..Default::default()
            }))
    }

    async fn capture_overview(&self) -> Result<CaptureOverview, BackendError> {
        let state = self.begin(MockCall::CaptureOverview)?;
        if !state.capabilities.supports_incremental_streams
            && !state.capabilities.supports_mitm
            && state.snapshot.capture_overview.is_none()
        {
            return Err(BackendError::Unsupported("capture overview"));
        }
        Ok(state.snapshot.capture_overview.unwrap_or_default())
    }

    async fn subscribe_dns(&self) -> Result<StreamSubscription<DnsQueryRecord>, BackendError> {
        let mut state = self.begin(MockCall::SubscribeDns)?;
        if !state.capabilities.supports_dns_watch {
            return Err(BackendError::Unsupported("dns watch"));
        }
        Ok(subscribe(&mut state.dns, None))
    }

    async fn recent_dns_queries(&self, limit: usize) -> Result<Vec<DnsQueryRecord>, BackendError> {
        let state = self.begin(MockCall::RecentDnsQueries(limit))?;
        if !state.capabilities.supports_dns_watch && state.snapshot.recent_dns.is_empty() {
            return Err(BackendError::Unsupported("recent dns queries"));
        }
        Ok(state
            .snapshot
            .recent_dns
            .iter()
            .take(limit)
            .cloned()
            .collect())
    }

    async fn subscribe_proxies(&self) -> Result<StreamSubscription<ProxyCatalog>, BackendError> {
        let mut state = self.begin(MockCall::SubscribeProxies)?;
        if !state.capabilities.supports_incremental_streams {
            return Err(BackendError::Unsupported("proxy watch"));
        }
        Ok(subscribe(&mut state.proxies, None))
    }

    async fn traffic_report(
        &self,
        range: TrafficRange,
        period_offset: i32,
    ) -> Result<TrafficStatsReport, BackendError> {
        let state = self.begin(MockCall::TrafficReport(range, period_offset))?;
        if !state.capabilities.supports_persistent_traffic
            && state.snapshot.traffic_report.is_none()
        {
            return Err(BackendError::Unsupported("persistent traffic report"));
        }
        let mut report = state.snapshot.traffic_report.clone().unwrap_or_default();
        report.range = range;
        Ok(report)
    }

    async fn traffic_report_bucket(
        &self,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) -> Result<TrafficStatsReport, BackendError> {
        let state = self.begin(MockCall::TrafficReportBucket(
            range,
            period_offset,
            bucket_index,
        ))?;
        if !state.capabilities.supports_persistent_traffic
            && state.snapshot.traffic_report.is_none()
        {
            return Err(BackendError::Unsupported("persistent traffic report"));
        }
        let mut report = state.snapshot.traffic_report.clone().unwrap_or_default();
        report.range = range;
        report.selected_bucket = bucket_index;
        Ok(report)
    }

    async fn traffic_item_detail(
        &self,
        dimension: TrafficDimension,
        name: &str,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) -> Result<TrafficDetailReport, BackendError> {
        let state = self.begin(MockCall::TrafficItemDetail(
            dimension,
            name.to_owned(),
            range,
            period_offset,
            bucket_index,
        ))?;
        if let Some(detail) = state.snapshot.traffic_detail_report.clone() {
            return Ok(detail);
        }
        Ok(TrafficDetailReport {
            dimension: Some(dimension),
            name: name.to_owned(),
            range,
            period_label: "mock".into(),
            selected_bucket: bucket_index,
            ..TrafficDetailReport::default()
        })
    }

    async fn geo_status(&self) -> Result<GeoStatus, BackendError> {
        let state = self.begin(MockCall::GeoStatus)?;
        Ok(state
            .snapshot
            .geo_status
            .clone()
            .unwrap_or_else(|| GeoStatus {
                auto_update: state.snapshot.daemon_settings.geo_auto_update,
                update_interval_hours: state.snapshot.daemon_settings.geo_update_interval_hours,
                assets: GeoAssetKind::ALL
                    .into_iter()
                    .map(|kind| GeoAssetInfo {
                        kind,
                        file_name: Some(kind.candidate_filenames()[0].to_owned()),
                        size_bytes: Some(1024 * 1024),
                        updated_at_rfc3339: Some("2025-01-01T00:00:00Z".into()),
                        custom_url: None,
                    })
                    .collect(),
            }))
    }

    async fn update_geo_item(&self, kind: GeoAssetKind) -> Result<(), BackendError> {
        drop(self.begin(MockCall::UpdateGeoItem(kind))?);
        Ok(())
    }

    async fn set_geo_url_override(
        &self,
        kind: GeoAssetKind,
        url: Option<String>,
    ) -> Result<GeoStatus, BackendError> {
        let mut state = self.begin(MockCall::SetGeoUrlOverride(kind, url.clone()))?;
        let auto_update = state.snapshot.daemon_settings.geo_auto_update;
        let update_interval_hours = state.snapshot.daemon_settings.geo_update_interval_hours;
        let status = state.snapshot.geo_status.get_or_insert_with(|| GeoStatus {
            auto_update,
            update_interval_hours,
            assets: GeoAssetKind::ALL
                .into_iter()
                .map(|k| GeoAssetInfo {
                    kind: k,
                    file_name: Some(k.candidate_filenames()[0].to_owned()),
                    size_bytes: Some(1024 * 1024),
                    updated_at_rfc3339: Some("2025-01-01T00:00:00Z".into()),
                    custom_url: None,
                })
                .collect(),
        });
        if let Some(asset) = status.assets.iter_mut().find(|a| a.kind == kind) {
            asset.custom_url = url;
        }
        Ok(status.clone())
    }

    async fn preview_rule_provider(&self, name: &str) -> Result<RuleSetPreview, BackendError> {
        let state = self.begin(MockCall::PreviewRuleProvider(name.to_owned()))?;
        if let Some(preview) = state.snapshot.rule_set_previews.get(name) {
            return Ok(preview.clone());
        }
        Ok(RuleSetPreview {
            provider_name: name.to_owned(),
            format: Some("mrs".into()),
            path: format!("rules/{name}.mrs"),
            text: "DOMAIN,example.com\nDOMAIN-SUFFIX,example.org".into(),
            truncated: false,
            total_lines: 2,
        })
    }

    async fn tailnet_status(&self) -> Result<TailnetStatus, BackendError> {
        let state = self.begin(MockCall::TailnetStatus)?;
        if !state.capabilities.supports_tailnet && state.snapshot.tailnet.is_none() {
            return Err(BackendError::Unsupported("tailnet"));
        }
        Ok(state.snapshot.tailnet.clone().unwrap_or_default())
    }

    async fn subscribe_tailnet(&self) -> Result<StreamSubscription<TailnetStatus>, BackendError> {
        let mut state = self.begin(MockCall::SubscribeTailnet)?;
        if !state.capabilities.supports_tailnet {
            return Err(BackendError::Unsupported("tailnet watch"));
        }
        Ok(subscribe(&mut state.tailnet, None))
    }

    async fn set_tailnet_exit_node(&self, node: Option<&str>) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::SetTailnetExitNode(node.map(ToOwned::to_owned)))?;
        if !state.capabilities.supports_tailnet {
            return Err(BackendError::Unsupported("tailnet exit node"));
        }
        let status = state
            .snapshot
            .tailnet
            .get_or_insert_with(TailnetStatus::default);
        status.exit_node = node.map(ToOwned::to_owned);
        for peer in &mut status.peers {
            peer.exit_node = node.is_some_and(|target| peer.id == target || peer.name == target);
        }
        state.snapshot.tailnet_config.exit_node = node.unwrap_or_default().to_owned();
        Ok(())
    }

    async fn tailnet_config(&self) -> Result<TailnetConfig, BackendError> {
        let state = self.begin(MockCall::TailnetConfig)?;
        if !state.capabilities.supports_tailnet {
            return Err(BackendError::Unsupported("tailnet config"));
        }
        let mut cfg = state.snapshot.tailnet_config.clone();
        cfg.has_auth_key = state.snapshot.tailnet_has_auth_key;
        Ok(cfg)
    }

    async fn update_tailnet_config(
        &self,
        update: TailnetConfigUpdate,
    ) -> Result<TailnetConfig, BackendError> {
        let mut state = self.begin(MockCall::UpdateTailnetConfig(update.clone()))?;
        if !state.capabilities.supports_tailnet {
            return Err(BackendError::Unsupported("tailnet config"));
        }
        if let Some(url) = &update.control_url {
            validate_tailnet_control_url(url).map_err(|msg| BackendError::Rejected {
                status: None,
                code: Some("invalid_params".into()),
                message: msg.into(),
            })?;
        }
        if let Some(dp) = &update.dialer_proxy {
            validate_tailnet_dialer_proxy(dp).map_err(|msg| BackendError::Rejected {
                status: None,
                code: Some("invalid_params".into()),
                message: msg.into(),
            })?;
        }
        if let Some(inbound) = &update.inbound {
            validate_tailnet_inbound(inbound).map_err(|message| BackendError::Rejected {
                status: None,
                code: Some("invalid_params".into()),
                message,
            })?;
        }
        let mut has_auth_key = state.snapshot.tailnet_has_auth_key;
        match update.auth_key {
            AuthKeyUpdate::Keep => {}
            AuthKeyUpdate::Set(v) => {
                has_auth_key = !v.trim().is_empty();
            }
            AuthKeyUpdate::Clear => {
                has_auth_key = false;
            }
        }
        state.snapshot.tailnet_has_auth_key = has_auth_key;

        let cfg = &mut state.snapshot.tailnet_config;
        cfg.configured = true;
        if let Some(v) = update.enable {
            cfg.enable = v;
        }
        if let Some(v) = update.hostname {
            cfg.hostname = v;
        }
        if let Some(v) = update.ephemeral {
            cfg.ephemeral = v;
        }
        if let Some(v) = update.accept_routes {
            cfg.accept_routes = v;
        }
        if let Some(v) = update.exit_node {
            cfg.exit_node = v;
        }
        if let Some(v) = update.exit_node_allow_lan_access {
            cfg.exit_node_allow_lan_access = v;
        }
        if let Some(v) = update.control_url {
            cfg.control_url = v;
        }
        if let Some(v) = update.dialer_proxy {
            cfg.dialer_proxy = v;
        }
        if let Some(v) = update.interface_name {
            cfg.interface_name = v;
        }
        if let Some(v) = update.routing_mark {
            cfg.routing_mark = v;
        }
        if let Some(v) = update.inbound {
            cfg.inbound = v;
        }
        cfg.has_auth_key = has_auth_key;
        Ok(cfg.clone())
    }

    async fn tailnet_login(&self) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::TailnetLogin)?;
        if !state.capabilities.supports_tailnet {
            return Err(BackendError::Unsupported("tailnet login"));
        }
        let status = state
            .snapshot
            .tailnet
            .get_or_insert_with(TailnetStatus::default);
        status.state = TailnetState::NeedsLogin;
        status.login_state = TailnetLoginState::Ready;
        status.login_url = Some("https://login.example.com/auth/mock".into());
        status.login_error = None;
        Ok(())
    }

    async fn tailnet_logout(&self) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::TailnetLogout)?;
        if !state.capabilities.supports_tailnet {
            return Err(BackendError::Unsupported("tailnet logout"));
        }
        let status = state
            .snapshot
            .tailnet
            .get_or_insert_with(TailnetStatus::default);
        status.state = TailnetState::NeedsLogin;
        status.exit_node = None;
        status.own_ips.clear();
        status.peers.clear();
        Ok(())
    }

    async fn tailnet_ping(
        &self,
        addr: &str,
        timeout_ms: u32,
    ) -> Result<TailnetPingResult, BackendError> {
        let state = self.begin(MockCall::TailnetPing(addr.to_owned(), timeout_ms))?;
        if !state.capabilities.supports_tailnet {
            return Err(BackendError::Unsupported("tailnet ping"));
        }
        if let Some(res) = state.snapshot.tailnet_ping_result.clone() {
            return Ok(res);
        }
        Ok(TailnetPingResult {
            addr: addr.to_owned(),
            latency_us: 12_400,
            path: TailnetPingPath::Direct,
            via: "203.0.113.10:41641".into(),
        })
    }

    async fn mitm_status(&self) -> Result<MitmStatus, BackendError> {
        let state = self.begin(MockCall::MitmStatus)?;
        if !state.capabilities.supports_mitm && state.snapshot.mitm.is_none() {
            return Err(BackendError::Unsupported("mitm"));
        }
        Ok(state.snapshot.mitm.clone().unwrap_or_default())
    }

    async fn set_mitm_capture(&self, enabled: bool) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::SetMitmCapture(enabled))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm capture"));
        }
        let mitm = state.snapshot.mitm.get_or_insert_with(MitmStatus::default);
        mitm.capture_enabled = enabled;
        if let Some(overview) = state.snapshot.capture_overview.as_mut() {
            overview.mitm_enabled = enabled;
        }
        Ok(())
    }

    async fn mitm_generate_ca(&self) -> Result<MitmCaInfo, BackendError> {
        let mut state = self.begin(MockCall::MitmGenerateCa)?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm ca generation"));
        }
        let ca = MitmCaInfo {
            installed: true,
            subject: Some("CN=cordtui-mock-ca".into()),
            fingerprint: Some("aa:bb:cc:dd".into()),
            not_before: Some("2025-01-01T00:00:00Z".into()),
            not_after: Some("2035-01-01T00:00:00Z".into()),
            pem: Some("-----BEGIN CERTIFICATE-----\nMOCK\n-----END CERTIFICATE-----\n".into()),
        };
        let mitm = state.snapshot.mitm.get_or_insert_with(MitmStatus::default);
        mitm.ca = Some(ca.clone());
        Ok(ca)
    }

    async fn mitm_config(&self) -> Result<MitmConfig, BackendError> {
        let state = self.begin(MockCall::MitmConfig)?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm config"));
        }
        Ok(state.snapshot.mitm_config.clone())
    }

    async fn update_mitm_config(&self, config: MitmConfig) -> Result<MitmConfig, BackendError> {
        let mut state = self.begin(MockCall::UpdateMitmConfig(config.clone()))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm config"));
        }
        state.snapshot.mitm_config = config.clone();
        Ok(config)
    }

    async fn mitm_validate_hostnames(
        &self,
        hostnames: Vec<String>,
    ) -> Result<Vec<MitmValidationIssue>, BackendError> {
        let state = self.begin(MockCall::MitmValidateHostnames(hostnames.clone()))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm validate"));
        }
        if !state.snapshot.mitm_validation_issues.is_empty() {
            return Ok(state.snapshot.mitm_validation_issues.clone());
        }
        // 默认在 Mock 中检出明显非法空项，其余视为合法。
        let issues = hostnames
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                let trimmed = entry.trim();
                if trimmed.is_empty() || trimmed.contains(' ') {
                    Some(MitmValidationIssue {
                        list: "hostname".into(),
                        index: idx as u32,
                        kind: "invalid".into(),
                        message: "hostname must not be empty or contain spaces".into(),
                    })
                } else {
                    None
                }
            })
            .collect();
        Ok(issues)
    }

    async fn mitm_trust_check(&self) -> Result<MitmTrustCheck, BackendError> {
        let state = self.begin(MockCall::MitmTrustCheck)?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm trust check"));
        }
        Ok(state.snapshot.mitm_trust.clone().unwrap_or_else(|| {
            let trust_state = match state.snapshot.mitm.as_ref().and_then(|m| m.ca.as_ref()) {
                Some(ca) if ca.installed => MitmTrustState::NotInstalled,
                _ => MitmTrustState::NotGenerated,
            };
            MitmTrustCheck {
                state: trust_state,
                checked_bundles: vec!["/etc/ssl/certs/ca-certificates.crt".into()],
                matched_bundle: None,
                install_hint: "sudo cp <ca.pem> /usr/local/share/ca-certificates/cordtui-mitm.crt && sudo update-ca-certificates".into(),
                remove_hint: "sudo rm -f /usr/local/share/ca-certificates/cordtui-mitm.crt && sudo update-ca-certificates".into(),
                detail: None,
            }
        }))
    }

    async fn mitm_export_ca(&self, path: &str) -> Result<String, BackendError> {
        let state = self.begin(MockCall::MitmExportCa(path.to_owned()))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm export ca"));
        }
        if state
            .snapshot
            .mitm
            .as_ref()
            .and_then(|m| m.ca.as_ref())
            .is_none()
        {
            return Err(BackendError::Rejected {
                status: Some(400),
                code: None,
                message: "no MITM CA certificate generated".into(),
            });
        }
        Ok(path.to_owned())
    }

    async fn mitm_modules(&self) -> Result<Vec<MitmModuleStatus>, BackendError> {
        let state = self.begin(MockCall::MitmModules)?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm modules"));
        }
        Ok(state.snapshot.mitm_modules.clone())
    }

    async fn mitm_fetch_module(&self, name: Option<&str>) -> Result<(), BackendError> {
        let state = self.begin(MockCall::MitmFetchModule(name.map(ToOwned::to_owned)))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm fetch module"));
        }
        Ok(())
    }

    async fn mitm_run_script(&self, name: &str) -> Result<MitmScriptRunResult, BackendError> {
        let state = self.begin(MockCall::MitmRunScript(name.to_owned()))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm run script"));
        }
        Ok(MitmScriptRunResult {
            name: name.to_owned(),
            logs: vec![format!("mock executed {name}")],
            result: Some("{}".into()),
            error: None,
        })
    }

    async fn mitm_exchange_detail(
        &self,
        id: i64,
    ) -> Result<Option<MitmExchangeDetail>, BackendError> {
        let state = self.begin(MockCall::MitmExchangeDetail(id))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm exchange detail"));
        }
        let id_str = id.to_string();
        let summary = state
            .snapshot
            .mitm
            .as_ref()
            .and_then(|m| m.recent_exchanges.iter().find(|e| e.id == id_str))
            .cloned();
        Ok(summary.map(|ex| MitmExchangeDetail {
            id,
            method: ex.method,
            url: format!("https://{}{}", ex.host, ex.path),
            original_url: None,
            host: ex.host.clone(),
            path: ex.path,
            proto: "HTTP/2.0".into(),
            status: ex.status,
            reason: ex
                .status
                .map(|c| if c < 400 { "OK" } else { "Error" }.into()),
            duration_ms: ex.duration_ms,
            ttfb_ms: ex.duration_ms.map(|d| d / 2),
            request_size: ex.request_size,
            response_size: ex.response_size,
            content_type: ex.content_type,
            rewritten: ex.rewritten,
            connection_id: ex.connection_id,
            process: Some("curl".into()),
            error: ex.error,
            start: ex.timestamp,
            request_headers: vec![
                ("Host".into(), ex.host.clone()),
                ("Accept".into(), "*/*".into()),
            ],
            response_headers: vec![("Content-Type".into(), "application/json".into())],
            actions: Vec::new(),
            route: Some(MitmExchangeRoute {
                rule: Some("DOMAIN".into()),
                rule_payload: Some(ex.host),
                chains: vec!["Proxy".into()],
            }),
        }))
    }

    async fn mitm_exchange_body(
        &self,
        id: i64,
        response: bool,
    ) -> Result<Option<MitmBodyPreview>, BackendError> {
        let state = self.begin(MockCall::MitmExchangeBody(id, response))?;
        if !state.capabilities.supports_mitm {
            return Err(BackendError::Unsupported("mitm exchange body"));
        }
        let text = if response {
            format!("{{\"id\":{id},\"ok\":true}}")
        } else {
            format!("request-body-{id}")
        };
        Ok(Some(MitmBodyPreview {
            size_bytes: text.len(),
            text_preview: text,
            truncated: false,
            encoding: None,
            is_binary: false,
        }))
    }

    async fn start_engine(&self) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::StartEngine)?;
        if !state.capabilities.supports_engine_control {
            return Err(BackendError::Unsupported("engine control"));
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1_700_000_000, |d| d.as_secs());
        let caps = state.capabilities;
        let info = state
            .snapshot
            .runtime_info
            .get_or_insert_with(|| CoreRuntimeInfo {
                engine_state: "running".into(),
                started_at_unix: Some(now),
                faults: Vec::new(),
                config_seq: 0,
                backend_mode: "daemon".into(),
                capabilities: caps,
                has_active_profile: true,
                ..Default::default()
            });
        info.engine_state = "running".into();
        info.started_at_unix = Some(now);
        Ok(())
    }

    async fn stop_engine(&self) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::StopEngine)?;
        if !state.capabilities.supports_engine_control {
            return Err(BackendError::Unsupported("engine control"));
        }
        let caps = state.capabilities;
        let info = state
            .snapshot
            .runtime_info
            .get_or_insert_with(|| CoreRuntimeInfo {
                engine_state: "stopped".into(),
                started_at_unix: None,
                faults: Vec::new(),
                config_seq: 0,
                backend_mode: "daemon".into(),
                capabilities: caps,
                has_active_profile: true,
                ..Default::default()
            });
        info.engine_state = "stopped".into();
        info.started_at_unix = None;
        Ok(())
    }

    async fn daemon_settings(&self) -> Result<DaemonSettings, BackendError> {
        Ok(self
            .begin(MockCall::DaemonSettings)?
            .snapshot
            .daemon_settings)
    }

    async fn config_overrides(&self) -> Result<ConfigOverrides, BackendError> {
        Ok(self
            .begin(MockCall::ConfigOverrides)?
            .snapshot
            .config_overrides
            .clone())
    }

    async fn save_config_overrides(
        &self,
        overrides: ConfigOverrides,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        let mut state = self.begin(MockCall::SaveConfigOverrides(Box::new(overrides.clone())))?;
        let conflicts = validate_port_conflicts(&overrides.general);
        if !conflicts.is_empty() {
            return Err(BackendError::Rejected {
                status: Some(400),
                code: Some("port_conflict".into()),
                message: conflicts.join("; "),
            });
        }
        state.snapshot.config_overrides = overrides.clone();
        let warning = state.snapshot.config_override_reload_warning.clone();
        Ok(ConfigOverrideSaveResult {
            overrides,
            reload_applied: warning.is_none(),
            reload_warning: warning,
        })
    }

    async fn save_raw_overrides_yaml(
        &self,
        raw_yaml: String,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        let mut state = self.begin(MockCall::SaveRawOverridesYaml(raw_yaml.clone()))?;
        state.snapshot.config_overrides.raw_yaml = raw_yaml;
        let overrides = state.snapshot.config_overrides.clone();
        let warning = state.snapshot.config_override_reload_warning.clone();
        Ok(ConfigOverrideSaveResult {
            overrides,
            reload_applied: warning.is_none(),
            reload_warning: warning,
        })
    }

    async fn set_daemon_settings(&self, settings: DaemonSettings) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::SetDaemonSettings(settings))?;
        state.snapshot.daemon_settings = settings;
        Ok(())
    }

    async fn core_memory_detail(&self) -> Result<CoreMemoryDetail, BackendError> {
        let state = self.begin(MockCall::CoreMemoryDetail)?;
        Ok(state
            .snapshot
            .core_memory_detail
            .clone()
            .unwrap_or(CoreMemoryDetail {
                rss_bytes: 48 * 1024 * 1024,
                rss_anon_bytes: Some(28 * 1024 * 1024),
                rss_file_bytes: Some(12 * 1024 * 1024),
                physical_footprint_bytes: Some(52 * 1024 * 1024),
                native_heap_in_use_bytes: Some(18 * 1024 * 1024),
                shared_idle_bytes: Some(3 * 1024 * 1024),
                connections_open: Some(state.snapshot.connections.connections.len() as u64),
                udp_flows: Some(2),
                nat_slots: Some(4),
                dns_main_cache: Some(MemoryBudget {
                    used: 128,
                    limit: 4096,
                }),
                dns_cache_entries: Some(128),
                dns_cache_storage_estimated_bytes: Some(64 * 1024),
                rules_main_table_bytes: Some(512 * 1024),
                rules_main_count: Some(state.snapshot.rules.len() as u64),
                rules_provider_count: Some(state.snapshot.providers.rules.len() as u64),
                runtime_workers: Some(4),
                runtime_alive_tasks: Some(19),
                runtime_global_queue_depth: Some(0),
                ..CoreMemoryDetail::default()
            }))
    }

    async fn release_core_memory(&self) -> Result<(), BackendError> {
        let mut state = self.begin(MockCall::ReleaseCoreMemory)?;
        if let Some(detail) = &mut state.snapshot.core_memory_detail {
            detail.rss_bytes /= 2;
            detail.shared_idle_bytes = Some(0);
        } else {
            state.snapshot.core_memory_detail = Some(CoreMemoryDetail {
                rss_bytes: 28 * 1024 * 1024,
                shared_idle_bytes: Some(0),
                runtime_workers: Some(4),
                ..CoreMemoryDetail::default()
            });
        }
        Ok(())
    }

    async fn export_backup(
        &self,
        request: BackupExportRequest,
    ) -> Result<BackupExportReport, BackendError> {
        let state = self.begin(MockCall::BackupExport(request.clone()))?;
        Ok(state
            .snapshot
            .backup_export_report
            .clone()
            .unwrap_or(BackupExportReport {
                path: request.path,
                created_at_rfc3339: "2025-01-01T00:00:00Z".into(),
                scope: request.scope,
                profile_count: 1,
                source_file_count: 1,
                has_overrides: request.scope.overrides,
                has_daemon_settings: request.scope.daemon_settings,
                archive_size_bytes: 512,
                sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            }))
    }

    async fn inspect_backup(
        &self,
        path: &std::path::Path,
    ) -> Result<BackupInspectReport, BackendError> {
        let state = self.begin(MockCall::BackupInspect(path.to_path_buf()))?;
        Ok(state
            .snapshot
            .backup_inspect_report
            .clone()
            .unwrap_or(BackupInspectReport {
                path: path.to_path_buf(),
                format_version: 1,
                created_at_rfc3339: "2025-01-01T00:00:00Z".into(),
                scope: BackupScope::all(),
                profile_count: 1,
                source_file_count: 1,
                has_overrides: true,
                has_daemon_settings: true,
                archive_size_bytes: 512,
                sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
                warnings: Vec::new(),
            }))
    }

    async fn restore_backup(
        &self,
        request: BackupRestoreRequest,
    ) -> Result<BackupRestoreReport, BackendError> {
        let state = self.begin(MockCall::BackupRestore(request.clone()))?;
        Ok(state
            .snapshot
            .backup_restore_report
            .clone()
            .unwrap_or(BackupRestoreReport {
                path: request.path,
                scope: request.scope,
                strategy: request.strategy,
                restored_profiles: usize::from(request.scope.profiles),
                restored_sources: usize::from(request.scope.profiles),
                restored_overrides: request.scope.overrides,
                restored_daemon_settings: request.scope.daemon_settings,
                reloaded: request.scope.profiles || request.scope.overrides,
                warnings: match request.strategy {
                    RestoreStrategy::Replace | RestoreStrategy::Merge => Vec::new(),
                },
            }))
    }
}

fn check_provider(items: &[ProviderItem], name: &str) -> Result<(), BackendError> {
    if items.iter().any(|item| item.name == name) {
        Ok(())
    } else {
        Err(missing("provider"))
    }
}

#[derive(Default)]
struct Profiles {
    nodes: HashMap<String, Vec<String>>,
    sync: HashMap<String, NodeSyncView>,
    next_id: u64,
    entries: Vec<ProfileEntry>,
    reports: HashMap<String, ProfileValidationReport>,
}

impl Profiles {
    fn impact(&self, id: &str) -> Option<crate::NodeSyncImpact> {
        let mut targets = vec![];
        let mut versions = vec![];
        for entry in &self.entries {
            if let Some(view) = self.sync.get(&entry.id)
                && view.sync.sources.iter().any(|s| s == id)
            {
                targets.push(crate::BindingImpact {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    bindings: view
                        .sync
                        .bindings
                        .values()
                        .filter(|b| b.source_id == id)
                        .count(),
                });
                versions.push(format!("{}:{}", entry.id, view.version));
            }
        }
        (!targets.is_empty()).then(|| crate::NodeSyncImpact {
            version: versions.join(","),
            targets,
        })
    }

    fn index(&self, id: &str) -> Result<usize, BackendError> {
        self.entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| missing("profile"))
    }

    fn report(&self, id: &str) -> ProfileValidationReport {
        self.reports.get(id).cloned().unwrap_or_default()
    }
}

#[derive(Clone, Default)]
pub struct MockProfileStore {
    profiles: Arc<Mutex<Profiles>>,
}

impl MockProfileStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_nodes(&self, id: &str, names: Vec<String>) {
        lock(&self.profiles).nodes.insert(id.to_owned(), names);
    }

    pub fn set_warnings(&self, id: &str, warnings: Vec<ValidationWarning>) {
        lock(&self.profiles)
            .reports
            .insert(id.into(), ProfileValidationReport { warnings });
    }

    fn import(&self, name: &str, source_url: Option<String>) -> ProfileEntry {
        let mut profiles = lock(&self.profiles);
        profiles.next_id += 1;
        let entry = ProfileEntry {
            id: format!("profile-{}", profiles.next_id),
            name: name.into(),
            source_url,
            updated_at_rfc3339: None,
            active: false,
            subscription_info: None,
            auto_update: None,
            auto_update_interval_minutes: None,
            has_age_key: false,
        };
        profiles.entries.push(entry.clone());
        entry
    }
}

#[async_trait]
impl ProfileStore for MockProfileStore {
    async fn list_profiles(&self) -> Result<Vec<ProfileEntry>, BackendError> {
        Ok(lock(&self.profiles).entries.clone())
    }

    async fn import_url(&self, name: &str, url: &str) -> Result<ProfileEntry, BackendError> {
        Ok(self.import(name, Some(url.into())))
    }

    async fn import_local_file(
        &self,
        name: &str,
        _path: &Path,
    ) -> Result<ProfileEntry, BackendError> {
        Ok(self.import(name, None))
    }

    async fn update_profile(&self, id: &str) -> Result<ProfileEntry, BackendError> {
        let mut profiles = lock(&self.profiles);
        let index = profiles.index(id)?;
        let entry = &mut profiles.entries[index];
        entry.updated_at_rfc3339 = Some("2025-01-01T00:00:00Z".into());
        Ok(entry.clone())
    }

    async fn node_sync_view(
        &self,
        id: &str,
        preview: Option<Vec<String>>,
    ) -> Result<NodeSyncView, BackendError> {
        let profiles = lock(&self.profiles);
        profiles.index(id)?;
        let mut view = profiles
            .sync
            .get(id)
            .cloned()
            .unwrap_or_else(|| NodeSyncView {
                id: id.into(),
                local_nodes: profiles.nodes.get(id).cloned().unwrap_or_default(),
                version: "0".into(),
                ..Default::default()
            });
        if let Some(sources) = preview {
            view.sync.sources = sources;
            for name in &view.local_nodes {
                if let Some(b) = view.sync.bindings.get(name) {
                    if !view.sync.sources.contains(&b.source_id) {
                        view.unlinked.push(name.clone());
                        view.sync.bindings.remove(name);
                    }
                } else if let Some(source) = view
                    .sync
                    .sources
                    .iter()
                    .rev()
                    .find(|id| profiles.nodes.get(*id).is_some_and(|n| n.contains(name)))
                {
                    view.sync
                        .bindings
                        .insert(name.clone(), NodeBinding::new(source.clone(), name.clone()));
                    view.suggested.push(name.clone());
                }
            }
        }
        Ok(view)
    }

    async fn node_sync_sources(
        &self,
        source: Option<String>,
        offset: usize,
        limit: usize,
    ) -> Result<NodeSourcePage, BackendError> {
        let profiles = lock(&self.profiles);
        let sources = profiles
            .entries
            .iter()
            .filter(|p| p.source_url.is_some())
            .map(|p| NodeSource {
                id: p.id.clone(),
                name: p.name.clone(),
            })
            .collect();
        let list = source
            .and_then(|s| profiles.nodes.get(&s))
            .cloned()
            .unwrap_or_default();
        let total = list.len();
        Ok(NodeSourcePage {
            sources,
            nodes: list
                .into_iter()
                .skip(offset)
                .take(limit.clamp(1, 512))
                .collect(),
            offset,
            total,
        })
    }

    async fn save_node_sync(
        &self,
        id: &str,
        edit: NodeSyncEdit,
    ) -> Result<NodeSyncResult, BackendError> {
        let mut view = self.node_sync_view(id, None).await?;
        if view.version != edit.version {
            return Err(BackendError::Rejected {
                status: Some(409),
                code: Some("stale_node_sync".into()),
                message: "Refresh node sync".into(),
            });
        }
        view.version = (view.version.parse::<usize>().unwrap_or_default() + 1).to_string();
        view.sync = edit.sync;
        let enabled = view.sync.enabled;
        lock(&self.profiles).sync.insert(id.into(), view.clone());
        if enabled {
            self.run_node_sync(id, None).await
        } else {
            Ok(NodeSyncResult {
                view,
                stats: Default::default(),
            })
        }
    }

    async fn run_node_sync(
        &self,
        id: &str,
        local: Option<String>,
    ) -> Result<NodeSyncResult, BackendError> {
        let mut view = self.node_sync_view(id, None).await?;
        let mut stats = NodeSyncStats::default();
        let mut profiles = lock(&self.profiles);
        for (name, b) in &mut view.sync.bindings {
            if !local.as_ref().map_or(b.enabled, |n| n == name) {
                stats.skipped += 1;
            } else if profiles
                .nodes
                .get(&b.source_id)
                .is_some_and(|nodes| nodes.contains(&b.upstream))
            {
                b.status = NodeMatch::Matched;
                stats.unchanged += 1;
            } else {
                b.status = NodeMatch::Missing;
                stats.missing += 1;
            }
        }
        profiles.sync.insert(id.into(), view.clone());
        Ok(NodeSyncResult { view, stats })
    }

    async fn deletion_impact(
        &self,
        id: &str,
    ) -> Result<Option<crate::NodeSyncImpact>, BackendError> {
        Ok(lock(&self.profiles).impact(id))
    }
    async fn delete_profile(&self, id: &str) -> Result<(), BackendError> {
        self.delete_profile_checked(id, None).await
    }
    async fn delete_profile_checked(
        &self,
        id: &str,
        version: Option<String>,
    ) -> Result<(), BackendError> {
        let mut profiles = lock(&self.profiles);
        let index = profiles.index(id)?;
        if profiles.impact(id).map(|impact| impact.version) != version {
            return Err(BackendError::Rejected {
                status: Some(409),
                code: Some("confirm_node_unlink".into()),
                message: "Review node bindings".into(),
            });
        }
        for view in profiles.sync.values_mut() {
            view.sync.sources.retain(|s| s != id);
            view.sync.bindings.retain(|_, b| b.source_id != id);
        }
        profiles.entries.remove(index);
        profiles.reports.remove(id);
        profiles.nodes.remove(id);
        profiles.sync.remove(id);
        Ok(())
    }

    async fn validate_profile(&self, id: &str) -> Result<ProfileValidationReport, BackendError> {
        let profiles = lock(&self.profiles);
        profiles.index(id)?;
        Ok(profiles.report(id))
    }

    async fn build_active_config(
        &self,
        id: &str,
    ) -> Result<(ConfigReloadSource, ProfileValidationReport), BackendError> {
        let mut profiles = lock(&self.profiles);
        profiles.index(id)?;
        for entry in &mut profiles.entries {
            entry.active = entry.id == id;
        }
        let source = ConfigReloadSource::Path("runtime/active.yaml".into());
        Ok((source, profiles.report(id)))
    }

    async fn update_profile_meta(
        &self,
        id: &str,
        patch: ProfilePatch,
    ) -> Result<ProfileEntry, BackendError> {
        let mut profiles = lock(&self.profiles);
        let index = profiles.index(id)?;
        let entry = &mut profiles.entries[index];
        if let Some(name) = patch.name {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(BackendError::Rejected {
                    status: Some(400),
                    code: Some("invalid_input".into()),
                    message: "profile name must not be empty".into(),
                });
            }
            entry.name = trimmed.to_owned();
        }
        if let Some(url) = patch.source_url {
            let trimmed = url.trim();
            let lower = trimmed.to_ascii_lowercase();
            if !lower.starts_with("http://") && !lower.starts_with("https://") {
                return Err(BackendError::Rejected {
                    status: Some(400),
                    code: Some("invalid_input".into()),
                    message: "subscription URL must use http:// or https:// scheme".into(),
                });
            }
            entry.source_url = Some(trimmed.to_owned());
        }
        if let Some(auto) = patch.auto_update {
            entry.auto_update = auto;
        }
        if let Some(mins) = patch.auto_update_interval_minutes {
            entry.auto_update_interval_minutes = mins;
        }
        match patch.age_key {
            AgeKeyPatch::Keep => {}
            AgeKeyPatch::Clear => entry.has_age_key = false,
            AgeKeyPatch::Set(k) => entry.has_age_key = !k.trim().is_empty(),
        }
        Ok(entry.clone())
    }

    async fn reorder_profiles(
        &self,
        ordered_ids: &[String],
    ) -> Result<Vec<ProfileEntry>, BackendError> {
        let mut profiles = lock(&self.profiles);
        if ordered_ids.len() != profiles.entries.len() {
            return Err(BackendError::Rejected {
                status: Some(400),
                code: Some("invalid_input".into()),
                message: "ordered_ids length does not match profiles count".into(),
            });
        }
        let mut next = Vec::with_capacity(ordered_ids.len());
        for id in ordered_ids {
            let idx = profiles.index(id)?;
            next.push(profiles.entries[idx].clone());
        }
        profiles.entries = next.clone();
        Ok(next)
    }

    async fn preview_profile(&self, id: &str) -> Result<ProfilePreview, BackendError> {
        let profiles = lock(&self.profiles);
        let index = profiles.index(id)?;
        let entry = &profiles.entries[index];
        let yaml = format!(
            "# preview for {}\nmixed-port: 7890\nmode: rule\nproxies: []\n",
            entry.name
        );
        let line_count = yaml.lines().count();
        let byte_len = yaml.len();
        Ok(ProfilePreview {
            id: entry.id.clone(),
            name: entry.name.clone(),
            merged_yaml: yaml,
            line_count,
            byte_len,
            truncated: false,
        })
    }

    async fn export_profile_yaml(
        &self,
        id: &str,
        dest_path: &Path,
    ) -> Result<ProfileExportResult, BackendError> {
        let profiles = lock(&self.profiles);
        let index = profiles.index(id)?;
        let entry = &profiles.entries[index];
        if dest_path.as_os_str().is_empty() {
            return Err(BackendError::Rejected {
                status: Some(400),
                code: Some("invalid_input".into()),
                message: "export path must not be empty".into(),
            });
        }
        Ok(ProfileExportResult {
            id: entry.id.clone(),
            name: entry.name.clone(),
            path: dest_path.to_path_buf(),
            byte_len: 42,
            sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
        })
    }
}

/// 系统代理测试替身记录的调用轨迹。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemProxyCall {
    Status,
    SetEnabled { enabled: bool, port: u16 },
}

#[derive(Default)]
struct MockSystemProxyState {
    status: SystemProxyStatus,
    calls: Vec<SystemProxyCall>,
    errors: VecDeque<BackendError>,
}

/// 纯内存系统代理控制测试替身，支持调用记录与错误注入。
#[derive(Clone, Default)]
pub struct MockSystemProxyController {
    state: Arc<Mutex<MockSystemProxyState>>,
}

impl MockSystemProxyController {
    pub fn new(initial: SystemProxyStatus) -> Self {
        Self {
            state: Arc::new(Mutex::new(MockSystemProxyState {
                status: initial,
                ..MockSystemProxyState::default()
            })),
        }
    }

    pub fn status_snapshot(&self) -> SystemProxyStatus {
        lock(&self.state).status.clone()
    }

    pub fn recorded_calls(&self) -> Vec<SystemProxyCall> {
        lock(&self.state).calls.clone()
    }

    pub fn clear_recorded_calls(&self) {
        lock(&self.state).calls.clear();
    }

    pub fn queue_error(&self, error: BackendError) {
        lock(&self.state).errors.push_back(error);
    }

    fn begin(
        &self,
        call: SystemProxyCall,
    ) -> Result<MutexGuard<'_, MockSystemProxyState>, BackendError> {
        let mut state = lock(&self.state);
        state.calls.push(call);
        if let Some(error) = state.errors.pop_front() {
            return Err(error);
        }
        Ok(state)
    }
}

#[async_trait]
impl SystemProxyController for MockSystemProxyController {
    async fn status(&self) -> Result<SystemProxyStatus, BackendError> {
        Ok(self.begin(SystemProxyCall::Status)?.status.clone())
    }

    async fn set_enabled(
        &self,
        enabled: bool,
        port: u16,
    ) -> Result<SystemProxyStatus, BackendError> {
        let mut state = self.begin(SystemProxyCall::SetEnabled { enabled, port })?;
        if enabled && port == 0 {
            return Err(BackendError::Rejected {
                status: None,
                code: Some("invalid_port".into()),
                message: "system proxy port must be in 1..=65535".into(),
            });
        }
        state.status.enabled = enabled;
        state.status.port = if enabled { port } else { 0 };
        if state.status.scope.is_empty() || state.status.scope == "none" {
            state.status.scope = "user".into();
        }
        Ok(state.status.clone())
    }
}
