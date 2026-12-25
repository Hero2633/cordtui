//! TEA（Elm 架构）核心消息类型：`Action`、`BackendEvent`、`Effect` 与弹窗状态。

use std::collections::HashMap;

use cordtui_domain::{
    BackendError, ConfigReloadSource, ConnectionSnapshot, CoreVersion, ExitIpInfo, GeneralConfig,
    GeneralPatch, LogEntry, LogLevel, MemorySample, ProfileEntry, ProfileValidationReport,
    ProviderCatalog, ProxyCatalog, RuleItem, ServiceProbeResult, StreamEvent, TrafficSample,
    TunnelMode, UiLanguage, ValidationWarning,
};

use crate::hit_map::ScrollRegion;

/// 6 个主页面标签。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Overview,
    Proxies,
    Profiles,
    Connections,
    Logs,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Overview,
        Tab::Proxies,
        Tab::Profiles,
        Tab::Connections,
        Tab::Logs,
        Tab::Settings,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Proxies => 1,
            Self::Profiles => 2,
            Self::Connections => 3,
            Self::Logs => 4,
            Self::Settings => 5,
        }
    }

    pub fn from_number(num: u8) -> Option<Self> {
        match num {
            1 => Some(Self::Overview),
            2 => Some(Self::Proxies),
            3 => Some(Self::Profiles),
            4 => Some(Self::Connections),
            5 => Some(Self::Logs),
            6 => Some(Self::Settings),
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
            Self::Overview => "1 Dashboard",
            Self::Proxies => "2 Proxies",
            Self::Profiles => "3 Profiles",
            Self::Connections => "4 Connections",
            Self::Logs => "5 Logs",
            Self::Settings => "6 Tools",
        }
    }
}

/// Tools / Settings 页面内部的三个子区（常规设置 / 规则列表 / 资源管理）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    #[default]
    General,
    Rules,
    Providers,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 3] = [Self::General, Self::Rules, Self::Providers];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Rules => "Rules",
            Self::Providers => "Providers",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::General => Self::Rules,
            Self::Rules => Self::Providers,
            Self::Providers => Self::General,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::General => Self::Providers,
            Self::Rules => Self::General,
            Self::Providers => Self::Rules,
        }
    }
}

/// 需要二次确认的高风险操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    DeleteProfile { id: String, name: String },
    CloseAllConnections,
}

/// 导入订阅弹窗焦点字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportField {
    Name,
    Source,
}

/// 弹窗覆盖层状态（任一时刻最多激活一个弹窗）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalState {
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
    },
    ImportProfile {
        name: String,
        source: String,
        focus: ImportField,
        error: Option<String>,
    },
    EditPort {
        value: String,
        error: Option<String>,
    },
    ValidationWarnings {
        profile_name: String,
        warnings: Vec<ValidationWarning>,
        scroll: usize,
        reloaded: bool,
        ephemeral_payload: bool,
    },
}

/// 命令面板中的内置命令标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    ModeRule,
    ModeGlobal,
    ModeDirect,
    TunOn,
    TunOff,
    TunToggle,
    DelayGroup,
    ProfileReload,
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
        id: CommandId::Quit,
        name: "quit",
        description: "Exit cordtui (keeps core running)",
        keywords: "quit exit tuichu 退出",
    },
];

