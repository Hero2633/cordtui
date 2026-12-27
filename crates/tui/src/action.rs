//! TEA（Elm 架构）核心消息类型：`Action`、`BackendEvent`、`Effect` 与弹窗状态。

use std::collections::HashMap;

use cordtui_domain::{
    BackendError, BackupExportReport, BackupExportRequest, BackupInspectReport,
    BackupRestoreReport, BackupRestoreRequest, BackupScope, CaptureOverview,
    ConfigOverrideSaveResult, ConfigOverrides, ConfigReloadSource, ConnectionSnapshot,
    CoreMemoryDetail, CoreRuntimeInfo, CoreVersion, DaemonSettings, DnsQueryRecord, DnsQueryResult,
    ExitIpInfo, GeneralConfig, GeneralPatch, GeoAssetKind, GeoStatus, LogEntry, LogLevel,
    MemorySample, MitmBodyPreview, MitmCaInfo, MitmConfig, MitmExchangeDetail, MitmModuleStatus,
    MitmScriptRunResult, MitmStatus, MitmTrustCheck, MitmValidationIssue, ProfileEntry,
    ProfileExportResult, ProfilePatch, ProfilePreview, ProfileValidationReport, ProviderCatalog,
    ProxyCatalog, RestoreStrategy, RuleItem, RuleSetPreview, ServiceProbeResult,
    ServiceProbeTarget, StreamEvent, SystemProxyStatus, TailnetConfig, TailnetConfigUpdate,
    TailnetPingResult, TailnetStatus, TrafficDetailReport, TrafficDimension, TrafficRange,
    TrafficSample, TrafficStatsReport, TunnelMode, UiLanguage, ValidationWarning,
};

use crate::hit_map::ScrollRegion;

/// FlClash 1:1 对应的 6 大主页面导航（快捷键 `1`~`6`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Dashboard,
    Proxies,
    Profiles,
    Requests,
    Traffic,
    Tools,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Dashboard,
        Tab::Proxies,
        Tab::Profiles,
        Tab::Requests,
        Tab::Traffic,
        Tab::Tools,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Dashboard => 0,
            Self::Proxies => 1,
            Self::Profiles => 2,
            Self::Requests => 3,
            Self::Traffic => 4,
            Self::Tools => 5,
        }
    }

    pub fn from_number(num: u8) -> Option<Self> {
        match num {
            1 => Some(Self::Dashboard),
            2 => Some(Self::Proxies),
            3 => Some(Self::Profiles),
            4 => Some(Self::Requests),
            5 => Some(Self::Traffic),
            6 => Some(Self::Tools),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "1  Dashboard",
            Self::Proxies => "2  Proxies",
            Self::Profiles => "3  Profiles",
            Self::Requests => "4  Requests",
            Self::Traffic => "5  Traffic",
            Self::Tools => "6  Tools",
        }
    }
}

/// Dashboard 左下卡片 3 胶囊切换（实时连接 / 最近请求 / DNS 查询）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DashboardActivityTab {
    #[default]
    LiveConnections,
    RecentRequests,
    DnsQueries,
}

/// Requests 左栏三段切换（连接 / HTTP / DNS）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum RequestsLeftTab {
    #[default]
    Connections,
    Http,
    Dns,
}

impl RequestsLeftTab {
    pub fn next(self) -> Self {
        match self {
            Self::Connections => Self::Http,
            Self::Http => Self::Dns,
            Self::Dns => Self::Connections,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Connections => Self::Dns,
            Self::Http => Self::Connections,
            Self::Dns => Self::Http,
        }
    }

    pub fn toggle(self) -> Self {
        self.next()
    }
}

/// Tools 页面分组主菜单与二级子页枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ToolsSubpage {
    #[default]
    Menu,
    Resources,
    Network,
    Dns,
    Logs,
    Tailscale,
    MitmCapture,
    MitmCertificate,
    MitmModules,
    MitmHostnames,
    MitmOptions,
    Theme,
    Keybindings,
    About,
    Backup,
    General,
    Tun,
    Sniffer,
    Ntp,
}

/// Tools -> DNS 子页顶部分段页签（保留实时缓存/查询 + 4 组 31 项覆写配置）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DnsTab {
    #[default]
    Live,
    Core,
    FakeIp,
    Nameserver,
    FallbackFilter,
}

impl DnsTab {
    pub const ALL: [Self; 5] = [
        Self::Live,
        Self::Core,
        Self::FakeIp,
        Self::Nameserver,
        Self::FallbackFilter,
    ];

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// 统一核心配置覆写字段标识（对应 `overrides.yaml` 中 General / Network / TUN / DNS / Sniffer / NTP 各键）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverrideField {
    // General (24)
    GenMixedPort,
    GenPort,
    GenSocksPort,
    GenRedirPort,
    GenTproxyPort,
    GenAllowLan,
    GenBindAddress,
    GenIpv6,
    GenTcpConcurrent,
    GenUnifiedDelay,
    GenFindProcessMode,
    GenGlobalUa,
    GenAppendSystemDns,
    GenHosts,
    GenAuthentication,
    GenSkipAuthPrefixes,
    GenTestUrl,
    GenDelayTestTimeout,
    GenCloseConnections,
    GenTrafficStatistics,
    GenOnlyStatisticsProxy,
    GenOpenLogs,
    GenCheckCertificate,
    GenLogLevel,

    // Network (6)
    NetRoutingMark,
    NetInterfaceName,
    NetDisableKeepAlive,
    NetKeepAliveIdle,
    NetKeepAliveInterval,
    NetBypassDomain,

    // TUN (5 基础 + 14 关键覆写 = 19)
    TunEnable,
    TunDevice,
    TunStack,
    TunAutoRoute,
    TunAutoDetectInterface,
    TunMtu,
    TunCongestionController,
    TunStrictRoute,
    TunRouteAddress,
    TunRouteExcludeAddress,
    TunDnsHijack,
    TunUdpTimeout,
    TunDisableIcmpForwarding,
    TunIncludeInterface,
    TunExcludeInterface,
    TunIncludeUid,
    TunExcludeUid,
    TunExcludeSrcPort,
    TunExcludeDstPort,

