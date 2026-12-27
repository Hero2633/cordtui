//! `cordd` 与 `backend-daemon` 共享的纯领域控制面协议（零网络/文件系统 I/O）。
//! 通过 Unix Domain Socket 交换经 `CtlEnvelope` 封装的 JSON 帧，避免 `backend-daemon` 反向依赖 `cordd`。

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::backend::{BackendCapabilities, StreamEvent};
use crate::backup::{
    BackupExportReport, BackupExportRequest, BackupInspectReport, BackupRestoreReport,
    BackupRestoreRequest,
};
use crate::config_override::{ConfigOverrideSaveResult, ConfigOverrides};
use crate::error::BackendError;
use crate::model::*;
use crate::profile::{
    NodeSourcePage, NodeSyncEdit, NodeSyncResult, NodeSyncView, ProfileEntry, ProfileExportResult,
    ProfilePatch, ProfilePreview, ProfileUpdateBatch, ProfileValidationReport,
};
use crate::stats::{
    DnsQueryRecord, TrafficDetailReport, TrafficDimension, TrafficRange, TrafficStatsReport,
};

/// 控制面协议版本号（随破坏性变更递增）。
pub const CTL_PROTOCOL_VERSION: u32 = 1;

/// 可序列化控制面错误，与领域 `BackendError` 支持无损双向转换。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CtlError {
    Unauthorized {
        message: String,
    },
    Unreachable {
        message: String,
    },
    Protocol {
        message: String,
    },
    Rejected {
        #[serde(default)]
        status: Option<u16>,
        #[serde(default)]
        code: Option<String>,
        message: String,
    },
    Timeout {
        timeout_ms: u64,
    },
    Unsupported {
        capability: String,
    },
    StreamClosed {
        message: String,
    },
    Internal {
        message: String,
    },
}

impl From<BackendError> for CtlError {
    fn from(err: BackendError) -> Self {
        match err {
            BackendError::Unauthorized { message } => Self::Unauthorized { message },
            BackendError::Unreachable { message } => Self::Unreachable { message },
            BackendError::Protocol { message } => Self::Protocol { message },
            BackendError::Rejected {
                status,
                code,
                message,
            } => Self::Rejected {
                status,
                code,
                message,
            },
            BackendError::Timeout { timeout_ms } => Self::Timeout { timeout_ms },
            BackendError::Unsupported(capability) => Self::Unsupported {
                capability: capability.to_owned(),
            },
            BackendError::StreamClosed { message } => Self::StreamClosed { message },
            BackendError::Internal { message } => Self::Internal { message },
        }
    }
}

/// 将控制面传回的未知/已知能力名映射为 `&'static str`，保留常见能力标识且不泄露内存。
fn static_capability_label(capability: &str) -> &'static str {
    match capability {
        "core runtime info" => "core runtime info",
        "capture overview" => "capture overview",
        "dns watch" => "dns watch",
        "recent dns queries" => "recent dns queries",
        "proxy watch" => "proxy watch",
        "persistent traffic report" => "persistent traffic report",
        "traffic detail report" => "traffic detail report",
        "geo status" => "geo status",
        "geo update item" => "geo update item",
        "geo url override" => "geo url override",
        "rule provider preview" => "rule provider preview",
        "tailnet" => "tailnet",
        "tailnet watch" => "tailnet watch",
        "tailnet exit node" => "tailnet exit node",
        "tailnet config" => "tailnet config",
        "tailnet login" => "tailnet login",
        "tailnet logout" => "tailnet logout",
        "tailnet ping" => "tailnet ping",
        "mitm" => "mitm",
        "mitm capture" => "mitm capture",
        "mitm ca generation" => "mitm ca generation",
        "mitm config" => "mitm config",
        "mitm validate" => "mitm validate",
        "mitm trust check" => "mitm trust check",
        "mitm export ca" => "mitm export ca",
        "mitm modules" => "mitm modules",
        "mitm fetch module" => "mitm fetch module",
        "mitm run script" => "mitm run script",
        "mitm exchange detail" => "mitm exchange detail",
        "mitm exchange body" => "mitm exchange body",
        "engine control" => "engine control",
        "daemon settings" => "daemon settings",
        "core memory detail" => "core memory detail",
        "core release memory" => "core release memory",
        "backup & restore" => "backup & restore",
        "config overrides" => "config overrides",
        "profile edit" => "profile edit",
        "profile reorder" => "profile reorder",
        "profile preview" => "profile preview",
        "profile export" => "profile export",
        "exit ip probe" => "exit ip probe",
        "manual selection" => "manual selection",
        "unfix" => "unfix",
        "rule disable" => "rule disable",
        "reload" => "reload",
        "mixed-port is disabled" => "mixed-port is disabled",
        _ => "daemon capability",
    }
}