/// 所有用户意图（键盘与鼠标统一归一化到此枚举）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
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
    ToggleAllowLan,
    ToggleIpv6,
    ToggleTcpConcurrent,
    SetLanguage(UiLanguage),
    ToggleLanguage,
    RefreshCurrentView,
    RefreshProbes,
    RefreshExitIp,
    RefreshServiceProbes,
    DismissOverlay,
    Quit,
    ForceQuit,

    // Dashboard 快捷跳转与操作
    JumpToProxyGroup(String),
    JumpToConnections,
    UpdateActiveProfile,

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
    InputBackspace,
    InputClear,
    ModalSwitchField,
    ModalConfirm,
    ModalCancel,
    ModalSelectCommand(usize),
    SelectImportField(ImportField),

    // 鼠标直接选中/滚轮
    SelectProxyGroup { index: usize },
    PrevProxyGroup,
    NextProxyGroup,
    SelectProxyNode { index: usize, activate: bool },
    SelectProfile { index: usize, activate: bool },
    UpdateProfileByIndex(usize),
    ValidateProfileByIndex(usize),
    RequestDeleteProfileByIndex(usize),
    SelectConnection { index: usize },
    SelectSettingsSection(SettingsSection),
    SelectSettingsGeneral { index: usize, activate: bool },
    SelectSettingsRule { index: usize, activate: bool },
    SelectSettingsProvider { index: usize },
    Scroll { region: ScrollRegion, delta: isize },

    // Proxies 专属
    TestSelectedProxyDelay,
    TestCurrentGroupDelays,
    UnfixCurrentGroup,
    CycleProxySort,

    // Profiles 专属
    OpenImportProfileModal,
    UpdateSelectedProfile,
    UpdateAllProfiles,
    ValidateSelectedProfile,
    RequestDeleteSelectedProfile,

    // Connections 专属
    CloseSelectedConnection,
    RequestCloseAllConnections,
    CycleConnectionSort,
    ToggleConnectionsPause,

    // Logs 专属
    ToggleLogsPause,
    CycleLogMinLevel,
    SetLogMinLevel(LogLevel),
    ClearLogs,

    // Settings / Resources / Rules 专属
    ToggleCurrentSettingOrRule,
    UpdateSelectedProvider,
    HealthcheckSelectedProvider,
    FlushAllCaches,
    FlushDnsCache,
    FlushFakeipCache,
    UpdateGeo,

    // 终端事件
    Resize(u16, u16),
    Noop,
}

/// 后台异步任务回流到主状态机的事件。
#[derive(Debug, Clone)]
pub enum BackendEvent {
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
    ProfileUpdated(Result<ProfileEntry, BackendError>),
    AllProfilesUpdated {
        updated: usize,
        failed: usize,
        last_error: Option<String>,
        profiles: Option<Vec<ProfileEntry>>,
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
    RulesLoaded(Result<Vec<RuleItem>, BackendError>),
    RulesDisabledUpdated {
        toggles: HashMap<usize, bool>,
        result: Result<(), BackendError>,
    },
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
    ExitIpProbed(Result<ExitIpInfo, BackendError>),
    IntranetIpLoaded(Option<String>),
    ServiceProbeUpdated(ServiceProbeResult),
    ServiceProbesFinished,
    TrafficStream(StreamEvent<TrafficSample>),
    MemoryStream(StreamEvent<MemorySample>),
    ConnectionsStream(StreamEvent<ConnectionSnapshot>),
    LogStream(StreamEvent<LogEntry>),
}

/// 状态机归约产生的异步副作用指令，由 `EffectExecutor` 在后台任务执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    LoadInitialData,
    RefreshTab(Tab),
    SyncStreams { tab: Tab, log_level: LogLevel },
    LoadDashboardProbes,
    ProbeExitIp,
    ProbeServiceDelays,
    PatchGeneral(GeneralPatch),
    SelectProxy { group: String, proxy: String },
    UnfixProxy { group: String },
    TestProxyDelay { proxy: String },
    TestGroupDelays { group: String, members: Vec<String> },
    ImportProfileUrl { name: String, url: String },
    ImportProfileFile { name: String, path: String },
    UpdateProfile { id: String },
    UpdateAllRemoteProfiles { ids: Vec<String> },
    DeleteProfile { id: String },
    ValidateProfile { id: String, name: String },
    ActivateProfile { id: String, name: String },
    CloseConnection { id: String },
    CloseAllConnections,
    SetRulesDisabled(HashMap<usize, bool>),
    UpdateProxyProvider { name: String },
    HealthcheckProxyProvider { name: String },
    UpdateRuleProvider { name: String },
    FlushDnsCache,
    FlushFakeipCache,
    FlushAllCaches,
    UpdateGeo,
}