    // DNS Core (12)
    DnsEnable,
    DnsListen,
    DnsListenRoutingMark,
    DnsUseHosts,
    DnsUseSystemHosts,
    DnsIpv6,
    DnsIpv6Timeout,
    DnsRespectRules,
    DnsPreferH3,
    DnsCacheAlgorithm,
    DnsCacheMaxSize,
    DnsEnhancedMode,

    // DNS Fake-IP (5)
    DnsFakeIpRange,
    DnsFakeIpRange6,
    DnsFakeIpFilter,
    DnsFakeIpFilterMode,
    DnsFakeIpTtl,

    // DNS Nameserver (9)
    DnsDefaultNameserver,
    DnsNameserverPolicy,
    DnsNameserver,
    DnsFallback,
    DnsFallbackLazyQuery,
    DnsProxyServerNameserver,
    DnsProxyServerNameserverPolicy,
    DnsDirectNameserver,
    DnsDirectNameserverFollowPolicy,

    // DNS Fallback Filter (5)
    DnsFallbackFilterGeoip,
    DnsFallbackFilterGeoipCode,
    DnsFallbackFilterGeosite,
    DnsFallbackFilterIpcidr,
    DnsFallbackFilterDomain,

    // Sniffer (11)
    SnifferEnable,
    SnifferOverrideDestination,
    SnifferForceDnsMapping,
    SnifferParsePureIp,
    SnifferForceDomain,
    SnifferSkipDomain,
    SnifferSkipSrcAddress,
    SnifferSkipDstAddress,
    SnifferHttpPorts,
    SnifferTlsPorts,
    SnifferQuicPorts,

    // NTP (6)
    NtpEnable,
    NtpServer,
    NtpPort,
    NtpInterval,
    NtpDialerProxy,
    NtpWriteToSystem,
}

/// Tools -> 资源二级页内的子切换（规则列表 / 代理集 & 规则集 / Geo 数据库）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ResourcesTab {
    #[default]
    Rules,
    Providers,
    Geo,
}

impl ResourcesTab {
    pub fn toggle(self) -> Self {
        match self {
            Self::Rules => Self::Providers,
            Self::Providers => Self::Geo,
            Self::Geo => Self::Rules,
        }
    }
}

/// Tools -> Tailscale 页面内双子页签。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TailnetTab {
    #[default]
    Peers,
    Settings,
}

impl TailnetTab {
    pub fn toggle(self) -> Self {
        match self {
            Self::Peers => Self::Settings,
            Self::Settings => Self::Peers,
        }
    }
}

/// Tools -> Tailscale 可编辑文本配置字段（严格对齐上游 `mesh.tailscale` 与 `tailscaleInbound`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TailnetSettingField {
    Hostname,
    ControlUrl,
    AuthKey,
    DialerProxy,
    InterfaceName,
    RoutingMark,
    InboundTcp,
    InboundUdp,
}

/// 需要二次确认的高风险操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    Upgrade(Box<crate::UpgradePlan>),
    StopEngine,
    ClearTailnetKey,
    SubmitForm(Box<ModalState>),
    DiscardOverrides,
    DiscardYaml(Box<crate::editor::Editor>),
    InspectDeleteProfile {
        id: String,
        name: String,
    },
    DeleteProfile {
        id: String,
        name: String,
        version: Option<String>,
    },
    CloseAllConnections,
    EnableMitm,
    RegenerateMitmCa,
    TailnetLogout,
    TailnetDisable,
}

/// 导入订阅弹窗焦点字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportField {
    Name,
    Source,
}

/// 单条配置编辑弹窗焦点字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditProfileField {
    Name,
    SourceUrl,
    AutoUpdate,
    IntervalMinutes,
    AgeKey,
}

impl EditProfileField {
    pub const ALL: [Self; 5] = [
        Self::Name,
        Self::SourceUrl,
        Self::AutoUpdate,
        Self::IntervalMinutes,
        Self::AgeKey,
    ];

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// DNS 查询弹窗焦点字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsQueryField {
    Domain,
    RecordType,
}

/// 备份/恢复范围复选框目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupScopeTarget {
    Profiles,
    Overrides,
    DaemonSettings,
}

/// 导出备份弹窗焦点字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupExportField {
    Path,
    ScopeProfiles,
    ScopeOverrides,
    ScopeSettings,
}

impl BackupExportField {
    pub const ALL: [Self; 4] = [
        Self::Path,
        Self::ScopeProfiles,
        Self::ScopeOverrides,
        Self::ScopeSettings,
    ];

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// 恢复备份弹窗焦点字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupRestoreField {
    Path,
    ScopeProfiles,
    ScopeOverrides,
    ScopeSettings,
    Strategy,
}

impl BackupRestoreField {
    pub const ALL: [Self; 5] = [
        Self::Path,
        Self::ScopeProfiles,
        Self::ScopeOverrides,
        Self::ScopeSettings,
        Self::Strategy,
    ];

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Traffic 排行榜维度（用于「全部应用 / 全部域名 / 全部节点」明细弹窗）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrafficRankDimension {
    Apps,
    Domains,
    Nodes,
}

impl TrafficRankDimension {
    pub fn to_domain(self) -> TrafficDimension {
        match self {
            Self::Apps => TrafficDimension::Apps,
            Self::Domains => TrafficDimension::Domains,
            Self::Nodes => TrafficDimension::Nodes,
        }
    }
}

/// 弹窗覆盖层状态（任一时刻最多激活一个弹窗）。
/// Proxies 页面视图模式（对齐 FlClash `ProxiesType`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProxiesViewMode {
    #[default]
    Tab,
    List,
}

impl ProxiesViewMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Tab => Self::List,
            Self::List => Self::Tab,
        }
    }
}

/// Proxies 网格布局密度（对齐 FlClash `ProxiesLayout`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProxiesLayout {
    Tight,
    #[default]
    Standard,
    Loose,
}

impl ProxiesLayout {
    pub fn next(self) -> Self {
        match self {
            Self::Tight => Self::Standard,
            Self::Standard => Self::Loose,
            Self::Loose => Self::Tight,
        }
    }
}