impl From<CtlError> for BackendError {
    fn from(err: CtlError) -> Self {
        match err {
            CtlError::Unauthorized { message } => Self::Unauthorized { message },
            CtlError::Unreachable { message } => Self::Unreachable { message },
            CtlError::Protocol { message } => Self::Protocol { message },
            CtlError::Rejected {
                status,
                code,
                message,
            } => Self::Rejected {
                status,
                code,
                message,
            },
            CtlError::Timeout { timeout_ms } => Self::Timeout { timeout_ms },
            CtlError::Unsupported { capability } => {
                Self::Unsupported(static_capability_label(&capability))
            }
            CtlError::StreamClosed { message } => Self::StreamClosed { message },
            CtlError::Internal { message } => Self::Internal { message },
        }
    }
}

/// 控制面按需流类型标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "stream", rename_all = "snake_case")]
pub enum CtlStreamKind {
    Changes,
    Traffic,
    Memory,
    Connections,
    Logs { level: LogLevel },
    Dns,
    Proxies,
    Tailnet,
}

/// 可序列化流事件封装，与 `StreamEvent<T>` 双向等价。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum CtlStreamEvent<T> {
    Data { payload: T },
    Reconnecting { attempt: u32, reason: String },
    ResyncRequired,
    Closed { error: Option<String> },
}

impl<T> From<StreamEvent<T>> for CtlStreamEvent<T> {
    fn from(event: StreamEvent<T>) -> Self {
        match event {
            StreamEvent::Data(payload) => Self::Data { payload },
            StreamEvent::Reconnecting { attempt, reason } => Self::Reconnecting { attempt, reason },
            StreamEvent::ResyncRequired => Self::ResyncRequired,
            StreamEvent::Closed { error } => Self::Closed { error },
        }
    }
}

impl<T> From<CtlStreamEvent<T>> for StreamEvent<T> {
    fn from(event: CtlStreamEvent<T>) -> Self {
        match event {
            CtlStreamEvent::Data { payload } => Self::Data(payload),
            CtlStreamEvent::Reconnecting { attempt, reason } => {
                Self::Reconnecting { attempt, reason }
            }
            CtlStreamEvent::ResyncRequired => Self::ResyncRequired,
            CtlStreamEvent::Closed { error } => Self::Closed { error },
        }
    }
}

/// 带类型标签的流帧载荷，供多路复用连接上的流推送使用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stream", content = "frame", rename_all = "snake_case")]
pub enum CtlStreamFrame {
    Changes(CtlStreamEvent<()>),
    Traffic(CtlStreamEvent<TrafficSample>),
    Memory(CtlStreamEvent<MemorySample>),
    Connections(CtlStreamEvent<ConnectionSnapshot>),
    Logs(CtlStreamEvent<LogEntry>),
    Dns(CtlStreamEvent<DnsQueryRecord>),
    Proxies(CtlStreamEvent<ProxyCatalog>),
    Tailnet(CtlStreamEvent<TailnetStatus>),
}

