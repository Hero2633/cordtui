//! 守护进程客户端适配器（`cordtui-backend-daemon`）。
//!
//! 仅依赖 `cordtui-domain`，通过 Unix Domain Socket（默认 `/run/cordtui/ctl.sock`）
//! 交换 4 字节小端长度前缀 + JSON 编码的 `CtlEnvelope`，实现 `CoreBackend` 与 `ProfileStore`。

pub mod frame;
mod profile;
mod stream;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use cordtui_domain::{
    BackendCapabilities, BackendError, BackupExportReport, BackupExportRequest,
    BackupInspectReport, BackupRestoreReport, BackupRestoreRequest, CaptureOverview,
    ConfigOverrideSaveResult, ConfigOverrides, ConfigReloadSource, ConnectionSnapshot, CoreBackend,
    CoreMemoryDetail, CoreRuntimeInfo, CoreVersion, CtlRequest, CtlResponse, CtlStreamFrame,
    CtlStreamKind, DaemonSettings, DnsQueryRecord, DnsQueryResult, ExitIpInfo, GeneralConfig,
    GeneralPatch, GeoAssetKind, GeoStatus, LogEntry, LogLevel, MemorySample, MitmBodyPreview,
    MitmCaInfo, MitmConfig, MitmExchangeDetail, MitmModuleStatus, MitmScriptRunResult, MitmStatus,
    MitmTrustCheck, MitmValidationIssue, ProviderCatalog, ProxyCatalog, RuleItem, RuleSetPreview,
    ServiceProbeResult, ServiceProbeTarget, StreamSubscription, TailnetConfig, TailnetConfigUpdate,
    TailnetPingResult, TailnetStatus, TrafficDetailReport, TrafficDimension, TrafficRange,
    TrafficSample, TrafficStatsReport,
};
use tracing::warn;

pub use profile::DaemonProfileStore;

/// 系统级 `cordd` 控制面默认 Unix Socket 路径。
pub const DEFAULT_DAEMON_SOCKET_SYSTEM: &str = "/run/cordtui/ctl.sock";

/// 单次控制面请求默认超时（毫秒，适用于轻量 unary RPC 与流建连）。
pub const DEFAULT_DAEMON_REQUEST_TIMEOUT_MS: u64 = 10_000;

/// 慢控制面操作默认超时（毫秒）：覆盖首次激活订阅时 Concord 冷下载 GeoIP（实测约 42.6s，留足余量）、
/// `geo.update` 串行拉取三库、Provider 更新/健康检查以及订阅下载 + `concord -t` 校验链路。
pub const DEFAULT_DAEMON_SLOW_REQUEST_TIMEOUT_MS: u64 = 120_000;

/// `DaemonBackend` 连接配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonBackendConfig {
    pub socket_path: PathBuf,
    pub request_timeout_ms: u64,
    /// 连接尚未建立或 `GetCapabilities` 暂时不可达时使用的回退能力集。
    pub fallback_capabilities: BackendCapabilities,
}

impl Default for DaemonBackendConfig {
    fn default() -> Self {
        Self {
            socket_path: PathBuf::from(DEFAULT_DAEMON_SOCKET_SYSTEM),
            request_timeout_ms: DEFAULT_DAEMON_REQUEST_TIMEOUT_MS,
            fallback_capabilities: BackendCapabilities::daemon_native(),
        }
    }
}

/// `CoreBackend` 实现：对接本机 `cordd` Unix Domain Socket 控制面。
#[derive(Clone)]
pub struct DaemonBackend {
    socket_path: PathBuf,
    request_timeout: Duration,
    slow_request_timeout: Duration,
    capabilities: Arc<RwLock<BackendCapabilities>>,
}