/// Proxies 节点卡片高度尺寸（对齐 FlClash `ProxyCardType`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProxyCardSize {
    Compact,
    #[default]
    Standard,
    Loose,
}

impl ProxyCardSize {
    pub fn next(self) -> Self {
        match self {
            Self::Compact => Self::Standard,
            Self::Standard => Self::Loose,
            Self::Loose => Self::Compact,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalState {
    NodeSync(Box<crate::node_sync::Dialog>),
    CommandPalette {
        query: String,
        selected: usize,
    },
    Help {
        scroll: usize,
    },
    Confirm {
        title: String,
        message: String,
        action: ConfirmAction,
        focus_confirm: bool,
        scroll: usize,
    },
    ImportProfile {
        name: String,
        source: String,
        focus: ImportField,
        prefer_local_file: bool,
        error: Option<String>,
    },
    EditPort {
        value: String,
        error: Option<String>,
    },
    EditUpdateInterval {
        value: String,
        error: Option<String>,
    },
    BackupExport {
        path: String,
        scope: BackupScope,
        focus: BackupExportField,
        error: Option<String>,
    },
    BackupRestore {
        path: String,
        scope: BackupScope,
        strategy: RestoreStrategy,
        focus: BackupRestoreField,
        inspect: Option<BackupInspectReport>,
        inspecting: bool,
        error: Option<String>,
    },
    MitmExportCa {
        path: String,
        error: Option<String>,
    },
    MitmEditHostname {
        index: Option<usize>,
        value: String,
        error: Option<String>,
    },
    MitmRunScript {
        name: String,
        error: Option<String>,
    },
    EditProfile {
        original: Box<ProfileEntry>,
        id: String,
        name: String,
        source_url: String,
        is_remote: bool,
        auto_update: Option<bool>,
        interval_minutes: String,
        age_key_input: String,
        has_existing_age_key: bool,
        clear_age_key: bool,
        focus: EditProfileField,
        error: Option<String>,
    },
    ProfilePreview {
        preview: ProfilePreview,
        scroll: usize,
    },
    ExportProfile {
        id: String,
        name: String,
        path: String,
        error: Option<String>,
    },
    TailnetPeerDetail {
        peer_id: String,
    },
    TailnetEditField {
        field: TailnetSettingField,
        value: String,
        error: Option<String>,
    },
    TailnetLoginUrl {
        url: String,
    },
    DnsQuery {
        domain: String,
        record_type: String,
        focus: DnsQueryField,
        error: Option<String>,
    },
    TrafficRankDetail {
        dimension: TrafficRankDimension,
        scroll: usize,
        query: String,

        selected: usize,
    },
    /// 流量单项交叉维度下钻弹窗（`UsageDetailSheet`）。
    TrafficItemDetail {
        dimension: TrafficRankDimension,
        name: String,
        detail: Option<TrafficDetailReport>,
        loading: bool,
        scroll: usize,
    },
    /// Geo 自定义 URL 覆写编辑弹窗。
    GeoUrlEdit {
        kind: GeoAssetKind,
        input: String,
        error: Option<String>,
    },
    /// 规则集（含 `.mrs` 反编译）文本预览弹窗。
    RuleSetPreview {
        preview: RuleSetPreview,
        scroll: usize,
    },
    /// 单条运行日志详情弹窗。
    LogDetail {
        entry: LogEntry,
        scroll: usize,
    },
    /// 运行日志导出到本地路径输入弹窗。
    LogExport {
        path: String,
        error: Option<String>,
    },
    ValidationWarnings {
        profile_name: String,
        warnings: Vec<ValidationWarning>,
        scroll: usize,
        reloaded: bool,
        ephemeral_payload: bool,
    },
    /// Proxies 策略组溢出下拉选择器。
    ProxyGroupPicker {
        selected: usize,
        scroll: usize,
    },
    /// Dashboard 内存详情弹窗（含 `core.stats(detail)` 拆解与释放内存）。
    MemoryDetail {
        scroll: usize,
    },
    /// Dashboard 配置详情弹窗。
    ProfileDetail {
        scroll: usize,
    },
    /// Dashboard 服务状态全量详情弹窗（含单条复测）。
    ServiceStatusDetail {
        scroll: usize,
    },
    /// 核心配置覆写单键文本/数字/列表/Map 编辑弹窗。
    EditConfigOverride {
        field: OverrideField,
        value: String,
        error: Option<String>,
    },
    /// `overrides.yaml` 原始 YAML 多行快速编辑与校验弹窗。
    EditOverridesYaml {
        editor: Box<crate::editor::Editor>,
    },
    LoadingProfile {
        serial: u64,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchScope {
    #[default]
    All,
    Commands,
    Nodes,
    Profiles,
    Settings,
}

impl SearchScope {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Commands,
        Self::Nodes,
        Self::Profiles,
        Self::Settings,
    ];
}

/// 命令面板中的内置命令标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    CheckUpdates,
    Upgrade(crate::UpgradeScope),
    ToggleAutoCheck,
    CopyEnv,
    About,
    General,
    GoRequests,
    GoTraffic,
    GoLogs,
    GoDns,
    DnsQueryModal,
    ModeRule,
    ModeGlobal,
    ModeDirect,
    TunOn,
    TunOff,
    TunToggle,
    SysProxyOn,
    SysProxyOff,
    SysProxyToggle,
    DelayGroup,
    ProfileReload,
    ProfileNodeSync,
    ProfileUpdateAll,
    CacheFlushDns,
    CacheFlushFakeip,
    GeoUpdate,
    ConnectionsCloseAll,
    LangZh,
    LangEn,
    LangToggle,
    ProbeRefresh,
    Quit,
}

/// 命令面板条目元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: CommandId,
    pub name: &'static str,
    pub description: &'static str,
    pub keywords: &'static str,
}

pub const COMMAND_SPECS: &[CommandSpec] = &[
    CommandSpec {
        id: CommandId::GoRequests,
        name: "requests",
        description: "Open Requests workbench (connections, DNS, hot hosts)",
        keywords: "requests connections dns qingqiu lianjie 请求 连接",
    },
    CommandSpec {
        id: CommandId::GoTraffic,
        name: "traffic",
        description: "Open Traffic statistics (day/week/month & rankings)",
        keywords: "traffic stats liuliang tongji 流量 统计",
    },
    CommandSpec {
        id: CommandId::GoLogs,
        name: "logs",
        description: "Open Tools -> Core -> Logs stream",
        keywords: "logs rizhi 日志",
    },
    CommandSpec {
        id: CommandId::CopyEnv,
        name: "copyEnv",
        description: "Show shell proxy exports",
        keywords: "copy export http_proxy 环境变量",
    },
    CommandSpec {
        id: CommandId::About,
        name: "about",
        description: "Versions and updates",
        keywords: "version 关于",
    },
    CommandSpec {
        id: CommandId::General,
        name: "general",
        description: "General settings",
        keywords: "settings 常规 通用设置",
    },
    CommandSpec {
        id: CommandId::GoDns,
        name: "dns",
        description: "Open Tools -> Core -> DNS panel",
        keywords: "dns cache query 解析 缓存",
    },
    CommandSpec {
        id: CommandId::DnsQueryModal,
        name: "dns query",
        description: "Run an interactive DNS lookup via core",
        keywords: "dns query lookup resolve chaxun 查询",
    },
    CommandSpec {
        id: CommandId::ModeRule,
        name: "mode rule",
        description: "Switch proxy mode to Rule",
        keywords: "rule mode proxy guize 规则",
    },
    CommandSpec {
        id: CommandId::ModeGlobal,
        name: "mode global",
        description: "Switch proxy mode to Global",
        keywords: "global mode proxy quanju 全局",
    },
    CommandSpec {
        id: CommandId::ModeDirect,
        name: "mode direct",
        description: "Switch proxy mode to Direct",
        keywords: "direct mode proxy zhilian 直连",
    },
    CommandSpec {
        id: CommandId::TunOn,
        name: "tun on",
        description: "Enable TUN virtual interface",
        keywords: "tun enable on kaiqi 虚拟网卡 开启",
    },
    CommandSpec {
        id: CommandId::TunOff,
        name: "tun off",
        description: "Disable TUN virtual interface",
        keywords: "tun disable off guanbi 虚拟网卡 关闭",
    },
    CommandSpec {
        id: CommandId::TunToggle,
        name: "tun toggle",
        description: "Toggle TUN virtual interface",
        keywords: "tun toggle switch qiehuan 虚拟网卡",
    },
    CommandSpec {
        id: CommandId::SysProxyOn,
        name: "sysproxy on",
        description: "Enable Linux system proxy env files",
        keywords: "sysproxy system proxy enable on xitongdaili 系统代理 开启",
    },
    CommandSpec {
        id: CommandId::SysProxyOff,
        name: "sysproxy off",
        description: "Disable Linux system proxy env files",
        keywords: "sysproxy system proxy disable off xitongdaili 系统代理 关闭",
    },
    CommandSpec {
        id: CommandId::SysProxyToggle,
        name: "sysproxy toggle",
        description: "Toggle Linux system proxy env files",
        keywords: "sysproxy system proxy toggle switch qiehuan 系统代理 切换",
    },
    CommandSpec {
        id: CommandId::DelayGroup,
        name: "delay group",
        description: "Test latency for all nodes in current proxy group",
        keywords: "delay test ping latency cesu 测速",
    },
    CommandSpec {
        id: CommandId::ProfileReload,
        name: "profile reload",
        description: "Rebuild and reload active profile",
        keywords: "profile reload config chongzai 重载 配置",
    },
    CommandSpec {
        id: CommandId::ProfileNodeSync,
        name: "profile node-sync",
        description: "Sync local nodes from subscriptions",
        keywords: "profile nodes sync link local subscription 节点同步 本地配置 关联 来源",
    },
    CommandSpec {
        id: CommandId::ProfileUpdateAll,
        name: "profile update-all",
        description: "Update all remote subscription profiles",
        keywords: "profile update all subscription gengxin 更新 订阅",
    },
    CommandSpec {
        id: CommandId::CacheFlushDns,
        name: "cache flush-dns",
        description: "Flush core DNS cache",
        keywords: "cache flush dns clear qingli 缓存",
    },
    CommandSpec {
        id: CommandId::CacheFlushFakeip,
        name: "cache flush-fakeip",
        description: "Flush core Fake-IP cache",
        keywords: "cache flush fakeip clear qingli 缓存",
    },
    CommandSpec {
        id: CommandId::GeoUpdate,
        name: "geo update",
        description: "Update GeoIP and GeoSite databases",
        keywords: "geo geoip geosite update database 数据库",
    },
    CommandSpec {
        id: CommandId::ConnectionsCloseAll,
        name: "connections close-all",
        description: "Close all active proxy connections",
        keywords: "connections close all kill duankai 断开 连接",
    },
    CommandSpec {
        id: CommandId::LangZh,
        name: "lang zh",
        description: "Switch UI language to Simplified Chinese",
        keywords: "lang language chinese zh zh-cn zhongwen 中文 语言",
    },
    CommandSpec {
        id: CommandId::LangEn,
        name: "lang en",
        description: "Switch UI language to English",
        keywords: "lang language english en en-us yingwen 英文 语言",
    },
    CommandSpec {
        id: CommandId::LangToggle,
        name: "lang toggle",
        description: "Toggle UI language between Chinese and English",
        keywords: "lang language toggle switch qiehuan 中英 语言",
    },
    CommandSpec {
        id: CommandId::ProbeRefresh,
        name: "probe refresh",
        description: "Refresh exit IP and service latency probes",
        keywords: "probe ip exit service delay refresh 探测 刷新",
    },
    CommandSpec {
        id: CommandId::CheckUpdates,
        name: "checkUpdates",
        description: "Check both stable releases",
        keywords: "check release 检查更新 正式版",
    },
    CommandSpec {
        id: CommandId::Upgrade(crate::UpgradeScope::Pair),
        name: "upgradeCordtui",
        description: "Upgrade or repair cordtui and cordd",
        keywords: "upgrade pair repair 配套 修复 升级客户端",
    },
    CommandSpec {
        id: CommandId::Upgrade(crate::UpgradeScope::Core),
        name: "upgradeConcord",
        description: "Upgrade Concord",
        keywords: "upgrade core kernel 升级内核",
    },
    CommandSpec {
        id: CommandId::Upgrade(crate::UpgradeScope::All),
        name: "upgradeAll",
        description: "Upgrade all eligible components",
        keywords: "upgrade all 全部升级",
    },
    CommandSpec {
        id: CommandId::ToggleAutoCheck,
        name: "toggleAutoCheck",
        description: "Toggle daily update checks",
        keywords: "automatic check daily 自动检查 每日检查",
    },
    CommandSpec {
        id: CommandId::Quit,
        name: "quit",
        description: "Exit cordtui (keeps core running)",
        keywords: "quit exit tuichu 退出",
    },
];

/// 所有用户意图（键盘与鼠标统一归一化到此枚举）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    CopyEnv,
    SetPalette(crate::preferences::Palette),
    CyclePalette,
    SetDensity(crate::preferences::Density),
    EditYaml(crate::editor::Edit),
    SetRefreshMode(crate::preferences::RefreshMode),
    ToggleToday,
    ShowToday(bool),
    ToggleExitFlag,
    CheckRelease,
    RequestUpgrade(crate::UpgradeScope),
    ToggleAutoCheck,
    ChooseShortcut(usize),
    BindShortcut(String),
    CancelShortcut,

    // 全局导航与控制
    SwitchTab(Tab),
    NextTab,
    PrevTab,
    OpenCommandPalette,
    ToggleHelpModal,
    CycleMode,
    SetMode(TunnelMode),
    ToggleTun,
    SetTun(bool),
    ToggleSystemProxy,
    SetSystemProxy(bool),
    ToggleAllowLan,
    ToggleTcpConcurrent,
    SetLanguage(UiLanguage),
    ToggleLanguage,
    RefreshCurrentView,
    RefreshProbes,
    RefreshExitIp,
    RefreshServiceProbes,
    OpenMemoryDetailModal,
    RefreshCoreMemoryDetail,
    ReleaseCoreMemory,
    OpenProfileDetailModal,
    OpenServiceStatusModal,
    RetestServiceProbe(usize),
    ScrollDashboardGroups(isize),
    DismissOverlay,
    Quit,
    ForceQuit,

    // Dashboard 快捷跳转与操作
    ToggleEngine,
    SetDashboardActivityTab(DashboardActivityTab),
    JumpToProxyGroup(String),
    JumpToRequests {
        dns_tab: bool,
    },
    UpdateActiveProfile,
    ReloadActiveProfile,

    // 列表与网格导航
    MoveUp,
    MoveDown,
    PageUp,
    PageDown,
    JumpTop,
    JumpBottom,
    FocusLeft,
    FocusRight,
    EnterSearch,
    Confirm,

    // 文本输入（用于搜索框或弹窗输入框）
    InputChar(char),
    Paste(String),
    InputBackspace,
    InputClear,
    ModalSwitchField,
    FocusForm(FormFocus),
    ModalConfirm,
    ModalCancel,
    ModalSelectCommand(usize),
    FilterCommands(SearchScope),
    CycleCommandScope(bool),
    SelectImportField(ImportField),
    SelectDnsQueryField(DnsQueryField),

    // Proxies 专属
    SelectProxyGroup {
        index: usize,
    },
    PrevProxyGroup,
    NextProxyGroup,
    SelectProxyNode {
        index: usize,
        activate: bool,
    },
    LocateActiveProxy,
    TestSelectedProxyDelay,
    TestCurrentGroupDelays,
    UnfixCurrentGroup,
    CycleProxySort,
    ToggleProxiesViewMode,
    CycleProxiesLayout,
    CycleProxiesCardSize,
    ToggleHideTimeoutProxies,
    OpenProxyGroupPicker,
    PickProxyGroup(usize),
    ToggleProxyGroupCollapsed {
        index: usize,
    },
    SelectProxyInGroup {
        group_index: usize,
        node_index: usize,
        activate: bool,
    },
    TestProxyNodeDelay {
        group_index: usize,
        node_index: usize,
    },
    TestProxyGroupByIndex {
        index: usize,
    },
    LocateProxyInGroup {
        group_index: usize,
    },

    // Profiles 专属
    OpenNodeSync(Option<usize>),
    NodeSync(crate::node_sync::NodeAction),
    OpenImportProfileModal {
        prefer_local_file: bool,
    },
    SelectProfile {
        index: usize,
        activate: bool,
    },
    UpdateSelectedProfile,
    UpdateProfileByIndex(usize),
    UpdateAllProfiles,
    ValidateSelectedProfile,
    ValidateProfileByIndex(usize),
    RequestDeleteSelectedProfile,
    RequestDeleteProfileByIndex(usize),
    OpenEditProfileModal,
    SelectEditProfileField(EditProfileField),
    CycleProfileAutoUpdate,
    ToggleClearProfileAgeKey,
    OpenProfileExtension,
    ShowProfileLinks,
    RequestPreviewSelectedProfile,
    OpenExportProfileModal,
    MoveProfileOrder(isize),

    // Requests 专属
    SetRequestsLeftTab(RequestsLeftTab),
    SelectConnection {
        index: usize,
    },
    SelectHttpExchange {
        index: usize,
    },
    SelectDnsRecord {
        index: usize,
    },
    ToggleRequestsDetail,
    FilterRequestsByHost(String),
    ClearRequestsFilter,
    JumpToRelatedConnection {
        connection_id: Option<u64>,
        host: String,
    },
    LoadMitmExchangeBody {
        id: i64,
        response: bool,
    },
    SetHotHostsSortByTraffic(bool),
    OpenDnsQueryModal,
    CloseSelectedConnection,
    RequestCloseAllConnections,
    CycleConnectionSort,
    ToggleConnectionHistory,
    ToggleConnectionsPause,

    // Traffic 专属
    SetTrafficRange(TrafficRange),
    CycleTrafficRange,
    TrafficPeriodPrev,
    TrafficPeriodNext,
    ToggleTrafficBucket(usize),
    StepTrafficBucket(i32),
    ClearTrafficBucket,
    OpenTrafficRankDetail(TrafficRankDimension),
    OpenTrafficItemDetail {
        dimension: TrafficRankDimension,
        name: String,
    },
    SelectTrafficRankModalRow {
        index: usize,
        activate: bool,
    },

    // Tools 分组菜单与二级子页
    OpenToolsSubpage(ToolsSubpage),
    ToolsBackToMenu,
    SelectToolsMenuRow {
        index: usize,
        activate: bool,
    },
    SetResourcesTab(ResourcesTab),
    SelectNetworkRow {
        index: usize,
        activate: bool,
    },
    SelectRuleRow {
        index: usize,
        activate: bool,
    },
    SelectProviderRow {
        index: usize,
    },
    UpdateProviderByIndex(usize),
    HealthcheckProviderByIndex(usize),
    PreviewProviderByIndex(usize),
    PreviewSelectedProvider,
    UpdateAllResources,
    SelectGeoRow(usize),
    UpdateGeoItem(GeoAssetKind),
    ToggleGeoAutoUpdate,
    CycleGeoUpdateInterval,
    OpenGeoUrlEdit(GeoAssetKind),
    ResetGeoUrl(GeoAssetKind),
    ToggleCurrentToolItem,
    UpdateSelectedProvider,
    HealthcheckSelectedProvider,
    FlushAllCaches,
    FlushDnsCache,
    FlushFakeipCache,
    UpdateGeo,

    // Tools -> Logs 专属
    ToggleLogsPause,
    CycleLogMinLevel,
    SetLogMinLevel(LogLevel),
    SetLogExactLevel(Option<LogLevel>),
    CycleCoreLogLevel,
    SelectLogRow {
        index: usize,
        open_detail: bool,
    },
    OpenSelectedLogDetail,
    OpenLogExportModal,
    ClearLogs,

    // Tools -> Tailscale 专属
    SelectTailnetPeer {
        index: usize,
        toggle_exit_node: bool,
    },
    OpenTailnetPeerDetail(usize),
    ClearTailnetExitNode,
    SwitchTailnetTab(TailnetTab),
    ToggleTailnetTab,
    ToggleTailnetEnable,
    SelectTailnetSetting {
        index: usize,
        activate: bool,
    },
    RequestTailnetLogin,
    OpenTailnetLoginUrlModal,
    RequestTailnetLogout,
    PingSelectedTailnetPeer,
    PingTailnetPeerById(String),
    ToggleTailnetExitNodeById(String),
    ClearTailnetAuthKey,

    // Tools -> MITM 专属
    ToggleMitmCapture,
    SetMitmCapture(bool),
    RequestToggleMitmEnable,
    GenerateMitmCa,
    RequestGenerateMitmCa,
    SelectMitmExchange(usize),
    CheckMitmTrust,
    OpenMitmExportCaModal,
    LoadMitmModules,
    SelectMitmModule(usize),
    FetchMitmModules(Option<String>),
    OpenMitmRunScriptModal,
    OpenMitmAddHostnameModal,
    OpenMitmEditHostnameModal,
    DeleteSelectedMitmHostname,
    SelectMitmHostname(usize),
    MoveMitmHostname {
        delta: isize,
    },
    ValidateMitmHostnames,
    ToggleMitmOption(usize),
    ApplyMitmConfig,

    // Tools -> 设置 -> 订阅自动更新间隔与本地备份/恢复
    SetSubscriptionUpdateInterval(u64),
    OpenUpdateIntervalModal,
    OpenBackupExportModal,
    OpenBackupRestoreModal,
    SelectBackupExportField(BackupExportField),
    SelectBackupRestoreField(BackupRestoreField),
    ToggleBackupScope(BackupScopeTarget),
    SetRestoreStrategy(RestoreStrategy),
    ToggleRestoreStrategy,
    InspectBackupArchive,

    // Tools -> 核心覆写配置（General / Network / TUN / DNS / Sniffer / NTP）
    SwitchDnsTab(DnsTab),
    CycleDnsTab {
        forward: bool,
    },
    SelectOverrideRow {
        index: usize,
        activate: bool,
    },
    ResetSelectedOverride,
    SaveConfigOverrides,
    ReloadOverrides,
    OpenProviderEditor(bool),
    OpenOverridesYamlModal,

    // 通用滚动与终端事件
    Scroll {
        region: ScrollRegion,
        delta: isize,
    },
    Resize(u16, u16),
    Noop,
}

/// 后台异步任务回流到主状态机的事件。
#[derive(Debug, Clone)]
pub enum BackendEvent {
    ConfigChanged,
    ControlQueueFull,
    OverridesQueueFull,
    ReleaseChecked(
        cordtui_domain::release::Component,
        cordtui_domain::release::Check,
    ),
    PreferencesSaved(Result<(), String>),
    ClientReplaced,
    VersionLoaded(Result<CoreVersion, BackendError>),
    GeneralLoaded(Result<GeneralConfig, BackendError>),
    GeneralPatched {
        patch: GeneralPatch,
        result: Result<(), BackendError>,
    },
    ProxiesLoaded(Result<ProxyCatalog, BackendError>),
    ProxySelected {
        group: String,
        proxy: String,
        result: Result<(), BackendError>,
    },
    ProxyUnfixed {
        group: String,
        result: Result<(), BackendError>,
    },
    ProxyDelayStarted {
        proxy: String,
    },
    ProxyDelayUpdated {
        proxy: String,
        result: Result<u32, BackendError>,
    },
    GroupDelayTestFinished {
        group: String,
        tested: usize,
        succeeded: usize,
    },
    ProfilesLoaded(Result<Vec<ProfileEntry>, BackendError>),
    ProfileImported(Result<ProfileEntry, BackendError>),
    ProfilesUpdated(Result<cordtui_domain::ProfileUpdateBatch, BackendError>),
    NodeSync {
        serial: u64,
        result: Result<crate::node_sync::Response, BackendError>,
    },
    ProfileDeletionChecked {
        id: String,
        result: Result<Option<cordtui_domain::NodeSyncImpact>, BackendError>,
    },
    ProfileDeleted {
        id: String,
        result: Result<(), BackendError>,
    },
    ProfileValidated {
        name: String,
        result: Result<ProfileValidationReport, BackendError>,
    },
    ProfileActivated {
        name: String,
        result: Result<
            (
                ConfigReloadSource,
                ProfileValidationReport,
                Vec<ProfileEntry>,
            ),
            BackendError,
        >,
    },
    ConnectionsSnapshotLoaded(Result<ConnectionSnapshot, BackendError>),
    ConnectionClosed {
        id: String,
        result: Result<(), BackendError>,
    },
    AllConnectionsClosed(Result<(), BackendError>),
    DnsQueryCompleted {
        domain: String,
        record_type: String,
        delay_ms: u32,
        result: Result<DnsQueryResult, BackendError>,
    },
    RulesLoaded(Result<Vec<RuleItem>, BackendError>),
    RulesDisabledUpdated {
        toggles: HashMap<usize, bool>,
        result: Result<(), BackendError>,
    },
    ProviderRecheckDue,
    ProvidersLoaded(Result<ProviderCatalog, BackendError>),
    ProviderActionFinished {
        label: String,
        result: Result<(), BackendError>,
    },
    CacheFlushed {
        kind: &'static str,
        result: Result<(), BackendError>,
    },
    GeoUpdated(Result<(), BackendError>),
    GeoStatusLoaded(Result<GeoStatus, BackendError>),
    GeoItemUpdated {
        kind: GeoAssetKind,
        result: Result<(), BackendError>,
    },
    GeoUrlUpdated {
        kind: GeoAssetKind,
        result: Result<GeoStatus, BackendError>,
    },
    RuleSetPreviewLoaded {
        serial: u64,
        result: Result<RuleSetPreview, BackendError>,
    },
    LogsExported(Result<String, String>),
    ExitIpProbed(Result<ExitIpInfo, BackendError>),
    IntranetIpLoaded(Option<String>),
    ServiceProbeUpdated(ServiceProbeResult),
    ServiceProbesFinished,
    CoreMemoryDetailLoaded(Result<Box<CoreMemoryDetail>, BackendError>),
    CoreMemoryReleased(Result<(), BackendError>),
    SystemProxyUpdated(SystemProxyStatus),
    SystemProxyFailed(BackendError),
    TrafficStream(StreamEvent<TrafficSample>),
    MemoryStream {
        event: StreamEvent<MemorySample>,
        app_bytes: u64,
    },
    ConnectionsStream(StreamEvent<ConnectionSnapshot>),
    LogStream(StreamEvent<LogEntry>),
    DnsStream(StreamEvent<DnsQueryRecord>),
    ProxiesStream(StreamEvent<ProxyCatalog>),
    TailnetStream(StreamEvent<TailnetStatus>),
    RuntimeInfoLoaded(Result<CoreRuntimeInfo, BackendError>),
    EngineStateToggled {
        running: bool,
        result: Result<(), BackendError>,
    },
    CaptureOverviewLoaded(Result<CaptureOverview, BackendError>),
    RecentDnsLoaded(Result<Vec<DnsQueryRecord>, BackendError>),
    TrafficReportLoaded {
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
        result: Result<TrafficStatsReport, BackendError>,
    },
    TrafficItemDetailLoaded {
        dimension: TrafficDimension,
        name: String,
        result: Result<TrafficDetailReport, BackendError>,
    },
    TailnetStatusLoaded(Result<TailnetStatus, BackendError>),
    TailnetExitNodeUpdated {
        node: Option<String>,
        result: Result<(), BackendError>,
    },
    TailnetConfigLoaded(Result<TailnetConfig, BackendError>),
    TailnetConfigUpdated(Result<TailnetConfig, BackendError>),
    TailnetLoginRequested(Result<(), BackendError>),
    TailnetLogoutCompleted(Result<(), BackendError>),
    TailnetPingCompleted {
        peer_id: String,
        addr: String,
        result: Result<TailnetPingResult, BackendError>,
    },
    MitmStatusLoaded(Result<MitmStatus, BackendError>),
    MitmCaptureUpdated {
        enabled: bool,
        result: Result<(), BackendError>,
    },
    MitmCaGenerated(Result<MitmCaInfo, BackendError>),
    MitmConfigLoaded(Result<MitmConfig, BackendError>),
    MitmConfigSaved(Result<MitmConfig, BackendError>),
    MitmValidationLoaded(Result<Vec<MitmValidationIssue>, BackendError>),
    MitmTrustLoaded(Result<MitmTrustCheck, BackendError>),
    MitmCaExported(Result<String, BackendError>),
    MitmModulesLoaded(Result<Vec<MitmModuleStatus>, BackendError>),
    MitmModuleFetched {
        name: Option<String>,
        result: Result<(), BackendError>,
    },
    MitmScriptExecuted(Result<MitmScriptRunResult, BackendError>),
    MitmExchangeDetailLoaded {
        id: i64,
        result: Result<Option<Box<MitmExchangeDetail>>, BackendError>,
    },
    MitmExchangeBodyLoaded {
        id: i64,
        response: bool,
        result: Result<Option<MitmBodyPreview>, BackendError>,
    },
    DaemonSettingsLoaded(Result<DaemonSettings, BackendError>),
    DaemonSettingsSaved(Result<DaemonSettings, BackendError>),
    BackupExported(Result<BackupExportReport, BackendError>),
    BackupInspected {
        path: String,
        result: Result<BackupInspectReport, BackendError>,
    },
    BackupRestored(Result<BackupRestoreReport, BackendError>),
    ProfileMetaUpdated(Result<ProfileEntry, BackendError>),
    ProfilesReordered(Result<Vec<ProfileEntry>, BackendError>),
    ProfileDocument {
        serial: u64,
        result: Result<crate::editor::Document, BackendError>,
    },
    ProfileExtensionSaved(Result<(), BackendError>),
    ProfileExported(Result<ProfileExportResult, BackendError>),
    ConfigOverridesLoaded(Result<Box<ConfigOverrides>, BackendError>),
    ConfigOverridesSaved(Result<Box<ConfigOverrideSaveResult>, BackendError>),
}

/// 状态机归约产生的异步副作用指令，由 `EffectExecutor` 在后台任务执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    CheckRelease(
        cordtui_domain::release::Component,
        u16,
        cordtui_domain::release::Check,
    ),
    Persist(crate::preferences::Preferences),
    LoadInitialData,
    RefreshConfig,
    ScheduleProviderRecheck,
    RefreshProviders,
    RefreshTab(Tab),
    SyncStreams {
        tab: Tab,
        tools_subpage: ToolsSubpage,
        log_level: LogLevel,
    },
    LoadDashboardProbes,
    ProbeExitIp,
    ProbeServiceDelays,
    ProbeSingleService(ServiceProbeTarget),
    LoadCoreMemoryDetail,
    ReleaseCoreMemory,
    LoadSystemProxy,
    SetSystemProxy(bool),
    PatchGeneral(GeneralPatch),
    SelectProxy {
        group: String,
        proxy: String,
    },
    UnfixProxy {
        group: String,
    },
    TestProxyDelay {
        proxy: String,
    },
    TestGroupDelays {
        group: String,
        members: Vec<String>,
    },
    ImportProfileUrl {
        name: String,
        url: String,
    },
    ImportProfileFile {
        name: String,
        path: String,
    },
    NodeSync(crate::node_sync::Request),
    UpdateProfile {
        id: String,
    },
    UpdateAllRemoteProfiles {
        ids: Vec<String>,
    },
    CheckProfileDeletion {
        id: String,
    },
    DeleteProfile {
        id: String,
        version: Option<String>,
    },
    ValidateProfile {
        id: String,
        name: String,
    },
    ActivateProfile {
        id: String,
        name: String,
    },
    CloseConnection {
        id: String,
    },
    CloseAllConnections,
    DnsQuery {
        domain: String,
        record_type: String,
    },
    SetRulesDisabled(HashMap<usize, bool>),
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
        serial: u64,
    },
    FlushDnsCache,
    FlushFakeipCache,
    FlushAllCaches,
    UpdateGeo,
    LoadGeoStatus,
    UpdateGeoItem(GeoAssetKind),
    SetGeoUrlOverride {
        kind: GeoAssetKind,
        url: Option<String>,
    },
    ExportLogs {
        path: String,
        entries: Vec<LogEntry>,
    },
    LoadRuntimeInfo,
    LoadVersions,
    SetEngineRunning {
        enable: bool,
    },
    LoadCaptureOverview,
    LoadRecentDns {
        limit: usize,
    },
    LoadTrafficReport {
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    },
    LoadTrafficItemDetail {
        dimension: TrafficDimension,
        name: String,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    },
    LoadTailnetStatus,
    SetTailnetExitNode(Option<String>),
    LoadTailnetConfig,
    UpdateTailnetConfig(TailnetConfigUpdate),
    TailnetLogin,
    TailnetLogout,
    TailnetPing {
        peer_id: String,
        addr: String,
        timeout_ms: u32,
    },
    LoadMitmStatus,
    SetMitmCapture(bool),
    GenerateMitmCa,
    LoadMitmConfig,
    SaveMitmConfig(MitmConfig),
    ValidateMitmHostnames(Vec<String>),
    CheckMitmTrust,
    ExportMitmCa {
        path: String,
    },
    LoadMitmModules,
    FetchMitmModule(Option<String>),
    RunMitmScript(String),
    LoadMitmExchangeDetail(i64),
    LoadMitmExchangeBody {
        id: i64,
        response: bool,
    },
    LoadDaemonSettings,
    ChangeDaemonSetting(cordtui_domain::DaemonSetting),
    ExportBackup(BackupExportRequest),
    InspectBackup(std::path::PathBuf),
    RestoreBackup(BackupRestoreRequest),
    UpdateProfileMeta {
        id: String,
        patch: ProfilePatch,
    },
    ReorderProfiles {
        ordered_ids: Vec<String>,
    },
    SaveProfileExtension {
        id: String,
        expected: String,
        content: String,
    },
    ReadProfile {
        id: String,
        serial: u64,
        kind: crate::editor::DocumentKind,
    },
    ExportProfileYaml {
        id: String,
        path: std::path::PathBuf,
    },
    LoadConfigOverrides,
    SaveConfigOverrides(Box<ConfigOverrides>),
    ImportProviderYaml(String),
    SaveRawOverridesYaml {
        raw_yaml: String,
        expected: String,
    },
}