/// 控制面请求枚举：完整覆盖 `CoreBackend` 全部 unary 方法、`ProfileStore` 全部方法及流管理。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum CtlRequest {
    // 能力协商与运行态
    GetCapabilities,
    SystemProxyChanged,
    Version,
    RuntimeInfo,
    General,
    PatchGeneral {
        patch: GeneralPatch,
    },
    ReloadConfig {
        source: ConfigReloadSource,
    },
    StartEngine,
    StopEngine,

    // 策略组与延迟测试
    Proxies,
    SelectProxy {
        group: String,
        proxy: String,
    },
    UnfixProxy {
        group: String,
    },
    TestProxyDelay {
        proxy: String,
        url: String,
        timeout_ms: u32,
    },
    TestGroupDelay {
        group: String,
        url: String,
        timeout_ms: u32,
    },

    // 连接、规则、资源与 DNS
    ConnectionsSnapshot,
    CloseConnection {
        id: String,
    },
    CloseAllConnections,
    Rules,
    SetRulesDisabled {
        toggles: HashMap<usize, bool>,
    },
    Providers,
    UpdateProxyProvider {
        name: String,
    },
    HealthcheckProxyProvider {
        name: String,
    },
    UpdateRuleProvider {
        name: String,
    },
    PreviewRuleProvider {
        name: String,
    },
    UpdateGeo,
    GeoStatus,
    UpdateGeoItem {
        kind: GeoAssetKind,
    },
    SetGeoUrlOverride {
        kind: GeoAssetKind,
        url: Option<String>,
    },
    DnsQuery {
        name: String,
        record_type: String,
    },
    FlushDnsCache,
    FlushFakeipCache,

    // 探针与扩展能力
    ProbeExitIp,
    RefreshExitIp,
    ProbeServiceDelay {
        target: ServiceProbeTarget,
        timeout_ms: u32,
    },
    LocalIntranetIp,
    CaptureOverview,
    RecentDnsQueries {
        limit: usize,
    },
    TrafficReport {
        range: TrafficRange,
        period_offset: i32,
        #[serde(default)]
        bucket_index: Option<usize>,
    },
    TrafficItemDetail {
        dimension: TrafficDimension,
        name: String,
        range: TrafficRange,
        period_offset: i32,
        #[serde(default)]
        bucket_index: Option<usize>,
    },
    TailnetStatus,
    SetTailnetExitNode {
        node: Option<String>,
    },
    TailnetConfig,
    UpdateTailnetConfig {
        update: TailnetConfigUpdate,
    },
    TailnetLogin,
    TailnetLogout,
    TailnetPing {
        addr: String,
        timeout_ms: u32,
    },
    MitmStatus,
    SetMitmCapture {
        enabled: bool,
    },
    MitmGenerateCa,
    MitmConfig,
    UpdateMitmConfig {
        config: MitmConfig,
    },
    MitmValidateHostnames {
        hostnames: Vec<String>,
    },
    MitmTrustCheck,
    MitmExportCa {
        path: String,
    },
    MitmModules,
    MitmFetchModule {
        name: Option<String>,
    },
    MitmRunScript {
        name: String,
    },
    MitmExchangeDetail {
        id: i64,
    },
    MitmExchangeBody {
        id: i64,
        response: bool,
    },
    GetDaemonSettings,
    ChangeDaemonSetting {
        change: DaemonSetting,
    },
    SetDaemonSettings {
        settings: DaemonSettings,
    },
    CoreMemoryDetail,
    ReleaseCoreMemory,

    // 本地备份与恢复
    BackupExport {
        request: BackupExportRequest,
    },
    BackupInspect {
        path: PathBuf,
    },
    BackupRestore {
        request: BackupRestoreRequest,
    },

    // 核心配置覆写（General / Network / TUN / DNS / Sniffer / NTP + 原始 YAML）
    GetConfigOverrides,
    SaveConfigOverrides {
        overrides: Box<ConfigOverrides>,
    },
    ImportProviderYaml {
        raw_yaml: String,
    },
    SaveRawOverridesYaml {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected: Option<String>,
        raw_yaml: String,
    },

    // ProfileStore 远程代理
    ProfileList,
    ProfileNodeSyncGet {
        id: String,
    },
    ProfileNodeSyncSources {
        source: Option<String>,
        offset: usize,
        limit: usize,
    },
    ProfileNodeSyncPreview {
        id: String,
        sources: Vec<String>,
    },
    ProfileNodeSyncSave {
        id: String,
        edit: NodeSyncEdit,
    },
    ProfileNodeSyncRun {
        id: String,
        local: Option<String>,
    },
    ProfileUpdateBatch {
        ids: Vec<String>,
    },
    ProfileImportUrl {
        name: String,
        url: String,
    },
    ProfileImportLocalFile {
        name: String,
        path: PathBuf,
    },
    ProfileUpdate {
        id: String,
    },
    ProfileDeletePreview {
        id: String,
    },
    ProfileDeleteConfirmed {
        id: String,
        version: String,
    },
    ProfileDelete {
        id: String,
    },
    ProfileValidate {
        id: String,
    },
    ProfileActivate {
        id: String,
    },
    ProfileBuildActiveConfig {
        id: String,
    },
    ProfileUpdateMeta {
        id: String,
        patch: ProfilePatch,
    },
    ProfileReorder {
        ordered_ids: Vec<String>,
    },
    ProfileExtension {
        id: String,
        content: Option<String>,
    },
    /// 使用单独的方法，旧服务不会忽略前置条件并覆盖别人的更改。
    ProfileSaveExtension {
        id: String,
        expected: String,
        content: String,
    },
    ProfileLinks {
        id: String,
    },
    ProfilePreview {
        id: String,
    },
    ProfileExportYaml {
        id: String,
        path: PathBuf,
    },

    // 按需流订阅管理
    Subscribe {
        kind: CtlStreamKind,
    },
    Unsubscribe {
        stream_id: u64,
    },
}