impl DaemonBackend {
    /// 构造客户端实例（不立即发网络/Socket 请求，能力集初始为 `config.fallback_capabilities`）。
    pub fn new(config: DaemonBackendConfig) -> Self {
        let timeout_ms = config.request_timeout_ms.max(1);
        let request_timeout = Duration::from_millis(timeout_ms);
        // 若用户显式把普通请求超时调高至超过 120s，则慢操作同步采用更大值，避免反而被截断。
        let slow_request_timeout = request_timeout.max(Duration::from_millis(
            DEFAULT_DAEMON_SLOW_REQUEST_TIMEOUT_MS,
        ));
        Self {
            socket_path: config.socket_path,
            request_timeout,
            slow_request_timeout,
            capabilities: Arc::new(RwLock::new(config.fallback_capabilities)),
        }
    }

    /// 覆盖慢控制面操作超时时长（毫秒，至少为 1ms）。
    pub fn with_slow_request_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.slow_request_timeout = Duration::from_millis(timeout_ms.max(1));
        self
    }

    /// 返回普通 unary RPC 超时时长。
    pub fn request_timeout(&self) -> Duration {
        self.request_timeout
    }

    /// 返回慢控制面操作超时时长。
    pub fn slow_request_timeout(&self) -> Duration {
        self.slow_request_timeout
    }

    /// 连接 `cordd` 并通过 `GetCapabilities` 协商真实能力集；若不可达则返回错误。
    pub async fn connect(config: DaemonBackendConfig) -> Result<Self, BackendError> {
        let client = Self::new(config);
        let _ = client.refresh_capabilities().await?;
        Ok(client)
    }

    /// 尽力连接并协商真实能力集；若 `cordd` 暂不可达则保留回退能力集并记录告警，供交互 TUI 自动重连。
    pub async fn connect_or_fallback(config: DaemonBackendConfig) -> Self {
        let client = Self::new(config);
        if let Err(err) = client.refresh_capabilities().await {
            warn!(
                socket = %client.socket_path.display(),
                error = %err,
                "failed to query cordd capabilities at startup; using fallback capability set"
            );
        }
        client
    }

    /// 向 `cordd` 重新拉取真实 `BackendCapabilities` 并刷新本地缓存。
    pub async fn refresh_capabilities(&self) -> Result<BackendCapabilities, BackendError> {
        let resp = self.call(CtlRequest::GetCapabilities).await?;
        match resp {
            CtlResponse::Capabilities(caps) => {
                if let Ok(mut guard) = self.capabilities.write() {
                    *guard = caps;
                }
                Ok(caps)
            }
            other => Err(frame::unexpected_response("Capabilities", &other)),
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// 基于同一 `ctl.sock` 与快/慢超时配置构造远程 `ProfileStore` 代理。
    pub fn profile_store(&self) -> DaemonProfileStore {
        DaemonProfileStore::new(self.socket_path.clone(), self.request_timeout)
            .with_slow_request_timeout(self.slow_request_timeout)
    }

    async fn call(&self, request: CtlRequest) -> Result<CtlResponse, BackendError> {
        frame::exchange_unary(&self.socket_path, self.request_timeout, request).await
    }

    async fn call_ack(&self, request: CtlRequest) -> Result<(), BackendError> {
        match self.call(request).await? {
            CtlResponse::Ack => Ok(()),
            other => Err(frame::unexpected_response("Ack", &other)),
        }
    }

    async fn call_slow(&self, request: CtlRequest) -> Result<CtlResponse, BackendError> {
        frame::exchange_unary(&self.socket_path, self.slow_request_timeout, request).await
    }

    async fn call_slow_ack(&self, request: CtlRequest) -> Result<(), BackendError> {
        match self.call_slow(request).await? {
            CtlResponse::Ack => Ok(()),
            other => Err(frame::unexpected_response("Ack", &other)),
        }
    }
}

#[async_trait]
impl CoreBackend for DaemonBackend {
    fn capabilities(&self) -> BackendCapabilities {
        self.capabilities
            .read()
            .map(|guard| *guard)
            .unwrap_or_else(|poisoned| *poisoned.into_inner())
    }

    async fn version(&self) -> Result<CoreVersion, BackendError> {
        match self.call(CtlRequest::Version).await? {
            CtlResponse::Version(version) => Ok(version),
            other => Err(frame::unexpected_response("Version", &other)),
        }
    }

    async fn general(&self) -> Result<GeneralConfig, BackendError> {
        match self.call(CtlRequest::General).await? {
            CtlResponse::General(general) => Ok(general),
            other => Err(frame::unexpected_response("General", &other)),
        }
    }

    async fn patch_general(&self, patch: GeneralPatch) -> Result<(), BackendError> {
        self.call_slow_ack(CtlRequest::PatchGeneral { patch }).await
    }

    async fn reload_config(&self, source: ConfigReloadSource) -> Result<(), BackendError> {
        // 首次激活或冷启动 `state_dir` 时上游 `config.apply` 可能触发 GeoIP 下载，使用慢操作超时。
        self.call_slow_ack(CtlRequest::ReloadConfig { source })
            .await
    }

    async fn proxies(&self) -> Result<ProxyCatalog, BackendError> {
        match self.call(CtlRequest::Proxies).await? {
            CtlResponse::Proxies(catalog) => Ok(catalog),
            other => Err(frame::unexpected_response("Proxies", &other)),
        }
    }

    async fn select_proxy(&self, group: &str, proxy: &str) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::SelectProxy {
            group: group.to_owned(),
            proxy: proxy.to_owned(),
        })
        .await
    }

    async fn unfix_proxy(&self, group: &str) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::UnfixProxy {
            group: group.to_owned(),
        })
        .await
    }

    async fn test_proxy_delay(
        &self,
        proxy: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<u32, BackendError> {
        match self
            .call(CtlRequest::TestProxyDelay {
                proxy: proxy.to_owned(),
                url: url.to_owned(),
                timeout_ms,
            })
            .await?
        {
            CtlResponse::ProxyDelay { delay_ms } => Ok(delay_ms),
            other => Err(frame::unexpected_response("ProxyDelay", &other)),
        }
    }

    async fn test_group_delay(
        &self,
        group: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<HashMap<String, u32>, BackendError> {
        match self
            .call(CtlRequest::TestGroupDelay {
                group: group.to_owned(),
                url: url.to_owned(),
                timeout_ms,
            })
            .await?
        {
            CtlResponse::GroupDelays { delays } => Ok(delays),
            other => Err(frame::unexpected_response("GroupDelays", &other)),
        }
    }

    async fn connections_snapshot(&self) -> Result<ConnectionSnapshot, BackendError> {
        match self.call(CtlRequest::ConnectionsSnapshot).await? {
            CtlResponse::Connections(snapshot) => Ok(snapshot),
            other => Err(frame::unexpected_response("Connections", &other)),
        }
    }

    async fn close_connection(&self, id: &str) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::CloseConnection { id: id.to_owned() })
            .await
    }

    async fn close_all_connections(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::CloseAllConnections).await
    }

    async fn rules(&self) -> Result<Vec<RuleItem>, BackendError> {
        match self.call(CtlRequest::Rules).await? {
            CtlResponse::Rules(rules) => Ok(rules),
            other => Err(frame::unexpected_response("Rules", &other)),
        }
    }

    async fn set_rules_disabled(&self, toggles: HashMap<usize, bool>) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::SetRulesDisabled { toggles })
            .await
    }

    async fn providers(&self) -> Result<ProviderCatalog, BackendError> {
        match self.call(CtlRequest::Providers).await? {
            CtlResponse::Providers(providers) => Ok(providers),
            other => Err(frame::unexpected_response("Providers", &other)),
        }
    }

    async fn update_proxy_provider(&self, name: &str) -> Result<(), BackendError> {
        self.call_slow_ack(CtlRequest::UpdateProxyProvider {
            name: name.to_owned(),
        })
        .await
    }

    async fn healthcheck_proxy_provider(&self, name: &str) -> Result<(), BackendError> {
        self.call_slow_ack(CtlRequest::HealthcheckProxyProvider {
            name: name.to_owned(),
        })
        .await
    }

    async fn update_rule_provider(&self, name: &str) -> Result<(), BackendError> {
        self.call_slow_ack(CtlRequest::UpdateRuleProvider {
            name: name.to_owned(),
        })
        .await
    }

    async fn update_geo(&self) -> Result<(), BackendError> {
        self.call_slow_ack(CtlRequest::UpdateGeo).await
    }

    async fn geo_status(&self) -> Result<GeoStatus, BackendError> {
        match self.call(CtlRequest::GeoStatus).await? {
            CtlResponse::GeoStatus(status) => Ok(status),
            other => Err(frame::unexpected_response("GeoStatus", &other)),
        }
    }

    async fn update_geo_item(&self, kind: GeoAssetKind) -> Result<(), BackendError> {
        self.call_slow_ack(CtlRequest::UpdateGeoItem { kind }).await
    }

    async fn set_geo_url_override(
        &self,
        kind: GeoAssetKind,
        url: Option<String>,
    ) -> Result<GeoStatus, BackendError> {
        match self
            .call_slow(CtlRequest::SetGeoUrlOverride { kind, url })
            .await?
        {
            CtlResponse::GeoStatus(status) => Ok(status),
            other => Err(frame::unexpected_response("GeoStatus", &other)),
        }
    }

    async fn preview_rule_provider(&self, name: &str) -> Result<RuleSetPreview, BackendError> {
        match self
            .call(CtlRequest::PreviewRuleProvider {
                name: name.to_owned(),
            })
            .await?
        {
            CtlResponse::RuleSetPreview(preview) => Ok(preview),
            other => Err(frame::unexpected_response("RuleSetPreview", &other)),
        }
    }

    async fn dns_query(
        &self,
        name: &str,
        record_type: &str,
    ) -> Result<DnsQueryResult, BackendError> {
        match self
            .call(CtlRequest::DnsQuery {
                name: name.to_owned(),
                record_type: record_type.to_owned(),
            })
            .await?
        {
            CtlResponse::DnsQuery(result) => Ok(result),
            other => Err(frame::unexpected_response("DnsQuery", &other)),
        }
    }

    async fn flush_dns_cache(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::FlushDnsCache).await
    }

    async fn flush_fakeip_cache(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::FlushFakeipCache).await
    }

    async fn subscribe_traffic(&self) -> Result<StreamSubscription<TrafficSample>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Traffic,
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Traffic(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Traffic stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn subscribe_memory(&self) -> Result<StreamSubscription<MemorySample>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Memory,
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Memory(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Memory stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn subscribe_connections(
        &self,
    ) -> Result<StreamSubscription<ConnectionSnapshot>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Connections,
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Connections(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Connections stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn subscribe_logs(
        &self,
        level: LogLevel,
    ) -> Result<StreamSubscription<LogEntry>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Logs { level },
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Logs(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Logs stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn probe_exit_ip(&self) -> Result<ExitIpInfo, BackendError> {
        match self.call(CtlRequest::ProbeExitIp).await? {
            CtlResponse::ExitIp(info) => Ok(info),
            other => Err(frame::unexpected_response("ExitIp", &other)),
        }
    }

    async fn refresh_exit_ip(&self) -> Result<ExitIpInfo, BackendError> {
        match self.call(CtlRequest::RefreshExitIp).await? {
            CtlResponse::ExitIp(info) => Ok(info),
            other => Err(frame::unexpected_response("ExitIp", &other)),
        }
    }

    async fn probe_service_delay(
        &self,
        target: &ServiceProbeTarget,
        timeout_ms: u32,
    ) -> ServiceProbeResult {
        match self
            .call(CtlRequest::ProbeServiceDelay {
                target: target.clone(),
                timeout_ms,
            })
            .await
        {
            Ok(CtlResponse::ServiceProbe(result)) => result,
            _ => ServiceProbeResult {
                name: target.name.clone(),
                url: target.url.clone(),
                delay_ms: None,
                ok: false,
            },
        }
    }

    async fn local_intranet_ip(&self) -> Option<String> {
        match self.call(CtlRequest::LocalIntranetIp).await {
            Ok(CtlResponse::IntranetIp { ip }) => ip,
            _ => None,
        }
    }

    async fn runtime_info(&self) -> Result<CoreRuntimeInfo, BackendError> {
        match self.call(CtlRequest::RuntimeInfo).await? {
            CtlResponse::RuntimeInfo(info) => Ok(info),
            other => Err(frame::unexpected_response("RuntimeInfo", &other)),
        }
    }

    async fn capture_overview(&self) -> Result<CaptureOverview, BackendError> {
        match self.call(CtlRequest::CaptureOverview).await? {
            CtlResponse::CaptureOverview(overview) => Ok(overview),
            other => Err(frame::unexpected_response("CaptureOverview", &other)),
        }
    }

    async fn subscribe_dns(&self) -> Result<StreamSubscription<DnsQueryRecord>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Dns,
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Dns(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Dns stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn recent_dns_queries(&self, limit: usize) -> Result<Vec<DnsQueryRecord>, BackendError> {
        match self.call(CtlRequest::RecentDnsQueries { limit }).await? {
            CtlResponse::RecentDnsQueries(records) => Ok(records),
            other => Err(frame::unexpected_response("RecentDnsQueries", &other)),
        }
    }

    async fn system_proxy_changed(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::SystemProxyChanged).await
    }

    async fn subscribe_changes(&self) -> Result<StreamSubscription<()>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Changes,
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Changes(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Changes stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn subscribe_proxies(&self) -> Result<StreamSubscription<ProxyCatalog>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Proxies,
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Proxies(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Proxies stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn traffic_report(
        &self,
        range: TrafficRange,
        period_offset: i32,
    ) -> Result<TrafficStatsReport, BackendError> {
        self.traffic_report_bucket(range, period_offset, None).await
    }

    async fn traffic_report_bucket(
        &self,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) -> Result<TrafficStatsReport, BackendError> {
        match self
            .call(CtlRequest::TrafficReport {
                range,
                period_offset,
                bucket_index,
            })
            .await?
        {
            CtlResponse::TrafficReport(report) => Ok(report),
            other => Err(frame::unexpected_response("TrafficReport", &other)),
        }
    }

    async fn traffic_item_detail(
        &self,
        dimension: TrafficDimension,
        name: &str,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) -> Result<TrafficDetailReport, BackendError> {
        match self
            .call(CtlRequest::TrafficItemDetail {
                dimension,
                name: name.to_owned(),
                range,
                period_offset,
                bucket_index,
            })
            .await?
        {
            CtlResponse::TrafficItemDetail(detail) => Ok(detail),
            other => Err(frame::unexpected_response("TrafficItemDetail", &other)),
        }
    }

    async fn tailnet_status(&self) -> Result<TailnetStatus, BackendError> {
        match self.call(CtlRequest::TailnetStatus).await? {
            CtlResponse::TailnetStatus(status) => Ok(status),
            other => Err(frame::unexpected_response("TailnetStatus", &other)),
        }
    }

    async fn subscribe_tailnet(&self) -> Result<StreamSubscription<TailnetStatus>, BackendError> {
        Ok(stream::spawn_ctl_stream(
            self.socket_path.clone(),
            CtlStreamKind::Tailnet,
            self.request_timeout,
            |frame| match frame {
                CtlStreamFrame::Tailnet(ev) => Ok(ev.into()),
                other => Err(BackendError::Protocol {
                    message: format!("expected Tailnet stream frame, got {other:?}"),
                }),
            },
        ))
    }

    async fn set_tailnet_exit_node(&self, node: Option<&str>) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::SetTailnetExitNode {
            node: node.map(ToOwned::to_owned),
        })
        .await
    }

    async fn tailnet_config(&self) -> Result<TailnetConfig, BackendError> {
        match self.call(CtlRequest::TailnetConfig).await? {
            CtlResponse::TailnetConfig(cfg) => Ok(cfg),
            other => Err(frame::unexpected_response("TailnetConfig", &other)),
        }
    }

    async fn update_tailnet_config(
        &self,
        update: TailnetConfigUpdate,
    ) -> Result<TailnetConfig, BackendError> {
        match self
            .call(CtlRequest::UpdateTailnetConfig { update })
            .await?
        {
            CtlResponse::TailnetConfig(cfg) => Ok(cfg),
            other => Err(frame::unexpected_response("TailnetConfig", &other)),
        }
    }

    async fn tailnet_login(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::TailnetLogin).await
    }

    async fn tailnet_logout(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::TailnetLogout).await
    }

    async fn tailnet_ping(
        &self,
        addr: &str,
        timeout_ms: u32,
    ) -> Result<TailnetPingResult, BackendError> {
        match self
            .call(CtlRequest::TailnetPing {
                addr: addr.to_owned(),
                timeout_ms,
            })
            .await?
        {
            CtlResponse::TailnetPing(res) => Ok(res),
            other => Err(frame::unexpected_response("TailnetPing", &other)),
        }
    }

    async fn mitm_status(&self) -> Result<MitmStatus, BackendError> {
        match self.call(CtlRequest::MitmStatus).await? {
            CtlResponse::MitmStatus(status) => Ok(status),
            other => Err(frame::unexpected_response("MitmStatus", &other)),
        }
    }

    async fn set_mitm_capture(&self, enabled: bool) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::SetMitmCapture { enabled }).await
    }

    async fn mitm_generate_ca(&self) -> Result<MitmCaInfo, BackendError> {
        match self.call(CtlRequest::MitmGenerateCa).await? {
            CtlResponse::MitmCa(ca) => Ok(ca),
            other => Err(frame::unexpected_response("MitmCa", &other)),
        }
    }

    async fn mitm_config(&self) -> Result<MitmConfig, BackendError> {
        match self.call(CtlRequest::MitmConfig).await? {
            CtlResponse::MitmConfig(cfg) => Ok(cfg),
            other => Err(frame::unexpected_response("MitmConfig", &other)),
        }
    }

    async fn update_mitm_config(&self, config: MitmConfig) -> Result<MitmConfig, BackendError> {
        match self.call(CtlRequest::UpdateMitmConfig { config }).await? {
            CtlResponse::MitmConfig(cfg) => Ok(cfg),
            other => Err(frame::unexpected_response("MitmConfig", &other)),
        }
    }

    async fn mitm_validate_hostnames(
        &self,
        hostnames: Vec<String>,
    ) -> Result<Vec<MitmValidationIssue>, BackendError> {
        match self
            .call(CtlRequest::MitmValidateHostnames { hostnames })
            .await?
        {
            CtlResponse::MitmValidationIssues(issues) => Ok(issues),
            other => Err(frame::unexpected_response("MitmValidationIssues", &other)),
        }
    }

    async fn mitm_trust_check(&self) -> Result<MitmTrustCheck, BackendError> {
        match self.call(CtlRequest::MitmTrustCheck).await? {
            CtlResponse::MitmTrustCheck(check) => Ok(check),
            other => Err(frame::unexpected_response("MitmTrustCheck", &other)),
        }
    }

    async fn mitm_export_ca(&self, path: &str) -> Result<String, BackendError> {
        match self
            .call(CtlRequest::MitmExportCa {
                path: path.to_owned(),
            })
            .await?
        {
            CtlResponse::MitmExportedCa { path } => Ok(path),
            other => Err(frame::unexpected_response("MitmExportedCa", &other)),
        }
    }

    async fn mitm_modules(&self) -> Result<Vec<MitmModuleStatus>, BackendError> {
        match self.call(CtlRequest::MitmModules).await? {
            CtlResponse::MitmModules(modules) => Ok(modules),
            other => Err(frame::unexpected_response("MitmModules", &other)),
        }
    }

    async fn mitm_fetch_module(&self, name: Option<&str>) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::MitmFetchModule {
            name: name.map(ToOwned::to_owned),
        })
        .await
    }

    async fn mitm_run_script(&self, name: &str) -> Result<MitmScriptRunResult, BackendError> {
        match self
            .call(CtlRequest::MitmRunScript {
                name: name.to_owned(),
            })
            .await?
        {
            CtlResponse::MitmScriptOutput(output) => Ok(output),
            other => Err(frame::unexpected_response("MitmScriptOutput", &other)),
        }
    }

    async fn mitm_exchange_detail(
        &self,
        id: i64,
    ) -> Result<Option<MitmExchangeDetail>, BackendError> {
        match self.call(CtlRequest::MitmExchangeDetail { id }).await? {
            CtlResponse::MitmExchangeDetail(detail) => Ok(detail.map(|d| *d)),
            other => Err(frame::unexpected_response("MitmExchangeDetail", &other)),
        }
    }

    async fn mitm_exchange_body(
        &self,
        id: i64,
        response: bool,
    ) -> Result<Option<MitmBodyPreview>, BackendError> {
        match self
            .call(CtlRequest::MitmExchangeBody { id, response })
            .await?
        {
            CtlResponse::MitmExchangeBody(body) => Ok(body),
            other => Err(frame::unexpected_response("MitmExchangeBody", &other)),
        }
    }

    async fn start_engine(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::StartEngine).await
    }

    async fn stop_engine(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::StopEngine).await
    }

    async fn daemon_settings(&self) -> Result<DaemonSettings, BackendError> {
        match self.call(CtlRequest::GetDaemonSettings).await? {
            CtlResponse::DaemonSettings(settings) => Ok(settings),
            other => Err(frame::unexpected_response("DaemonSettings", &other)),
        }
    }

    async fn change_daemon_setting(
        &self,
        change: cordtui_domain::DaemonSetting,
    ) -> Result<DaemonSettings, BackendError> {
        match self
            .call(CtlRequest::ChangeDaemonSetting { change })
            .await?
        {
            CtlResponse::DaemonSettings(settings) => Ok(settings),
            other => Err(frame::unexpected_response("DaemonSettings", &other)),
        }
    }

    async fn set_daemon_settings(&self, settings: DaemonSettings) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::SetDaemonSettings { settings })
            .await
    }

    async fn core_memory_detail(&self) -> Result<CoreMemoryDetail, BackendError> {
        match self.call(CtlRequest::CoreMemoryDetail).await? {
            CtlResponse::CoreMemoryDetail(detail) => Ok(*detail),
            other => Err(frame::unexpected_response("CoreMemoryDetail", &other)),
        }
    }

    async fn release_core_memory(&self) -> Result<(), BackendError> {
        self.call_ack(CtlRequest::ReleaseCoreMemory).await
    }

    async fn export_backup(
        &self,
        request: BackupExportRequest,
    ) -> Result<BackupExportReport, BackendError> {
        match self.call(CtlRequest::BackupExport { request }).await? {
            CtlResponse::BackupExported(report) => Ok(report),
            other => Err(frame::unexpected_response("BackupExported", &other)),
        }
    }

    async fn inspect_backup(&self, path: &Path) -> Result<BackupInspectReport, BackendError> {
        match self
            .call(CtlRequest::BackupInspect {
                path: path.to_path_buf(),
            })
            .await?
        {
            CtlResponse::BackupInspected(report) => Ok(report),
            other => Err(frame::unexpected_response("BackupInspected", &other)),
        }
    }

    async fn restore_backup(
        &self,
        request: BackupRestoreRequest,
    ) -> Result<BackupRestoreReport, BackendError> {
        match self.call(CtlRequest::BackupRestore { request }).await? {
            CtlResponse::BackupRestored(report) => Ok(report),
            other => Err(frame::unexpected_response("BackupRestored", &other)),
        }
    }

    async fn config_overrides(&self) -> Result<ConfigOverrides, BackendError> {
        match self.call(CtlRequest::GetConfigOverrides).await? {
            CtlResponse::ConfigOverrides(cfg) => Ok(*cfg),
            other => Err(frame::unexpected_response("ConfigOverrides", &other)),
        }
    }

    async fn save_config_overrides(
        &self,
        overrides: ConfigOverrides,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        // 保存覆写后会触发 active.yaml 重建与慢超时热重载（CONFIG_APPLY_TIMEOUT），因此走慢 RPC 超时。
        match self
            .call_slow(CtlRequest::SaveConfigOverrides {
                overrides: Box::new(overrides),
            })
            .await?
        {
            CtlResponse::ConfigOverrideSaved(result) => Ok(*result),
            other => Err(frame::unexpected_response("ConfigOverrideSaved", &other)),
        }
    }

    async fn import_provider_yaml(
        &self,
        raw_yaml: String,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        match self
            .call_slow(CtlRequest::ImportProviderYaml { raw_yaml })
            .await?
        {
            CtlResponse::ConfigOverrideSaved(result) => Ok(*result),
            other => Err(frame::unexpected_response("ConfigOverrideSaved", &other)),
        }
    }
    async fn save_raw_overrides_checked(
        &self,
        expected: String,
        raw_yaml: String,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        match self
            .call_slow(CtlRequest::SaveRawOverridesYaml {
                raw_yaml,
                expected: Some(expected),
            })
            .await?
        {
            CtlResponse::ConfigOverrideSaved(result) => Ok(*result),
            other => Err(frame::unexpected_response("ConfigOverrideSaved", &other)),
        }
    }

    async fn save_raw_overrides_yaml(
        &self,
        raw_yaml: String,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        match self
            .call_slow(CtlRequest::SaveRawOverridesYaml {
                raw_yaml,
                expected: None,
            })
            .await?
        {
            CtlResponse::ConfigOverrideSaved(result) => Ok(*result),
            other => Err(frame::unexpected_response("ConfigOverrideSaved", &other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_custom_timeouts_separate_fast_and_slow_operations() {
        let default_backend = DaemonBackend::new(DaemonBackendConfig::default());
        assert_eq!(
            default_backend.request_timeout(),
            Duration::from_millis(DEFAULT_DAEMON_REQUEST_TIMEOUT_MS)
        );
        assert_eq!(
            default_backend.slow_request_timeout(),
            Duration::from_millis(DEFAULT_DAEMON_SLOW_REQUEST_TIMEOUT_MS)
        );
        let default_store = default_backend.profile_store();
        assert_eq!(
            default_store.request_timeout(),
            Duration::from_millis(10_000)
        );
        assert_eq!(
            default_store.slow_request_timeout(),
            Duration::from_millis(120_000)
        );

        // 用户显式调高普通请求超时超过 120s 时，慢操作超时不应被反向压低。
        let high_cfg = DaemonBackendConfig {
            request_timeout_ms: 180_000,
            ..DaemonBackendConfig::default()
        };
        let high_backend = DaemonBackend::new(high_cfg);
        assert_eq!(high_backend.request_timeout(), Duration::from_secs(180));
        assert_eq!(
            high_backend.slow_request_timeout(),
            Duration::from_secs(180)
        );

        // 显式覆写为 0 时钳制到至少 1ms，避免零超时异常。
        let custom_backend = default_backend.with_slow_request_timeout_ms(0);
        assert_eq!(
            custom_backend.slow_request_timeout(),
            Duration::from_millis(1)
        );
    }
}