/// 表单保留当前字段，以便按钮获得焦点时不丢失草稿位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormFocus {
    #[default]
    Field,
    Auxiliary,
    Cancel,
    Submit,
}
impl ModalState {
    pub(crate) fn form_edges(&self) -> Option<(bool, bool)> {
        use ModalState::*;
        Some(match self {
            ImportProfile { focus, .. } => {
                (*focus == ImportField::Name, *focus == ImportField::Source)
            }
            DnsQuery { focus, .. } => (
                *focus == DnsQueryField::Domain,
                *focus == DnsQueryField::RecordType,
            ),
            EditProfile { focus, .. } => (
                *focus == EditProfileField::Name,
                *focus == EditProfileField::AgeKey,
            ),
            BackupExport { focus, .. } => (
                *focus == BackupExportField::Path,
                *focus == BackupExportField::ScopeSettings,
            ),
            BackupRestore { focus, .. } => (
                *focus == BackupRestoreField::Path,
                *focus == BackupRestoreField::Strategy,
            ),
            EditOverridesYaml { .. }
            | EditPort { .. }
            | EditUpdateInterval { .. }
            | GeoUrlEdit { .. }
            | LogExport { .. }
            | MitmExportCa { .. }
            | MitmEditHostname { .. }
            | MitmRunScript { .. }
            | TailnetEditField { .. }
            | EditConfigOverride { .. }
            | ExportProfile { .. } => (true, true),
            _ => return None,
        })
    }
}