/// 控制面响应枚举：覆盖所有单次 RPC 响应、流确认、异步流帧与结构化错误。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", content = "data", rename_all = "snake_case")]
pub enum CtlResponse {
    Ack,
    Capabilities(BackendCapabilities),
    Version(CoreVersion),
    RuntimeInfo(CoreRuntimeInfo),
    General(GeneralConfig),
    Proxies(ProxyCatalog),
    ProxyDelay {
        delay_ms: u32,
    },
    GroupDelays {
        delays: HashMap<String, u32>,
    },
    Connections(ConnectionSnapshot),
    Rules(Vec<RuleItem>),
    Providers(ProviderCatalog),
    GeoStatus(GeoStatus),
    RuleSetPreview(RuleSetPreview),
    DnsQuery(DnsQueryResult),
    ExitIp(ExitIpInfo),
    ServiceProbe(ServiceProbeResult),
    IntranetIp {
        ip: Option<String>,
    },
    CaptureOverview(CaptureOverview),
    RecentDnsQueries(Vec<DnsQueryRecord>),
    TrafficReport(TrafficStatsReport),
    TrafficItemDetail(TrafficDetailReport),
    TailnetStatus(TailnetStatus),
    TailnetConfig(TailnetConfig),
    TailnetPing(TailnetPingResult),
    MitmStatus(MitmStatus),
    MitmCa(MitmCaInfo),
    MitmConfig(MitmConfig),
    MitmValidationIssues(Vec<MitmValidationIssue>),
    MitmTrustCheck(MitmTrustCheck),
    MitmExportedCa {
        path: String,
    },
    MitmModules(Vec<MitmModuleStatus>),
    MitmScriptOutput(MitmScriptRunResult),
    MitmExchangeDetail(Option<Box<MitmExchangeDetail>>),
    MitmExchangeBody(Option<MitmBodyPreview>),
    DaemonSettings(DaemonSettings),
    CoreMemoryDetail(Box<CoreMemoryDetail>),
    BackupExported(BackupExportReport),
    BackupInspected(BackupInspectReport),
    BackupRestored(BackupRestoreReport),
    ConfigOverrides(Box<ConfigOverrides>),
    ConfigOverrideSaved(Box<ConfigOverrideSaveResult>),
    Profiles(Vec<ProfileEntry>),
    ProfileDeleteImpact(Option<crate::NodeSyncImpact>),
    ProfileNodeSyncView(NodeSyncView),
    ProfileNodeSyncSources(NodeSourcePage),
    ProfileNodeSyncResult(NodeSyncResult),
    ProfileUpdateBatch(ProfileUpdateBatch),
    Profile(ProfileEntry),
    ProfileValidation(ProfileValidationReport),
    ProfileText(String),
    ProfilePreview(ProfilePreview),
    ProfileExported(ProfileExportResult),
    ActiveConfig {
        source: ConfigReloadSource,
        report: ProfileValidationReport,
    },
    Subscribed {
        stream_id: u64,
        kind: CtlStreamKind,
    },
    StreamFrame {
        stream_id: u64,
        frame: CtlStreamFrame,
    },
    Error(CtlError),
}

/// 控制面双向消息方向包装。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "direction", content = "body", rename_all = "snake_case")]
pub enum CtlMessage {
    Request(CtlRequest),
    Response(CtlResponse),
}

/// 控制面顶层协议信封（带协议版本号与请求关联 ID）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CtlEnvelope {
    pub version: u32,
    pub id: u64,
    pub message: CtlMessage,
}

impl CtlEnvelope {
    pub fn request(id: u64, req: CtlRequest) -> Self {
        Self {
            version: CTL_PROTOCOL_VERSION,
            id,
            message: CtlMessage::Request(req),
        }
    }

    pub fn response(id: u64, resp: CtlResponse) -> Self {
        Self {
            version: CTL_PROTOCOL_VERSION,
            id,
            message: CtlMessage::Response(resp),
        }
    }

    pub fn error(id: u64, err: impl Into<CtlError>) -> Self {
        Self::response(id, CtlResponse::Error(err.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::{BackupScope, RestoreStrategy};
    use crate::profile::ValidationWarning;

    #[test]
    fn subscription_schedule_distinguishes_inherit_from_legacy_null() {
        use crate::ProfilePatch;
        for auto in [None, Some(None), Some(Some(false)), Some(Some(true))] {
            for minutes in [None, Some(None), Some(Some(60))] {
                let patch = ProfilePatch {
                    auto_update: auto,
                    auto_update_interval_minutes: minutes,
                    ..Default::default()
                };
                let wire = serde_json::to_string(&patch).unwrap();
                assert_eq!(serde_json::from_str::<ProfilePatch>(&wire).unwrap(), patch);
            }
        }
        let old: ProfilePatch =
            serde_json::from_str(r#"{"auto_update":null,"auto_update_interval_minutes":null}"#)
                .unwrap();
        assert_eq!(old, ProfilePatch::default());
    }

    #[test]
    fn ctl_error_roundtrips_all_backend_error_variants() {
        let cases = vec![
            BackendError::Unauthorized {
                message: "bad token".into(),
            },
            BackendError::Unreachable {
                message: "socket refused".into(),
            },
            BackendError::Protocol {
                message: "malformed frame".into(),
            },
            BackendError::Rejected {
                status: Some(422),
                code: Some("invalid_yaml".into()),
                message: "syntax error".into(),
            },
            BackendError::Timeout { timeout_ms: 3000 },
            BackendError::Unsupported("dns watch"),
            BackendError::StreamClosed {
                message: "eof".into(),
            },
            BackendError::Internal {
                message: "unexpected".into(),
            },
        ];

        for orig in cases {
            let ctl: CtlError = orig.clone().into();
            let encoded = serde_json::to_string(&ctl).expect("serialize CtlError");
            let decoded: CtlError = serde_json::from_str(&encoded).expect("deserialize CtlError");
            assert_eq!(decoded, ctl);
            let back: BackendError = decoded.into();
            assert_eq!(back, orig);
        }

        // 未知能力字符串安全回退到静态默认标签。
        let unknown = CtlError::Unsupported {
            capability: "future_feature".into(),
        };
        let back: BackendError = unknown.into();
        assert_eq!(back, BackendError::Unsupported("daemon capability"));
    }

    #[test]
    fn ctl_envelope_roundtrips_requests_responses_and_stream_frames() {
        let requests = vec![
            CtlRequest::GetCapabilities,
            CtlRequest::RuntimeInfo,
            CtlRequest::StartEngine,
            CtlRequest::StopEngine,
            CtlRequest::PatchGeneral {
                patch: GeneralPatch {
                    mode: Some(TunnelMode::Global),
                    ..GeneralPatch::default()
                },
            },
            CtlRequest::ReloadConfig {
                source: ConfigReloadSource::Path(PathBuf::from("runtime/active.yaml")),
            },
            CtlRequest::SelectProxy {
                group: "PROXY".into(),
                proxy: "HK-01".into(),
            },
            CtlRequest::SetRulesDisabled {
                toggles: HashMap::from([(0, true), (2, false)]),
            },
            CtlRequest::ProbeServiceDelay {
                target: ServiceProbeTarget {
                    name: "Example".into(),
                    url: "https://example.com".into(),
                },
                timeout_ms: 5000,
            },
            CtlRequest::TrafficReport {
                range: TrafficRange::Week,
                period_offset: -1,
                bucket_index: Some(2),
            },
            CtlRequest::TrafficItemDetail {
                dimension: TrafficDimension::Apps,
                name: "curl".into(),
                range: TrafficRange::Day,
                period_offset: 0,
                bucket_index: None,
            },
            CtlRequest::GeoStatus,
            CtlRequest::UpdateGeoItem {
                kind: GeoAssetKind::Mmdb,
            },
            CtlRequest::SetGeoUrlOverride {
                kind: GeoAssetKind::Geosite,
                url: Some("https://example.com/geosite.dat".into()),
            },
            CtlRequest::PreviewRuleProvider {
                name: "direct-rules".into(),
            },
            CtlRequest::SetTailnetExitNode {
                node: Some("exit-node-1".into()),
            },
            CtlRequest::SetMitmCapture { enabled: true },
            CtlRequest::MitmGenerateCa,
            CtlRequest::MitmConfig,
            CtlRequest::UpdateMitmConfig {
                config: MitmConfig {
                    enable: true,
                    hostname: vec!["api.example.com".into(), "-skip.example.com".into()],
                    skip_server_cert_verify: true,
                    auto_quic_block: false,
                    h2: true,
                    decrypt_untrusted: false,
                },
            },
            CtlRequest::MitmValidateHostnames {
                hostnames: vec!["example.com".into()],
            },
            CtlRequest::MitmTrustCheck,
            CtlRequest::MitmExportCa {
                path: "/tmp/cordtui-mitm-ca.pem".into(),
            },
            CtlRequest::MitmModules,
            CtlRequest::MitmFetchModule {
                name: Some("demo-mod".into()),
            },
            CtlRequest::MitmRunScript {
                name: "demo-script".into(),
            },
            CtlRequest::MitmExchangeDetail { id: 1 },
            CtlRequest::MitmExchangeBody {
                id: 1,
                response: true,
            },
            CtlRequest::GetDaemonSettings,
            CtlRequest::SetDaemonSettings {
                settings: DaemonSettings {
                    subscription_update_interval_secs: 21_600,
                    geo_auto_update: true,
                    geo_update_interval_hours: 12,
                },
            },
            CtlRequest::CoreMemoryDetail,
            CtlRequest::ReleaseCoreMemory,
            CtlRequest::BackupExport {
                request: BackupExportRequest {
                    path: PathBuf::from("backups/cordtui-backup.json"),
                    scope: BackupScope::all(),
                },
            },
            CtlRequest::BackupInspect {
                path: PathBuf::from("backups/cordtui-backup.json"),
            },
            CtlRequest::BackupRestore {
                request: BackupRestoreRequest {
                    path: PathBuf::from("backups/cordtui-backup.json"),
                    scope: BackupScope {
                        profiles: true,
                        overrides: false,
                        daemon_settings: true,
                    },
                    strategy: RestoreStrategy::Merge,
                },
            },
            CtlRequest::ProfileImportLocalFile {
                name: "local".into(),
                path: PathBuf::from("sample.yaml"),
            },
            CtlRequest::ProfileBuildActiveConfig {
                id: "profile-1".into(),
            },
            CtlRequest::ProfileUpdateMeta {
                id: "profile-1".into(),
                patch: ProfilePatch {
                    name: Some("Renamed".into()),
                    auto_update: Some(Some(true)),
                    auto_update_interval_minutes: Some(Some(30)),
                    ..ProfilePatch::default()
                },
            },
            CtlRequest::ProfileReorder {
                ordered_ids: vec!["profile-2".into(), "profile-1".into()],
            },
            CtlRequest::ProfilePreview {
                id: "profile-1".into(),
            },
            CtlRequest::ProfileExportYaml {
                id: "profile-1".into(),
                path: PathBuf::from("exports/profile-1.yaml"),
            },
            CtlRequest::Subscribe {
                kind: CtlStreamKind::Logs {
                    level: LogLevel::Warning,
                },
            },
            CtlRequest::Unsubscribe { stream_id: 42 },
        ];

        for (idx, req) in requests.into_iter().enumerate() {
            let env = CtlEnvelope::request(idx as u64 + 1, req);
            let raw = serde_json::to_string(&env).expect("serialize request envelope");
            let parsed: CtlEnvelope =
                serde_json::from_str(&raw).expect("deserialize request envelope");
            assert_eq!(parsed, env);
            assert_eq!(parsed.version, CTL_PROTOCOL_VERSION);
        }

        let responses = vec![
            CtlResponse::Ack,
            CtlResponse::Capabilities(BackendCapabilities::daemon_native()),
            CtlResponse::RuntimeInfo(CoreRuntimeInfo {
                engine_state: "running".into(),
                started_at_unix: Some(1_700_000_000),
                faults: vec![],
                config_seq: 7,
                backend_mode: "daemon".into(),
                capabilities: BackendCapabilities::daemon_native(),
                has_active_profile: true,
                ..Default::default()
            }),
            CtlResponse::DaemonSettings(DaemonSettings {
                subscription_update_interval_secs: 43_200,
                geo_auto_update: false,
                geo_update_interval_hours: 24,
            }),
            CtlResponse::CoreMemoryDetail(Box::new(CoreMemoryDetail {
                rss_bytes: 64 * 1024 * 1024,
                rss_anon_bytes: Some(32 * 1024 * 1024),
                dns_main_cache: Some(MemoryBudget {
                    used: 120,
                    limit: 4096,
                }),
                tailscale_go_bytes: Some(4 * 1024 * 1024),
                runtime_workers: Some(4),
                ..CoreMemoryDetail::default()
            })),
            CtlResponse::CaptureOverview(CaptureOverview {
                http_requests: 120,
                failed_requests: 3,
                total_closed_connections: 98,
                mitm_enabled: true,
            }),
            CtlResponse::TailnetStatus(TailnetStatus {
                network: "tailscale".into(),
                state: TailnetState::Running,
                login_state: TailnetLoginState::Idle,
                login_url: None,
                login_error: None,
                error: None,
                name: Some("node-a".into()),
                own_ips: vec!["100.64.0.1".into()],
                exit_node: Some("exit-1".into()),
                peers: vec![TailnetPeer {
                    id: "peer-1".into(),
                    name: "exit-1".into(),
                    dns_name: "exit-1.example.ts.net".into(),
                    ips: vec!["100.64.0.2".into()],
                    os: "linux".into(),
                    online: true,
                    active: true,
                    direct: true,
                    relay: None,
                    exit_node: true,
                    exit_node_option: true,
                    last_seen: 0,
                    key_expiry: 0,
                    routes: vec!["10.0.0.0/24".into()],
                    rx_bytes: 1024,
                    tx_bytes: 2048,
                }],
            }),
            CtlResponse::TailnetConfig(TailnetConfig {
                enable: true,
                hostname: "node-a".into(),
                has_auth_key: true,
                inbound: TailnetInboundPorts {
                    tcp: vec![22],
                    udp: vec![41641],
                },
                configured: true,
                ..TailnetConfig::default()
            }),
            CtlResponse::TailnetPing(TailnetPingResult {
                addr: "100.64.0.2".into(),
                latency_us: 12_340,
                path: TailnetPingPath::Direct,
                via: "203.0.113.5:41641".into(),
            }),
            CtlResponse::MitmStatus(MitmStatus {
                capture_enabled: true,
                total_exchanges: 12,
                failed_exchanges: 1,
                ca: Some(MitmCaInfo {
                    installed: true,
                    subject: Some("CN=cordtui-mitm".into()),
                    fingerprint: Some("ab:cd".into()),
                    not_before: Some("2025-01-01T00:00:00Z".into()),
                    not_after: Some("2030-01-01T00:00:00Z".into()),
                    pem: Some(
                        "-----BEGIN CERTIFICATE-----\nDEMO\n-----END CERTIFICATE-----\n".into(),
                    ),
                }),
                recent_exchanges: vec![MitmExchangeSummary {
                    id: "ex-1".into(),
                    method: "GET".into(),
                    host: "example.com".into(),
                    path: "/api".into(),
                    status: Some(200),
                    duration_ms: Some(45),
                    timestamp: Some("2025-01-01T00:00:00Z".into()),
                    error: None,
                    connection_id: Some(1),
                    rewritten: false,
                    content_type: Some("application/json".into()),
                    request_size: 128,
                    response_size: 512,
                }],
            }),
            CtlResponse::ActiveConfig {
                source: ConfigReloadSource::Path(PathBuf::from("runtime/active.yaml")),
                report: ProfileValidationReport {
                    warnings: vec![ValidationWarning {
                        level: "warning".into(),
                        code: "W001".into(),
                        path: "dns".into(),
                        message: "sample warning".into(),
                    }],
                },
            },
            CtlResponse::Subscribed {
                stream_id: 9,
                kind: CtlStreamKind::Dns,
            },
            CtlResponse::StreamFrame {
                stream_id: 9,
                frame: CtlStreamFrame::Dns(CtlStreamEvent::from(StreamEvent::Data(
                    DnsQueryRecord {
                        id: 1,
                        domain: "example.com".into(),
                        record_type: "A".into(),
                        answers: vec!["192.0.2.1".into()],
                        delay_ms: 12,
                        cached: false,
                        route_tag: "DIRECT".into(),
                        timestamp_rfc3339: "2025-01-01T00:00:00Z".into(),
                    },
                ))),
            },
            CtlResponse::StreamFrame {
                stream_id: 10,
                frame: CtlStreamFrame::Connections(CtlStreamEvent::ResyncRequired),
            },
            CtlResponse::StreamFrame {
                stream_id: 11,
                frame: CtlStreamFrame::Traffic(CtlStreamEvent::Reconnecting {
                    attempt: 2,
                    reason: "core restart".into(),
                }),
            },
            CtlResponse::StreamFrame {
                stream_id: 12,
                frame: CtlStreamFrame::Tailnet(CtlStreamEvent::Closed {
                    error: Some("stopped".into()),
                }),
            },
            CtlResponse::Error(BackendError::Timeout { timeout_ms: 1500 }.into()),
        ];

        for (idx, resp) in responses.into_iter().enumerate() {
            let env = CtlEnvelope::response(idx as u64 + 100, resp);
            let raw = serde_json::to_string(&env).expect("serialize response envelope");
            let parsed: CtlEnvelope =
                serde_json::from_str(&raw).expect("deserialize response envelope");
            assert_eq!(parsed, env);
        }
    }

    #[test]
    fn stream_event_converts_losslessly_with_ctl_stream_event() {
        let events = vec![
            StreamEvent::Data(TrafficSample {
                up_bytes_per_sec: 128,
                down_bytes_per_sec: 512,
            }),
            StreamEvent::Reconnecting {
                attempt: 3,
                reason: "retry".into(),
            },
            StreamEvent::ResyncRequired,
            StreamEvent::Closed { error: None },
            StreamEvent::Closed {
                error: Some("broken pipe".into()),
            },
        ];
        for ev in events {
            let wire = CtlStreamEvent::from(ev.clone());
            let back = StreamEvent::from(wire);
            assert_eq!(back, ev);
        }
    }
}
