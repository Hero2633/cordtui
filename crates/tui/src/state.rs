//! TEA 状态机（`AppState`）与纯归约函数（`reduce` / `apply_backend_event`）。
//! 本模块不做任何网络或终端 I/O，所有异步操作均以 `Vec<Effect>` 返回。

mod editor;
mod forms;
mod node_sync;
mod palette;
mod recovery;
pub(crate) mod releases;
use recovery::Feed;
mod rows;
use rows::{ConnectionRows, Indexed, ProxyRows};

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use cordtui_domain::{
    AgeKeyPatch, AuthKeyUpdate, BackendCapabilities, BackendError, BackupExportRequest,
    BackupRestoreRequest, BackupScope, CaptureOverview, ConfigOverrides, ConfigReloadSource,
    ConnectionItem, ConnectionSnapshot, ConnectionSortField, CoreMemoryDetail, CoreRuntimeInfo,
    CoreVersion, DaemonSettings, DnsQueryRecord, ExitIpInfo, GeneralConfig, GeneralPatch,
    GeoAssetKind, GeoStatus, LogEntry, LogLevel, MemorySample, MitmBodyPreview, MitmConfig,
    MitmExchangeDetail, MitmExchangeSummary, MitmModuleStatus, MitmScriptRunResult, MitmStatus,
    MitmTrustCheck, MitmValidationIssue, ProfileEntry, ProfilePatch, ProviderCatalog, ProviderItem,
    ProxyCatalog, ProxyMemberView, ProxySortOrder, RestoreStrategy, RuleItem, ServiceProbeResult,
    ServiceProbeTarget, StreamEvent, SystemProxyStatus, TailnetConfig, TailnetConfigUpdate,
    TailnetInboundPorts, TailnetPingResult, TailnetStatus, TrafficRange, TrafficSample,
    TrafficStatsReport, TunPatch, TunnelMode, UiLanguage, parse_tailnet_port_list,
    validate_port_conflicts, validate_tailnet_control_url, validate_tailnet_dialer_proxy,
    validate_tailnet_inbound,
};

use crate::TuiConfig;
use crate::action::{
    Action, BackendEvent, BackupExportField, BackupRestoreField, BackupScopeTarget, COMMAND_SPECS,
    CommandId, CommandSpec, ConfirmAction, DashboardActivityTab, DnsQueryField, DnsTab,
    EditProfileField, Effect, ImportField, ModalState, OverrideField, ProxiesLayout,
    ProxiesViewMode, ProxyCardSize, RequestsLeftTab, ResourcesTab, Tab, TailnetSettingField,
    TailnetTab, ToolsSubpage, TrafficRankDimension,
};
use crate::editor::{DocumentKind, Source};
use crate::hit_map::ScrollRegion;
use crate::i18n::{self, t};
use crate::preferences::ProxyPreferences;
use crate::theme;

/// Dashboard 速率波形历史采样窗口长度。
pub const SPARKLINE_HISTORY_CAPACITY: usize = 60;
/// 工具菜单含 18 个子页和语言开关。
pub const TOOLS_MENU_COUNT: usize = 19;
/// 菜单顺序与动作编号分离，保留已有键位和子页映射。
pub const TOOL_ORDER: [usize; TOOLS_MENU_COUNT] = [
    14, 10, 11, 12, 13, 1, 2, 3, 4, 0, 15, 16, 17, 5, 6, 7, 8, 9, 18,
];
/// Tools -> 网络二级子页运行态快捷开关条目数（索引 `0..9`）。
pub const NETWORK_RUNTIME_SETTING_COUNT: usize = 9;
/// Tools -> 网络二级子页设置条目总数（运行态 9 项 + 网络覆写 6 项 = 15）。
pub const NETWORK_SETTING_COUNT: usize = 15;
/// 客户端内存保留的最近 DNS 查询记录上限。
pub const MAX_DNS_RECORDS: usize = 200;
/// Dashboard「最近请求」面板保留的观察连接上限。
pub const MAX_RECENT_REQUESTS: usize = cordtui_domain::RECENT_CONNECTION_LIMIT;

/// 连接内核前的初始状态提示文案（中/英），用于在连接就绪后精准清理。
const CONNECTING_STATUS_ZH: &str = "正在连接内核...";
const CONNECTING_STATUS_EN: &str = "Connecting to core...";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMessage {
    pub tone: StatusTone,
    pub text: String,
}

impl StatusMessage {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            tone: StatusTone::Info,
            text: text.into(),
        }
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self {
            tone: StatusTone::Success,
            text: text.into(),
        }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            tone: StatusTone::Warning,
            text: text.into(),
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            tone: StatusTone::Error,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct OverviewState {
    pub show_region_code: bool,
    pub current_traffic: TrafficSample,
    pub current_memory: MemorySample,
    pub app_memory_bytes: u64,
    pub up_history: VecDeque<u64>,
    pub down_history: VecDeque<u64>,
    pub peak_up: u64,
    pub peak_down: u64,
    pub session_upload_total: u64,
    pub session_download_total: u64,
    pub exit_ip: Option<ExitIpInfo>,
    pub exit_ip_probing: bool,
    pub exit_ip_error: Option<String>,
    pub intranet_ip: Option<String>,
    pub service_probes: Vec<ServiceProbeResult>,
    pub service_probing: bool,
    pub service_probe_runs: usize,
    pub service_spinner_frame: u8,
    pub activity_tab: DashboardActivityTab,
    pub memory_detail: Option<CoreMemoryDetail>,
    pub memory_detail_loading: bool,
    pub memory_detail_error: Option<String>,
    pub releasing_memory: bool,
    pub groups_scroll: usize,
}

impl OverviewState {
    pub fn new(config: &TuiConfig) -> Self {
        let service_probes = config
            .service_probes
            .iter()
            .map(|target| ServiceProbeResult {
                name: target.name.clone(),
                url: target.url.clone(),
                delay_ms: None,
                ok: false,
            })
            .collect();
        Self {
            show_region_code: config.preferences.show_region_code,
            exit_ip_probing: config.probe_exit_ip,
            service_probes,
            service_probing: config.probe_exit_ip && !config.service_probes.is_empty(),
            service_probe_runs: usize::from(
                config.probe_exit_ip && !config.service_probes.is_empty(),
            ),
            activity_tab: DashboardActivityTab::LiveConnections,
            ..Self::default()
        }
    }

    pub fn push_traffic(&mut self, sample: TrafficSample) {
        self.current_traffic = sample;
        self.peak_up = self.peak_up.max(sample.up_bytes_per_sec);
        self.peak_down = self.peak_down.max(sample.down_bytes_per_sec);
        self.session_upload_total = self
            .session_upload_total
            .saturating_add(sample.up_bytes_per_sec);
        self.session_download_total = self
            .session_download_total
            .saturating_add(sample.down_bytes_per_sec);
        if self.up_history.len() >= SPARKLINE_HISTORY_CAPACITY {
            self.up_history.pop_front();
        }
        self.up_history.push_back(sample.up_bytes_per_sec);
        if self.down_history.len() >= SPARKLINE_HISTORY_CAPACITY {
            self.down_history.pop_front();
        }
        self.down_history.push_back(sample.down_bytes_per_sec);
    }

    pub fn up_series(&self) -> Vec<u64> {
        self.up_history.iter().copied().collect()
    }

    pub fn down_series(&self) -> Vec<u64> {
        self.down_history.iter().copied().collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProxyPaneFocus {
    Groups,
    #[default]
    Nodes,
}

#[derive(Debug, Clone)]
pub struct ProxiesState {
    pub catalog: Indexed<ProxyCatalog, ProxyRows>,
    pub focus: ProxyPaneFocus,
    pub selected_group: usize,
    pub group_scroll: usize,
    pub selected_node: usize,
    pub node_scroll: usize,
    pub grid_columns: usize,
    pub sort: ProxySortOrder,
    pub search_query: String,
    pub searching: bool,
    pub view_mode: ProxiesViewMode,
    pub layout: ProxiesLayout,
    pub card_size: ProxyCardSize,
    pub hide_timeout_proxies: bool,
    pub collapsed_groups: BTreeSet<String>,
    pub(crate) reveal_group: bool,
    pub list_scroll: usize,
    pub testing_proxies: HashSet<String>,
    pub queued_proxies: HashSet<String>,
    pub testing_group: Option<String>,
}

impl Default for ProxiesState {
    fn default() -> Self {
        Self::from(&ProxyPreferences::default())
    }
}

impl From<&ProxyPreferences> for ProxiesState {
    fn from(p: &ProxyPreferences) -> Self {
        Self {
            catalog: Default::default(),
            focus: ProxyPaneFocus::Nodes,
            selected_group: 0,
            group_scroll: 0,
            selected_node: 0,
            node_scroll: 0,
            grid_columns: 1,
            sort: p.sort,
            search_query: String::new(),
            searching: false,
            view_mode: p.view_mode,
            layout: p.layout,
            card_size: p.card_size,
            hide_timeout_proxies: p.hide_timeout_proxies,
            collapsed_groups: p.collapsed_groups.clone(),
            reveal_group: false,
            list_scroll: 0,
            testing_proxies: HashSet::new(),
            queued_proxies: HashSet::new(),
            testing_group: None,
        }
    }
}

impl ProxiesState {
    fn replace_catalog(&mut self, catalog: ProxyCatalog, preferred: Option<&str>) {
        // 订阅更新可能改变分组顺序，恢复浏览位置时不能按旧下标选择。
        if let Some(name) = preferred {
            let selected = self.selected_group;
            if catalog.groups.get(selected).is_none_or(|g| g.name != name) {
                let next = catalog
                    .groups
                    .iter()
                    .position(|g| g.name == name)
                    .unwrap_or(0);
                if selected != next {
                    self.selected_group = next;
                    self.selected_node = 0;
                    self.node_scroll = 0;
                    self.list_scroll = 0;
                    self.reveal_group = next != 0;
                }
            }
        }
        self.catalog = catalog.into();
        self.clamp_selection();
    }

    pub fn current_group_name(&self) -> Option<&str> {
        self.catalog
            .groups
            .get(self.selected_group)
            .map(|g| g.name.as_str())
    }

    /// 返回指定策略组经过搜索、排序及「隐藏超时节点」过滤后的成员视图。
    pub fn members_for_group(&self, group_name: &str) -> Vec<ProxyMemberView> {
        let Some(group) = self
            .catalog
            .groups
            .iter()
            .position(|g| g.name == group_name)
        else {
            return Vec::new();
        };
        let rows = self.rows();
        (0..rows.len(&self.catalog, group))
            .filter_map(|i| rows.at(&self.catalog, group, i))
            .collect()
    }

    pub fn current_members(&self) -> Vec<ProxyMemberView> {
        let Some(name) = self.current_group_name() else {
            return Vec::new();
        };
        self.members_for_group(name)
    }

    pub fn clamp_selection(&mut self) {
        clamp_index(&mut self.selected_group, self.catalog.groups.len());
        let members_len = self.count(self.selected_group);
        clamp_index(&mut self.selected_node, members_len);
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProfilesState {
    pub store_available: bool,
    pub loaded: bool,
    pub load_error: Option<StatusMessage>,
    pub entries: Vec<ProfileEntry>,
    pub selected: usize,
    pub scroll: usize,
    pub grid_columns: usize,
    pub search_query: String,
    pub searching: bool,
}

impl ProfilesState {
    pub fn filtered_entries(&self) -> impl Iterator<Item = &ProfileEntry> {
        let query = self.search_query.trim().to_lowercase();
        self.entries.iter().filter(move |entry| {
            query.is_empty()
                || entry.name.to_lowercase().contains(&query)
                || entry
                    .source_url
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
        })
    }

    pub(crate) fn matching_count(&self) -> usize {
        if self.search_query.trim().is_empty() {
            self.entries.len()
        } else {
            self.filtered_entries().count()
        }
    }

    pub fn selected_entry(&self) -> Option<&ProfileEntry> {
        self.filtered_entries().nth(self.selected)
    }

    pub fn clamp_selection(&mut self) {
        let len = self.matching_count();
        clamp_index(&mut self.selected, len);
    }
}

#[derive(Debug, Clone, Default)]
pub struct ConnectionsState {
    pub snapshot: Indexed<ConnectionSnapshot, ConnectionRows>,
    pub closed: Indexed<ConnectionSnapshot, ConnectionRows>,
    pub history_pinned: bool,
    pub last_sample_at: Option<Instant>,
    pub rates: HashMap<String, u64>,
    pub sort: ConnectionSortField,
    pub descending: bool,
    pub paused: bool,
    pub selected: usize,
    pub scroll: usize,
    pub search_query: String,
    pub searching: bool,
}

impl ConnectionsState {
    pub fn new() -> Self {
        Self {
            descending: true,
            ..Self::default()
        }
    }

    pub fn apply_snapshot(&mut self, mut next: ConnectionSnapshot, now: Instant) {
        if self.paused {
            return;
        }
        if next == *self.snapshot && next.recent_closed.is_empty() {
            // 下一次有流量时，应以本次采样时间为基准。缺省速率已按 0 排序。
            self.last_sample_at = Some(now);
            if !self.rates.is_empty() && self.sort == ConnectionSortField::Rate {
                self.snapshot.invalidate();
            }
            self.rates.clear();
            return;
        }
        if let Some(prev_time) = self.last_sample_at {
            let elapsed_ms = now
                .saturating_duration_since(prev_time)
                .as_millis()
                .min(u128::from(u64::MAX)) as u64;
            if elapsed_ms > 0 {
                self.rates = next.compute_rates(&self.snapshot, elapsed_ms);
            }
        }
        self.last_sample_at = Some(now);
        // 初始快照和增量可能重叠。连接 ID 在内核重启后可能复用。
        if !next.recent_closed.is_empty() {
            let history = &mut self.closed.connections;
            for item in next.recent_closed.drain(..).take(MAX_RECENT_REQUESTS).rev() {
                if let Some(i) = history
                    .iter()
                    .position(|c| c.id == item.id && c.start_rfc3339 == item.start_rfc3339)
                {
                    history.remove(i);
                }
                history.insert(0, item);
            }
            history.truncate(MAX_RECENT_REQUESTS);
        }
        self.snapshot = next.into();
        if self.snapshot.connections.is_empty() {
            self.rates.clear();
        }
        self.clamp_selection();
    }

    pub fn showing_closed(&self) -> bool {
        (self.history_pinned || self.snapshot.connections.is_empty())
            && !self.closed.connections.is_empty()
    }

    pub fn displayed_snapshot(&self) -> &ConnectionSnapshot {
        if self.showing_closed() {
            &self.closed
        } else {
            &self.snapshot
        }
    }

    pub fn recent_requests(&self) -> impl Iterator<Item = &ConnectionItem> {
        let items = if self.closed.connections.is_empty() {
            &self.snapshot.connections
        } else {
            &self.closed.connections
        };
        items.iter().take(MAX_RECENT_REQUESTS)
    }

    pub fn visible_rows(&self) -> Vec<&ConnectionItem> {
        self.rows().collect()
    }

    pub fn selected_connection(&self) -> Option<&ConnectionItem> {
        self.rows().nth(self.selected)
    }

    pub fn clamp_selection(&mut self) {
        let len = self.matching_count();
        clamp_index(&mut self.selected, len);
    }
}

/// Requests 双栏分析工作台专属状态。
#[derive(Debug, Clone, Default)]
pub struct RequestsState {
    pub left_tab: RequestsLeftTab,
    pub http_selected: usize,
    pub http_scroll: usize,
    pub dns_selected: usize,
    pub dns_scroll: usize,
    pub hot_hosts_by_traffic: bool,
    pub detail_open: bool,
    pub detail_scroll: usize,
    pub exchange_detail: Option<MitmExchangeDetail>,
    pub exchange_detail_loading: bool,
    pub exchange_body: Option<(bool, MitmBodyPreview)>,
}

/// Traffic 流量统计大屏专属视图状态。
#[derive(Debug, Clone, Default)]
pub struct TrafficViewState {
    pub range: TrafficRange,
    pub period_offset: i32,
    pub selected_bucket: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct LogsState {
    pub buffer: VecDeque<LogEntry>,
    pub capacity: usize,
    pub min_level: LogLevel,
    /// 精确级别筛选：`None` 表示 `All`（显示全部非 Silent 日志），`Some(level)` 仅显示该精确级别。
    pub exact_level: Option<LogLevel>,
    pub paused: bool,
    pub search_query: String,
    pub searching: bool,
    pub selected: usize,
    pub scroll: usize,
    pub follow_tail: bool,
}

impl LogsState {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            buffer: VecDeque::with_capacity(cap.min(4096)),
            capacity: cap,
            min_level: LogLevel::Debug,
            exact_level: None,
            paused: false,
            search_query: String::new(),
            searching: false,
            selected: 0,
            scroll: 0,
            follow_tail: true,
        }
    }

    pub fn push(&mut self, entry: LogEntry) {
        while self.buffer.len() >= self.capacity {
            self.buffer.pop_front();
        }
        self.buffer.push_back(entry);
    }

    pub(crate) fn matching_entries(&self) -> impl DoubleEndedIterator<Item = &LogEntry> + Clone {
        self.buffer.iter().filter(|entry| {
            entry.level.matches_min_level(self.min_level)
                && entry.matches_exact(self.exact_level, &self.search_query)
        })
    }

    pub fn filtered_entries(&self) -> Vec<&LogEntry> {
        self.matching_entries().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Proxy,
    Rule,
}

#[derive(Debug, Clone)]
pub struct ProviderRow<'a> {
    pub kind: ProviderKind,
    pub item: &'a ProviderItem,
}

/// Tools 分组主菜单与二级子页统一状态。
#[derive(Debug, Clone, Default)]
pub struct ToolsState {
    pub subpage: ToolsSubpage,
    pub menu_selected: usize,
    pub menu_scroll: usize,
    pub resources_tab: ResourcesTab,
    pub network_selected: usize,
    pub network_scroll: usize,
    pub dns_tab: DnsTab,
    pub config_overrides: ConfigOverrides,
    pub config_overrides_dirty: bool,
    pub config_overrides_saving: bool,
    pub config_overrides_selected: usize,
    pub config_overrides_scroll: usize,
    pub rules: Vec<RuleItem>,
    pub rule_selected: usize,
    pub rule_scroll: usize,
    pub rule_search: String,
    pub rule_searching: bool,
    pub providers: ProviderCatalog,
    pub providers_loaded: bool,
    pub providers_error: Option<StatusMessage>,
    preview_pending: Option<(u64, String, StatusMessage)>,
    pub provider_selected: usize,
    pub provider_scroll: usize,
    pub geo_status: GeoStatus,
    pub geo_selected: usize,
    pub tailnet_tab: TailnetTab,
    pub tailnet_selected: usize,
    pub tailnet_scroll: usize,
    pub tailnet_setting_selected: usize,
    pub tailnet_setting_scroll: usize,
    pub tailnet_pings: HashMap<String, Result<TailnetPingResult, String>>,
    pub tailnet_pinging: HashSet<String>,
    pub mitm_selected: usize,
    pub mitm_scroll: usize,
    pub mitm_module_selected: usize,
    pub mitm_module_scroll: usize,
    pub mitm_hostname_selected: usize,
    pub mitm_hostname_scroll: usize,
    pub mitm_option_selected: usize,
    pub mitm_config_dirty: bool,
    pub info_scroll: usize,
    pub theme_cursor: Option<usize>,
    pub last_backup_notice: Option<StatusMessage>,
}

impl ToolsState {
    pub fn menu_position(&self) -> usize {
        TOOL_ORDER
            .iter()
            .position(|&id| id == self.menu_selected)
            .unwrap_or_default()
    }
    fn move_menu(&mut self, delta: isize) {
        let mut pos = self.menu_position();
        shift_index(&mut pos, TOOLS_MENU_COUNT, delta);
        self.menu_selected = TOOL_ORDER[pos];
    }
    pub fn filtered_rules(&self) -> impl Iterator<Item = &RuleItem> {
        self.rules
            .iter()
            .filter(move |rule| rule.matches(&self.rule_search))
    }

    pub(crate) fn rule_count(&self) -> usize {
        if self.rule_search.trim().is_empty() {
            self.rules.len()
        } else {
            self.filtered_rules().count()
        }
    }

    pub fn provider_rows(&self) -> impl Iterator<Item = ProviderRow<'_>> {
        self.providers
            .proxies
            .iter()
            .map(|item| ProviderRow {
                kind: ProviderKind::Proxy,
                item,
            })
            .chain(self.providers.rules.iter().map(|item| ProviderRow {
                kind: ProviderKind::Rule,
                item,
            }))
    }

    pub(crate) fn provider_count(&self) -> usize {
        self.providers.proxies.len() + self.providers.rules.len()
    }

    pub fn clamp_selection(&mut self) {
        clamp_index(&mut self.menu_selected, TOOLS_MENU_COUNT);
        clamp_index(&mut self.network_selected, NETWORK_SETTING_COUNT);
        let rules_len = self.rule_count();
        clamp_index(&mut self.rule_selected, rules_len);
        let providers_len = self.provider_count();
        clamp_index(&mut self.provider_selected, providers_len);
    }
}

/// TUI 顶层统一状态树。
#[derive(Debug, Clone)]
pub struct AppState {
    pub preferences: crate::preferences::Preferences,
    pub recording: Option<usize>,
    pub(crate) confirmed_upgrade: Option<crate::UpgradePlan>,
    pub client_replaced: bool,
    pub release_checks: [cordtui_domain::release::Check; 2],
    pub today_bytes: Option<u64>,
    pub active_tab: Tab,
    pub language: UiLanguage,
    pub probe_exit_ip_enabled: bool,
    pub should_quit: bool,
    pub connected: bool,
    connection_error: Option<StatusMessage>,
    snapshot_error: Option<(std::mem::Discriminant<BackendEvent>, StatusMessage)>,
    pub connected_since: Option<Instant>,
    notices: std::collections::BTreeMap<Feed, String>,
    pub core_version: CoreVersion,
    pub general: GeneralConfig,
    pub sysproxy_available: bool,
    pub sysproxy: SystemProxyStatus,
    pub capabilities: BackendCapabilities,
    pub form_focus: crate::action::FormFocus,
    pub modal: Option<ModalState>,
    pending_form: Option<forms::Pending>,
    pub(crate) palette: palette::Palette,
    pub status: Option<StatusMessage>,
    pub terminal_size: (u16, u16),
    pub overview: OverviewState,
    pub proxies: ProxiesState,
    pub profiles: ProfilesState,
    node_sync_serial: u64,
    document_serial: u64,
    pub connections: ConnectionsState,
    pub requests: RequestsState,
    pub dns_records: VecDeque<DnsQueryRecord>,
    pub next_dns_record_id: u64,
    pub traffic_view: TrafficViewState,
    pub runtime_info: Option<CoreRuntimeInfo>,
    pub capture_overview: Option<CaptureOverview>,
    pub persisted_traffic_report: Option<TrafficStatsReport>,
    pub tailnet_status: Option<TailnetStatus>,
    pub tailnet_config: TailnetConfig,
    pub mitm_status: Option<MitmStatus>,
    pub mitm_config: MitmConfig,
    pub mitm_trust: Option<MitmTrustCheck>,
    pub mitm_modules: Vec<MitmModuleStatus>,
    pub mitm_validation_issues: Vec<MitmValidationIssue>,
    pub mitm_last_script_result: Option<MitmScriptRunResult>,
    pub daemon_settings: DaemonSettings,
    pub(crate) profile_interval: Option<Result<u64, ()>>,
    pub(crate) feedback_page: usize,
    pub logs: LogsState,
    pub tools: ToolsState,
}

impl AppState {
    pub fn new(
        config: &TuiConfig,
        has_profile_store: bool,
        capabilities: BackendCapabilities,
    ) -> Self {
        let lang = config.language;
        Self {
            preferences: config.preferences.clone(),
            recording: None,
            confirmed_upgrade: None,
            client_replaced: false,
            release_checks: config.release_checks.clone(),
            today_bytes: None,
            active_tab: Tab::Dashboard,
            language: lang,
            probe_exit_ip_enabled: config.probe_exit_ip,
            should_quit: false,
            connected: false,
            connection_error: None,
            snapshot_error: None,
            connected_since: None,
            notices: Default::default(),
            core_version: CoreVersion::default(),
            general: GeneralConfig::default(),
            sysproxy_available: false,
            sysproxy: SystemProxyStatus::default(),
            capabilities,
            form_focus: Default::default(),
            modal: None,
            pending_form: None,
            palette: Default::default(),
            status: Some(StatusMessage::info(t(
                lang,
                CONNECTING_STATUS_ZH,
                CONNECTING_STATUS_EN,
            ))),
            terminal_size: (120, 36),
            overview: OverviewState::new(config),
            proxies: ProxiesState::from(&config.preferences.proxies),
            node_sync_serial: 0,
            document_serial: 0,
            profiles: ProfilesState {
                store_available: has_profile_store,
                grid_columns: 3,
                ..ProfilesState::default()
            },
            connections: ConnectionsState::new(),
            requests: RequestsState::default(),
            dns_records: VecDeque::new(),
            next_dns_record_id: 1,
            traffic_view: TrafficViewState::default(),
            runtime_info: None,
            capture_overview: None,
            persisted_traffic_report: None,
            tailnet_status: None,
            tailnet_config: TailnetConfig::default(),
            mitm_status: None,
            mitm_config: MitmConfig::default(),
            mitm_trust: None,
            mitm_modules: Vec::new(),
            mitm_validation_issues: Vec::new(),
            mitm_last_script_result: None,
            daemon_settings: DaemonSettings::default(),
            profile_interval: None,
            feedback_page: 0,
            logs: LogsState::new(config.log_buffer_capacity),
            tools: ToolsState {
                menu_selected: TOOL_ORDER[0],
                ..Default::default()
            },
        }
    }

    pub fn session_uptime_secs(&self) -> u64 {
        self.connected_since
            .map(|since| since.elapsed().as_secs())
            .unwrap_or(0)
    }

    /// 判断当前是否已确认没有任何订阅/激活配置（避免初始加载期间误闪提示）。
    pub fn has_no_profiles(&self) -> bool {
        if !self.profiles.entries.is_empty() {
            return false;
        }
        if self.profiles.loaded {
            return true;
        }
        self.runtime_info
            .as_ref()
            .is_some_and(|info| !info.has_active_profile)
    }

    /// 判断核心代理引擎当前是否处于运行态。
    /// 若 `runtime_info.engine_state` 已拉取且不为 `"running"`，视为已停止。
    pub fn is_engine_running(&self) -> bool {
        if !self.connected {
            return false;
        }
        if self.capabilities.supports_engine_control {
            if let Some(info) = &self.runtime_info {
                return info.engine_state.eq_ignore_ascii_case("running");
            }
        }
        true
    }

    /// 精确内核运行时长（秒）：仅当能力位开启、引擎运行中且守护进程上报 `started_at_unix` 时返回。
    pub fn core_uptime_secs(&self) -> Option<u64> {
        if !self.capabilities.supports_core_uptime || !self.is_engine_running() {
            return None;
        }
        let started = self.runtime_info.as_ref()?.started_at_unix?;
        Some(now_unix_secs().saturating_sub(started))
    }

    /// 返回 `cordd` 持久化流量统计报表；若尚未返回或范围不匹配则展示空报表。
    pub fn active_traffic_report(&self) -> std::borrow::Cow<'_, TrafficStatsReport> {
        if let Some(report) = &self.persisted_traffic_report {
            if report.range == self.traffic_view.range {
                return std::borrow::Cow::Borrowed(report);
            }
        }
        std::borrow::Cow::Owned(TrafficStatsReport {
            range: self.traffic_view.range,
            ..TrafficStatsReport::default()
        })
    }

    fn push_dns_record(&mut self, record: DnsQueryRecord) {
        if record.id != 0 {
            if let Some(pos) = self.dns_records.iter().position(|r| r.id == record.id) {
                self.dns_records.remove(pos);
            }
        }
        self.dns_records.push_front(record);
        while self.dns_records.len() > MAX_DNS_RECORDS {
            self.dns_records.pop_back();
        }
    }

    fn clamp_daemon_selections(&mut self) {
        let peer_len = self
            .tailnet_status
            .as_ref()
            .map_or(0, |status| status.peers.len());
        clamp_index(&mut self.tools.tailnet_selected, peer_len);
        clamp_index(
            &mut self.tools.tailnet_setting_selected,
            crate::views::tailnet::TAILNET_SETTING_COUNT,
        );
        let exchange_len = self
            .mitm_status
            .as_ref()
            .map_or(0, |status| status.recent_exchanges.len());
        clamp_index(&mut self.tools.mitm_selected, exchange_len);
        let http_len = self.http_count();
        clamp_index(&mut self.requests.http_selected, http_len);
        clamp_index(
            &mut self.tools.mitm_module_selected,
            self.mitm_modules.len(),
        );
        clamp_index(
            &mut self.tools.mitm_hostname_selected,
            self.mitm_config.hostname.len(),
        );
        clamp_index(&mut self.tools.mitm_option_selected, 4);
    }

    pub fn filtered_dns_records(&self) -> impl Iterator<Item = &DnsQueryRecord> {
        let query = self.connections.search_query.trim().to_lowercase();
        self.dns_records.iter().filter(move |rec| {
            query.is_empty()
                || rec.domain.to_lowercase().contains(&query)
                || rec.record_type.to_lowercase().contains(&query)
                || rec
                    .answers
                    .iter()
                    .any(|ans| ans.to_lowercase().contains(&query))
        })
    }

    pub(crate) fn dns_count(&self) -> usize {
        if self.connections.search_query.trim().is_empty() {
            self.dns_records.len()
        } else {
            self.filtered_dns_records().count()
        }
    }

    pub fn filtered_http_exchanges(&self) -> impl Iterator<Item = &MitmExchangeSummary> {
        let query = self.connections.search_query.trim().to_lowercase();
        self.mitm_status
            .iter()
            .flat_map(|status| &status.recent_exchanges)
            .filter(move |ex| {
                query.is_empty()
                    || ex.host.to_lowercase().contains(&query)
                    || ex.path.to_lowercase().contains(&query)
                    || ex.method.to_lowercase().contains(&query)
                    || ex
                        .error
                        .as_deref()
                        .is_some_and(|e| e.to_lowercase().contains(&query))
            })
    }

    pub(crate) fn http_count(&self) -> usize {
        if self.connections.search_query.trim().is_empty() {
            self.mitm_status
                .as_ref()
                .map_or(0, |status| status.recent_exchanges.len())
        } else {
            self.filtered_http_exchanges().count()
        }
    }

    pub fn selected_http_exchange(&self) -> Option<&MitmExchangeSummary> {
        self.filtered_http_exchanges()
            .nth(self.requests.http_selected)
    }

    pub fn selected_dns_record(&self) -> Option<&DnsQueryRecord> {
        self.filtered_dns_records().nth(self.requests.dns_selected)
    }

    pub fn average_dns_delay_ms(&self) -> Option<u32> {
        if self.dns_records.is_empty() {
            return None;
        }
        let sum: u64 = self.dns_records.iter().map(|r| u64::from(r.delay_ms)).sum();
        Some((sum / self.dns_records.len() as u64) as u32)
    }

    /// 基于当前观测 DNS 记录计算真实缓存命中率百分比。
    pub fn dns_cache_hit_rate_pct(&self) -> Option<u8> {
        if self.dns_records.is_empty() {
            return None;
        }
        let hits = self.dns_records.iter().filter(|r| r.cached).count();
        Some(((hits * 100) / self.dns_records.len()) as u8)
    }

    /// 基于真实 MITM HTTP 抓包交换记录计算 HTTP 成功率（2xx/3xx 且无错误）。
    pub fn http_success_rate_pct(&self) -> Option<u8> {
        let exchanges = &self.mitm_status.as_ref()?.recent_exchanges;
        if exchanges.is_empty() {
            return None;
        }
        let ok = exchanges
            .iter()
            .filter(|e| e.error.is_none() && e.status.is_some_and(|code| code < 400))
            .count();
        Some(((ok * 100) / exchanges.len()) as u8)
    }

    /// 基于真实 MITM HTTP 抓包交换记录计算平均响应耗时（毫秒）。
    pub fn average_http_duration_ms(&self) -> Option<u32> {
        let exchanges = &self.mitm_status.as_ref()?.recent_exchanges;
        let mut sum: u64 = 0;
        let mut count: u64 = 0;
        for ex in exchanges {
            if let Some(ms) = ex.duration_ms {
                sum = sum.saturating_add(u64::from(ms));
                count += 1;
            }
        }
        (count > 0).then(|| (sum / count) as u32)
    }

    /// 判断某主机是否存在 MITM 抓包记录（用于热点主机 MITM 标记）。
    pub fn host_has_mitm_capture(&self, host: &str) -> bool {
        self.mitm_status.as_ref().is_some_and(|st| {
            st.recent_exchanges
                .iter()
                .any(|ex| ex.host.eq_ignore_ascii_case(host))
        })
    }

    /// 获取某主机的真实观测耗时：优先取 MITM HTTP 交换均值，次取 DNS 记录均值，均无返回 `None`。
    pub fn host_latency_ms(&self, host: &str) -> Option<u32> {
        if let Some(st) = &self.mitm_status {
            let mut sum: u64 = 0;
            let mut count: u64 = 0;
            for ex in &st.recent_exchanges {
                if ex.host.eq_ignore_ascii_case(host)
                    && let Some(ms) = ex.duration_ms
                {
                    sum = sum.saturating_add(u64::from(ms));
                    count += 1;
                }
            }
            if let Some(avg) = sum.checked_div(count) {
                return Some(avg as u32);
            }
        }
        let mut sum: u64 = 0;
        let mut count: u64 = 0;
        for rec in &self.dns_records {
            if rec.domain.eq_ignore_ascii_case(host) {
                sum = sum.saturating_add(u64::from(rec.delay_ms));
                count += 1;
            }
        }
        (count > 0).then(|| (sum / count) as u32)
    }

    fn trigger_load_selected_http_detail(&mut self, effects: &mut Vec<Effect>) {
        if !self.capabilities.supports_mitm {
            return;
        }
        if let Some(ex) = self.selected_http_exchange()
            && let Ok(id) = ex.id.parse::<i64>()
        {
            if self
                .requests
                .exchange_detail
                .as_ref()
                .is_some_and(|d| d.id == id)
            {
                return;
            }
            self.requests.exchange_detail_loading = true;
            self.requests.exchange_body = None;
            effects.push(Effect::LoadMitmExchangeDetail(id));
        }
    }

    fn mark_connected(&mut self) {
        if let Some(previous) = self.connection_error.take()
            && self.status.as_ref() == Some(&previous)
        {
            self.status = None;
        }
        if !self.connected {
            self.connected = true;
            self.connected_since = Some(Instant::now());
        } else if self.connected_since.is_none() {
            self.connected_since = Some(Instant::now());
        }
        if matches!(
            &self.status,
            Some(StatusMessage {
                tone: StatusTone::Info,
                text,
            }) if text == CONNECTING_STATUS_ZH || text == CONNECTING_STATUS_EN
        ) {
            self.status = None;
        }
    }

    /// 判断当前是否处于文本编辑态（搜索输入或文本弹窗），用于屏蔽单键快捷操作。
    pub fn is_text_input_active(&self) -> bool {
        if self.form_focus != crate::action::FormFocus::Field {
            return false;
        }
        if let Some(modal) = &self.modal {
            if let ModalState::NodeSync(dialog) = modal {
                return dialog.cursor.searching;
            }
            return matches!(
                modal,
                ModalState::CommandPalette { .. }
                    | ModalState::LogExport { .. }
                    | ModalState::TrafficRankDetail { .. }
                    | ModalState::GeoUrlEdit { .. }
                    | ModalState::ImportProfile { .. }
                    | ModalState::EditPort { .. }
                    | ModalState::EditUpdateInterval { .. }
                    | ModalState::MitmExportCa { .. }
                    | ModalState::MitmEditHostname { .. }
                    | ModalState::MitmRunScript { .. }
                    | ModalState::TailnetEditField { .. }
                    | ModalState::DnsQuery { .. }
                    | ModalState::BackupExport { .. }
                    | ModalState::BackupRestore { .. }
                    | ModalState::EditProfile { .. }
                    | ModalState::ExportProfile { .. }
                    | ModalState::EditConfigOverride { .. }
                    | ModalState::EditOverridesYaml { .. }
            );
        }
        self.is_searching()
    }

    /// 判断当前页面是否开启了行内搜索模式。
    pub fn is_searching(&self) -> bool {
        match self.active_tab {
            Tab::Proxies => self.proxies.searching,
            Tab::Profiles => self.profiles.searching,
            Tab::Requests => self.connections.searching,
            Tab::Tools => match self.tools.subpage {
                ToolsSubpage::Logs => self.logs.searching,
                ToolsSubpage::Resources => self.tools.rule_searching,
                _ => false,
            },
            Tab::Dashboard | Tab::Traffic => false,
        }
    }

    fn active_search_mut(&mut self) -> Option<&mut String> {
        match self.active_tab {
            Tab::Proxies if self.proxies.searching => Some(&mut self.proxies.search_query),
            Tab::Profiles if self.profiles.searching => Some(&mut self.profiles.search_query),
            Tab::Requests if self.connections.searching => Some(&mut self.connections.search_query),
            Tab::Tools => match self.tools.subpage {
                ToolsSubpage::Logs if self.logs.searching => Some(&mut self.logs.search_query),
                ToolsSubpage::Resources if self.tools.rule_searching => {
                    Some(&mut self.tools.rule_search)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// 根据命令面板查询字符串模糊筛选并按相关性排序。
    pub fn filtered_commands(query: &str) -> Vec<&'static CommandSpec> {
        let trimmed = query.trim().to_lowercase();
        if trimmed.is_empty() {
            return COMMAND_SPECS.iter().collect();
        }
        let mut scored: Vec<(i32, &'static CommandSpec)> = COMMAND_SPECS
            .iter()
            .filter_map(|spec| {
                let score = fuzzy_score(&trimmed, spec.name, spec.description, spec.keywords)?;
                Some((score, spec))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(b.1.name)));
        scored.into_iter().map(|(_, spec)| spec).collect()
    }

    /// 纯状态归约：消费 `Action` 更新状态并产出异步 `Effect`。
    pub fn reduce(&mut self, action: Action) -> Vec<Effect> {
        if matches!(
            self.modal,
            Some(ModalState::EditProfile { error: Some(_), .. })
        ) && matches!(action, Action::PageUp | Action::PageDown)
        {
            self.feedback_page = if action == Action::PageUp {
                self.feedback_page.saturating_sub(1)
            } else {
                self.feedback_page.saturating_add(1)
            };
            return vec![];
        }
        if !matches!(action, Action::Resize(..) | Action::Noop) {
            self.feedback_page = 0;
        }
        if self.guard_form(&action) {
            return Vec::new();
        }
        if let Action::FocusForm(focus) = action {
            if self
                .modal
                .as_ref()
                .and_then(ModalState::form_edges)
                .is_some()
                && !self.tools.config_overrides_saving
            {
                use crate::action::FormFocus;
                if focus == FormFocus::Field || focus == FormFocus::Auxiliary {
                    let first = self.form_focus == FormFocus::Submit;
                    match &mut self.modal {
                        Some(ModalState::ImportProfile { focus, .. }) => {
                            *focus = if first {
                                ImportField::Name
                            } else {
                                ImportField::Source
                            }
                        }
                        Some(ModalState::DnsQuery { focus, .. }) => {
                            *focus = if first {
                                DnsQueryField::Domain
                            } else {
                                DnsQueryField::RecordType
                            }
                        }
                        Some(ModalState::EditProfile { focus, .. }) => {
                            *focus = if first {
                                EditProfileField::Name
                            } else {
                                EditProfileField::AgeKey
                            }
                        }
                        Some(ModalState::BackupExport { focus, .. }) => {
                            *focus = if first {
                                BackupExportField::Path
                            } else {
                                BackupExportField::ScopeSettings
                            }
                        }
                        Some(ModalState::BackupRestore { focus, .. }) => {
                            *focus = if first {
                                BackupRestoreField::Path
                            } else {
                                BackupRestoreField::Strategy
                            }
                        }
                        _ => {}
                    }
                }
                self.form_focus = focus;
            }
            return Vec::new();
        }
        if matches!(
            action,
            Action::ModalCancel
                | Action::DismissOverlay
                | Action::ModalConfirm
                | Action::SelectImportField(_)
                | Action::SelectDnsQueryField(_)
                | Action::SelectEditProfileField(_)
                | Action::SelectBackupExportField(_)
                | Action::SelectBackupRestoreField(_)
                | Action::ToggleBackupScope(_)
                | Action::SetRestoreStrategy(_)
                | Action::ToggleRestoreStrategy
                | Action::EditYaml(_)
                | Action::CycleProfileAutoUpdate
                | Action::InspectBackupArchive
        ) || self.modal.is_none()
        {
            self.form_focus = Default::default();
        }
        if self.handle_yaml(&action) {
            return Vec::new();
        }
        if matches!(action, Action::ModalCancel | Action::DismissOverlay)
            && matches!(
                self.modal,
                Some(ModalState::Confirm {
                    action: ConfirmAction::DiscardYaml(_),
                    ..
                })
            )
            && let Some(ModalState::Confirm {
                action: ConfirmAction::DiscardYaml(editor),
                ..
            }) = self.modal.take()
        {
            self.modal = Some(ModalState::EditOverridesYaml { editor });
            return Vec::new();
        }
        let group_before = self.proxies.selected_group;
        let follow_keyboard = self.modal.is_none()
            && matches!(
                action,
                Action::MoveUp
                    | Action::MoveDown
                    | Action::FocusLeft
                    | Action::FocusRight
                    | Action::JumpTop
                    | Action::JumpBottom
                    | Action::PageUp
                    | Action::PageDown
                    | Action::NextProxyGroup
                    | Action::PrevProxyGroup
                    | Action::PickProxyGroup(_)
                    | Action::LocateActiveProxy
                    | Action::ToggleProxiesViewMode
                    | Action::CycleProxiesLayout
                    | Action::CycleProxiesCardSize
                    | Action::ToggleHideTimeoutProxies
                    | Action::JumpToProxyGroup(_)
                    | Action::Resize(..)
            );
        let folds_before = self.proxies.collapsed_groups.len();
        let mut effects = Vec::new();
        let lang = self.language;
        match action {
            Action::EditYaml(_) => {}
            Action::CopyEnv => {
                let port = self.general.mixed_port;
                if port == 0 {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "混合端口未启用",
                        "Mixed port is disabled",
                    )));
                } else {
                    let text = format!(
                        "export http_proxy=http://127.0.0.1:{port}\nexport https_proxy=http://127.0.0.1:{port}\nexport all_proxy=socks5h://127.0.0.1:{port}"
                    );
                    self.modal = Some(ModalState::RuleSetPreview {
                        preview: cordtui_domain::RuleSetPreview {
                            provider_name: t(lang, "代理环境变量", "Proxy environment").into(),
                            total_lines: 3,
                            text,
                            ..Default::default()
                        },
                        scroll: 0,
                    });
                }
            }
            Action::CheckRelease => {
                let checks = self.check_releases(true);
                if !checks.is_empty() {
                    effects.push(Effect::LoadVersions);
                    effects.extend(checks);
                }
            }
            Action::RequestUpgrade(scope) => self.request_upgrade(scope),
            Action::ToggleAutoCheck => {
                self.preferences.disable_auto_check = !self.preferences.disable_auto_check;
                effects.push(Effect::Persist(self.preferences.clone()));
            }
            Action::SetRefreshMode(mode) => {
                if self.preferences.refresh_mode != mode {
                    self.preferences.refresh_mode = mode;
                    effects.push(Effect::Persist(self.preferences.clone()));
                }
            }
            Action::SetDensity(density) => {
                if self.preferences.density != density {
                    self.preferences.density = density;
                    effects.push(Effect::Persist(self.preferences.clone()));
                }
            }
            Action::SetPalette(palette) => {
                self.tools.theme_cursor = None;
                self.preferences.palette = palette;
                effects.push(Effect::Persist(self.preferences.clone()));
            }
            Action::CyclePalette => {
                let all = crate::preferences::Palette::ALL;
                let i = all
                    .iter()
                    .position(|p| *p == self.preferences.palette)
                    .unwrap_or_default();
                let pos = self.tools.theme_cursor.unwrap_or((i + 1) % all.len());
                return self.reduce(Action::SetPalette(all[pos % all.len()]));
            }
            Action::ToggleExitFlag => {
                self.overview.show_region_code = !self.overview.show_region_code
            }
            Action::ToggleToday => return self.reduce(Action::ShowToday(!self.preferences.today)),
            Action::ShowToday(today) => {
                if self.preferences.today == today {
                    return effects;
                }
                self.preferences.today = today;
                effects.push(Effect::Persist(self.preferences.clone()));
                if self.preferences.today {
                    effects.push(Effect::LoadTrafficReport {
                        range: TrafficRange::Day,
                        period_offset: 0,
                        bucket_index: None,
                    });
                }
            }
            Action::ChooseShortcut(i) => {
                if i < crate::preferences::SHORTCUTS.len() {
                    self.recording = Some(i);
                }
            }
            Action::CancelShortcut => self.recording = None,
            Action::BindShortcut(key) => {
                if let Some(index) = self.recording.take() {
                    match self
                        .preferences
                        .bind(crate::preferences::SHORTCUTS[index], &key)
                    {
                        Ok(()) => effects.push(Effect::Persist(self.preferences.clone())),
                        Err(err) => {
                            self.status = Some(StatusMessage::error(format!(
                                "{}: {err}",
                                t(lang, "键位冲突或不支持", "Invalid shortcut")
                            )))
                        }
                    }
                }
            }
            Action::Noop => {}
            Action::Resize(w, h) => {
                self.terminal_size = (w, h);
            }
            Action::ForceQuit => {
                self.should_quit = true;
            }
            Action::Quit => {
                if self.modal.is_none() && !self.is_searching() {
                    self.should_quit = true;
                }
            }
            Action::SwitchTab(tab) => {
                self.switch_tab(tab, &mut effects);
            }
            Action::NextTab => {
                self.switch_tab(self.active_tab.next(), &mut effects);
            }
            Action::PrevTab => {
                self.switch_tab(self.active_tab.prev(), &mut effects);
            }
            Action::OpenCommandPalette => {
                self.open_palette();
                self.modal = Some(ModalState::CommandPalette {
                    query: String::new(),
                    selected: 0,
                });
            }
            Action::ToggleHelpModal => {
                if matches!(self.modal, Some(ModalState::Help { .. })) {
                    self.modal = None;
                } else {
                    self.modal = Some(ModalState::Help { scroll: 0 });
                }
            }
            Action::DismissOverlay | Action::ModalCancel
                if matches!(self.modal, Some(ModalState::NodeSync(_))) =>
            {
                self.node_action(crate::node_sync::NodeAction::Back, &mut effects);
            }
            Action::DismissOverlay => {
                if self.modal.is_some() {
                    self.modal = None;
                } else if self.exit_search_mode() {
                    // 退出搜索保留当前过滤结果；再次 Esc 清除过滤。
                } else if self.active_tab == Tab::Requests && self.requests.detail_open {
                    self.requests.detail_open = false;
                    self.requests.detail_scroll = 0;
                } else if self.clear_active_search_query() {
                    self.status = Some(StatusMessage::info(t(
                        lang,
                        "已清除搜索过滤",
                        "Search filter cleared",
                    )));
                } else if self.active_tab == Tab::Tools && self.tools.subpage != ToolsSubpage::Menu
                {
                    self.set_tools_subpage(ToolsSubpage::Menu, &mut effects);
                } else {
                    self.status = None;
                }
            }
            Action::CycleMode => {
                let next = self.general.mode.next();
                self.request_set_mode(next, &mut effects);
            }
            Action::SetMode(mode) => {
                self.request_set_mode(mode, &mut effects);
            }
            Action::ToggleTun => {
                let target = !self.general.tun.enable;
                self.request_set_tun(target, &mut effects);
            }
            Action::SetTun(enabled) => {
                self.request_set_tun(enabled, &mut effects);
            }
            Action::ToggleSystemProxy => {
                let target = !self.sysproxy.enabled;
                self.request_set_system_proxy(target, &mut effects);
            }
            Action::SetSystemProxy(enabled) => {
                self.request_set_system_proxy(enabled, &mut effects);
            }
            Action::ToggleAllowLan => {
                let next = !self.general.allow_lan;
                self.status = Some(StatusMessage::info(if next {
                    t(lang, "正在开启局域网代理...", "Enabling Allow LAN...")
                } else {
                    t(lang, "正在关闭局域网代理...", "Disabling Allow LAN...")
                }));
                effects.push(Effect::PatchGeneral(GeneralPatch {
                    allow_lan: Some(next),
                    ..GeneralPatch::default()
                }));
            }
            Action::ToggleTcpConcurrent => {
                let next = !self.general.tcp_concurrent;
                effects.push(Effect::PatchGeneral(GeneralPatch {
                    tcp_concurrent: Some(next),
                    ..GeneralPatch::default()
                }));
            }
            Action::SetLanguage(new_lang) => {
                self.language = new_lang;
                self.status = Some(StatusMessage::success(match new_lang {
                    UiLanguage::ZhCn => "界面语言已切换为简体中文",
                    UiLanguage::EnUs => "Language switched to English",
                }));
            }
            Action::ToggleLanguage => {
                let next = self.language.toggle();
                self.language = next;
                self.status = Some(StatusMessage::success(match next {
                    UiLanguage::ZhCn => "界面语言已切换为简体中文",
                    UiLanguage::EnUs => "Language switched to English",
                }));
            }
            Action::RefreshCurrentView => {
                let title = i18n::page_title(self.active_tab, lang);
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("已请求刷新{title}"),
                    UiLanguage::EnUs => format!("Refresh requested for {title}"),
                }));
                if self.active_tab == Tab::Dashboard && self.probe_exit_ip_enabled {
                    self.overview.exit_ip_probing = true;
                    self.start_service_probe_run();
                }
                if self.active_tab == Tab::Dashboard
                    && self.preferences.today
                    && self.capabilities.supports_persistent_traffic
                {
                    effects.push(Effect::LoadTrafficReport {
                        range: TrafficRange::Day,
                        period_offset: 0,
                        bucket_index: None,
                    });
                }
                if self.active_tab == Tab::Traffic && self.capabilities.supports_persistent_traffic
                {
                    self.request_traffic_report_if_supported(&mut effects);
                }
                if self.active_tab == Tab::Tools
                    && self.tools.subpage == ToolsSubpage::Tailscale
                    && self.capabilities.supports_tailnet
                {
                    effects.push(Effect::LoadTailnetConfig);
                }
                effects.push(Effect::RefreshTab(self.active_tab));
            }
            Action::RefreshProbes => {
                if self.probe_exit_ip_enabled {
                    self.overview.exit_ip_probing = true;
                    self.start_service_probe_run();
                }
                if !self.probe_exit_ip_enabled {
                    self.status = Some(StatusMessage::info(t(
                        lang,
                        "已关闭自动探测。点击出口 IP 或测速可单独测试。",
                        "Auto probes off. Click the exit IP or Test to probe manually.",
                    )));
                }
                effects.push(Effect::LoadDashboardProbes);
            }
            Action::RefreshExitIp => {
                self.overview.exit_ip_probing = true;
                self.overview.exit_ip_error = None;
                self.status = None;
                effects.push(Effect::ProbeExitIp);
            }
            Action::RefreshServiceProbes => {
                self.start_service_probe_run();
                self.status = None;
                effects.push(Effect::ProbeServiceDelays);
            }
            Action::OpenMemoryDetailModal => {
                self.overview.memory_detail_loading = true;
                self.overview.memory_detail_error = None;
                self.modal = Some(ModalState::MemoryDetail { scroll: 0 });
                effects.push(Effect::LoadCoreMemoryDetail);
            }
            Action::RefreshCoreMemoryDetail => {
                self.overview.memory_detail_loading = true;
                self.overview.memory_detail_error = None;
                effects.push(Effect::LoadCoreMemoryDetail);
            }
            Action::ReleaseCoreMemory => {
                self.overview.releasing_memory = true;
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在请求内核释放内存...",
                    "Requesting core memory release...",
                )));
                effects.push(Effect::ReleaseCoreMemory);
            }
            Action::OpenProfileDetailModal => {
                self.modal = Some(ModalState::ProfileDetail { scroll: 0 });
            }
            Action::OpenServiceStatusModal => {
                self.modal = Some(ModalState::ServiceStatusDetail { scroll: 0 });
            }
            Action::RetestServiceProbe(idx) => {
                if let Some(item) = self.overview.service_probes.get_mut(idx) {
                    item.delay_ms = None;
                    let target = ServiceProbeTarget {
                        name: item.name.clone(),
                        url: item.url.clone(),
                    };
                    self.start_service_probe_run();
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在复测服务 {}...", target.name),
                        UiLanguage::EnUs => format!("Retesting {}...", target.name),
                    }));
                    effects.push(Effect::ProbeSingleService(target));
                }
            }
            Action::ScrollDashboardGroups(delta) => {
                let total_rows = self.proxies.catalog.groups.len().max(1);
                self.overview.groups_scroll =
                    shift_scroll(self.overview.groups_scroll, total_rows, delta);
            }
            Action::ToggleEngine => {
                if !self.capabilities.supports_engine_control {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前内核不支持热停或启动核心引擎",
                        "Current core does not support engine start/stop",
                    )));
                } else if !self.connected {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "尚未连接到守护进程，无法控制核心引擎",
                        "Not connected to daemon; cannot control core engine",
                    )));
                } else {
                    if self.is_engine_running() {
                        self.ask(
                            "停止引擎",
                            "Stop engine",
                            "将中断所有代理连接，需重新启动引擎才能恢复。",
                            "All proxy connections will drop until you restart the engine.",
                            ConfirmAction::StopEngine,
                        );
                        return effects;
                    }
                    self.status = Some(StatusMessage::info(t(
                        lang,
                        "正在启动核心引擎...",
                        "Starting core engine...",
                    )));
                    effects.push(Effect::SetEngineRunning { enable: true });
                }
            }
            Action::SetDashboardActivityTab(tab) => {
                self.overview.activity_tab = tab;
            }
            Action::JumpToProxyGroup(group_name) => {
                if let Some(idx) = self
                    .proxies
                    .catalog
                    .groups
                    .iter()
                    .position(|g| g.name == group_name)
                {
                    self.proxies.selected_group = idx;
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                }
                self.switch_tab(Tab::Proxies, &mut effects);
            }
            Action::JumpToRequests { dns_tab } => {
                self.connections.history_pinned = !dns_tab
                    && self.overview.activity_tab == DashboardActivityTab::RecentRequests
                    && !self.connections.closed.connections.is_empty();
                self.connections.search_query.clear();
                self.connections.selected = 0;
                self.connections.scroll = 0;
                self.requests.detail_open = false;
                self.requests.left_tab = if dns_tab {
                    RequestsLeftTab::Dns
                } else {
                    RequestsLeftTab::Connections
                };
                self.switch_tab(Tab::Requests, &mut effects);
            }
            Action::UpdateActiveProfile => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "未配置本地 ProfileStore（只读模式）",
                        "ProfileStore is not configured (read-only mode)",
                    )));
                } else if let Some(entry) = self
                    .profiles
                    .entries
                    .iter()
                    .find(|e| e.active)
                    .or_else(|| self.profiles.entries.first())
                {
                    let id = entry.id.clone();
                    let name = entry.name.clone();
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在更新配置 {name}..."),
                        UiLanguage::EnUs => format!("Updating profile {name}..."),
                    }));
                    effects.push(Effect::UpdateProfile { id });
                } else {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "暂无可更新的配置",
                        "No profile available to update",
                    )));
                }
            }
            Action::ReloadActiveProfile => {
                self.execute_command(CommandId::ProfileReload, &mut effects);
            }
            Action::EnterSearch => {
                self.enter_search_mode();
            }
            Action::Paste(text) if self.is_text_input_active() => {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                if let Some(ModalState::NodeSync(dialog)) = &mut self.modal {
                    dialog.paste(&text);
                } else if text.len() <= 65536 {
                    for c in text.chars().filter(|c| !c.is_control()) {
                        self.handle_input_char(c);
                    }
                }
            }
            Action::Paste(_) => {}
            Action::InputChar(ch) => {
                self.handle_input_char(ch);
            }
            Action::InputBackspace => {
                self.handle_input_backspace();
            }
            Action::InputClear => {
                self.handle_input_clear();
            }
            Action::FocusForm(_) => {}
            Action::ModalSwitchField => {
                if let Some(modal) = &mut self.modal {
                    match modal {
                        ModalState::ImportProfile { focus, .. } => {
                            *focus = match *focus {
                                ImportField::Name => ImportField::Source,
                                ImportField::Source => ImportField::Name,
                            };
                        }
                        ModalState::DnsQuery { focus, .. } => {
                            *focus = match *focus {
                                DnsQueryField::Domain => DnsQueryField::RecordType,
                                DnsQueryField::RecordType => DnsQueryField::Domain,
                            };
                        }
                        ModalState::Confirm { focus_confirm, .. } => {
                            *focus_confirm = !*focus_confirm;
                        }
                        ModalState::BackupExport { focus, .. } => {
                            *focus = focus.next();
                        }
                        ModalState::BackupRestore { focus, .. } => {
                            *focus = focus.next();
                        }
                        ModalState::EditProfile { focus, .. } => {
                            *focus = focus.next();
                        }
                        _ => {}
                    }
                }
            }
            Action::SelectImportField(field) => {
                if let Some(ModalState::ImportProfile { focus, .. }) = &mut self.modal {
                    *focus = field;
                }
            }
            Action::SelectDnsQueryField(field) => {
                if let Some(ModalState::DnsQuery { focus, .. }) = &mut self.modal {
                    *focus = field;
                }
            }
            Action::FilterCommands(scope) => self.set_command_scope(scope),
            Action::CycleCommandScope(back) => {
                self.set_command_scope(self.palette.next_scope(back))
            }
            Action::ModalSelectCommand(index) => {
                if let Some(ModalState::CommandPalette { selected, .. }) = &mut self.modal {
                    let count = self.palette.len();
                    if index < count {
                        *selected = index;
                        self.confirm_modal(&mut effects);
                    }
                }
            }
            Action::ModalConfirm => {
                self.confirm_modal(&mut effects);
            }
            Action::ModalCancel => {
                self.modal = None;
            }
            Action::MoveUp => self.move_cursor(-1),
            Action::MoveDown => self.move_cursor(1),
            Action::PageUp => self.move_cursor(-10),
            Action::PageDown => self.move_cursor(10),
            Action::JumpTop => self.jump_cursor(true),
            Action::JumpBottom => self.jump_cursor(false),
            Action::FocusLeft => self.handle_focus_horizontal(true, &mut effects),
            Action::FocusRight => self.handle_focus_horizontal(false, &mut effects),
            Action::Confirm => {
                if self.modal.is_some() {
                    self.confirm_modal(&mut effects);
                } else if self.is_searching() {
                    self.exit_search_mode();
                } else {
                    self.confirm_current_view(&mut effects);
                }
            }
            Action::SelectProxyGroup { index } => {
                if index < self.proxies.catalog.groups.len() {
                    if self.proxies.selected_group != index {
                        self.proxies.selected_group = index;
                        self.proxies.selected_node = 0;
                        self.proxies.node_scroll = 0;
                    }
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                }
            }
            Action::PrevProxyGroup => {
                let total = self.proxies.catalog.groups.len();
                if total > 0 {
                    let next = if self.proxies.selected_group == 0 {
                        total - 1
                    } else {
                        self.proxies.selected_group - 1
                    };
                    self.proxies.selected_group = next;
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                }
            }
            Action::NextProxyGroup => {
                let total = self.proxies.catalog.groups.len();
                if total > 0 {
                    self.proxies.selected_group = (self.proxies.selected_group + 1) % total;
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                }
            }
            Action::SelectProxyNode { index, activate } => {
                let len = self.proxies.count(self.proxies.selected_group);
                if index < len {
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                    self.proxies.selected_node = index;
                    if activate {
                        self.activate_selected_proxy(&mut effects);
                    }
                }
            }
            Action::LocateActiveProxy => {
                let group = self.proxies.selected_group;
                if let Some(name) = self
                    .proxies
                    .catalog
                    .groups
                    .get(group)
                    .and_then(|g| g.now.as_ref())
                    && let Some(idx) = self.proxies.position(group, name)
                {
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                    self.proxies.selected_node = idx;
                    let cols = self.proxies.grid_columns.max(1);
                    self.proxies.node_scroll = idx / cols;
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("已定位到当前生效节点：{name}"),
                        UiLanguage::EnUs => format!("Located active proxy: {name}"),
                    }));
                } else {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前过滤条件下未找到生效节点",
                        "Active proxy not found in current view",
                    )));
                }
            }
            Action::TestSelectedProxyDelay => {
                if let Some(name) = self
                    .proxies
                    .member_name(self.proxies.selected_group, self.proxies.selected_node)
                {
                    let proxy = name.to_owned();
                    self.proxies.testing_proxies.insert(proxy.clone());
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在测试节点延迟：{proxy}..."),
                        UiLanguage::EnUs => format!("Testing delay for {proxy}..."),
                    }));
                    effects.push(Effect::TestProxyDelay { proxy });
                }
            }
            Action::TestCurrentGroupDelays => {
                self.trigger_group_delay_test(&mut effects);
            }
            Action::UnfixCurrentGroup => {
                if let Some(group) = self.proxies.catalog.groups.get(self.proxies.selected_group) {
                    if group.group_type.supports_unfix() {
                        let name = group.name.clone();
                        self.status = Some(StatusMessage::info(match lang {
                            UiLanguage::ZhCn => format!("正在取消固定策略组 {name}..."),
                            UiLanguage::EnUs => format!("Unfixing proxy in {name}..."),
                        }));
                        effects.push(Effect::UnfixProxy { group: name });
                    } else {
                        self.status = Some(StatusMessage::warning(match lang {
                            UiLanguage::ZhCn => {
                                format!(
                                    "策略组 '{}' ({}) 不支持取消固定",
                                    group.name, group.group_type
                                )
                            }
                            UiLanguage::EnUs => format!(
                                "Group '{}' ({}) does not support unfix",
                                group.name, group.group_type
                            ),
                        }));
                    }
                }
            }
            Action::CycleProxySort => {
                self.proxies.sort = self.proxies.sort.next();
                self.proxies.clamp_selection();
                let label = i18n::proxy_sort_label(self.proxies.sort, lang);
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("节点排序：{label}"),
                    UiLanguage::EnUs => format!("Proxy sort: {label}"),
                }));
            }
            Action::ToggleProxiesViewMode => {
                self.proxies.view_mode = self.proxies.view_mode.toggle();
                let label = i18n::proxies_view_mode_label(self.proxies.view_mode, lang);
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("代理视图：{label}"),
                    UiLanguage::EnUs => format!("Proxies view: {label}"),
                }));
            }
            Action::CycleProxiesLayout => {
                self.proxies.layout = self.proxies.layout.next();
                let label = i18n::proxies_layout_label(self.proxies.layout, lang);
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("代理布局密度：{label}"),
                    UiLanguage::EnUs => format!("Proxies layout: {label}"),
                }));
            }
            Action::CycleProxiesCardSize => {
                self.proxies.card_size = self.proxies.card_size.next();
                let label = i18n::proxies_card_size_label(self.proxies.card_size, lang);
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("代理卡片尺寸：{label}"),
                    UiLanguage::EnUs => format!("Proxy card size: {label}"),
                }));
            }
            Action::ToggleHideTimeoutProxies => {
                self.proxies.hide_timeout_proxies = !self.proxies.hide_timeout_proxies;
                self.proxies.clamp_selection();
                self.status = Some(StatusMessage::info(if self.proxies.hide_timeout_proxies {
                    t(lang, "已隐藏超时节点", "Hiding timed-out proxies")
                } else {
                    t(lang, "已显示全部节点", "Showing all proxies")
                }));
            }
            Action::OpenProxyGroupPicker => {
                if !self.proxies.catalog.groups.is_empty() {
                    let selected = self
                        .proxies
                        .selected_group
                        .min(self.proxies.catalog.groups.len() - 1);
                    self.modal = Some(ModalState::ProxyGroupPicker {
                        selected,
                        scroll: selected.saturating_sub(4),
                    });
                }
            }
            Action::PickProxyGroup(index) => {
                if index < self.proxies.catalog.groups.len() {
                    self.proxies.selected_group = index;
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                    if let Some(group) = self.proxies.catalog.groups.get(index) {
                        self.proxies.collapsed_groups.remove(&group.name);
                    }
                }
                self.modal = None;
            }
            Action::ToggleProxyGroupCollapsed { index } => {
                if let Some(group) = self.proxies.catalog.groups.get(index) {
                    let name = group.name.clone();
                    if !self.proxies.collapsed_groups.remove(&name) {
                        self.proxies.collapsed_groups.insert(name);
                    }
                    if self.proxies.selected_group != index {
                        self.proxies.selected_group = index;
                        self.proxies.selected_node = 0;
                    }
                }
            }
            Action::SelectProxyInGroup {
                group_index,
                node_index,
                activate,
            } => {
                if group_index < self.proxies.catalog.groups.len() {
                    let len = self.proxies.count(group_index);
                    if node_index < len {
                        self.proxies.selected_group = group_index;
                        self.proxies.selected_node = node_index;
                        self.proxies.focus = ProxyPaneFocus::Nodes;
                        if activate {
                            self.activate_selected_proxy(&mut effects);
                        }
                    }
                }
            }
            Action::TestProxyNodeDelay {
                group_index,
                node_index,
            } => {
                if let Some(name) = self.proxies.member_name(group_index, node_index) {
                    let proxy = name.to_owned();
                    self.proxies.selected_group = group_index;
                    self.proxies.selected_node = node_index;
                    self.proxies.queued_proxies.remove(&proxy);
                    self.proxies.testing_proxies.insert(proxy.clone());
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在测试节点延迟：{proxy}..."),
                        UiLanguage::EnUs => format!("Testing delay for {proxy}..."),
                    }));
                    effects.push(Effect::TestProxyDelay { proxy });
                }
            }
            Action::TestProxyGroupByIndex { index } => {
                if index < self.proxies.catalog.groups.len() {
                    self.proxies.selected_group = index;
                    self.trigger_group_delay_test(&mut effects);
                }
            }
            Action::LocateProxyInGroup { group_index } => {
                if let Some(group) = self.proxies.catalog.groups.get(group_index) {
                    let name = group.name.clone();
                    self.proxies.selected_group = group_index;
                    self.proxies.collapsed_groups.remove(&name);
                    if let Some(name) = group.now.as_ref()
                        && let Some(idx) = self.proxies.position(group_index, name)
                    {
                        self.proxies.reveal_group = true;
                        self.proxies.focus = ProxyPaneFocus::Nodes;
                        self.proxies.selected_node = idx;
                        let cols = self.proxies.grid_columns.max(1);
                        self.proxies.node_scroll = idx / cols;
                        self.status = Some(StatusMessage::info(match lang {
                            UiLanguage::ZhCn => format!("已定位到当前生效节点：{name}"),
                            UiLanguage::EnUs => format!("Located active proxy: {name}"),
                        }));
                    } else {
                        self.status = Some(StatusMessage::warning(t(
                            lang,
                            "当前过滤条件下未找到生效节点",
                            "Active proxy not found in current view",
                        )));
                    }
                }
            }
            Action::OpenImportProfileModal { prefer_local_file } => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "未配置本地 ProfileStore（只读模式）",
                        "ProfileStore is not configured (read-only mode)",
                    )));
                } else {
                    self.modal = Some(ModalState::ImportProfile {
                        name: String::new(),
                        source: String::new(),
                        focus: ImportField::Name,
                        prefer_local_file,
                        error: None,
                    });
                }
            }
            Action::OpenNodeSync(index) => self.open_node_sync(index, &mut effects),
            Action::NodeSync(action) => self.node_action(action, &mut effects),
            Action::SelectProfile { index, activate } => {
                let len = self.profiles.matching_count();
                if index < len {
                    self.profiles.selected = index;
                    if activate {
                        self.activate_selected_profile(&mut effects);
                    }
                }
            }
            Action::UpdateSelectedProfile => {
                self.trigger_update_selected_profile(&mut effects);
            }
            Action::UpdateProfileByIndex(index) => {
                let len = self.profiles.matching_count();
                if index < len {
                    self.profiles.selected = index;
                    self.trigger_update_selected_profile(&mut effects);
                }
            }
            Action::UpdateAllProfiles => {
                self.trigger_update_all_profiles(&mut effects);
            }
            Action::ValidateSelectedProfile => {
                self.trigger_validate_selected_profile(&mut effects);
            }
            Action::ValidateProfileByIndex(index) => {
                let len = self.profiles.matching_count();
                if index < len {
                    self.profiles.selected = index;
                    self.trigger_validate_selected_profile(&mut effects);
                }
            }
            Action::RequestDeleteSelectedProfile => {
                self.trigger_request_delete_selected_profile(&mut effects);
            }
            Action::RequestDeleteProfileByIndex(index) => {
                let len = self.profiles.matching_count();
                if index < len {
                    self.profiles.selected = index;
                    self.trigger_request_delete_selected_profile(&mut effects);
                }
            }
            Action::OpenEditProfileModal => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "未配置本地 ProfileStore（只读模式）",
                        "ProfileStore is not configured (read-only mode)",
                    )));
                } else if let Some(entry) = self.profiles.selected_entry() {
                    let interval_minutes = entry
                        .auto_update_interval_minutes
                        .map(|m| m.to_string())
                        .unwrap_or_default();
                    self.profile_interval = None;
                    effects.push(Effect::LoadDaemonSettings);
                    self.modal = Some(ModalState::EditProfile {
                        original: Box::new(entry.clone()),
                        id: entry.id.clone(),
                        name: entry.name.clone(),
                        source_url: entry.source_url.clone().unwrap_or_default(),
                        is_remote: entry.source_url.is_some(),
                        auto_update: entry.auto_update,
                        interval_minutes,
                        age_key_input: String::new(),
                        has_existing_age_key: entry.has_age_key,
                        clear_age_key: false,
                        focus: EditProfileField::Name,
                        error: None,
                    });
                }
            }
            Action::SelectEditProfileField(field) => {
                if let Some(ModalState::EditProfile { focus, .. }) = &mut self.modal {
                    *focus = field;
                }
            }
            Action::CycleProfileAutoUpdate => {
                if let Some(ModalState::EditProfile {
                    auto_update,
                    focus,
                    error,
                    ..
                }) = &mut self.modal
                {
                    *focus = EditProfileField::AutoUpdate;
                    *auto_update = match *auto_update {
                        None => Some(true),
                        Some(true) => Some(false),
                        Some(false) => None,
                    };
                    *error = None;
                }
            }
            Action::ToggleClearProfileAgeKey => {
                if let Some(ModalState::EditProfile {
                    clear_age_key,
                    age_key_input,
                    error,
                    ..
                }) = &mut self.modal
                {
                    *clear_age_key = !*clear_age_key;
                    if *clear_age_key {
                        age_key_input.clear();
                    }
                    *error = None;
                }
            }
            Action::OpenProfileExtension => {
                self.read_profile(DocumentKind::Extension, &mut effects)
            }
            Action::ShowProfileLinks => self.read_profile(DocumentKind::Links, &mut effects),
            Action::RequestPreviewSelectedProfile => {
                self.read_profile(DocumentKind::Preview, &mut effects)
            }
            Action::OpenExportProfileModal => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "未配置本地 ProfileStore（只读模式）",
                        "ProfileStore is not configured (read-only mode)",
                    )));
                } else if let Some(entry) = self.profiles.selected_entry() {
                    let default_path = format!("/var/lib/cordtui/exports/{}.yaml", entry.id);
                    self.modal = Some(ModalState::ExportProfile {
                        id: entry.id.clone(),
                        name: entry.name.clone(),
                        path: default_path,
                        error: None,
                    });
                }
            }
            Action::MoveProfileOrder(delta) => {
                self.move_selected_profile_order(delta, &mut effects);
            }
            Action::SetRequestsLeftTab(tab) => {
                self.requests.left_tab = tab;
                self.requests.detail_scroll = 0;
                if tab == RequestsLeftTab::Http && self.capabilities.supports_mitm {
                    effects.push(Effect::LoadMitmStatus);
                    if self.requests.detail_open {
                        self.trigger_load_selected_http_detail(&mut effects);
                    }
                }
            }
            Action::SelectConnection { index } => {
                let len = self.connections.matching_count();
                if index < len {
                    self.requests.left_tab = RequestsLeftTab::Connections;
                    self.connections.history_pinned = self.connections.showing_closed();
                    self.connections.selected = index;
                    self.requests.detail_scroll = 0;
                }
            }
            Action::SelectHttpExchange { index } => {
                let len = self.http_count();
                if index < len {
                    self.requests.left_tab = RequestsLeftTab::Http;
                    self.requests.http_selected = index;
                    self.requests.detail_scroll = 0;
                    self.requests.exchange_body = None;
                    if self.requests.detail_open {
                        self.trigger_load_selected_http_detail(&mut effects);
                    }
                }
            }
            Action::SelectDnsRecord { index } => {
                let len = self.dns_count();
                if index < len {
                    self.requests.left_tab = RequestsLeftTab::Dns;
                    self.requests.dns_selected = index;
                    self.requests.detail_scroll = 0;
                }
            }
            Action::ToggleRequestsDetail => {
                self.requests.detail_open = !self.requests.detail_open;
                if self.requests.detail_open
                    && self.requests.left_tab == RequestsLeftTab::Connections
                {
                    self.connections.history_pinned = self.connections.showing_closed();
                }
                self.requests.detail_scroll = 0;
                if self.requests.detail_open && self.requests.left_tab == RequestsLeftTab::Http {
                    self.trigger_load_selected_http_detail(&mut effects);
                }
            }
            Action::FilterRequestsByHost(host) => {
                let trimmed = host.trim().to_owned();
                if !trimmed.is_empty() {
                    if self.connections.search_query.eq_ignore_ascii_case(&trimmed) {
                        self.connections.search_query.clear();
                        self.status = Some(StatusMessage::info(t(
                            lang,
                            "已取消主机过滤",
                            "Host filter cleared",
                        )));
                    } else {
                        self.connections.search_query = trimmed.clone();
                        self.status = Some(StatusMessage::info(match lang {
                            UiLanguage::ZhCn => format!("已按主机筛选：{trimmed}"),
                            UiLanguage::EnUs => format!("Filtered by host: {trimmed}"),
                        }));
                    }
                    self.connections.searching = false;
                    self.clamp_active_tab();
                }
            }
            Action::ClearRequestsFilter => {
                if !self.connections.search_query.is_empty() {
                    self.connections.search_query.clear();
                    self.connections.searching = false;
                    self.clamp_active_tab();
                    self.status = Some(StatusMessage::info(t(
                        lang,
                        "已清除请求筛选",
                        "Request filter cleared",
                    )));
                }
            }
            Action::JumpToRelatedConnection {
                connection_id,
                host,
            } => {
                self.requests.left_tab = RequestsLeftTab::Connections;
                self.connections.searching = false;
                let mut matched_idx = None;
                if let Some(cid) = connection_id {
                    let cid_str = cid.to_string();
                    self.connections.search_query.clear();
                    self.connections.history_pinned = !self
                        .connections
                        .snapshot
                        .connections
                        .iter()
                        .any(|c| c.id == cid_str)
                        && self
                            .connections
                            .closed
                            .connections
                            .iter()
                            .any(|c| c.id == cid_str);
                    matched_idx = self.connections.rows().position(|c| c.id == cid_str);
                }
                if let Some(idx) = matched_idx {
                    self.connections.selected = idx;
                } else if !host.trim().is_empty() {
                    self.connections.search_query = host.trim().to_owned();
                    self.connections.clamp_selection();
                }
                self.requests.detail_scroll = 0;
            }
            Action::LoadMitmExchangeBody { id, response } => {
                if !self.capabilities.supports_mitm {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前后端不支持读取 HTTP 报文体",
                        "Active backend does not support HTTP body inspection",
                    )));
                } else {
                    self.status = Some(StatusMessage::info(if response {
                        t(lang, "正在加载响应体预览...", "Loading response body...")
                    } else {
                        t(lang, "正在加载请求体预览...", "Loading request body...")
                    }));
                    effects.push(Effect::LoadMitmExchangeBody { id, response });
                }
            }
            Action::SetHotHostsSortByTraffic(by_traffic) => {
                self.requests.hot_hosts_by_traffic = by_traffic;
            }
            Action::OpenDnsQueryModal => {
                self.modal = Some(ModalState::DnsQuery {
                    domain: String::new(),
                    record_type: "A".into(),
                    focus: DnsQueryField::Domain,
                    error: None,
                });
            }
            Action::CloseSelectedConnection => {
                if self.requests.left_tab == RequestsLeftTab::Connections
                    && !self.connections.showing_closed()
                    && let Some(conn) = self.connections.selected_connection()
                {
                    let id = conn.id.clone();
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在断开连接 {id}..."),
                        UiLanguage::EnUs => format!("Closing connection {id}..."),
                    }));
                    effects.push(Effect::CloseConnection { id });
                }
            }
            Action::RequestCloseAllConnections if self.connections.showing_closed() => {
                self.status = Some(StatusMessage::warning(t(
                    lang,
                    "历史记录只读，请在请求页检查活跃连接",
                    "History is read-only. Check live connections on Requests.",
                )));
            }
            Action::RequestCloseAllConnections => {
                let count = self.connections.snapshot.connections.len();
                self.modal = Some(ModalState::Confirm {
                    title: t(lang, "断开全部连接", "Close All Connections").into(),
                    message: if matches!(self.active_tab, Tab::Dashboard | Tab::Requests)
                        && !self.connections.paused
                    {
                        match lang {
                            UiLanguage::ZhCn => format!("确认断开全部 {count} 条活跃连接？"),
                            UiLanguage::EnUs => format!("Close all {count} active connections?"),
                        }
                    } else {
                        t(
                            lang,
                            "确认断开全部活跃连接？",
                            "Close all active connections?",
                        )
                        .into()
                    },
                    action: ConfirmAction::CloseAllConnections,
                    focus_confirm: false,
                    scroll: 0,
                });
            }
            Action::ToggleConnectionHistory => {
                if !self.connections.closed.connections.is_empty() {
                    self.connections.history_pinned = !self.connections.history_pinned;
                    self.connections.selected = 0;
                    self.connections.scroll = 0;
                    self.requests.detail_scroll = 0;
                    self.requests.left_tab = RequestsLeftTab::Connections;
                }
            }
            Action::CycleConnectionSort => {
                self.connections.sort = self.connections.sort.next();
                self.connections.clamp_selection();
                let label = i18n::conn_sort_label(self.connections.sort, lang);
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("连接排序：{label}"),
                    UiLanguage::EnUs => format!("Connections sort: {label}"),
                }));
            }
            Action::ToggleConnectionsPause => {
                self.connections.paused = !self.connections.paused;
                if !self.connections.paused {
                    effects.push(Effect::RefreshTab(Tab::Requests));
                }
                self.status = Some(StatusMessage::info(if self.connections.paused {
                    t(lang, "已暂停连接刷新", "Connections stream paused")
                } else {
                    t(lang, "已恢复连接刷新", "Connections stream resumed")
                }));
            }
            Action::SetTrafficRange(range) => {
                self.traffic_view.range = range;
                self.traffic_view.period_offset = 0;
                self.traffic_view.selected_bucket = None;
                self.request_traffic_report_if_supported(&mut effects);
            }
            Action::CycleTrafficRange => {
                self.traffic_view.range = self.traffic_view.range.next();
                self.traffic_view.period_offset = 0;
                self.traffic_view.selected_bucket = None;
                self.request_traffic_report_if_supported(&mut effects);
            }
            Action::TrafficPeriodPrev => {
                self.traffic_view.period_offset = self.traffic_view.period_offset.saturating_sub(1);
                self.traffic_view.selected_bucket = None;
                self.request_traffic_report_if_supported(&mut effects);
            }
            Action::TrafficPeriodNext => {
                if self.traffic_view.period_offset < 0 {
                    self.traffic_view.period_offset += 1;
                    self.traffic_view.selected_bucket = None;
                    self.request_traffic_report_if_supported(&mut effects);
                }
            }
            Action::ToggleTrafficBucket(idx) => {
                let total_buckets = self.active_traffic_report().buckets.len();
                if idx < total_buckets {
                    if self.traffic_view.selected_bucket == Some(idx) {
                        self.traffic_view.selected_bucket = None;
                    } else {
                        self.traffic_view.selected_bucket = Some(idx);
                    }
                    self.request_traffic_report_if_supported(&mut effects);
                }
            }
            Action::StepTrafficBucket(delta) => {
                let total_buckets = self.active_traffic_report().buckets.len();
                if total_buckets > 0 {
                    let next = match self.traffic_view.selected_bucket {
                        None => {
                            if delta >= 0 {
                                0
                            } else {
                                total_buckets - 1
                            }
                        }
                        Some(cur) => {
                            let shifted = (cur as i32 + delta).rem_euclid(total_buckets as i32);
                            shifted as usize
                        }
                    };
                    self.traffic_view.selected_bucket = Some(next);
                    self.request_traffic_report_if_supported(&mut effects);
                }
            }
            Action::ClearTrafficBucket => {
                if self.traffic_view.selected_bucket.is_some() {
                    self.traffic_view.selected_bucket = None;
                    self.request_traffic_report_if_supported(&mut effects);
                }
            }
            Action::OpenTrafficRankDetail(dimension) => {
                self.modal = Some(ModalState::TrafficRankDetail {
                    dimension,
                    scroll: 0,
                    query: String::new(),
                    selected: 0,
                });
            }
            Action::OpenTrafficItemDetail { dimension, name } => {
                self.modal = Some(ModalState::TrafficItemDetail {
                    dimension,
                    name: name.clone(),
                    detail: None,
                    loading: true,
                    scroll: 0,
                });
                effects.push(Effect::LoadTrafficItemDetail {
                    dimension: dimension.to_domain(),
                    name,
                    range: self.traffic_view.range,
                    period_offset: self.traffic_view.period_offset,
                    bucket_index: self.traffic_view.selected_bucket,
                });
            }
            Action::SelectTrafficRankModalRow { index, activate } => {
                if let Some(ModalState::TrafficRankDetail { selected, .. }) = &mut self.modal {
                    *selected = index;
                    if activate {
                        self.confirm_modal(&mut effects);
                    }
                }
            }
            Action::OpenToolsSubpage(subpage) => {
                if self.active_tab != Tab::Tools {
                    self.active_tab = Tab::Tools;
                }
                self.set_tools_subpage(subpage, &mut effects);
            }
            Action::ToolsBackToMenu => {
                self.set_tools_subpage(ToolsSubpage::Menu, &mut effects);
            }
            Action::SelectToolsMenuRow { index, activate } => {
                if index < TOOLS_MENU_COUNT {
                    self.tools.menu_selected = index;
                    if activate {
                        self.activate_tools_menu_row(index, &mut effects);
                    }
                }
            }
            Action::SetResourcesTab(tab) => {
                self.tools.resources_tab = tab;
                self.tools.rule_searching = false;
                if tab == ResourcesTab::Geo {
                    effects.push(Effect::LoadGeoStatus);
                }
            }
            Action::SelectNetworkRow { index, activate } => {
                if index < NETWORK_SETTING_COUNT {
                    self.tools.network_selected = index;
                    if activate {
                        self.toggle_selected_network_setting(&mut effects);
                    }
                }
            }
            Action::SelectRuleRow { index, activate } => {
                let len = self.tools.rule_count();
                if index < len {
                    self.tools.resources_tab = ResourcesTab::Rules;
                    self.tools.rule_selected = index;
                    if activate {
                        self.toggle_selected_rule(&mut effects);
                    }
                }
            }
            Action::SelectProviderRow { index } => {
                let len = self.tools.provider_count();
                if index < len {
                    self.tools.resources_tab = ResourcesTab::Providers;
                    self.tools.provider_selected = index;
                }
            }
            Action::UpdateProviderByIndex(index) => {
                let len = self.tools.provider_count();
                if index < len {
                    self.tools.resources_tab = ResourcesTab::Providers;
                    self.tools.provider_selected = index;
                    self.update_selected_provider(&mut effects);
                }
            }
            Action::HealthcheckProviderByIndex(index) => {
                let len = self.tools.provider_count();
                if index < len {
                    self.tools.resources_tab = ResourcesTab::Providers;
                    self.tools.provider_selected = index;
                    self.healthcheck_selected_provider(&mut effects);
                }
            }
            Action::PreviewProviderByIndex(index) => {
                let len = self.tools.provider_count();
                if index < len {
                    self.tools.resources_tab = ResourcesTab::Providers;
                    self.tools.provider_selected = index;
                    self.preview_selected_provider(&mut effects);
                }
            }
            Action::PreviewSelectedProvider => {
                self.preview_selected_provider(&mut effects);
            }
            Action::UpdateAllResources => {
                let mut count = 0usize;
                for item in &self.tools.providers.proxies {
                    effects.push(Effect::UpdateProxyProvider {
                        name: item.name.clone(),
                    });
                    count += 1;
                }
                for item in &self.tools.providers.rules {
                    effects.push(Effect::UpdateRuleProvider {
                        name: item.name.clone(),
                    });
                    count += 1;
                }
                effects.push(Effect::UpdateGeo);
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => {
                        format!("正在更新全部资源（{count} 个集 + Geo 数据库）...")
                    }
                    UiLanguage::EnUs => {
                        format!("Updating all resources ({count} providers + Geo databases)...")
                    }
                }));
            }
            Action::SelectGeoRow(index) => {
                if index < GeoAssetKind::ALL.len() {
                    self.tools.resources_tab = ResourcesTab::Geo;
                    self.tools.geo_selected = index;
                }
            }
            Action::UpdateGeoItem(kind) => {
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在更新 Geo {}...", kind.as_ipc_type()),
                    UiLanguage::EnUs => format!("Updating Geo {}...", kind.as_ipc_type()),
                }));
                effects.push(Effect::UpdateGeoItem(kind));
            }
            Action::ToggleGeoAutoUpdate => {
                let mut settings = self.daemon_settings;
                settings.geo_auto_update = !settings.geo_auto_update;
                self.daemon_settings = settings;
                self.tools.geo_status.auto_update = settings.geo_auto_update;
                self.status = Some(StatusMessage::info(if settings.geo_auto_update {
                    t(
                        lang,
                        "正在开启 Geo 自动更新...",
                        "Enabling Geo auto-update...",
                    )
                } else {
                    t(
                        lang,
                        "正在关闭 Geo 自动更新...",
                        "Disabling Geo auto-update...",
                    )
                }));
                effects.push(Effect::ChangeDaemonSetting(
                    cordtui_domain::DaemonSetting::GeoAutoUpdate(settings.geo_auto_update),
                ));
            }
            Action::CycleGeoUpdateInterval => {
                const PRESETS: [u32; 6] = [6, 12, 24, 48, 72, 168];
                let current = self.daemon_settings.geo_update_interval_hours;
                let next = PRESETS
                    .iter()
                    .copied()
                    .find(|&h| h > current)
                    .unwrap_or(PRESETS[0]);
                let mut settings = self.daemon_settings;
                settings.geo_update_interval_hours = next;
                self.daemon_settings = settings;
                self.tools.geo_status.update_interval_hours = next;
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在设置 Geo 更新间隔为 {next} 小时..."),
                    UiLanguage::EnUs => format!("Setting Geo update interval to {next}h..."),
                }));
                effects.push(Effect::ChangeDaemonSetting(
                    cordtui_domain::DaemonSetting::GeoInterval(next),
                ));
            }
            Action::OpenGeoUrlEdit(kind) => {
                let current = self
                    .tools
                    .geo_status
                    .assets
                    .iter()
                    .find(|a| a.kind == kind)
                    .and_then(|a| a.custom_url.clone())
                    .unwrap_or_default();
                self.modal = Some(ModalState::GeoUrlEdit {
                    kind,
                    input: current,
                    error: None,
                });
            }
            Action::ResetGeoUrl(kind) => {
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在重置 {} 自定义 URL...", kind.as_ipc_type()),
                    UiLanguage::EnUs => format!("Resetting {} custom URL...", kind.as_ipc_type()),
                }));
                effects.push(Effect::SetGeoUrlOverride { kind, url: None });
            }
            Action::ToggleCurrentToolItem => match self.tools.subpage {
                ToolsSubpage::Menu => {
                    let idx = self.tools.menu_selected;
                    self.activate_tools_menu_row(idx, &mut effects);
                }
                ToolsSubpage::Network => self.toggle_selected_network_setting(&mut effects),
                ToolsSubpage::Resources => match self.tools.resources_tab {
                    ResourcesTab::Rules => self.toggle_selected_rule(&mut effects),
                    ResourcesTab::Providers => self.update_selected_provider(&mut effects),
                    ResourcesTab::Geo => {
                        let kind = GeoAssetKind::ALL
                            .get(self.tools.geo_selected)
                            .copied()
                            .unwrap_or(GeoAssetKind::Mmdb);
                        effects.push(Effect::UpdateGeoItem(kind));
                    }
                },
                ToolsSubpage::Tailscale => match self.tools.tailnet_tab {
                    TailnetTab::Peers => self.toggle_selected_tailnet_exit_node(&mut effects),
                    TailnetTab::Settings => self.activate_selected_tailnet_setting(&mut effects),
                },
                ToolsSubpage::MitmCapture => self.toggle_mitm_capture(&mut effects),
                ToolsSubpage::MitmOptions => {
                    self.toggle_mitm_option(self.tools.mitm_option_selected);
                }
                ToolsSubpage::General
                | ToolsSubpage::Tun
                | ToolsSubpage::Sniffer
                | ToolsSubpage::Ntp => {
                    self.activate_selected_override_field();
                }
                ToolsSubpage::Dns if self.tools.dns_tab != DnsTab::Live => {
                    self.activate_selected_override_field();
                }
                _ => {}
            },
            Action::UpdateSelectedProvider => {
                self.update_selected_provider(&mut effects);
            }
            Action::HealthcheckSelectedProvider => {
                self.healthcheck_selected_provider(&mut effects);
            }
            Action::FlushAllCaches => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在清理 DNS 与 Fake-IP 缓存...",
                    "Flushing DNS & Fake-IP caches...",
                )));
                effects.push(Effect::FlushAllCaches);
            }
            Action::FlushDnsCache => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在清理 DNS 缓存...",
                    "Flushing DNS cache...",
                )));
                effects.push(Effect::FlushDnsCache);
            }
            Action::FlushFakeipCache => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在清理 Fake-IP 缓存...",
                    "Flushing Fake-IP cache...",
                )));
                effects.push(Effect::FlushFakeipCache);
            }
            Action::UpdateGeo => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在更新 GeoIP / GeoSite 数据库...",
                    "Updating GeoIP / GeoSite databases...",
                )));
                effects.push(Effect::UpdateGeo);
            }
            Action::ToggleLogsPause => {
                self.logs.paused = !self.logs.paused;
                if !self.logs.paused {
                    self.logs.follow_tail = true;
                }
                self.status = Some(StatusMessage::info(if self.logs.paused {
                    t(lang, "已暂停日志滚动", "Log scrolling paused")
                } else {
                    t(lang, "已恢复日志滚动", "Log scrolling resumed")
                }));
            }
            Action::CycleLogMinLevel => {
                let next = match self.logs.exact_level {
                    None => Some(LogLevel::Debug),
                    Some(LogLevel::Debug) => Some(LogLevel::Info),
                    Some(LogLevel::Info) => Some(LogLevel::Warning),
                    Some(LogLevel::Warning) => Some(LogLevel::Error),
                    Some(LogLevel::Error | LogLevel::Silent) => None,
                };
                return self.reduce(Action::SetLogExactLevel(next));
            }
            Action::SetLogMinLevel(level) => {
                self.logs.exact_level = None;
                self.set_log_min_level(level, &mut effects);
            }
            Action::SetLogExactLevel(exact) => {
                self.logs.exact_level = exact;
                self.logs.selected = 0;
                self.logs.scroll = 0;
                self.logs.follow_tail = true;
                // 若用户筛选 Debug 级别而当前流订阅级别高于 Debug，自动下调流订阅级别以免漏事件。
                if exact.unwrap_or(LogLevel::Debug) < self.logs.min_level {
                    self.set_log_min_level(LogLevel::Debug, &mut effects);
                }
            }
            Action::CycleCoreLogLevel => {
                let next = match self.general.log_level {
                    LogLevel::Debug => LogLevel::Info,
                    LogLevel::Info => LogLevel::Warning,
                    LogLevel::Warning => LogLevel::Error,
                    LogLevel::Error => LogLevel::Silent,
                    LogLevel::Silent => LogLevel::Debug,
                };
                self.general.log_level = next;
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => {
                        format!("正在切换内核日志级别为 {}...", i18n::log_level_label(next))
                    }
                    UiLanguage::EnUs => {
                        format!(
                            "Switching core log level to {}...",
                            i18n::log_level_label(next)
                        )
                    }
                }));
                effects.push(Effect::PatchGeneral(GeneralPatch {
                    log_level: Some(next),
                    ..GeneralPatch::default()
                }));
            }
            Action::SelectLogRow { index, open_detail } => {
                let entry = self.logs.matching_entries().nth(index).cloned();
                if let Some(entry) = entry {
                    self.logs.selected = index;
                    self.logs.follow_tail = false;
                    if open_detail {
                        self.modal = Some(ModalState::LogDetail { entry, scroll: 0 });
                    }
                }
            }
            Action::OpenSelectedLogDetail => {
                if let Some(entry) = self.logs.matching_entries().nth(self.logs.selected) {
                    self.modal = Some(ModalState::LogDetail {
                        entry: entry.clone(),
                        scroll: 0,
                    });
                }
            }
            Action::OpenLogExportModal => {
                self.modal = Some(ModalState::LogExport {
                    path: "cordtui-logs.log".to_owned(),
                    error: None,
                });
            }
            Action::ClearLogs => {
                self.logs.buffer.clear();
                self.logs.selected = 0;
                self.logs.scroll = 0;
                self.logs.follow_tail = true;
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "日志缓冲区已清空",
                    "Log buffer cleared",
                )));
            }
            Action::SelectTailnetPeer {
                index,
                toggle_exit_node,
            } => {
                let len = self
                    .tailnet_status
                    .as_ref()
                    .map_or(0, |status| status.peers.len());
                if index < len {
                    self.tools.tailnet_selected = index;
                    if toggle_exit_node {
                        self.toggle_selected_tailnet_exit_node(&mut effects);
                    }
                }
            }
            Action::OpenTailnetPeerDetail(index) => {
                if let Some(peer) = self.tailnet_peer_at_display_index(index) {
                    let peer_id = peer.id.clone();
                    self.tools.tailnet_selected = index;
                    self.modal = Some(ModalState::TailnetPeerDetail { peer_id });
                }
            }
            Action::ClearTailnetExitNode => {
                self.clear_tailnet_exit_node(&mut effects);
            }
            Action::SwitchTailnetTab(tab) => {
                self.tools.tailnet_tab = tab;
            }
            Action::ToggleTailnetTab => {
                self.tools.tailnet_tab = self.tools.tailnet_tab.toggle();
            }
            Action::ToggleTailnetEnable => {
                self.toggle_tailnet_enable(&mut effects);
            }
            Action::SelectTailnetSetting { index, activate } => {
                if index < crate::views::tailnet::TAILNET_SETTING_COUNT {
                    self.tools.tailnet_setting_selected = index;
                    if activate {
                        self.activate_selected_tailnet_setting(&mut effects);
                    }
                }
            }
            Action::RequestTailnetLogin => {
                self.request_tailnet_login(&mut effects);
            }
            Action::OpenTailnetLoginUrlModal => {
                if let Some(url) = self
                    .tailnet_status
                    .as_ref()
                    .and_then(|s| s.login_url.as_deref())
                    .filter(|u| !u.is_empty())
                {
                    self.modal = Some(ModalState::TailnetLoginUrl {
                        url: url.to_owned(),
                    });
                } else {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前没有可用的登录链接，请先按 [l] 获取",
                        "No login URL available yet; press [l] to request one",
                    )));
                }
            }
            Action::RequestTailnetLogout => {
                self.request_tailnet_logout();
            }
            Action::PingSelectedTailnetPeer => {
                if let Some(peer) = self.tailnet_peer_at_display_index(self.tools.tailnet_selected)
                {
                    let peer_id = peer.id.clone();
                    self.ping_tailnet_peer_by_id(&peer_id, &mut effects);
                }
            }
            Action::PingTailnetPeerById(peer_id) => {
                self.ping_tailnet_peer_by_id(&peer_id, &mut effects);
            }
            Action::ToggleTailnetExitNodeById(peer_id) => {
                self.toggle_tailnet_exit_node_by_id(&peer_id, &mut effects);
            }
            Action::ClearTailnetAuthKey => {
                if self.capabilities.supports_tailnet {
                    self.ask(
                        "清除授权密钥",
                        "Clear auth key",
                        "删除已保存的 Tailnet 密钥，重新授权时需再次输入。",
                        "Delete the saved Tailnet key. Future authorization may require a new key.",
                        ConfirmAction::ClearTailnetKey,
                    );
                }
            }
            Action::ToggleMitmCapture => {
                self.toggle_mitm_capture(&mut effects);
            }
            Action::SetMitmCapture(enabled) => {
                self.set_mitm_capture(enabled, &mut effects);
            }
            Action::RequestToggleMitmEnable => {
                if !self.capabilities.supports_mitm {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前后端不支持 MITM 配置",
                        "Active backend does not support MITM configuration",
                    )));
                } else if self.mitm_config.enable {
                    self.mitm_config.enable = false;
                    self.tools.mitm_config_dirty = true;
                    effects.push(Effect::SaveMitmConfig(self.mitm_config.clone()));
                } else {
                    self.modal = Some(ModalState::Confirm {
                        title: t(lang, "启用 HTTPS 解密", "Enable HTTPS Decryption").into(),
                        message: t(
                            lang,
                            "启用后内核将使用本地 CA 对命中主机名的 HTTPS 流量进行解密，请确认已了解安全风险并生成根 CA 证书。",
                            "The core will decrypt HTTPS traffic for matching hostnames using the local CA. Confirm to continue.",
                        )
                        .into(),
                        action: ConfirmAction::EnableMitm,
                        focus_confirm: false,
                scroll:0,
                    });
                }
            }
            Action::GenerateMitmCa => {
                self.generate_mitm_ca(&mut effects);
            }
            Action::RequestGenerateMitmCa => {
                if self
                    .mitm_status
                    .as_ref()
                    .and_then(|s| s.ca.as_ref())
                    .is_some()
                {
                    self.modal = Some(ModalState::Confirm {
                        title: t(lang, "重生成 MITM CA 证书", "Regenerate MITM CA").into(),
                        message: t(
                            lang,
                            "重新生成根 CA 会使旧证书失效，您需重新导出并更新系统信任库。确认继续？",
                            "Regenerating replaces the current root CA. You must re-export and reinstall it in OS trust stores. Continue?",
                        )
                        .into(),
                        action: ConfirmAction::RegenerateMitmCa,
                        focus_confirm: false,
                scroll:0,
                    });
                } else {
                    self.generate_mitm_ca(&mut effects);
                }
            }
            Action::SelectMitmExchange(index) => {
                let len = self
                    .mitm_status
                    .as_ref()
                    .map_or(0, |status| status.recent_exchanges.len());
                if index < len {
                    self.tools.mitm_selected = index;
                }
            }
            Action::CheckMitmTrust => {
                if !self.capabilities.supports_mitm {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前后端不支持信任库检查",
                        "Active backend does not support trust check",
                    )));
                } else {
                    self.status = Some(StatusMessage::info(t(
                        lang,
                        "正在检查 Linux 系统信任库...",
                        "Checking Linux system trust store...",
                    )));
                    effects.push(Effect::CheckMitmTrust);
                }
            }
            Action::OpenMitmExportCaModal => {
                if self
                    .mitm_status
                    .as_ref()
                    .and_then(|s| s.ca.as_ref())
                    .is_none()
                {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "尚未生成根 CA 证书",
                        "No root CA generated yet",
                    )));
                } else {
                    self.modal = Some(ModalState::MitmExportCa {
                        path: "./cordtui-mitm-ca.pem".into(),
                        error: None,
                    });
                }
            }
            Action::LoadMitmModules => {
                if self.capabilities.supports_mitm {
                    effects.push(Effect::LoadMitmModules);
                }
            }
            Action::SelectMitmModule(index) => {
                if index < self.mitm_modules.len() {
                    self.tools.mitm_module_selected = index;
                }
            }
            Action::FetchMitmModules(target) => {
                if !self.capabilities.supports_mitm {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前后端不支持模块拉取",
                        "Active backend does not support module fetch",
                    )));
                } else {
                    let resolved = match target {
                        Some(ref s) if s.is_empty() => self
                            .mitm_modules
                            .get(self.tools.mitm_module_selected)
                            .map(|m| m.name.clone()),
                        other => other,
                    };
                    self.status = Some(StatusMessage::info(match (&resolved, lang) {
                        (Some(name), UiLanguage::ZhCn) => format!("正在拉取模块 {name}..."),
                        (Some(name), UiLanguage::EnUs) => format!("Fetching module {name}..."),
                        (None, UiLanguage::ZhCn) => "正在拉取全部模块远程文件...".into(),
                        (None, UiLanguage::EnUs) => "Fetching all module resources...".into(),
                    }));
                    effects.push(Effect::FetchMitmModule(resolved));
                }
            }
            Action::OpenMitmRunScriptModal => {
                if !self.capabilities.supports_mitm {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前后端不支持运行 MITM 脚本",
                        "Active backend does not support MITM script execution",
                    )));
                } else {
                    self.modal = Some(ModalState::MitmRunScript {
                        name: String::new(),
                        error: None,
                    });
                }
            }
            Action::OpenMitmAddHostnameModal => {
                self.modal = Some(ModalState::MitmEditHostname {
                    index: None,
                    value: String::new(),
                    error: None,
                });
            }
            Action::OpenMitmEditHostnameModal => {
                if let Some(existing) = self
                    .mitm_config
                    .hostname
                    .get(self.tools.mitm_hostname_selected)
                    .cloned()
                {
                    self.modal = Some(ModalState::MitmEditHostname {
                        index: Some(self.tools.mitm_hostname_selected),
                        value: existing,
                        error: None,
                    });
                }
            }
            Action::DeleteSelectedMitmHostname => {
                let idx = self.tools.mitm_hostname_selected;
                if idx < self.mitm_config.hostname.len() {
                    self.mitm_config.hostname.remove(idx);
                    self.tools.mitm_config_dirty = true;
                    self.mitm_validation_issues.clear();
                    self.clamp_daemon_selections();
                }
            }
            Action::SelectMitmHostname(index) => {
                if index < self.mitm_config.hostname.len() {
                    self.tools.mitm_hostname_selected = index;
                }
            }
            Action::MoveMitmHostname { delta } => {
                let len = self.mitm_config.hostname.len();
                let idx = self.tools.mitm_hostname_selected;
                if len >= 2 && idx < len {
                    let target = (idx as isize + delta).clamp(0, (len - 1) as isize) as usize;
                    if target != idx {
                        self.mitm_config.hostname.swap(idx, target);
                        self.tools.mitm_hostname_selected = target;
                        self.tools.mitm_config_dirty = true;
                        self.mitm_validation_issues.clear();
                    }
                }
            }
            Action::ValidateMitmHostnames => {
                if !self.capabilities.supports_mitm {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前后端不支持主机名校验",
                        "Active backend does not support hostname validation",
                    )));
                } else {
                    self.status = Some(StatusMessage::info(t(
                        lang,
                        "正在校验主机名白名单...",
                        "Validating hostnames...",
                    )));
                    effects.push(Effect::ValidateMitmHostnames(
                        self.mitm_config.hostname.clone(),
                    ));
                }
            }
            Action::ToggleMitmOption(index) => {
                self.toggle_mitm_option(index);
            }
            Action::ApplyMitmConfig => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在保存 MITM 配置到 overrides.yaml 并热重载...",
                    "Saving MITM config to overrides.yaml and reloading...",
                )));
                effects.push(Effect::SaveMitmConfig(self.mitm_config.clone()));
            }
            Action::SetSubscriptionUpdateInterval(secs) => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在保存订阅自动更新间隔...",
                    "Saving subscription auto-update interval...",
                )));
                effects.push(Effect::ChangeDaemonSetting(
                    cordtui_domain::DaemonSetting::SubscriptionInterval(secs),
                ));
            }
            Action::OpenUpdateIntervalModal => {
                let current_secs = self.daemon_settings.subscription_update_interval_secs;
                let value = if current_secs == 0 {
                    String::new()
                } else {
                    (current_secs / 3600).max(1).to_string()
                };
                self.modal = Some(ModalState::EditUpdateInterval { value, error: None });
            }
            Action::OpenBackupExportModal => {
                self.modal = Some(ModalState::BackupExport {
                    path: "/var/lib/cordtui/cordtui-backup.json".to_owned(),
                    scope: BackupScope::all(),
                    focus: BackupExportField::Path,
                    error: None,
                });
            }
            Action::OpenBackupRestoreModal => {
                self.modal = Some(ModalState::BackupRestore {
                    path: "/var/lib/cordtui/cordtui-backup.json".to_owned(),
                    scope: BackupScope::all(),
                    strategy: RestoreStrategy::Replace,
                    focus: BackupRestoreField::Path,
                    inspect: None,
                    inspecting: false,
                    error: None,
                });
            }
            Action::SelectBackupExportField(field) => {
                if let Some(ModalState::BackupExport { focus, .. }) = &mut self.modal {
                    *focus = field;
                }
            }
            Action::SelectBackupRestoreField(field) => {
                if let Some(ModalState::BackupRestore { focus, .. }) = &mut self.modal {
                    *focus = field;
                }
            }
            Action::ToggleBackupScope(target) => {
                let index = match target {
                    BackupScopeTarget::Profiles => 1,
                    BackupScopeTarget::Overrides => 2,
                    BackupScopeTarget::DaemonSettings => 3,
                };
                match &mut self.modal {
                    Some(ModalState::BackupExport { focus, .. }) => {
                        *focus = BackupExportField::ALL[index]
                    }
                    Some(ModalState::BackupRestore { focus, .. }) => {
                        *focus = BackupRestoreField::ALL[index]
                    }
                    _ => {}
                }
                let scope_opt = match &mut self.modal {
                    Some(ModalState::BackupExport { scope, error, .. })
                    | Some(ModalState::BackupRestore { scope, error, .. }) => {
                        *error = None;
                        Some(scope)
                    }
                    _ => None,
                };
                if let Some(scope) = scope_opt {
                    match target {
                        BackupScopeTarget::Profiles => scope.profiles = !scope.profiles,
                        BackupScopeTarget::Overrides => scope.overrides = !scope.overrides,
                        BackupScopeTarget::DaemonSettings => {
                            scope.daemon_settings = !scope.daemon_settings
                        }
                    }
                }
            }
            Action::SetRestoreStrategy(next_strategy) => {
                if let Some(ModalState::BackupRestore {
                    strategy,
                    error,
                    focus,
                    ..
                }) = &mut self.modal
                {
                    *focus = BackupRestoreField::Strategy;
                    *strategy = next_strategy;
                    *error = None;
                }
            }
            Action::ToggleRestoreStrategy => {
                if let Some(ModalState::BackupRestore {
                    strategy, error, ..
                }) = &mut self.modal
                {
                    *strategy = strategy.toggle();
                    *error = None;
                }
            }
            Action::InspectBackupArchive => {
                self.request_inspect_backup(&mut effects);
            }
            Action::SwitchDnsTab(tab) => {
                self.tools.dns_tab = tab;
                self.tools.config_overrides_selected = 0;
                self.tools.config_overrides_scroll = 0;
                if tab != DnsTab::Live {
                    effects.push(Effect::LoadConfigOverrides);
                }
            }
            Action::CycleDnsTab { forward } => {
                self.tools.dns_tab = if forward {
                    self.tools.dns_tab.next()
                } else {
                    self.tools.dns_tab.prev()
                };
                self.tools.config_overrides_selected = 0;
                self.tools.config_overrides_scroll = 0;
                if self.tools.dns_tab != DnsTab::Live {
                    effects.push(Effect::LoadConfigOverrides);
                }
            }
            Action::SelectOverrideRow { index, activate } => {
                let fields = crate::views::config_overrides::fields_for_subpage(
                    self.tools.subpage,
                    self.tools.dns_tab,
                );
                if index < fields.len() {
                    self.tools.config_overrides_selected = index;
                    if activate {
                        self.activate_selected_override_field();
                    }
                }
            }
            Action::ResetSelectedOverride => {
                self.reset_selected_override_field();
            }
            Action::ReloadOverrides => {
                if !self.tools.config_overrides_saving {
                    if self.tools.config_overrides_dirty {
                        self.modal = Some(ModalState::Confirm {
                            title: t(lang, "放弃未保存的修改？", "Discard unsaved edits?").into(),
                            message: t(
                                lang,
                                "从磁盘重新加载覆写，丢弃当前表单修改。",
                                "Reload overrides from disk and discard edits in this form.",
                            )
                            .into(),
                            action: ConfirmAction::DiscardOverrides,
                            focus_confirm: false,
                            scroll: 0,
                        });
                    } else {
                        effects.push(Effect::LoadConfigOverrides);
                    }
                }
            }
            Action::SaveConfigOverrides => {
                self.request_save_config_overrides(&mut effects);
            }
            Action::OpenProviderEditor(template) => {
                self.open_yaml(
                    Source::Providers,
                    if template {
                        "rule-providers:\n  ".into()
                    } else {
                        String::new()
                    },
                );
            }
            Action::OpenOverridesYamlModal => {
                self.open_yaml(
                    Source::Overrides,
                    self.tools.config_overrides.raw_yaml.clone(),
                );
            }
            Action::Scroll { region, delta } => {
                self.apply_scroll(region, delta);
            }
        }
        self.clear_inactive_notices();
        self.track_form(&effects);
        if !matches!(self.modal, Some(ModalState::CommandPalette { .. })) {
            self.palette.close();
        }
        if self.language != lang
            || self.preferences.show_region_code != self.overview.show_region_code
        {
            if self.language != lang {
                self.preferences.language = Some(self.language);
            }
            self.preferences.show_region_code = self.overview.show_region_code;
            effects.push(Effect::Persist(self.preferences.clone()));
        }
        if follow_keyboard
            && self.active_tab == Tab::Proxies
            && self.proxies.view_mode == ProxiesViewMode::List
        {
            self.proxies.reveal_group = true;
        }
        let p = &mut self.preferences.proxies;
        let view = &self.proxies;
        if group_before != view.selected_group
            || folds_before != view.collapsed_groups.len()
            || p.sort != view.sort
            || p.view_mode != view.view_mode
            || p.layout != view.layout
            || p.card_size != view.card_size
            || p.hide_timeout_proxies != view.hide_timeout_proxies
        {
            p.sort = view.sort;
            p.view_mode = view.view_mode;
            p.layout = view.layout;
            p.card_size = view.card_size;
            p.hide_timeout_proxies = view.hide_timeout_proxies;
            if let Some(group) = view.current_group_name() {
                p.selected_group = Some(group.to_owned());
            }
            p.collapsed_groups.clone_from(&view.collapsed_groups);
            effects.push(Effect::Persist(self.preferences.clone()));
        }
        effects
    }

    fn request_traffic_report_if_supported(&self, effects: &mut Vec<Effect>) {
        if self.capabilities.supports_persistent_traffic {
            effects.push(Effect::LoadTrafficReport {
                range: self.traffic_view.range,
                period_offset: self.traffic_view.period_offset,
                bucket_index: self.traffic_view.selected_bucket,
            });
        }
    }

    /// 返回全量流量排行榜经关键词过滤后的条目列表（优先使用 `all_*` 全量榜单，缺省回退 `top_*`）。
    pub fn filtered_traffic_rank_items(
        &self,
        dimension: TrafficRankDimension,
        query: &str,
    ) -> Vec<&cordtui_domain::TrafficRankItem> {
        let Some(report) = self
            .persisted_traffic_report
            .as_ref()
            .filter(|r| r.range == self.traffic_view.range)
        else {
            return vec![];
        };
        let source: &[cordtui_domain::TrafficRankItem] = match dimension {
            TrafficRankDimension::Apps => {
                if !report.all_apps.is_empty() {
                    &report.all_apps
                } else {
                    &report.top_apps
                }
            }
            TrafficRankDimension::Domains => {
                if !report.all_domains.is_empty() {
                    &report.all_domains
                } else {
                    &report.top_domains
                }
            }
            TrafficRankDimension::Nodes => {
                if !report.all_nodes.is_empty() {
                    &report.all_nodes
                } else {
                    &report.top_nodes
                }
            }
        };
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return source.iter().collect();
        }
        source
            .iter()
            .filter(|item| item.name.to_ascii_lowercase().contains(&q))
            .collect()
    }

    fn preview_selected_provider(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        let Some(row) = self.tools.provider_rows().nth(self.tools.provider_selected) else {
            return;
        };
        if row.kind != ProviderKind::Rule {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "仅规则集支持内容预览",
                "Preview is only available for rule providers",
            )));
            return;
        }
        let name = row.item.name.clone();
        self.document_serial = self.document_serial.wrapping_add(1);
        let serial = self.document_serial;
        let loading = StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("正在加载规则集 '{name}' 预览..."),
            UiLanguage::EnUs => format!("Loading rule provider '{name}' preview..."),
        });
        self.status = Some(loading.clone());
        self.tools.preview_pending = Some((serial, name.clone(), loading));
        effects.push(Effect::PreviewRuleProvider { name, serial });
    }

    fn tailnet_peer_at_display_index(
        &self,
        display_idx: usize,
    ) -> Option<&cordtui_domain::TailnetPeer> {
        let status = self.tailnet_status.as_ref()?;
        let order = crate::views::tailnet::sorted_peer_indices(&status.peers);
        let &raw_idx = order.get(display_idx)?;
        status.peers.get(raw_idx)
    }

    fn toggle_selected_tailnet_exit_node(&mut self, effects: &mut Vec<Effect>) {
        let Some(peer) = self.tailnet_peer_at_display_index(self.tools.tailnet_selected) else {
            return;
        };
        let peer_id = peer.id.clone();
        self.toggle_tailnet_exit_node_by_id(&peer_id, effects);
    }

    fn toggle_tailnet_exit_node_by_id(&mut self, peer_id: &str, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "当前后端不支持 Tailscale 组网控制",
                "Active backend does not support Tailnet control",
            )));
            return;
        }
        let Some(status) = &self.tailnet_status else {
            return;
        };
        let Some(peer) = status.peers.iter().find(|p| p.id == peer_id) else {
            return;
        };
        if !peer.exit_node && !peer.exit_node_option {
            let name = crate::views::tailnet::peer_display_name(peer).to_owned();
            self.status = Some(StatusMessage::warning(match lang {
                UiLanguage::ZhCn => format!("节点 {name} 未开放 Exit Node 选项"),
                UiLanguage::EnUs => format!("Peer {name} is not advertised as an exit node"),
            }));
            return;
        }
        let target = if peer.exit_node {
            None
        } else {
            let id = if peer.id.is_empty() {
                peer.name.clone()
            } else {
                peer.id.clone()
            };
            Some(id)
        };
        self.status = Some(StatusMessage::info(match (&target, lang) {
            (Some(node), UiLanguage::ZhCn) => format!("正在切换 Tailscale Exit Node -> {node}..."),
            (Some(node), UiLanguage::EnUs) => format!("Setting Tailscale exit node -> {node}..."),
            (None, UiLanguage::ZhCn) => "正在清除 Tailscale Exit Node...".into(),
            (None, UiLanguage::EnUs) => "Clearing Tailscale exit node...".into(),
        }));
        effects.push(Effect::SetTailnetExitNode(target));
    }

    fn toggle_tailnet_enable(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "当前后端不支持 Tailscale 组网控制",
                "Active backend does not support Tailnet control",
            )));
            return;
        }
        let currently_on = self.tailnet_config.enable
            || matches!(
                self.tailnet_status.as_ref().map(|s| &s.state),
                Some(cordtui_domain::TailnetState::Running)
            );
        if currently_on {
            self.modal = Some(ModalState::Confirm {
                title: t(lang, "停用 Tailscale", "Turn Off Tailscale").into(),
                message: t(
                    lang,
                    "停用后本机将断开 Tailnet 组网并停止通过 TAILSCALE 路由流量，确定继续？",
                    "This disconnects from the tailnet and stops routing TAILSCALE traffic. Continue?",
                )
                .into(),
                action: ConfirmAction::TailnetDisable,
                focus_confirm: false,
                scroll:0,
            });
        } else {
            self.status = Some(StatusMessage::info(t(
                lang,
                "正在启用 Tailscale...",
                "Enabling Tailscale...",
            )));
            effects.push(Effect::UpdateTailnetConfig(TailnetConfigUpdate {
                enable: Some(true),
                ..TailnetConfigUpdate::default()
            }));
        }
    }

    fn activate_selected_tailnet_setting(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            return;
        }
        let cfg = self.tailnet_config.clone();
        match self.tools.tailnet_setting_selected {
            0 => self.toggle_tailnet_enable(effects),
            1 => {
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::Hostname,
                    value: cfg.hostname,
                    error: None,
                });
            }
            2 => {
                let next = !cfg.ephemeral;
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在更新 ephemeral 选项...",
                    "Updating ephemeral option...",
                )));
                effects.push(Effect::UpdateTailnetConfig(TailnetConfigUpdate {
                    ephemeral: Some(next),
                    ..TailnetConfigUpdate::default()
                }));
            }
            3 => {
                let next = !cfg.accept_routes;
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在更新 accept-routes 选项...",
                    "Updating accept-routes option...",
                )));
                effects.push(Effect::UpdateTailnetConfig(TailnetConfigUpdate {
                    accept_routes: Some(next),
                    ..TailnetConfigUpdate::default()
                }));
            }
            4 => {
                let next = !cfg.exit_node_allow_lan_access;
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在更新 Exit Node LAN 访问选项...",
                    "Updating exit node LAN access...",
                )));
                effects.push(Effect::UpdateTailnetConfig(TailnetConfigUpdate {
                    exit_node_allow_lan_access: Some(next),
                    ..TailnetConfigUpdate::default()
                }));
            }
            5 => {
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::ControlUrl,
                    value: cfg.control_url,
                    error: None,
                });
            }
            6 => {
                // 安全策略：守护进程绝不回传 authKey 明文，编辑弹窗始终从空输入开始。
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::AuthKey,
                    value: String::new(),
                    error: None,
                });
            }
            7 => {
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::DialerProxy,
                    value: cfg.dialer_proxy,
                    error: None,
                });
            }
            8 => {
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::InterfaceName,
                    value: cfg.interface_name,
                    error: None,
                });
            }
            9 => {
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::RoutingMark,
                    value: if cfg.routing_mark == 0 {
                        String::new()
                    } else {
                        cfg.routing_mark.to_string()
                    },
                    error: None,
                });
            }
            10 => {
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::InboundTcp,
                    value: cfg
                        .inbound
                        .tcp
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    error: None,
                });
            }
            11 => {
                self.modal = Some(ModalState::TailnetEditField {
                    field: TailnetSettingField::InboundUdp,
                    value: cfg
                        .inbound
                        .udp
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    error: None,
                });
            }
            _ => {}
        }
    }

    fn clear_tailnet_auth_key(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            return;
        }
        self.status = Some(StatusMessage::info(t(
            lang,
            "正在清除授权密钥...",
            "Clearing auth key...",
        )));
        effects.push(Effect::UpdateTailnetConfig(TailnetConfigUpdate {
            auth_key: AuthKeyUpdate::Clear,
            ..TailnetConfigUpdate::default()
        }));
    }

    fn request_tailnet_login(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            return;
        }
        self.status = Some(StatusMessage::info(t(
            lang,
            "正在向内核请求 Tailscale 登录链接...",
            "Requesting Tailscale login URL...",
        )));
        effects.push(Effect::TailnetLogin);
    }

    fn request_tailnet_logout(&mut self) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            return;
        }
        let retires_key = self.tailnet_config.has_auth_key && !self.tailnet_config.ephemeral;
        let msg = if retires_key {
            t(
                lang,
                "登出将注销当前设备会话并重新要求认证。注意：非 ephemeral 模式下已配置的 auth-key 将一并停用/不再自动复用。",
                "Signing out logs this device out of the tailnet. Note: non-ephemeral auth-key credentials may be retired.",
            )
        } else {
            t(
                lang,
                "登出将注销当前 Tailscale 设备会话，重新使用需再次登录，确定继续？",
                "Signing out logs this device out of the tailnet. You will need to sign in again. Continue?",
            )
        };
        self.modal = Some(ModalState::Confirm {
            title: t(lang, "登出 Tailscale", "Sign Out Tailscale").into(),
            message: msg.into(),
            action: ConfirmAction::TailnetLogout,
            focus_confirm: false,
            scroll: 0,
        });
    }

    fn ping_tailnet_peer_by_id(&mut self, peer_id: &str, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            return;
        }
        let Some(peer) = self
            .tailnet_status
            .as_ref()
            .and_then(|s| s.peers.iter().find(|p| p.id == peer_id))
        else {
            return;
        };
        if !peer.online {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "目标节点当前离线，无法 Ping",
                "Cannot ping an offline peer",
            )));
            return;
        }
        let Some(addr) = peer.ips.first().cloned() else {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "目标节点无可用 Tailnet IP 地址",
                "Peer has no Tailnet IP address",
            )));
            return;
        };
        let pid = peer.id.clone();
        self.tools.tailnet_pinging.insert(pid.clone());
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("正在 Ping {addr}..."),
            UiLanguage::EnUs => format!("Pinging {addr}..."),
        }));
        effects.push(Effect::TailnetPing {
            peer_id: pid,
            addr,
            timeout_ms: 5_000,
        });
    }

    fn clear_tailnet_exit_node(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tailnet {
            return;
        }
        self.status = Some(StatusMessage::info(t(
            lang,
            "正在清除 Tailscale Exit Node...",
            "Clearing Tailscale exit node...",
        )));
        effects.push(Effect::SetTailnetExitNode(None));
    }

    fn toggle_mitm_capture(&mut self, effects: &mut Vec<Effect>) {
        let next = !self
            .mitm_status
            .as_ref()
            .is_some_and(|status| status.capture_enabled);
        self.set_mitm_capture(next, effects);
    }

    fn set_mitm_capture(&mut self, enabled: bool, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_mitm {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "当前后端不支持 MITM 抓包控制",
                "Active backend does not support MITM capture",
            )));
            return;
        }
        self.status = Some(StatusMessage::info(if enabled {
            t(lang, "正在开启 MITM 抓包...", "Enabling MITM capture...")
        } else {
            t(lang, "正在关闭 MITM 抓包...", "Disabling MITM capture...")
        }));
        effects.push(Effect::SetMitmCapture(enabled));
    }

    fn generate_mitm_ca(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_mitm {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "当前后端不支持生成 MITM CA 证书",
                "Active backend does not support MITM CA generation",
            )));
            return;
        }
        self.status = Some(StatusMessage::info(t(
            lang,
            "正在生成 MITM CA 证书...",
            "Generating MITM CA certificate...",
        )));
        effects.push(Effect::GenerateMitmCa);
    }

    fn set_tools_subpage(&mut self, subpage: ToolsSubpage, effects: &mut Vec<Effect>) {
        self.exit_search_mode();
        self.recording = None;
        self.tools.subpage = subpage;
        self.tools.info_scroll = 0;
        self.tools.theme_cursor = None;
        effects.push(Effect::SyncStreams {
            tab: self.active_tab,
            tools_subpage: subpage,
            log_level: self.logs.min_level,
        });
        match subpage {
            ToolsSubpage::Resources => {
                effects.push(Effect::LoadGeoStatus);
                effects.push(Effect::LoadDaemonSettings);
                effects.push(Effect::RefreshTab(Tab::Tools));
            }
            ToolsSubpage::Network => {
                effects.push(Effect::RefreshTab(Tab::Tools));
                effects.push(Effect::LoadConfigOverrides);
            }
            ToolsSubpage::Dns
            | ToolsSubpage::General
            | ToolsSubpage::Tun
            | ToolsSubpage::Sniffer
            | ToolsSubpage::Ntp => {
                self.tools.config_overrides_selected = 0;
                self.tools.config_overrides_scroll = 0;
                effects.push(Effect::LoadConfigOverrides);
            }
            ToolsSubpage::Tailscale if self.capabilities.supports_tailnet => {
                effects.push(Effect::LoadTailnetStatus);
                effects.push(Effect::LoadTailnetConfig);
            }
            ToolsSubpage::MitmCapture if self.capabilities.supports_mitm => {
                effects.push(Effect::LoadMitmStatus);
                effects.push(Effect::LoadMitmConfig);
            }
            ToolsSubpage::MitmCertificate if self.capabilities.supports_mitm => {
                effects.push(Effect::LoadMitmStatus);
                effects.push(Effect::CheckMitmTrust);
            }
            ToolsSubpage::MitmModules if self.capabilities.supports_mitm => {
                effects.push(Effect::LoadMitmModules);
            }
            ToolsSubpage::MitmHostnames | ToolsSubpage::MitmOptions
                if self.capabilities.supports_mitm =>
            {
                effects.push(Effect::LoadMitmConfig);
            }
            ToolsSubpage::About => effects.push(Effect::LoadVersions),
            ToolsSubpage::Backup => {
                effects.push(Effect::LoadDaemonSettings);
            }
            _ => {}
        }
    }

    fn toggle_mitm_option(&mut self, index: usize) {
        match index {
            0 => {
                self.mitm_config.skip_server_cert_verify = !self.mitm_config.skip_server_cert_verify
            }
            1 => self.mitm_config.auto_quic_block = !self.mitm_config.auto_quic_block,
            2 => self.mitm_config.h2 = !self.mitm_config.h2,
            3 => self.mitm_config.decrypt_untrusted = !self.mitm_config.decrypt_untrusted,
            _ => return,
        }
        self.tools.mitm_option_selected = index;
        self.tools.mitm_config_dirty = true;
    }

    fn activate_tools_menu_row(&mut self, index: usize, effects: &mut Vec<Effect>) {
        let lang = self.language;
        match index {
            0 => self.set_tools_subpage(ToolsSubpage::Resources, effects),
            1 => self.set_tools_subpage(ToolsSubpage::Network, effects),
            2 => self.set_tools_subpage(ToolsSubpage::Dns, effects),
            3 => self.set_tools_subpage(ToolsSubpage::Logs, effects),
            4 => self.set_tools_subpage(ToolsSubpage::Tailscale, effects),
            5 => {
                if !self.capabilities.supports_mitm {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "当前内核未启用 HTTPS 解密功能",
                        "HTTPS Decrypt is not enabled in the current core",
                    )));
                }
                self.set_tools_subpage(ToolsSubpage::MitmCapture, effects);
            }
            6 => self.set_tools_subpage(ToolsSubpage::MitmCertificate, effects),
            7 => self.set_tools_subpage(ToolsSubpage::MitmModules, effects),
            8 => self.set_tools_subpage(ToolsSubpage::MitmHostnames, effects),
            9 => self.set_tools_subpage(ToolsSubpage::MitmOptions, effects),
            10 => {
                let next = self.language.toggle();
                self.language = next;
                self.status = Some(StatusMessage::success(match next {
                    UiLanguage::ZhCn => "界面语言已切换为简体中文",
                    UiLanguage::EnUs => "Language switched to English",
                }));
            }
            11 => self.set_tools_subpage(ToolsSubpage::Theme, effects),
            12 => self.set_tools_subpage(ToolsSubpage::Keybindings, effects),
            13 => self.set_tools_subpage(ToolsSubpage::Backup, effects),
            14 => self.set_tools_subpage(ToolsSubpage::General, effects),
            15 => self.set_tools_subpage(ToolsSubpage::Tun, effects),
            16 => self.set_tools_subpage(ToolsSubpage::Sniffer, effects),
            18 => self.set_tools_subpage(ToolsSubpage::About, effects),
            17 => self.set_tools_subpage(ToolsSubpage::Ntp, effects),
            _ => {}
        }
    }

    fn set_log_min_level(&mut self, level: LogLevel, effects: &mut Vec<Effect>) {
        self.logs.min_level = level;
        let lang = self.language;
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("日志级别过滤：{}", i18n::log_level_label(level)),
            UiLanguage::EnUs => format!("Log min level: {}", i18n::log_level_label(level)),
        }));
        if self.active_tab == Tab::Tools && self.tools.subpage == ToolsSubpage::Logs {
            effects.push(Effect::SyncStreams {
                tab: Tab::Tools,
                tools_subpage: ToolsSubpage::Logs,
                log_level: self.logs.min_level,
            });
        }
    }

    fn trigger_update_selected_profile(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.profiles.store_available {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "未配置本地 ProfileStore（只读模式）",
                "ProfileStore is not configured (read-only mode)",
            )));
        } else if let Some(entry) = self.profiles.selected_entry() {
            let id = entry.id.clone();
            let name = entry.name.clone();
            self.status = Some(StatusMessage::info(match lang {
                UiLanguage::ZhCn => format!("正在更新配置 {name}..."),
                UiLanguage::EnUs => format!("Updating profile {name}..."),
            }));
            effects.push(Effect::UpdateProfile { id });
        }
    }

    fn trigger_validate_selected_profile(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.profiles.store_available {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "未配置本地 ProfileStore（只读模式）",
                "ProfileStore is not configured (read-only mode)",
            )));
        } else if let Some(entry) = self.profiles.selected_entry() {
            let id = entry.id.clone();
            let name = entry.name.clone();
            self.status = Some(StatusMessage::info(match lang {
                UiLanguage::ZhCn => format!("正在校验配置 {name}..."),
                UiLanguage::EnUs => format!("Validating profile {name}..."),
            }));
            effects.push(Effect::ValidateProfile { id, name });
        }
    }

    fn trigger_request_delete_selected_profile(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.profiles.store_available {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "未配置本地 ProfileStore（只读模式）",
                "ProfileStore is not configured (read-only mode)",
            )));
        } else if let Some(entry) = self.profiles.selected_entry() {
            let mut msg = match lang {
                UiLanguage::ZhCn => format!("确认删除配置 '{}' ({})？", entry.name, entry.id),
                UiLanguage::EnUs => format!("Delete profile '{}' ({})?", entry.name, entry.id),
            };
            if entry.active {
                msg.push_str(match lang {
                    UiLanguage::ZhCn => {
                        "\n[!] 该配置当前处于激活状态，删除后旧配置只保留到内核进程重启或切换配置。"
                    }
                    UiLanguage::EnUs => {
                        "\n[!] The running profile stays in memory until the core process restarts or you switch profiles."
                    }
                });
            }
            let proxy_prov = self.tools.providers.proxies.len();
            let rule_prov = self.tools.providers.rules.len();
            if entry.active && (proxy_prov > 0 || rule_prov > 0) {
                msg.push_str(&match lang {
                    UiLanguage::ZhCn => format!(
                        "\n[!] 当前运行配置引用了 {proxy_prov} 个代理集 / {rule_prov} 个规则集，请确认无误。"
                    ),
                    UiLanguage::EnUs => format!(
                        "\n[!] Active runtime references {proxy_prov} proxy / {rule_prov} rule provider(s)."
                    ),
                });
            }
            let id = entry.id.clone();
            let name = entry.name.clone();
            let action = if entry.source_url.is_some() {
                effects.push(Effect::CheckProfileDeletion { id: id.clone() });
                ConfirmAction::InspectDeleteProfile { id, name }
            } else {
                ConfirmAction::DeleteProfile {
                    id,
                    name,
                    version: None,
                }
            };
            self.modal = Some(ModalState::Confirm {
                title: t(lang, "删除配置", "Delete Profile").into(),
                message: msg,
                action,
                focus_confirm: false,
                scroll: 0,
            });
        }
    }

    fn move_selected_profile_order(&mut self, delta: isize, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.profiles.store_available {
            return;
        }
        if !self.profiles.search_query.trim().is_empty() {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "搜索过滤中暂不支持调整顺序，请先清除过滤",
                "Clear search filter before reordering profiles",
            )));
            return;
        }
        let len = self.profiles.entries.len();
        if len < 2 {
            return;
        }
        let cur = self.profiles.selected.min(len - 1);
        let target = if delta < 0 {
            if cur == 0 {
                return;
            }
            cur - 1
        } else {
            if cur + 1 >= len {
                return;
            }
            cur + 1
        };
        let mut ordered_ids: Vec<String> =
            self.profiles.entries.iter().map(|e| e.id.clone()).collect();
        ordered_ids.swap(cur, target);
        self.profiles.entries.swap(cur, target);
        self.profiles.selected = target;
        effects.push(Effect::ReorderProfiles { ordered_ids });
    }

    /// 消费后台任务与控制面流事件，更新状态并按需触发后续副作用。
    pub fn apply_backend_event(&mut self, event: BackendEvent) -> Vec<Effect> {
        if let Some(effects) = self.finish_form(&event) {
            return effects;
        }
        let mut effects = Vec::new();
        let lang = self.language;
        // 只有同类快照返回后，才能撤下仍由该请求占用的底栏。
        let source = std::mem::discriminant(&event);
        if let Some((kind, message)) = &self.snapshot_error
            && *kind == source
        {
            if self.status.as_ref() == Some(message) {
                self.status = None;
            }
            self.snapshot_error = None;
        }
        match event {
            BackendEvent::ConfigChanged => {
                effects.push(Effect::RefreshConfig);
                if let Some(ModalState::NodeSync(dialog)) = &mut self.modal {
                    dialog.needs_refresh = true;
                    self.refresh_node_sync(&mut effects);
                }
                if self.active_tab == Tab::Tools
                    && !self.tools.config_overrides_dirty
                    && !self.tools.config_overrides_saving
                    && (self.modal.is_none()
                        || matches!(self.modal, Some(ModalState::EditOverridesYaml { .. })))
                {
                    effects.push(Effect::LoadConfigOverrides);
                }
            }
            BackendEvent::OverridesQueueFull => {
                self.tools.config_overrides_saving = false;
                self.status = Some(StatusMessage::error(t(
                    lang,
                    "保存队列已满，请稍后重试",
                    "Save queue full. Retry shortly.",
                )));
            }
            BackendEvent::ControlQueueFull => {
                self.status = Some(StatusMessage::error(t(
                    lang,
                    "操作过多，本次未提交。请稍后重试",
                    "Too many changes. This operation was not submitted. Retry shortly.",
                )));
            }
            BackendEvent::ClientReplaced => self.client_replaced = true,
            BackendEvent::ReleaseChecked(component, result) => {
                self.release_checks[component as usize] = result;
            }
            BackendEvent::PreferencesSaved(result) => {
                if let Err(err) = result {
                    self.status = Some(StatusMessage::error(err));
                }
            }

            BackendEvent::VersionLoaded(Ok(version)) => {
                self.core_version = version;
                self.mark_connected();
            }
            BackendEvent::VersionLoaded(Err(err)) => {
                self.connected = false;
                self.connected_since = None;
                self.status = Some(StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("内核连接错误：{err}"),
                    UiLanguage::EnUs => format!("Core error: {err}"),
                }));
                self.connection_error = self.status.clone();
            }
            BackendEvent::GeneralLoaded(Ok(general)) => {
                let route_changed = self.connected
                    && (self.general.mode != general.mode
                        || self.general.mixed_port != general.mixed_port
                        || self.general.tun != general.tun);
                self.general = general;
                if route_changed {
                    self.route_changed(&mut effects);
                }
                self.mark_connected();
            }
            BackendEvent::GeneralLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("加载通用配置失败：{err}"),
                    UiLanguage::EnUs => format!("Failed to load general config: {err}"),
                }));
                self.snapshot_error = self.status.clone().map(|message| (source, message));
            }
            BackendEvent::GeneralPatched { patch, result } => match result {
                Ok(()) => {
                    self.general.apply_patch(&patch);
                    if patch.mode.is_some() || patch.mixed_port.is_some() || patch.tun.is_some() {
                        self.route_changed(&mut effects);
                    }
                    self.mark_connected();
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "配置已更新",
                        "Configuration updated",
                    )));
                }
                Err(BackendError::Rejected {
                    code: Some(code), ..
                }) if code == "no_active_profile" => {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "请先激活可用配置，或在工具中保存覆写供下次激活",
                        "Activate a profile first or save overrides in Tools for later.",
                    )));
                }
                Err(err) => {
                    let message = match lang {
                        UiLanguage::ZhCn => format!("配置更新失败：{err}"),
                        UiLanguage::EnUs => format!("Update failed: {err}"),
                    };
                    if let Some(ModalState::EditPort { error, .. }) = &mut self.modal
                        && patch.mixed_port.is_some()
                    {
                        *error = Some(message.clone());
                    }
                    self.status = Some(StatusMessage::error(message));
                }
            },
            BackendEvent::ProxiesLoaded(Ok(catalog)) => {
                self.proxies
                    .replace_catalog(catalog, self.preferences.proxies.selected_group.as_deref());
                self.mark_connected();
            }
            BackendEvent::ProxiesLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("加载代理列表失败：{err}"),
                    UiLanguage::EnUs => format!("Failed to load proxies: {err}"),
                }));
                self.snapshot_error = self.status.clone().map(|message| (source, message));
            }
            BackendEvent::ProxySelected {
                group,
                proxy,
                result,
            } => match result {
                Ok(()) => {
                    if let Some(g) = self
                        .proxies
                        .catalog
                        .groups
                        .iter_mut()
                        .find(|g| g.name == group)
                    {
                        g.now = Some(proxy.clone());
                        if g.group_type.supports_unfix() {
                            g.fixed = Some(proxy.clone());
                        }
                    }
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("已切换 {group} -> {proxy}"),
                        UiLanguage::EnUs => format!("Switched {group} -> {proxy}"),
                    }));
                    self.route_changed(&mut effects);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("切换 {group} -> {proxy} 失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to switch {group} -> {proxy}: {err}"),
                    }));
                }
            },
            BackendEvent::ProxyUnfixed { group, result } => match result {
                Ok(()) => {
                    if let Some(g) = self
                        .proxies
                        .catalog
                        .groups
                        .iter_mut()
                        .find(|g| g.name == group)
                    {
                        g.fixed = None;
                    }
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("已取消固定 {group}"),
                        UiLanguage::EnUs => format!("Unfixed {group}"),
                    }));
                    self.route_changed(&mut effects);
                    effects.push(Effect::RefreshTab(Tab::Proxies));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("取消固定 {group} 失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to unfix {group}: {err}"),
                    }));
                }
            },
            BackendEvent::ProxyDelayStarted { proxy } => {
                self.proxies.queued_proxies.remove(&proxy);
                self.proxies.testing_proxies.insert(proxy);
            }
            BackendEvent::ProxyDelayUpdated { proxy, result } => {
                self.proxies.queued_proxies.remove(&proxy);
                self.proxies.testing_proxies.remove(&proxy);
                if let Some(node) = self
                    .proxies
                    .catalog
                    .nodes
                    .iter_mut()
                    .find(|n| n.name == proxy)
                {
                    match &result {
                        Ok(ms) => {
                            node.delay_ms = Some(*ms);
                            node.alive = true;
                        }
                        Err(_) => {
                            node.delay_ms = None;
                            node.alive = false;
                        }
                    }
                }
                if self.proxies.testing_group.is_none() {
                    match result {
                        Ok(ms) => {
                            self.status = Some(StatusMessage::success(format!("{proxy}: {ms} ms")));
                        }
                        Err(err) => {
                            self.status = Some(StatusMessage::warning(format!("{proxy}: {err}")));
                        }
                    }
                }
            }
            BackendEvent::GroupDelayTestFinished {
                group,
                tested,
                succeeded,
            } => {
                if self.proxies.testing_group.as_deref() == Some(group.as_str()) {
                    self.proxies.testing_group = None;
                }
                if let Some(g) = self.proxies.catalog.group(&group) {
                    for member in &g.members {
                        self.proxies.queued_proxies.remove(member);
                    }
                }
                self.status = Some(StatusMessage::success(match lang {
                    UiLanguage::ZhCn => {
                        format!("策略组 '{group}' 测速完成：{succeeded}/{tested} 可用")
                    }
                    UiLanguage::EnUs => {
                        format!("Group '{group}' delay test done: {succeeded}/{tested} alive")
                    }
                }));
            }
            BackendEvent::ProfilesLoaded(Ok(entries)) => {
                if let Some(previous) = self.profiles.load_error.take()
                    && self.status.as_ref() == Some(&previous)
                {
                    self.status = None;
                }
                self.profiles.loaded = true;
                let previous = self.profiles.selected_entry().map(|p| p.id.clone());
                self.profiles.entries = entries;
                if let Some(selected) = previous
                    .and_then(|id| self.profiles.filtered_entries().position(|p| p.id == id))
                {
                    self.profiles.selected = selected;
                }
                self.profiles.clamp_selection();
            }
            BackendEvent::ProfilesLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("加载配置列表失败：{err}"),
                    UiLanguage::EnUs => format!("Failed to load profiles: {err}"),
                }));
                self.profiles.load_error = self.status.clone();
            }
            BackendEvent::NodeSync { serial, result } => {
                self.receive_node_sync(serial, result, &mut effects);
            }
            BackendEvent::ProfileImported(Ok(entry)) => {
                let name = entry.name.clone();
                let id = entry.id.clone();
                self.profiles.entries.retain(|e| e.id != id);
                self.profiles.entries.push(entry);
                if self.active_tab == Tab::Dashboard && self.modal.is_none() {
                    self.switch_tab(Tab::Profiles, &mut effects);
                }
                self.profiles.search_query.clear();
                self.profiles.selected = self.profiles.entries.len() - 1;
                self.status = Some(StatusMessage::success(match lang {
                    UiLanguage::ZhCn => format!("已导入配置 '{name}'，按 Enter 启用"),
                    UiLanguage::EnUs => format!("Imported '{name}'. Enter to activate."),
                }));
            }
            BackendEvent::ProfileImported(Err(err)) => {
                let message = match lang {
                    UiLanguage::ZhCn => format!("导入失败：{err}"),
                    UiLanguage::EnUs => format!("Import failed: {err}"),
                };
                if let Some(ModalState::ImportProfile { error, .. }) = &mut self.modal {
                    *error = Some(message.clone());
                }
                self.status = Some(StatusMessage::error(message));
            }
            BackendEvent::ProfilesUpdated(result) => {
                effects.push(Effect::RefreshTab(Tab::Profiles));
                self.status = Some(match result {
                    Err(err) => StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("更新失败：{err}"),
                        UiLanguage::EnUs => format!("Update failed: {err}"),
                    }),
                    Ok(batch) => {
                        let failures = batch.sources.iter().filter(|s| s.error.is_some()).count();
                        let updated = batch.sources.len() - failures;
                        let synced: usize = batch.targets.iter().map(|t| t.stats.updated).sum();
                        let missing: usize = batch.targets.iter().map(|t| t.stats.missing).sum();
                        let errors = batch.targets.iter().filter(|t| t.error.is_some()).count();
                        let mut message = match lang {
                            UiLanguage::ZhCn => format!("订阅已更新 {updated}，失败 {failures}"),
                            UiLanguage::EnUs => {
                                format!("Subscriptions · {updated} updated, {failures} failed")
                            }
                        };
                        if !batch.targets.is_empty() {
                            message.push_str(&match lang {
                                UiLanguage::ZhCn=>format!("  节点更新 {synced}，缺失 {missing}，同步失败 {errors}"),
                                UiLanguage::EnUs=>format!("  Nodes · {synced} updated, {missing} missing, {errors} sync failures"),
                            });
                        }
                        if let Some(detail) = batch
                            .sources
                            .iter()
                            .find_map(|s| s.error.as_ref())
                            .or_else(|| batch.targets.iter().find_map(|t| t.error.as_ref()))
                        {
                            StatusMessage::error(format!("{message} · {detail}"))
                        } else if missing > 0 {
                            StatusMessage::warning(message)
                        } else {
                            StatusMessage::success(message)
                        }
                    }
                });
            }
            BackendEvent::ProfileDeletionChecked { id, result } => {
                if let Some(ModalState::Confirm {
                    action,
                    message,
                    focus_confirm,
                    ..
                }) = &mut self.modal
                    && let ConfirmAction::InspectDeleteProfile { id: pending, name } = action
                    && id == *pending
                {
                    match result {
                        Ok(impact) => {
                            if let Some(info) = &impact {
                                message.push_str(t(
                                    lang,
                                    "\n将解除以下关联，保留本地节点：",
                                    "\nUnlink these bindings and keep local nodes:",
                                ));
                                for item in &info.targets {
                                    let unit = match lang {
                                        UiLanguage::ZhCn => "条关联",
                                        UiLanguage::EnUs if item.bindings == 1 => "binding",
                                        UiLanguage::EnUs => "bindings",
                                    };
                                    message.push_str(&format!(
                                        "\n  {}  ·  {} {unit}",
                                        item.name, item.bindings
                                    ));
                                }
                            }
                            *action = ConfirmAction::DeleteProfile {
                                id,
                                name: name.clone(),
                                version: impact.map(|i| i.version),
                            };
                            *focus_confirm = false;
                        }
                        Err(err) => {
                            self.modal = None;
                            self.status = Some(StatusMessage::error(format!(
                                "{} · {err}",
                                t(
                                    lang,
                                    "无法检查关联，已取消删除",
                                    "Could not check bindings. Deletion cancelled"
                                )
                            )));
                        }
                    }
                }
            }
            BackendEvent::ProfileDeleted { id, result } => match result {
                Ok(()) => {
                    self.profiles.entries.retain(|entry| entry.id != id);
                    self.profiles.clamp_selection();
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("已删除配置 {id}"),
                        UiLanguage::EnUs => format!("Deleted profile {id}"),
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("删除失败：{err}"),
                        UiLanguage::EnUs => format!("Delete failed: {err}"),
                    }));
                }
            },
            BackendEvent::ProfileValidated { name, result } => match result {
                Ok(report) => {
                    if report.has_warnings() {
                        if self.modal.is_none() {
                            self.modal = Some(ModalState::ValidationWarnings {
                                profile_name: name.clone(),
                                warnings: report.warnings,
                                scroll: 0,
                                reloaded: false,
                                ephemeral_payload: false,
                            });
                        }
                        self.status = Some(StatusMessage::warning(match lang {
                            UiLanguage::ZhCn => format!("配置 '{name}' 校验发现告警"),
                            UiLanguage::EnUs => {
                                format!("Validation finished with warnings for '{name}'")
                            }
                        }));
                    } else {
                        self.status = Some(StatusMessage::success(match lang {
                            UiLanguage::ZhCn => format!("配置 '{name}' 校验通过（0 告警）"),
                            UiLanguage::EnUs => {
                                format!("Profile '{name}' passed validation with 0 warnings")
                            }
                        }));
                    }
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("配置 '{name}' 校验失败：{err}"),
                        UiLanguage::EnUs => format!("Validation failed for '{name}': {err}"),
                    }));
                }
            },
            BackendEvent::ProfileActivated { name, result } => match result {
                Ok((source, report, entries)) => {
                    self.profiles.entries = entries;
                    self.profiles.clamp_selection();
                    let warning_count = report.warning_count();
                    let ephemeral = matches!(source, ConfigReloadSource::Payload(_));
                    if report.has_warnings() && self.modal.is_none() {
                        self.modal = Some(ModalState::ValidationWarnings {
                            profile_name: name.clone(),
                            warnings: report.warnings,
                            scroll: 0,
                            reloaded: true,
                            ephemeral_payload: ephemeral,
                        });
                    }
                    self.status = Some(if ephemeral {
                        StatusMessage::warning(match lang {
                            UiLanguage::ZhCn => {
                                format!("已通过临时 Payload 重载 '{name}'（重启/SIGHUP 不持久）")
                            }
                            UiLanguage::EnUs => format!(
                                "Reloaded '{name}' via temporary payload (not persisted across restart/SIGHUP)"
                            ),
                        })
                    } else if warning_count > 0 {
                        StatusMessage::warning(match lang {
                            UiLanguage::ZhCn => {
                                format!("已激活 '{name}'（含 {warning_count} 条告警）")
                            }
                            UiLanguage::EnUs => {
                                format!("Activated '{name}' with {warning_count} warning(s)")
                            }
                        })
                    } else {
                        StatusMessage::success(match lang {
                            UiLanguage::ZhCn => format!("已激活配置 '{name}'"),
                            UiLanguage::EnUs => format!("Activated profile '{name}'"),
                        })
                    });
                    effects.push(Effect::RefreshTab(Tab::Dashboard));
                    effects.push(Effect::RefreshTab(Tab::Proxies));
                    effects.push(Effect::RefreshTab(Tab::Tools));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("激活 '{name}' 失败：{err}"),
                        UiLanguage::EnUs => format!("Activate '{name}' failed: {err}"),
                    }));
                }
            },
            BackendEvent::ConnectionsSnapshotLoaded(Ok(snapshot)) => {
                self.connections.apply_snapshot(snapshot, Instant::now());
            }
            BackendEvent::ConnectionsSnapshotLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("加载连接快照失败：{err}"),
                    UiLanguage::EnUs => format!("Failed to load connections: {err}"),
                }));
                self.snapshot_error = self.status.clone().map(|message| (source, message));
            }
            BackendEvent::ConnectionClosed { id, result } => match result {
                Ok(()) => {
                    self.connections.snapshot.connections.retain(|c| c.id != id);
                    self.connections.clamp_selection();
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("已断开连接 {id}"),
                        UiLanguage::EnUs => format!("Closed connection {id}"),
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("断开连接失败：{err}"),
                        UiLanguage::EnUs => format!("Close connection failed: {err}"),
                    }));
                }
            },
            BackendEvent::AllConnectionsClosed(result) => match result {
                Ok(()) => {
                    self.connections.snapshot.connections.clear();
                    self.connections.clamp_selection();
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "已断开全部活跃连接",
                        "Closed all active connections",
                    )));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("断开全部连接失败：{err}"),
                        UiLanguage::EnUs => format!("Close all connections failed: {err}"),
                    }));
                }
            },
            BackendEvent::DnsQueryCompleted {
                domain,
                record_type,
                delay_ms,
                result,
            } => match result {
                Ok(res) => {
                    let answers: Vec<String> = res.answers.into_iter().map(|a| a.data).collect();
                    let answer_summary = if answers.is_empty() {
                        t(lang, "无记录", "no answers").to_owned()
                    } else {
                        answers.join(", ")
                    };
                    let record = DnsQueryRecord {
                        id: self.next_dns_record_id,
                        domain: domain.clone(),
                        record_type: record_type.to_ascii_uppercase(),
                        answers,
                        delay_ms,
                        cached: false,
                        route_tag: "CORE".into(),
                        timestamp_rfc3339: now_rfc3339(),
                    };
                    self.next_dns_record_id = self.next_dns_record_id.saturating_add(1);
                    self.dns_records.push_front(record);
                    while self.dns_records.len() > MAX_DNS_RECORDS {
                        self.dns_records.pop_back();
                    }
                    self.requests.dns_selected = 0;
                    self.requests.dns_scroll = 0;
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => {
                            format!(
                                "DNS {domain} ({record_type}): {answer_summary} ({delay_ms} ms)"
                            )
                        }
                        UiLanguage::EnUs => {
                            format!(
                                "DNS {domain} ({record_type}): {answer_summary} ({delay_ms} ms)"
                            )
                        }
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("DNS 查询 {domain} 失败：{err}"),
                        UiLanguage::EnUs => format!("DNS query {domain} failed: {err}"),
                    }));
                }
            },
            BackendEvent::RulesLoaded(Ok(rules)) => {
                self.tools.rules = rules;
                self.tools.clamp_selection();
            }
            BackendEvent::RulesLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("加载规则失败：{err}"),
                    UiLanguage::EnUs => format!("Failed to load rules: {err}"),
                }));
                self.snapshot_error = self.status.clone().map(|message| (source, message));
            }
            BackendEvent::RulesDisabledUpdated { toggles, result } => match result {
                Ok(()) => {
                    for rule in &mut self.tools.rules {
                        if let Some(&disabled) = toggles.get(&rule.index) {
                            rule.disabled = disabled;
                        }
                    }
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "规则状态已更新",
                        "Rule state updated",
                    )));
                }
                Err(BackendError::Unsupported(_)) => {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "内核不支持逐条开关，请在配置扩展中调整规则",
                        "Read-only rules. Edit the profile extension instead.",
                    )));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("规则切换失败：{err}"),
                        UiLanguage::EnUs => format!("Rule toggle failed: {err}"),
                    }));
                }
            },
            BackendEvent::ProviderRecheckDue => {
                if self.active_tab == Tab::Tools
                    && self.tools.subpage == ToolsSubpage::Resources
                    && self.tools.resources_tab == ResourcesTab::Providers
                {
                    effects.push(Effect::RefreshProviders);
                }
            }
            BackendEvent::ProvidersLoaded(Ok(providers)) => {
                if let Some(error) = self.tools.providers_error.take()
                    && self.status.as_ref() == Some(&error)
                {
                    self.status = None;
                }
                self.tools.providers_loaded = true;
                self.tools.providers = providers;
                self.tools.clamp_selection();
            }
            BackendEvent::ProvidersLoaded(Err(err)) => {
                let error = StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("读取集合失败，按 r 重试：{err}"),
                    UiLanguage::EnUs => format!("Providers unavailable. Press r to retry. {err}"),
                });
                if self.active_tab == Tab::Tools
                    && self.tools.subpage == ToolsSubpage::Resources
                    && self.tools.resources_tab == ResourcesTab::Providers
                {
                    self.status = Some(error.clone());
                }
                self.tools.providers_error = Some(error);
            }
            BackendEvent::ProviderActionFinished { label, result } => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("{label} 完成"),
                        UiLanguage::EnUs => format!("{label} completed"),
                    }));
                    effects.push(Effect::RefreshTab(Tab::Tools));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("{label} 失败：{err}"),
                        UiLanguage::EnUs => format!("{label} failed: {err}"),
                    }));
                }
            },
            BackendEvent::CacheFlushed { kind, result } => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("已清理 {kind} 缓存"),
                        UiLanguage::EnUs => format!("Flushed {kind} cache"),
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("清理 {kind} 失败：{err}"),
                        UiLanguage::EnUs => format!("Flush {kind} failed: {err}"),
                    }));
                }
            },
            BackendEvent::GeoUpdated(result) => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "Geo 数据库已更新",
                        "Geo databases updated",
                    )));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("Geo 更新失败：{err}"),
                        UiLanguage::EnUs => format!("Geo update failed: {err}"),
                    }));
                }
            },
            BackendEvent::GeoStatusLoaded(result) => match result {
                Ok(status) => {
                    self.tools.geo_status = status;
                }
                Err(err) => {
                    if self.active_tab == Tab::Tools
                        && self.tools.subpage == ToolsSubpage::Resources
                        && self.tools.resources_tab == ResourcesTab::Geo
                    {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("加载 Geo 状态失败：{err}"),
                            UiLanguage::EnUs => format!("Failed to load Geo status: {err}"),
                        }));
                    }
                }
            },
            BackendEvent::GeoItemUpdated { kind, result } => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("Geo {} 已更新", kind.as_ipc_type()),
                        UiLanguage::EnUs => format!("Geo {} updated", kind.as_ipc_type()),
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("Geo {} 更新失败：{err}", kind.as_ipc_type()),
                        UiLanguage::EnUs => {
                            format!("Geo {} update failed: {err}", kind.as_ipc_type())
                        }
                    }));
                }
            },
            BackendEvent::GeoUrlUpdated { kind, result } => match result {
                Ok(status) => {
                    self.tools.geo_status = status;
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("{} URL 覆写已更新", kind.as_ipc_type()),
                        UiLanguage::EnUs => format!("{} URL override updated", kind.as_ipc_type()),
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => {
                            format!("{} URL 覆写保存失败：{err}", kind.as_ipc_type())
                        }
                        UiLanguage::EnUs => {
                            format!("Failed to save {} URL override: {err}", kind.as_ipc_type())
                        }
                    }));
                }
            },
            BackendEvent::RuleSetPreviewLoaded { serial, result } => {
                if self
                    .tools
                    .preview_pending
                    .as_ref()
                    .is_some_and(|(current, _, _)| *current == serial)
                {
                    let visible = self.preview_visible();
                    self.clear_preview();
                    if visible {
                        match result {
                            Ok(preview) => {
                                self.status = Some(StatusMessage::success(t(
                                    lang,
                                    "规则集已加载",
                                    "Rule provider loaded",
                                )));
                                self.modal =
                                    Some(ModalState::RuleSetPreview { preview, scroll: 0 });
                            }
                            Err(err) => {
                                self.status = Some(StatusMessage::error(match lang {
                                    UiLanguage::ZhCn => {
                                        format!("预览不可用，按 u 更新后重试：{err}")
                                    }
                                    UiLanguage::EnUs => format!(
                                        "Preview unavailable. Press u to update and retry. {err}"
                                    ),
                                }));
                            }
                        }
                    }
                }
            }
            BackendEvent::LogsExported(result) => match result {
                Ok(path) => {
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("日志已导出至 {path} (0600)"),
                        UiLanguage::EnUs => format!("Logs exported to {path} (0600)"),
                    }));
                }
                Err(err) => {
                    let message = match lang {
                        UiLanguage::ZhCn => format!("导出日志失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to export logs: {err}"),
                    };
                    if let Some(ModalState::LogExport { error, .. }) = &mut self.modal {
                        *error = Some(message.clone());
                    }
                    self.status = Some(StatusMessage::error(message));
                }
            },
            BackendEvent::ExitIpProbed(result) => {
                self.overview.exit_ip_probing = false;
                match result {
                    Ok(info) => {
                        self.overview.exit_ip = Some(info);
                        self.overview.exit_ip_error = None;
                    }
                    Err(err) => {
                        self.overview.exit_ip = None;
                        self.overview.exit_ip_error = Some(err.to_string());
                    }
                }
            }
            BackendEvent::IntranetIpLoaded(ip) => {
                self.overview.intranet_ip = ip;
            }
            BackendEvent::ServiceProbeUpdated(result) => {
                if let Some(existing) = self
                    .overview
                    .service_probes
                    .iter_mut()
                    .find(|item| item.name == result.name)
                {
                    *existing = result;
                } else {
                    self.overview.service_probes.push(result);
                }
            }
            BackendEvent::ServiceProbesFinished => {
                self.overview.service_probe_runs =
                    self.overview.service_probe_runs.saturating_sub(1);
                self.overview.service_probing = self.overview.service_probe_runs > 0;
            }
            BackendEvent::CoreMemoryDetailLoaded(result) => {
                self.overview.memory_detail_loading = false;
                match result {
                    Ok(detail) => {
                        self.overview.current_memory.in_use_bytes = detail.rss_bytes;
                        self.overview.memory_detail = Some(*detail);
                        self.overview.memory_detail_error = None;
                    }
                    Err(err) => {
                        self.overview.memory_detail_error = Some(err.to_string());
                    }
                }
            }
            BackendEvent::CoreMemoryReleased(result) => {
                self.overview.releasing_memory = false;
                match result {
                    Ok(()) => {
                        self.overview.memory_detail_loading = true;
                        self.status = Some(StatusMessage::success(t(
                            lang,
                            "已触发内核释放内存，正在刷新统计...",
                            "Core memory release triggered; refreshing stats...",
                        )));
                        effects.push(Effect::LoadCoreMemoryDetail);
                    }
                    Err(err) => {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("释放内存失败：{err}"),
                            UiLanguage::EnUs => format!("Failed to release memory: {err}"),
                        }));
                    }
                }
            }
            BackendEvent::SystemProxyUpdated(status) => {
                let was_pending = matches!(
                    &self.status,
                    Some(StatusMessage {
                        tone: StatusTone::Info,
                        text,
                    }) if text == "正在开启系统代理..."
                        || text == "正在关闭系统代理..."
                        || text == "Enabling system proxy..."
                        || text == "Disabling system proxy..."
                );
                self.sysproxy = status;
                // 卡片本身已即时反馈 ON/OFF 与端口，仅清理先前的 pending 提示，不写入冗余底栏文案。
                if was_pending {
                    self.status = None;
                }
            }
            BackendEvent::SystemProxyFailed(err) => {
                self.status = Some(StatusMessage::error(match lang {
                    UiLanguage::ZhCn => format!("系统代理操作失败：{err}"),
                    UiLanguage::EnUs => format!("System proxy error: {err}"),
                }));
            }
            BackendEvent::TrafficStream(stream_event) => {
                self.observe_feed(Feed::Traffic, &stream_event);
                match stream_event {
                    StreamEvent::Data(sample) => {
                        self.mark_connected();
                        self.overview.push_traffic(sample);
                    }
                    StreamEvent::ResyncRequired => {
                        self.mark_connected();
                        if self.active_tab == Tab::Traffic {
                            self.request_traffic_report_if_supported(&mut effects);
                        }
                        effects.push(Effect::RefreshTab(self.active_tab));
                    }
                    StreamEvent::Reconnecting { .. } | StreamEvent::Closed { .. } => {}
                }
            }
            BackendEvent::MemoryStream { event, app_bytes } => {
                self.observe_feed(Feed::Memory, &event);
                match event {
                    StreamEvent::Data(sample) => {
                        self.mark_connected();
                        self.overview.current_memory = sample;
                        self.overview.app_memory_bytes = app_bytes;
                    }
                    StreamEvent::ResyncRequired => {}
                    StreamEvent::Reconnecting { .. } | StreamEvent::Closed { .. } => {}
                }
            }
            BackendEvent::ConnectionsStream(stream_event) => {
                self.observe_feed(Feed::Connections, &stream_event);
                match stream_event {
                    StreamEvent::Data(snapshot) => {
                        self.mark_connected();
                        self.connections.apply_snapshot(snapshot, Instant::now());
                    }
                    StreamEvent::ResyncRequired => {
                        effects.push(Effect::RefreshTab(self.active_tab));
                    }
                    StreamEvent::Reconnecting { .. } | StreamEvent::Closed { .. } => {}
                }
            }
            BackendEvent::LogStream(stream_event) => {
                self.observe_feed(Feed::Logs, &stream_event);
                match stream_event {
                    StreamEvent::Data(entry) => {
                        self.mark_connected();
                        self.logs.push(entry);
                    }
                    StreamEvent::ResyncRequired => {}
                    StreamEvent::Reconnecting { .. } | StreamEvent::Closed { .. } => {}
                }
            }
            BackendEvent::DnsStream(stream_event) => {
                self.observe_feed(Feed::Dns, &stream_event);
                match stream_event {
                    StreamEvent::Data(record) => {
                        self.mark_connected();
                        self.push_dns_record(record);
                    }
                    StreamEvent::ResyncRequired => {
                        effects.push(Effect::LoadRecentDns {
                            limit: MAX_DNS_RECORDS,
                        });
                    }
                    StreamEvent::Reconnecting { .. } | StreamEvent::Closed { .. } => {}
                }
            }
            BackendEvent::ProxiesStream(stream_event) => {
                self.observe_feed(Feed::Proxies, &stream_event);
                match stream_event {
                    StreamEvent::Data(catalog) => {
                        self.mark_connected();
                        if *self.proxies.catalog != catalog {
                            self.proxies.replace_catalog(
                                catalog,
                                self.preferences.proxies.selected_group.as_deref(),
                            );
                        }
                    }
                    StreamEvent::ResyncRequired => {
                        effects.push(Effect::RefreshTab(Tab::Proxies));
                    }
                    StreamEvent::Reconnecting { .. } | StreamEvent::Closed { .. } => {}
                }
            }
            BackendEvent::TailnetStream(stream_event) => {
                self.observe_feed(Feed::Tailnet, &stream_event);
                match stream_event {
                    StreamEvent::Data(status) => {
                        self.mark_connected();
                        self.tailnet_status = Some(status);
                        self.clamp_daemon_selections();
                    }
                    StreamEvent::ResyncRequired => {
                        effects.push(Effect::LoadTailnetStatus);
                    }
                    StreamEvent::Reconnecting { .. } | StreamEvent::Closed { .. } => {}
                }
            }
            BackendEvent::RuntimeInfoLoaded(result) => {
                if let Ok(info) = result {
                    self.mark_connected();
                    self.runtime_info = Some(info);
                }
            }
            BackendEvent::EngineStateToggled { running, result } => match result {
                Ok(()) => {
                    if let Some(info) = &mut self.runtime_info {
                        if running {
                            info.engine_state = "running".into();
                            info.started_at_unix = Some(now_unix_secs());
                        } else {
                            info.engine_state = "stopped".into();
                            info.started_at_unix = None;
                        }
                    }
                    if !running {
                        self.overview.current_traffic = TrafficSample::default();
                    }
                    self.status = Some(StatusMessage::success(if running {
                        t(lang, "核心引擎已启动", "Core engine started")
                    } else {
                        t(lang, "核心引擎已停止", "Core engine stopped")
                    }));
                    effects.push(Effect::LoadRuntimeInfo);
                    if running {
                        effects.push(Effect::RefreshTab(Tab::Dashboard));
                    }
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => {
                            if running {
                                format!("启动核心引擎失败：{err}")
                            } else {
                                format!("停止核心引擎失败：{err}")
                            }
                        }
                        UiLanguage::EnUs => {
                            if running {
                                format!("Failed to start core engine: {err}")
                            } else {
                                format!("Failed to stop core engine: {err}")
                            }
                        }
                    }));
                    effects.push(Effect::LoadRuntimeInfo);
                }
            },
            BackendEvent::CaptureOverviewLoaded(result) => {
                if let Ok(overview) = result {
                    self.capture_overview = Some(overview);
                }
            }
            BackendEvent::RecentDnsLoaded(result) => {
                if let Ok(records) = result {
                    for rec in records.into_iter().rev() {
                        self.push_dns_record(rec);
                    }
                }
            }
            BackendEvent::TrafficReportLoaded {
                range,
                period_offset,
                bucket_index,
                result,
            } => {
                if range == TrafficRange::Day
                    && period_offset == 0
                    && bucket_index.is_none()
                    && let Ok(r) = &result
                {
                    self.today_bytes = Some(r.total_bytes);
                }

                if range == self.traffic_view.range
                    && period_offset == self.traffic_view.period_offset
                    && bucket_index == self.traffic_view.selected_bucket
                {
                    if let Ok(report) = result {
                        self.persisted_traffic_report = Some(report);
                    }
                }
            }
            BackendEvent::TrafficItemDetailLoaded {
                dimension,
                name,
                result,
            } => {
                if let Some(ModalState::TrafficItemDetail {
                    dimension: cur_dim,
                    name: cur_name,
                    detail,
                    loading,
                    ..
                }) = &mut self.modal
                {
                    if cur_dim.to_domain() == dimension && cur_name == &name {
                        *loading = false;
                        match result {
                            Ok(report) => *detail = Some(report),
                            Err(err) => {
                                self.status = Some(StatusMessage::error(match lang {
                                    UiLanguage::ZhCn => format!("加载流量明细失败：{err}"),
                                    UiLanguage::EnUs => {
                                        format!("Failed to load traffic detail: {err}")
                                    }
                                }));
                            }
                        }
                    }
                }
            }
            BackendEvent::TailnetStatusLoaded(result) => match result {
                Ok(status) => {
                    self.tailnet_status = Some(status);
                    self.clamp_daemon_selections();
                }
                Err(err) => {
                    if self.active_tab == Tab::Tools
                        && self.tools.subpage == ToolsSubpage::Tailscale
                    {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("加载 Tailscale 状态失败：{err}"),
                            UiLanguage::EnUs => format!("Failed to load Tailscale status: {err}"),
                        }));
                    }
                }
            },
            BackendEvent::TailnetExitNodeUpdated { node, result } => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(match (&node, lang) {
                        (Some(target), UiLanguage::ZhCn) => {
                            format!("Tailscale Exit Node 已切换为 {target}")
                        }
                        (Some(target), UiLanguage::EnUs) => {
                            format!("Tailscale exit node set to {target}")
                        }
                        (None, UiLanguage::ZhCn) => "已清除 Tailscale Exit Node".into(),
                        (None, UiLanguage::EnUs) => "Tailscale exit node cleared".into(),
                    }));
                    effects.push(Effect::LoadTailnetStatus);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("切换 Tailscale Exit Node 失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to set Tailscale exit node: {err}"),
                    }));
                }
            },
            BackendEvent::TailnetConfigLoaded(result) => match result {
                Ok(cfg) => {
                    self.tailnet_config = cfg;
                }
                Err(err) => {
                    if self.active_tab == Tab::Tools
                        && self.tools.subpage == ToolsSubpage::Tailscale
                    {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("加载 Tailscale 配置失败：{err}"),
                            UiLanguage::EnUs => format!("Failed to load Tailscale config: {err}"),
                        }));
                    }
                }
            },
            BackendEvent::TailnetConfigUpdated(result) => match result {
                Ok(cfg) => {
                    let enabled = cfg.enable;
                    self.tailnet_config = cfg;
                    self.status = Some(StatusMessage::success(if enabled {
                        t(
                            lang,
                            "Tailscale 配置已保存并应用",
                            "Tailscale configuration saved and applied",
                        )
                    } else {
                        t(
                            lang,
                            "Tailscale 配置已保存（当前已停用）",
                            "Tailscale configuration saved (disabled)",
                        )
                    }));
                    effects.push(Effect::LoadTailnetStatus);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("保存 Tailscale 配置失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to save Tailscale config: {err}"),
                    }));
                }
            },
            BackendEvent::TailnetLoginRequested(result) => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::info(t(
                        lang,
                        "已发起登录请求，正在刷新登录链接...",
                        "Login requested; refreshing login URL...",
                    )));
                    effects.push(Effect::LoadTailnetStatus);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("请求 Tailscale 登录失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to request Tailscale login: {err}"),
                    }));
                }
            },
            BackendEvent::TailnetLogoutCompleted(result) => match result {
                Ok(()) => {
                    self.tools.tailnet_pings.clear();
                    self.tools.tailnet_pinging.clear();
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "已登出 Tailscale 设备",
                        "Signed out of Tailscale",
                    )));
                    effects.push(Effect::LoadTailnetStatus);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("登出 Tailscale 失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to sign out of Tailscale: {err}"),
                    }));
                }
            },
            BackendEvent::TailnetPingCompleted {
                peer_id,
                addr,
                result,
            } => {
                self.tools.tailnet_pinging.remove(&peer_id);
                match result {
                    Ok(res) => {
                        let summary = crate::views::tailnet::format_ping_result(&res, lang);
                        self.tools.tailnet_pings.insert(peer_id, Ok(res));
                        self.status =
                            Some(StatusMessage::success(format!("Ping {addr}: {summary}")));
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        self.tools.tailnet_pings.insert(peer_id, Err(msg.clone()));
                        self.status = Some(StatusMessage::error(format!("Ping {addr}: {msg}")));
                    }
                }
            }
            BackendEvent::MitmStatusLoaded(result) => match result {
                Ok(status) => {
                    if let Some(overview) = &mut self.capture_overview {
                        overview.mitm_enabled = status.capture_enabled;
                    }
                    self.mitm_status = Some(status);
                    self.clamp_daemon_selections();
                }
                Err(err) => {
                    if self.active_tab == Tab::Tools
                        && matches!(
                            self.tools.subpage,
                            ToolsSubpage::MitmCapture | ToolsSubpage::MitmCertificate
                        )
                    {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("加载 MITM 状态失败：{err}"),
                            UiLanguage::EnUs => format!("Failed to load MITM status: {err}"),
                        }));
                    }
                }
            },
            BackendEvent::MitmCaptureUpdated { enabled, result } => match result {
                Ok(()) => {
                    if let Some(status) = &mut self.mitm_status {
                        status.capture_enabled = enabled;
                    }
                    if let Some(overview) = &mut self.capture_overview {
                        overview.mitm_enabled = enabled;
                    }
                    self.status = Some(StatusMessage::success(if enabled {
                        t(lang, "MITM 抓包已开启", "MITM capture enabled")
                    } else {
                        t(lang, "MITM 抓包已关闭", "MITM capture disabled")
                    }));
                    effects.push(Effect::LoadMitmStatus);
                    effects.push(Effect::LoadCaptureOverview);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("切换 MITM 抓包失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to toggle MITM capture: {err}"),
                    }));
                }
            },
            BackendEvent::MitmCaGenerated(result) => match result {
                Ok(ca) => {
                    if let Some(status) = &mut self.mitm_status {
                        status.ca = Some(ca);
                    }
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "MITM CA 证书已生成",
                        "MITM CA certificate generated",
                    )));
                    effects.push(Effect::LoadMitmStatus);
                    effects.push(Effect::CheckMitmTrust);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("生成 MITM CA 证书失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to generate MITM CA: {err}"),
                    }));
                }
            },
            BackendEvent::MitmConfigLoaded(result) => match result {
                Ok(cfg) => {
                    self.mitm_config = cfg;
                    self.tools.mitm_config_dirty = false;
                    self.clamp_daemon_selections();
                }
                Err(err) => {
                    if self.active_tab == Tab::Tools
                        && matches!(
                            self.tools.subpage,
                            ToolsSubpage::MitmHostnames | ToolsSubpage::MitmOptions
                        )
                    {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("读取 MITM 配置失败：{err}"),
                            UiLanguage::EnUs => format!("Failed to load MITM config: {err}"),
                        }));
                    }
                }
            },
            BackendEvent::MitmConfigSaved(result) => match result {
                Ok(cfg) => {
                    self.mitm_config = cfg;
                    self.tools.mitm_config_dirty = false;
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "MITM 配置已保存至 overrides.yaml",
                        "MITM config saved to overrides.yaml",
                    )));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("保存 MITM 配置失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to save MITM config: {err}"),
                    }));
                }
            },
            BackendEvent::MitmValidationLoaded(result) => match result {
                Ok(issues) => {
                    let count = issues.len();
                    self.mitm_validation_issues = issues;
                    self.status = Some(if count == 0 {
                        StatusMessage::success(t(
                            lang,
                            "主机名校验通过（0 个问题）",
                            "Hostnames valid (0 issues)",
                        ))
                    } else {
                        StatusMessage::warning(match lang {
                            UiLanguage::ZhCn => format!("主机名校验发现 {count} 个问题"),
                            UiLanguage::EnUs => {
                                format!("Hostname validation found {count} issue(s)")
                            }
                        })
                    });
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("校验主机名失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to validate hostnames: {err}"),
                    }));
                }
            },
            BackendEvent::MitmTrustLoaded(result) => match result {
                Ok(check) => {
                    self.mitm_trust = Some(check);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("检查信任库失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to check trust store: {err}"),
                    }));
                }
            },
            BackendEvent::MitmCaExported(result) => match result {
                Ok(path) => {
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("CA PEM 已导出至 {path}"),
                        UiLanguage::EnUs => format!("CA PEM exported to {path}"),
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("导出 CA PEM 失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to export CA PEM: {err}"),
                    }));
                }
            },
            BackendEvent::MitmModulesLoaded(result) => match result {
                Ok(modules) => {
                    self.mitm_modules = modules;
                    self.clamp_daemon_selections();
                }
                Err(err) => {
                    if self.active_tab == Tab::Tools
                        && self.tools.subpage == ToolsSubpage::MitmModules
                    {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("加载 MITM 模块失败：{err}"),
                            UiLanguage::EnUs => format!("Failed to load MITM modules: {err}"),
                        }));
                    }
                }
            },
            BackendEvent::MitmModuleFetched { name, result } => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(match (name, lang) {
                        (Some(n), UiLanguage::ZhCn) => format!("模块 {n} 已触发拉取"),
                        (Some(n), UiLanguage::EnUs) => format!("Triggered fetch for module {n}"),
                        (None, UiLanguage::ZhCn) => "已触发全部模块远程文件拉取".into(),
                        (None, UiLanguage::EnUs) => "Triggered fetch for all modules".into(),
                    }));
                    effects.push(Effect::LoadMitmModules);
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("拉取模块失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to fetch module: {err}"),
                    }));
                }
            },
            BackendEvent::MitmScriptExecuted(result) => match result {
                Ok(output) => {
                    let has_err = output.error.is_some();
                    let name = output.name.clone();
                    self.mitm_last_script_result = Some(output);
                    self.status = Some(if has_err {
                        StatusMessage::warning(match lang {
                            UiLanguage::ZhCn => format!("脚本 {name} 执行返回错误，详见详情栏"),
                            UiLanguage::EnUs => format!("Script {name} returned an error"),
                        })
                    } else {
                        StatusMessage::success(match lang {
                            UiLanguage::ZhCn => format!("脚本 {name} 执行完成"),
                            UiLanguage::EnUs => format!("Script {name} completed"),
                        })
                    });
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("运行脚本失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to run script: {err}"),
                    }));
                }
            },
            BackendEvent::MitmExchangeDetailLoaded { id, result } => {
                self.requests.exchange_detail_loading = false;
                match result {
                    Ok(Some(detail)) => {
                        self.requests.exchange_detail = Some(*detail);
                    }
                    Ok(None) => {
                        self.status = Some(StatusMessage::warning(match lang {
                            UiLanguage::ZhCn => format!("抓包缓冲中已不再保留交换 #{id}"),
                            UiLanguage::EnUs => {
                                format!("Exchange #{id} is no longer held in capture")
                            }
                        }));
                    }
                    Err(err) => {
                        self.status = Some(StatusMessage::error(match lang {
                            UiLanguage::ZhCn => format!("加载 HTTP 交换详情失败：{err}"),
                            UiLanguage::EnUs => {
                                format!("Failed to load HTTP exchange detail: {err}")
                            }
                        }));
                    }
                }
            }
            BackendEvent::MitmExchangeBodyLoaded {
                id,
                response,
                result,
            } => match result {
                Ok(Some(preview)) => {
                    self.requests.exchange_body = Some((response, preview));
                    self.status = Some(StatusMessage::success(if response {
                        t(lang, "响应体预览已加载", "Response body loaded")
                    } else {
                        t(lang, "请求体预览已加载", "Request body loaded")
                    }));
                }
                Ok(None) => {
                    self.status = Some(StatusMessage::warning(match lang {
                        UiLanguage::ZhCn => format!("抓包缓冲中未保留 #{id} 的正文内容"),
                        UiLanguage::EnUs => format!("Body for #{id} is no longer held"),
                    }));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("读取报文体失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to load body: {err}"),
                    }));
                }
            },
            BackendEvent::DaemonSettingsLoaded(Ok(settings)) => {
                self.profile_interval = Some(Ok(settings.subscription_update_interval_secs));
                self.daemon_settings = settings;
                self.tools.geo_status.auto_update = settings.geo_auto_update;
                self.tools.geo_status.update_interval_hours = settings.geo_update_interval_hours;
            }
            BackendEvent::DaemonSettingsLoaded(Err(_)) => self.profile_interval = Some(Err(())),
            BackendEvent::DaemonSettingsSaved(result) => match result {
                Ok(settings) => {
                    self.profile_interval = Some(Ok(settings.subscription_update_interval_secs));
                    self.daemon_settings = settings;
                    self.tools.geo_status.auto_update = settings.geo_auto_update;
                    self.tools.geo_status.update_interval_hours =
                        settings.geo_update_interval_hours;
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "自动更新设置已保存",
                        "Auto-update settings saved",
                    )));
                }
                Err(err) => {
                    effects.push(Effect::LoadDaemonSettings);
                    self.status = Some(StatusMessage::error(format!(
                        "{}: {err}",
                        t(
                            lang,
                            "保存自动更新设置失败",
                            "Failed to save auto-update settings"
                        )
                    )));
                }
            },
            BackendEvent::BackupExported(result) => match result {
                Ok(report) => {
                    let sha_short: String = report.sha256.chars().take(12).collect();
                    let msg = match lang {
                        UiLanguage::ZhCn => format!(
                            "备份已导出: {} ({} 份配置 / {} 个源 / sha256:{sha_short}...)",
                            report.path.display(),
                            report.profile_count,
                            report.source_file_count,
                        ),
                        UiLanguage::EnUs => format!(
                            "Backup exported: {} ({} profiles / {} sources / sha256:{sha_short}...)",
                            report.path.display(),
                            report.profile_count,
                            report.source_file_count,
                        ),
                    };
                    self.status = Some(StatusMessage::success(msg));
                    self.tools.last_backup_notice = self.status.clone();
                    if matches!(self.modal, Some(ModalState::BackupExport { .. })) {
                        self.modal = None;
                    }
                }
                Err(err) => {
                    let msg = match lang {
                        UiLanguage::ZhCn => format!("导出备份失败：{err}"),
                        UiLanguage::EnUs => format!("Backup export failed: {err}"),
                    };
                    self.status = Some(StatusMessage::error(msg.clone()));
                    self.tools.last_backup_notice = self.status.clone();
                    if let Some(ModalState::BackupExport { error, .. }) = &mut self.modal {
                        *error = Some(msg);
                    }
                }
            },
            BackendEvent::BackupInspected { path, result } => {
                if let Some(ModalState::BackupRestore {
                    path: current_path,
                    scope,
                    inspect,
                    inspecting,
                    error,
                    ..
                }) = &mut self.modal
                    && current_path.trim() == path.trim()
                {
                    *inspecting = false;
                    match result {
                        Ok(report) => {
                            // 自动收窄范围至归档中实际包含且当前选中的项，避免误以为未包含项会被恢复。
                            scope.profiles = scope.profiles && report.scope.profiles;
                            scope.overrides = scope.overrides && report.scope.overrides;
                            scope.daemon_settings =
                                scope.daemon_settings && report.scope.daemon_settings;
                            if scope.is_empty() {
                                *scope = report.scope;
                            }
                            *inspect = Some(report);
                            *error = None;
                        }
                        Err(err) => {
                            *inspect = None;
                            *error = Some(match lang {
                                UiLanguage::ZhCn => format!("归档校验失败：{err}"),
                                UiLanguage::EnUs => format!("Archive validation failed: {err}"),
                            });
                        }
                    }
                }
            }
            BackendEvent::BackupRestored(result) => match result {
                Ok(report) => {
                    let reload_tag = if report.reloaded {
                        t(lang, "已热重载", "reloaded")
                    } else if report.restored_profiles > 0 || report.restored_overrides {
                        t(lang, "待重载/查看告警", "pending reload")
                    } else {
                        t(lang, "仅同步设置", "settings synced")
                    };
                    let warn_suffix = if report.warnings.is_empty() {
                        String::new()
                    } else {
                        match lang {
                            UiLanguage::ZhCn => format!(" ({} 条告警)", report.warnings.len()),
                            UiLanguage::EnUs => format!(" ({} warnings)", report.warnings.len()),
                        }
                    };
                    let msg = match lang {
                        UiLanguage::ZhCn => format!(
                            "备份已恢复: {} 份配置 / {} 个源 / 覆写:{} / 设置:{} [{reload_tag}]{warn_suffix}",
                            report.restored_profiles,
                            report.restored_sources,
                            if report.restored_overrides {
                                "是"
                            } else {
                                "否"
                            },
                            if report.restored_daemon_settings {
                                "是"
                            } else {
                                "否"
                            },
                        ),
                        UiLanguage::EnUs => format!(
                            "Backup restored: {} profiles / {} sources / overrides:{} / settings:{} [{reload_tag}]{warn_suffix}",
                            report.restored_profiles,
                            report.restored_sources,
                            if report.restored_overrides {
                                "yes"
                            } else {
                                "no"
                            },
                            if report.restored_daemon_settings {
                                "yes"
                            } else {
                                "no"
                            },
                        ),
                    };
                    let needs_reload = !report.reloaded
                        && (report.restored_profiles > 0 || report.restored_overrides);
                    self.status = Some(if report.warnings.is_empty() && !needs_reload {
                        StatusMessage::success(msg)
                    } else {
                        StatusMessage::warning(msg)
                    });
                    self.tools.last_backup_notice = self.status.clone();
                    if matches!(self.modal, Some(ModalState::BackupRestore { .. })) {
                        self.modal = None;
                    }
                    effects.push(Effect::RefreshTab(Tab::Profiles));
                    effects.push(Effect::LoadDaemonSettings);
                    if report.reloaded {
                        effects.push(Effect::RefreshTab(Tab::Dashboard));
                    }
                }
                Err(err) => {
                    let msg = match lang {
                        UiLanguage::ZhCn => format!("恢复未确认，请核对当前配置：{err}"),
                        UiLanguage::EnUs => {
                            format!("Restore unconfirmed, check current configuration: {err}")
                        }
                    };
                    self.status = Some(StatusMessage::error(msg.clone()));
                    self.tools.last_backup_notice = self.status.clone();
                    if let Some(ModalState::BackupRestore {
                        inspecting, error, ..
                    }) = &mut self.modal
                    {
                        *inspecting = false;
                        *error = Some(msg);
                    }
                }
            },
            BackendEvent::ProfileMetaUpdated(result) => match result {
                Ok(entry) => {
                    if let Some(slot) = self
                        .profiles
                        .entries
                        .iter_mut()
                        .find(|item| item.id == entry.id)
                    {
                        *slot = entry.clone();
                    }
                    if matches!(self.modal, Some(ModalState::EditProfile { .. })) {
                        self.modal = None;
                    }
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!("已保存配置 '{}' 的元数据", entry.name),
                        UiLanguage::EnUs => format!("Saved metadata for '{}'", entry.name),
                    }));
                }
                Err(err) => {
                    let msg = match lang {
                        UiLanguage::ZhCn => format!("保存配置元数据失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to save profile metadata: {err}"),
                    };
                    self.status = Some(StatusMessage::error(msg.clone()));
                    if let Some(ModalState::EditProfile { error, .. }) = &mut self.modal {
                        *error = Some(msg);
                    }
                }
            },
            BackendEvent::ProfilesReordered(result) => match result {
                Ok(entries) => {
                    self.profiles.entries = entries;
                    self.profiles.clamp_selection();
                    self.status = Some(StatusMessage::success(t(
                        lang,
                        "配置顺序已保存",
                        "Profile order saved",
                    )));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(match lang {
                        UiLanguage::ZhCn => format!("保存配置顺序失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to save profile order: {err}"),
                    }));
                    effects.push(Effect::RefreshTab(Tab::Profiles));
                }
            },
            BackendEvent::ProfileDocument { serial, result } => {
                self.receive_document(serial, result)
            }
            BackendEvent::ProfileExtensionSaved(result) => {
                self.tools.config_overrides_saving = false;
                match result {
                    Ok(()) => {
                        if matches!(&self.modal,Some(ModalState::EditOverridesYaml { editor }) if matches!(editor.source,Source::Extension(_)))
                        {
                            self.modal = None;
                        }
                        self.status = Some(StatusMessage::success(t(
                            lang,
                            "扩展已校验保存，按 Enter 激活配置后生效",
                            "Extension saved. Activate profile with Enter to apply.",
                        )));
                    }
                    Err(err) => self.yaml_error(&err),
                }
            }
            BackendEvent::ProfileExported(result) => match result {
                Ok(exported) => {
                    let sha_short: String = exported.sha256.chars().take(12).collect();
                    if matches!(self.modal, Some(ModalState::ExportProfile { .. })) {
                        self.modal = None;
                    }
                    self.status = Some(StatusMessage::success(match lang {
                        UiLanguage::ZhCn => format!(
                            "已导出 '{}' 至 {} (sha256:{sha_short}...)",
                            exported.name,
                            exported.path.display()
                        ),
                        UiLanguage::EnUs => format!(
                            "Exported '{}' to {} (sha256:{sha_short}...)",
                            exported.name,
                            exported.path.display()
                        ),
                    }));
                }
                Err(err) => {
                    let msg = match lang {
                        UiLanguage::ZhCn => format!("导出配置 YAML 失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to export profile YAML: {err}"),
                    };
                    self.status = Some(StatusMessage::error(msg.clone()));
                    if let Some(ModalState::ExportProfile { error, .. }) = &mut self.modal {
                        *error = Some(msg);
                    }
                }
            },
            BackendEvent::ConfigOverridesLoaded(result) => match result {
                Ok(overrides) => {
                    if !self.tools.config_overrides_dirty
                        && !self.tools.config_overrides_saving
                        && !matches!(self.modal, Some(ModalState::EditConfigOverride { .. }))
                    {
                        self.tools.config_overrides = *overrides;
                    }
                }
                Err(err) => {
                    self.status = Some(StatusMessage::warning(match lang {
                        UiLanguage::ZhCn => format!("读取覆写配置失败：{err}"),
                        UiLanguage::EnUs => format!("Failed to load config overrides: {err}"),
                    }));
                    self.snapshot_error = self.status.clone().map(|message| (source, message));
                }
            },
            BackendEvent::ConfigOverridesSaved(result) => {
                self.tools.config_overrides_saving = false;
                match result {
                    Ok(saved) => {
                        if saved.reload_applied
                            && matches!(&self.modal,Some(ModalState::EditOverridesYaml {editor}) if editor.source==Source::Providers)
                        {
                            effects.push(Effect::ScheduleProviderRecheck);
                        }
                        self.tools.config_overrides = saved.overrides;
                        self.tools.config_overrides_dirty = false;
                        if matches!(&self.modal,Some(ModalState::EditOverridesYaml { editor }) if !matches!(editor.source,Source::Extension(_)))
                        {
                            self.modal = None;
                        }
                        if saved.reload_applied {
                            self.status = Some(StatusMessage::success(t(
                                lang,
                                "覆写配置已写入 overrides.yaml 并热重载生效",
                                "Overrides saved to overrides.yaml and reloaded",
                            )));
                            effects.push(Effect::RefreshTab(Tab::Tools));
                        } else if let Some(warn_msg) = saved.reload_warning {
                            self.status = Some(StatusMessage::warning(match lang {
                                UiLanguage::ZhCn => {
                                    format!("已保存到 overrides.yaml（热重载提示：{warn_msg}）")
                                }
                                UiLanguage::EnUs => {
                                    format!("Saved to overrides.yaml (reload notice: {warn_msg})")
                                }
                            }));
                        } else {
                            self.status = Some(StatusMessage::info(t(
                                lang,
                                "覆写已写盘，激活配置后生效",
                                "Overrides saved. Activate a profile to apply.",
                            )));
                        }
                    }
                    Err(err) => {
                        if matches!(&err, BackendError::Rejected {code:Some(code),..} if code=="stale_overrides")
                            && !self.tools.config_overrides_dirty
                        {
                            // 编辑器持有独立快照。只更新底层表单，下次打开即可看到最新版本。
                            effects.push(Effect::LoadConfigOverrides);
                        }
                        self.yaml_error(&err)
                    }
                }
            }
        }
        effects
    }

    pub(crate) fn start_service_probe_run(&mut self) {
        if !self.overview.service_probes.is_empty() {
            self.overview.service_probe_runs = self.overview.service_probe_runs.saturating_add(1);
            self.overview.service_probing = true;
        }
    }

    fn route_changed(&mut self, effects: &mut Vec<Effect>) {
        self.overview.exit_ip = None;
        self.overview.exit_ip_error = None;
        if self.probe_exit_ip_enabled {
            self.overview.exit_ip_probing = true;
            self.start_service_probe_run();
            effects.push(Effect::LoadDashboardProbes);
        }
    }

    fn switch_tab(&mut self, target: Tab, effects: &mut Vec<Effect>) {
        if self.active_tab == target {
            // 再次点击「工具」主导航时回到工具主菜单，符合 FlClash 体验。
            if target == Tab::Tools && self.tools.subpage != ToolsSubpage::Menu {
                self.set_tools_subpage(ToolsSubpage::Menu, effects);
            }
            return;
        }
        self.exit_search_mode();
        self.recording = None;
        if self
            .status
            .as_ref()
            .is_some_and(|s| s.tone == StatusTone::Success)
        {
            self.status = None;
        }
        if target == Tab::Dashboard {
            if self.probe_exit_ip_enabled {
                self.start_service_probe_run();
            }
            self.connections.paused = false;
            self.overview.exit_ip_probing = self.probe_exit_ip_enabled;
        }
        self.active_tab = target;
        effects.push(Effect::SyncStreams {
            tab: target,
            tools_subpage: self.tools.subpage,
            log_level: self.logs.min_level,
        });
        if target == Tab::Traffic {
            self.request_traffic_report_if_supported(effects);
        }
        effects.push(Effect::RefreshTab(target));
    }

    fn request_set_mode(&mut self, mode: TunnelMode, effects: &mut Vec<Effect>) {
        let patch = GeneralPatch {
            mode: Some(mode),
            ..GeneralPatch::default()
        };
        let label = i18n::tunnel_mode_label(mode, self.language);
        self.status = Some(StatusMessage::info(match self.language {
            UiLanguage::ZhCn => format!("正在切换出站模式为 {label}..."),
            UiLanguage::EnUs => format!("Switching mode to {label}..."),
        }));
        effects.push(Effect::PatchGeneral(patch));
    }

    fn request_set_tun(&mut self, enabled: bool, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.capabilities.supports_tun_toggle {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "当前后端不支持切换 TUN",
                "Active backend does not support TUN toggle",
            )));
            return;
        }
        let patch = GeneralPatch {
            tun: Some(TunPatch {
                enable: Some(enabled),
                ..TunPatch::default()
            }),
            ..GeneralPatch::default()
        };
        self.status = Some(StatusMessage::info(if enabled {
            t(lang, "正在开启虚拟网卡 TUN...", "Enabling TUN...")
        } else {
            t(lang, "正在关闭虚拟网卡 TUN...", "Disabling TUN...")
        }));
        effects.push(Effect::PatchGeneral(patch));
    }

    fn request_set_system_proxy(&mut self, enabled: bool, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.sysproxy_available {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "当前会话未挂载系统代理控制器",
                "System proxy controller is not mounted in this session",
            )));
            return;
        }
        if enabled && self.general.mixed_port == 0 {
            self.status = Some(StatusMessage::error(t(
                lang,
                "混合端口为 0，拒绝写入无效系统代理",
                "Mixed port is 0; refusing to enable invalid system proxy",
            )));
            return;
        }
        self.status = Some(StatusMessage::info(if enabled {
            t(lang, "正在开启系统代理...", "Enabling system proxy...")
        } else {
            t(lang, "正在关闭系统代理...", "Disabling system proxy...")
        }));
        effects.push(Effect::SetSystemProxy(enabled));
    }

    fn enter_search_mode(&mut self) {
        match self.active_tab {
            Tab::Proxies => self.proxies.searching = true,
            Tab::Profiles => self.profiles.searching = true,
            Tab::Requests => self.connections.searching = true,
            Tab::Tools => match self.tools.subpage {
                ToolsSubpage::Logs => self.logs.searching = true,
                ToolsSubpage::Resources => {
                    self.tools.resources_tab = ResourcesTab::Rules;
                    self.tools.rule_searching = true;
                }
                _ => {}
            },
            Tab::Dashboard | Tab::Traffic => {}
        }
    }

    fn exit_search_mode(&mut self) -> bool {
        match self.active_tab {
            Tab::Proxies => std::mem::take(&mut self.proxies.searching),
            Tab::Profiles => std::mem::take(&mut self.profiles.searching),
            Tab::Requests => std::mem::take(&mut self.connections.searching),
            Tab::Tools => {
                let logs = std::mem::take(&mut self.logs.searching);
                let rules = std::mem::take(&mut self.tools.rule_searching);
                logs || rules
            }
            Tab::Dashboard | Tab::Traffic => false,
        }
    }

    fn clear_active_search_query(&mut self) -> bool {
        let query = match self.active_tab {
            Tab::Proxies => &mut self.proxies.search_query,
            Tab::Profiles => &mut self.profiles.search_query,
            Tab::Requests => &mut self.connections.search_query,
            Tab::Tools => match self.tools.subpage {
                ToolsSubpage::Logs => &mut self.logs.search_query,
                ToolsSubpage::Resources => &mut self.tools.rule_search,
                _ => return false,
            },
            Tab::Dashboard | Tab::Traffic => return false,
        };
        if query.is_empty() {
            return false;
        }
        query.clear();
        self.clamp_active_tab();
        true
    }

    fn handle_input_char(&mut self, ch: char) {
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::CommandPalette { query, selected } => {
                    query.push(ch);
                    self.palette.filter(query);
                    *selected = 0;
                }
                ModalState::ImportProfile {
                    name,
                    source,
                    focus,
                    error,
                    ..
                } => {
                    *error = None;
                    match focus {
                        ImportField::Name => name.push(ch),
                        ImportField::Source => source.push(ch),
                    }
                }
                ModalState::DnsQuery {
                    domain,
                    record_type,
                    focus,
                    error,
                } => {
                    *error = None;
                    match focus {
                        DnsQueryField::Domain => domain.push(ch),
                        DnsQueryField::RecordType => {
                            if ch.is_ascii_alphanumeric() && record_type.len() < 8 {
                                record_type.push(ch.to_ascii_uppercase());
                            }
                        }
                    }
                }
                ModalState::EditPort { value, error } if ch.is_ascii_digit() && value.len() < 5 => {
                    value.push(ch);
                    *error = None;
                }
                ModalState::EditUpdateInterval { value, error }
                    if ch.is_ascii_digit() && value.len() < 4 =>
                {
                    value.push(ch);
                    *error = None;
                }
                ModalState::BackupExport {
                    path,
                    focus: BackupExportField::Path,
                    error,
                    ..
                } => {
                    path.push(ch);
                    *error = None;
                }
                ModalState::BackupRestore {
                    path,
                    focus: BackupRestoreField::Path,
                    inspect,
                    error,
                    ..
                } => {
                    path.push(ch);
                    *inspect = None;
                    *error = None;
                }
                ModalState::MitmExportCa { path: buf, error }
                | ModalState::MitmEditHostname {
                    value: buf, error, ..
                }
                | ModalState::MitmRunScript { name: buf, error }
                    if buf.len() < 256 =>
                {
                    buf.push(ch);
                    *error = None;
                }
                ModalState::EditProfile {
                    name,
                    source_url,
                    interval_minutes,
                    age_key_input,
                    clear_age_key,
                    focus,
                    error,
                    ..
                } => {
                    *error = None;
                    match focus {
                        EditProfileField::Name => name.push(ch),
                        EditProfileField::SourceUrl => source_url.push(ch),
                        EditProfileField::IntervalMinutes => {
                            if ch.is_ascii_digit() && interval_minutes.len() < 5 {
                                interval_minutes.push(ch);
                            }
                        }
                        EditProfileField::AgeKey => {
                            if !ch.is_whitespace() && !ch.is_control() {
                                age_key_input.push(ch);
                                *clear_age_key = false;
                            }
                        }
                        EditProfileField::AutoUpdate => {}
                    }
                }
                ModalState::ExportProfile { path, error, .. } => {
                    path.push(ch);
                    *error = None;
                }
                ModalState::GeoUrlEdit { input, error, .. } => {
                    if !ch.is_whitespace() && !ch.is_control() {
                        input.push(ch);
                        *error = None;
                    }
                }
                ModalState::LogExport { path, error } => {
                    if !ch.is_control() {
                        path.push(ch);
                        *error = None;
                    }
                }
                ModalState::TrafficRankDetail {
                    query,
                    selected,
                    scroll,
                    ..
                } => {
                    if !ch.is_control() {
                        query.push(ch);
                        *selected = 0;
                        *scroll = 0;
                    }
                }
                ModalState::TailnetEditField {
                    field,
                    value,
                    error,
                } => {
                    let allow = match field {
                        TailnetSettingField::RoutingMark => ch.is_ascii_digit() && value.len() < 10,
                        TailnetSettingField::AuthKey => !ch.is_whitespace(),
                        _ => !ch.is_control(),
                    };
                    if allow {
                        value.push(ch);
                        *error = None;
                    }
                }
                ModalState::EditConfigOverride { value, error, .. }
                    if !ch.is_control() && value.len() < 1024 =>
                {
                    value.push(ch);
                    *error = None;
                }
                _ => {}
            }
            return;
        }
        if let Some(query) = self.active_search_mut() {
            query.push(ch);
            self.clamp_active_tab();
        }
    }

    fn handle_input_backspace(&mut self) {
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::CommandPalette { query, selected } => {
                    query.pop();
                    self.palette.filter(query);
                    *selected = 0;
                }
                ModalState::ImportProfile {
                    name,
                    source,
                    focus,
                    error,
                    ..
                } => {
                    *error = None;
                    match focus {
                        ImportField::Name => {
                            name.pop();
                        }
                        ImportField::Source => {
                            source.pop();
                        }
                    }
                }
                ModalState::DnsQuery {
                    domain,
                    record_type,
                    focus,
                    error,
                } => {
                    *error = None;
                    match focus {
                        DnsQueryField::Domain => {
                            domain.pop();
                        }
                        DnsQueryField::RecordType => {
                            record_type.pop();
                        }
                    }
                }
                ModalState::EditPort { value, error }
                | ModalState::EditUpdateInterval { value, error }
                | ModalState::MitmExportCa { path: value, error }
                | ModalState::MitmEditHostname { value, error, .. }
                | ModalState::MitmRunScript { name: value, error }
                | ModalState::TailnetEditField { value, error, .. }
                | ModalState::EditConfigOverride { value, error, .. } => {
                    value.pop();
                    *error = None;
                }
                ModalState::BackupExport {
                    path,
                    focus: BackupExportField::Path,
                    error,
                    ..
                } => {
                    path.pop();
                    *error = None;
                }
                ModalState::BackupRestore {
                    path,
                    focus: BackupRestoreField::Path,
                    inspect,
                    error,
                    ..
                } => {
                    path.pop();
                    *inspect = None;
                    *error = None;
                }
                ModalState::EditProfile {
                    name,
                    source_url,
                    interval_minutes,
                    age_key_input,
                    focus,
                    error,
                    ..
                } => {
                    *error = None;
                    match focus {
                        EditProfileField::Name => {
                            name.pop();
                        }
                        EditProfileField::SourceUrl => {
                            source_url.pop();
                        }
                        EditProfileField::IntervalMinutes => {
                            interval_minutes.pop();
                        }
                        EditProfileField::AgeKey => {
                            age_key_input.pop();
                        }
                        EditProfileField::AutoUpdate => {}
                    }
                }
                ModalState::ExportProfile { path, error, .. } => {
                    path.pop();
                    *error = None;
                }
                ModalState::GeoUrlEdit { input, error, .. } => {
                    input.pop();
                    *error = None;
                }
                ModalState::LogExport { path, error } => {
                    path.pop();
                    *error = None;
                }
                ModalState::TrafficRankDetail {
                    query,
                    selected,
                    scroll,
                    ..
                } => {
                    query.pop();
                    *selected = 0;
                    *scroll = 0;
                }
                _ => {}
            }
            return;
        }
        if let Some(query) = self.active_search_mut() {
            query.pop();
            self.clamp_active_tab();
        }
    }

    fn handle_input_clear(&mut self) {
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::CommandPalette { query, selected } => {
                    query.clear();
                    self.palette.filter(query);
                    *selected = 0;
                }
                ModalState::ImportProfile {
                    name,
                    source,
                    focus,
                    error,
                    ..
                } => {
                    *error = None;
                    match focus {
                        ImportField::Name => name.clear(),
                        ImportField::Source => source.clear(),
                    }
                }
                ModalState::DnsQuery {
                    domain,
                    record_type,
                    focus,
                    error,
                } => {
                    *error = None;
                    match focus {
                        DnsQueryField::Domain => domain.clear(),
                        DnsQueryField::RecordType => record_type.clear(),
                    }
                }
                ModalState::TrafficRankDetail {
                    query,
                    scroll,
                    selected,
                    ..
                } => {
                    query.clear();
                    *scroll = 0;
                    *selected = 0;
                }
                ModalState::GeoUrlEdit {
                    input: value,
                    error,
                    ..
                }
                | ModalState::LogExport { path: value, error }
                | ModalState::EditPort { value, error }
                | ModalState::EditUpdateInterval { value, error }
                | ModalState::MitmExportCa { path: value, error }
                | ModalState::MitmEditHostname { value, error, .. }
                | ModalState::MitmRunScript { name: value, error }
                | ModalState::TailnetEditField { value, error, .. }
                | ModalState::EditConfigOverride { value, error, .. } => {
                    value.clear();
                    *error = None;
                }
                ModalState::BackupExport {
                    path,
                    focus: BackupExportField::Path,
                    error,
                    ..
                } => {
                    path.clear();
                    *error = None;
                }
                ModalState::BackupRestore {
                    path,
                    focus: BackupRestoreField::Path,
                    inspect,
                    error,
                    ..
                } => {
                    path.clear();
                    *inspect = None;
                    *error = None;
                }
                ModalState::EditProfile {
                    name,
                    source_url,
                    interval_minutes,
                    age_key_input,
                    focus,
                    error,
                    ..
                } => {
                    *error = None;
                    match focus {
                        EditProfileField::Name => name.clear(),
                        EditProfileField::SourceUrl => source_url.clear(),
                        EditProfileField::IntervalMinutes => interval_minutes.clear(),
                        EditProfileField::AgeKey => age_key_input.clear(),
                        EditProfileField::AutoUpdate => {}
                    }
                }
                ModalState::ExportProfile { path, error, .. } => {
                    path.clear();
                    *error = None;
                }
                _ => {}
            }
            return;
        }
        if let Some(query) = self.active_search_mut() {
            query.clear();
            self.clamp_active_tab();
        }
    }

    fn clamp_active_tab(&mut self) {
        match self.active_tab {
            Tab::Proxies => self.proxies.clamp_selection(),
            Tab::Profiles => self.profiles.clamp_selection(),
            Tab::Requests => {
                self.connections.clamp_selection();
                let http_len = self.http_count();
                clamp_index(&mut self.requests.http_selected, http_len);
                let dns_len = self.dns_count();
                clamp_index(&mut self.requests.dns_selected, dns_len);
            }
            Tab::Tools => self.tools.clamp_selection(),
            Tab::Dashboard | Tab::Traffic => {}
        }
    }

    fn move_theme_cursor(&mut self, delta: isize) {
        let all = crate::preferences::Palette::ALL;
        let pos = self.tools.theme_cursor.get_or_insert_with(|| {
            all.iter()
                .position(|p| *p == self.preferences.palette)
                .unwrap_or_default()
        });
        shift_index(pos, all.len(), delta);
    }

    fn move_cursor(&mut self, delta: isize) {
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::NodeSync(dialog) => {
                    dialog.input(crate::node_sync::NodeAction::Move(delta), self.language);
                }
                ModalState::CommandPalette { selected, .. } => {
                    let count = self.palette.len();
                    shift_index(selected, count, delta);
                }
                ModalState::Help { scroll }
                | ModalState::MemoryDetail { scroll }
                | ModalState::ProfileDetail { scroll }
                | ModalState::ServiceStatusDetail { scroll } => {
                    *scroll = shift_scroll(*scroll, 64, delta);
                }
                ModalState::TrafficItemDetail { scroll, .. }
                | ModalState::LogDetail { scroll, .. }
                | ModalState::RuleSetPreview { scroll, .. } => {
                    *scroll = shift_scroll(*scroll, usize::from(u16::MAX), delta);
                }
                ModalState::TrafficRankDetail {
                    dimension, query, ..
                } => {
                    let dim = *dimension;
                    let q = query.clone();
                    let count = self.filtered_traffic_rank_items(dim, &q).len();
                    if let Some(ModalState::TrafficRankDetail {
                        selected: sel,
                        scroll: scr,
                        ..
                    }) = &mut self.modal
                    {
                        shift_index(sel, count, delta);
                        if *sel < *scr {
                            *scr = *sel;
                        } else if *sel >= scr.saturating_add(14) {
                            *scr = sel.saturating_sub(13);
                        }
                    }
                }
                ModalState::ValidationWarnings {
                    warnings, scroll, ..
                } => {
                    *scroll = shift_scroll(*scroll, warnings.len(), delta);
                }
                ModalState::ProxyGroupPicker { selected, scroll } => {
                    let count = self.proxies.catalog.groups.len();
                    shift_index(selected, count, delta);
                    if *selected < *scroll {
                        *scroll = *selected;
                    } else if *selected >= scroll.saturating_add(12) {
                        *scroll = selected.saturating_sub(11);
                    }
                }
                ModalState::ProfilePreview { preview, scroll } => {
                    *scroll = shift_scroll(*scroll, preview.line_count, delta);
                }
                ModalState::EditProfile { focus, .. } => {
                    *focus = if delta < 0 {
                        focus.prev()
                    } else {
                        focus.next()
                    };
                }
                ModalState::ExportProfile { .. } => {}
                ModalState::ImportProfile { focus, .. } => {
                    *focus = match *focus {
                        ImportField::Name => ImportField::Source,
                        ImportField::Source => ImportField::Name,
                    };
                }
                ModalState::DnsQuery { focus, .. } => {
                    *focus = match *focus {
                        DnsQueryField::Domain => DnsQueryField::RecordType,
                        DnsQueryField::RecordType => DnsQueryField::Domain,
                    };
                }
                ModalState::Confirm { scroll, .. } => {
                    *scroll = scroll.saturating_add_signed(delta);
                }
                ModalState::EditPort { .. }
                | ModalState::EditUpdateInterval { .. }
                | ModalState::MitmExportCa { .. }
                | ModalState::MitmEditHostname { .. }
                | ModalState::MitmRunScript { .. }
                | ModalState::TailnetEditField { .. }
                | ModalState::TailnetPeerDetail { .. }
                | ModalState::TailnetLoginUrl { .. }
                | ModalState::GeoUrlEdit { .. }
                | ModalState::LogExport { .. }
                | ModalState::EditConfigOverride { .. } => {}
                ModalState::EditOverridesYaml { .. } | ModalState::LoadingProfile { .. } => {}
                ModalState::BackupExport { focus, .. } => {
                    *focus = if delta < 0 {
                        focus.prev()
                    } else {
                        focus.next()
                    };
                }
                ModalState::BackupRestore { focus, .. } => {
                    *focus = if delta < 0 {
                        focus.prev()
                    } else {
                        focus.next()
                    };
                }
            }
            return;
        }

        match self.active_tab {
            Tab::Dashboard | Tab::Traffic => {}
            Tab::Proxies => match self.proxies.focus {
                ProxyPaneFocus::Groups => {
                    let prev = self.proxies.selected_group;
                    shift_index(
                        &mut self.proxies.selected_group,
                        self.proxies.catalog.groups.len(),
                        delta,
                    );
                    if self.proxies.selected_group != prev {
                        self.proxies.selected_node = 0;
                        self.proxies.node_scroll = 0;
                    }
                }
                ProxyPaneFocus::Nodes => {
                    let len = self.proxies.count(self.proxies.selected_group);
                    let cols = self.proxies.grid_columns.max(1) as isize;
                    let step = delta * cols;
                    shift_index(&mut self.proxies.selected_node, len, step);
                }
            },
            Tab::Profiles => {
                let len = self.profiles.matching_count();
                let cols = self.profiles.grid_columns.max(1) as isize;
                let step = if delta.abs() == 1 {
                    delta * cols
                } else {
                    delta
                };
                shift_index(&mut self.profiles.selected, len, step);
            }
            Tab::Requests => match self.requests.left_tab {
                RequestsLeftTab::Connections => {
                    let len = self.connections.matching_count();
                    shift_index(&mut self.connections.selected, len, delta);
                }
                RequestsLeftTab::Http => {
                    let len = self.http_count();
                    shift_index(&mut self.requests.http_selected, len, delta);
                    self.requests.exchange_body = None;
                }
                RequestsLeftTab::Dns => {
                    let len = self.dns_count();
                    shift_index(&mut self.requests.dns_selected, len, delta);
                }
            },
            Tab::Tools => match self.tools.subpage {
                ToolsSubpage::Menu => {
                    self.tools.move_menu(delta);
                }
                ToolsSubpage::Network => {
                    shift_index(
                        &mut self.tools.network_selected,
                        NETWORK_SETTING_COUNT,
                        delta,
                    );
                }
                ToolsSubpage::Resources => match self.tools.resources_tab {
                    ResourcesTab::Rules => {
                        let len = self.tools.rule_count();
                        shift_index(&mut self.tools.rule_selected, len, delta);
                    }
                    ResourcesTab::Providers => {
                        let len = self.tools.provider_count();
                        shift_index(&mut self.tools.provider_selected, len, delta);
                    }
                    ResourcesTab::Geo => {
                        shift_index(&mut self.tools.geo_selected, GeoAssetKind::ALL.len(), delta);
                    }
                },
                ToolsSubpage::Logs => {
                    let len = self.logs.matching_entries().count();
                    if delta < 0 {
                        self.logs.follow_tail = false;
                    }
                    shift_index(&mut self.logs.selected, len, delta);
                    if len > 0 && self.logs.selected + 1 >= len {
                        self.logs.follow_tail = true;
                    }
                }
                ToolsSubpage::Dns => {
                    if self.tools.dns_tab == DnsTab::Live {
                        let len = self.dns_records.len();
                        shift_index(&mut self.requests.dns_selected, len, delta);
                    } else {
                        let len = crate::views::config_overrides::fields_for_subpage(
                            self.tools.subpage,
                            self.tools.dns_tab,
                        )
                        .len();
                        shift_index(&mut self.tools.config_overrides_selected, len, delta);
                    }
                }
                ToolsSubpage::General
                | ToolsSubpage::Tun
                | ToolsSubpage::Sniffer
                | ToolsSubpage::Ntp => {
                    let len = crate::views::config_overrides::fields_for_subpage(
                        self.tools.subpage,
                        self.tools.dns_tab,
                    )
                    .len();
                    shift_index(&mut self.tools.config_overrides_selected, len, delta);
                }
                ToolsSubpage::Tailscale => match self.tools.tailnet_tab {
                    TailnetTab::Peers => {
                        let len = self
                            .tailnet_status
                            .as_ref()
                            .map_or(0, |status| status.peers.len());
                        if len > 0 {
                            shift_index(&mut self.tools.tailnet_selected, len, delta);
                        } else {
                            self.tools.info_scroll =
                                shift_scroll(self.tools.info_scroll, 64, delta);
                        }
                    }
                    TailnetTab::Settings => {
                        shift_index(
                            &mut self.tools.tailnet_setting_selected,
                            crate::views::tailnet::TAILNET_SETTING_COUNT,
                            delta,
                        );
                    }
                },
                ToolsSubpage::MitmCapture => {
                    let len = self
                        .mitm_status
                        .as_ref()
                        .map_or(0, |status| status.recent_exchanges.len());
                    if len > 0 {
                        shift_index(&mut self.tools.mitm_selected, len, delta);
                    } else {
                        self.tools.info_scroll = shift_scroll(self.tools.info_scroll, 64, delta);
                    }
                }
                ToolsSubpage::MitmModules => {
                    shift_index(
                        &mut self.tools.mitm_module_selected,
                        self.mitm_modules.len(),
                        delta,
                    );
                }
                ToolsSubpage::MitmHostnames => {
                    shift_index(
                        &mut self.tools.mitm_hostname_selected,
                        self.mitm_config.hostname.len(),
                        delta,
                    );
                }
                ToolsSubpage::MitmOptions => {
                    shift_index(&mut self.tools.mitm_option_selected, 4, delta);
                }
                ToolsSubpage::Theme => self.move_theme_cursor(delta),
                ToolsSubpage::About => self.move_about(delta),
                ToolsSubpage::MitmCertificate
                | ToolsSubpage::Keybindings
                | ToolsSubpage::Backup => {
                    self.tools.info_scroll = shift_scroll(self.tools.info_scroll, 64, delta);
                }
            },
        }
    }

    fn jump_cursor(&mut self, top: bool) {
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::CommandPalette { selected, .. } => {
                    let count = self.palette.len();
                    *selected = if top || count == 0 { 0 } else { count - 1 };
                }
                ModalState::Help { scroll }
                | ModalState::MemoryDetail { scroll }
                | ModalState::ProfileDetail { scroll }
                | ModalState::ServiceStatusDetail { scroll } => {
                    *scroll = if top { 0 } else { 64 };
                }
                ModalState::TrafficItemDetail { scroll, .. }
                | ModalState::LogDetail { scroll, .. }
                | ModalState::RuleSetPreview { scroll, .. } => {
                    *scroll = if top { 0 } else { usize::from(u16::MAX) - 1 };
                }
                ModalState::TrafficRankDetail {
                    dimension, query, ..
                } => {
                    let dim = *dimension;
                    let q = query.clone();
                    let count = self.filtered_traffic_rank_items(dim, &q).len();
                    if let Some(ModalState::TrafficRankDetail {
                        selected, scroll, ..
                    }) = &mut self.modal
                    {
                        *selected = if top || count == 0 { 0 } else { count - 1 };
                        *scroll = if top { 0 } else { selected.saturating_sub(13) };
                    }
                }
                ModalState::ValidationWarnings {
                    warnings, scroll, ..
                } => {
                    *scroll = if top {
                        0
                    } else {
                        warnings.len().saturating_sub(1)
                    };
                }
                ModalState::ProxyGroupPicker { selected, scroll } => {
                    let count = self.proxies.catalog.groups.len();
                    *selected = if top || count == 0 { 0 } else { count - 1 };
                    *scroll = if top { 0 } else { selected.saturating_sub(11) };
                }
                ModalState::ProfilePreview { preview, scroll } => {
                    *scroll = if top {
                        0
                    } else {
                        preview.line_count.saturating_sub(1)
                    };
                }
                _ => {}
            }
            return;
        }
        match self.active_tab {
            Tab::Dashboard | Tab::Traffic => {}
            Tab::Proxies => match self.proxies.focus {
                ProxyPaneFocus::Groups => {
                    let len = self.proxies.catalog.groups.len();
                    self.proxies.selected_group = if top || len == 0 { 0 } else { len - 1 };
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                }
                ProxyPaneFocus::Nodes => {
                    let len = self.proxies.count(self.proxies.selected_group);
                    self.proxies.selected_node = if top || len == 0 { 0 } else { len - 1 };
                }
            },
            Tab::Profiles => {
                let len = self.profiles.matching_count();
                self.profiles.selected = if top || len == 0 { 0 } else { len - 1 };
            }
            Tab::Requests => match self.requests.left_tab {
                RequestsLeftTab::Connections => {
                    let len = self.connections.matching_count();
                    self.connections.selected = if top || len == 0 { 0 } else { len - 1 };
                }
                RequestsLeftTab::Http => {
                    let len = self.http_count();
                    self.requests.http_selected = if top || len == 0 { 0 } else { len - 1 };
                    self.requests.exchange_body = None;
                }
                RequestsLeftTab::Dns => {
                    let len = self.dns_count();
                    self.requests.dns_selected = if top || len == 0 { 0 } else { len - 1 };
                }
            },
            Tab::Tools => match self.tools.subpage {
                ToolsSubpage::Menu => {
                    self.tools.menu_selected =
                        TOOL_ORDER[if top { 0 } else { TOOLS_MENU_COUNT - 1 }];
                }
                ToolsSubpage::Network => {
                    self.tools.network_selected = if top { 0 } else { NETWORK_SETTING_COUNT - 1 };
                }
                ToolsSubpage::Resources => match self.tools.resources_tab {
                    ResourcesTab::Rules => {
                        let len = self.tools.rule_count();
                        self.tools.rule_selected = if top || len == 0 { 0 } else { len - 1 };
                    }
                    ResourcesTab::Providers => {
                        let len = self.tools.provider_count();
                        self.tools.provider_selected = if top || len == 0 { 0 } else { len - 1 };
                    }
                    ResourcesTab::Geo => {
                        self.tools.geo_selected = if top { 0 } else { GeoAssetKind::ALL.len() - 1 };
                    }
                },
                ToolsSubpage::Logs => {
                    let len = self.logs.matching_entries().count();
                    if top {
                        self.logs.follow_tail = false;
                        self.logs.selected = 0;
                        self.logs.scroll = 0;
                    } else {
                        self.logs.follow_tail = true;
                        self.logs.selected = len.saturating_sub(1);
                        self.logs.scroll = len.saturating_sub(1);
                    }
                }
                ToolsSubpage::General
                | ToolsSubpage::Tun
                | ToolsSubpage::Sniffer
                | ToolsSubpage::Ntp => {
                    let len = crate::views::config_overrides::fields_for_subpage(
                        self.tools.subpage,
                        self.tools.dns_tab,
                    )
                    .len();
                    self.tools.config_overrides_selected =
                        if top || len == 0 { 0 } else { len - 1 };
                }
                ToolsSubpage::Dns if self.tools.dns_tab != DnsTab::Live => {
                    let len = crate::views::config_overrides::fields_for_subpage(
                        self.tools.subpage,
                        self.tools.dns_tab,
                    )
                    .len();
                    self.tools.config_overrides_selected =
                        if top || len == 0 { 0 } else { len - 1 };
                }
                ToolsSubpage::About => {
                    self.tools.info_scroll = if top {
                        0
                    } else {
                        releases::ABOUT_ACTIONS.len() - 1
                    }
                }
                _ => {
                    self.tools.info_scroll = if top { 0 } else { 32 };
                }
            },
        }
    }

    fn handle_focus_horizontal(&mut self, left: bool, effects: &mut Vec<Effect>) {
        if let Some(ModalState::Confirm { focus_confirm, .. }) = &mut self.modal {
            *focus_confirm = !left;
            return;
        }
        match self.active_tab {
            Tab::Proxies => {
                let len = self.proxies.count(self.proxies.selected_group);
                self.proxies.focus = ProxyPaneFocus::Nodes;
                shift_index(
                    &mut self.proxies.selected_node,
                    len,
                    if left { -1 } else { 1 },
                );
            }
            Tab::Profiles => {
                let len = self.profiles.matching_count();
                shift_index(&mut self.profiles.selected, len, if left { -1 } else { 1 });
            }
            Tab::Requests => {
                self.requests.left_tab = if left {
                    self.requests.left_tab.prev()
                } else {
                    self.requests.left_tab.next()
                };
                self.requests.detail_scroll = 0;
                if self.requests.left_tab == RequestsLeftTab::Http
                    && self.capabilities.supports_mitm
                {
                    effects.push(Effect::LoadMitmStatus);
                    if self.requests.detail_open {
                        self.trigger_load_selected_http_detail(effects);
                    }
                }
            }
            Tab::Traffic => {
                if left {
                    self.traffic_view.period_offset =
                        self.traffic_view.period_offset.saturating_sub(1);
                    self.request_traffic_report_if_supported(effects);
                } else if self.traffic_view.period_offset < 0 {
                    self.traffic_view.period_offset += 1;
                    self.request_traffic_report_if_supported(effects);
                }
            }
            Tab::Tools if self.tools.subpage == ToolsSubpage::About => {
                self.move_about(if left { -1 } else { 1 })
            }
            Tab::Tools if self.tools.subpage == ToolsSubpage::Resources => {
                let tab = self.tools.resources_tab.toggle();
                self.tools.resources_tab = if left { tab.toggle() } else { tab };
                self.tools.rule_searching = false;
            }
            Tab::Tools if self.tools.subpage == ToolsSubpage::Backup => {
                const PRESETS: [u64; 4] = [0, 21_600, 43_200, 86_400];
                let current = self.daemon_settings.subscription_update_interval_secs;
                let idx = PRESETS.iter().position(|&v| v == current).unwrap_or(0);
                let next_idx = if left {
                    (idx + PRESETS.len() - 1) % PRESETS.len()
                } else {
                    (idx + 1) % PRESETS.len()
                };
                let secs = PRESETS[next_idx];
                self.status = Some(StatusMessage::info(t(
                    self.language,
                    "正在保存订阅自动更新间隔...",
                    "Saving subscription auto-update interval...",
                )));
                effects.push(Effect::ChangeDaemonSetting(
                    cordtui_domain::DaemonSetting::SubscriptionInterval(secs),
                ));
            }
            _ => {}
        }
    }

    fn apply_scroll(&mut self, region: ScrollRegion, delta: isize) {
        match region {
            ScrollRegion::ModalList => self.move_cursor(delta),
            ScrollRegion::ProxyGroups => {
                let prev = self.proxies.selected_group;
                let step = if delta > 0 { 1 } else { -1 };
                shift_index(
                    &mut self.proxies.selected_group,
                    self.proxies.catalog.groups.len(),
                    step,
                );
                if self.proxies.selected_group != prev {
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                }
            }
            ScrollRegion::ProxyNodes => {
                if self.proxies.view_mode == ProxiesViewMode::List {
                    // 精确上界由绘制时的折叠、过滤和视口共同决定。
                    self.proxies.list_scroll =
                        self.proxies.list_scroll.saturating_add_signed(delta);
                } else {
                    let len = self.proxies.count(self.proxies.selected_group);
                    let cols = self.proxies.grid_columns.max(1) as isize;
                    let step = if delta > 0 { cols } else { -cols };
                    shift_index(&mut self.proxies.selected_node, len, step);
                }
            }
            ScrollRegion::Profiles => {
                let len = self.profiles.matching_count();
                let cols = self.profiles.grid_columns.max(1) as isize;
                let step = if delta > 0 { cols } else { -cols };
                shift_index(&mut self.profiles.selected, len, step);
            }
            ScrollRegion::RequestsConnections => {
                let len = self.connections.matching_count();
                shift_index(&mut self.connections.selected, len, delta);
            }
            ScrollRegion::RequestsHttp => {
                let len = self.http_count();
                shift_index(&mut self.requests.http_selected, len, delta);
                self.requests.exchange_body = None;
            }
            ScrollRegion::RequestsDns => {
                let len = self.dns_count();
                shift_index(&mut self.requests.dns_selected, len, delta);
            }
            ScrollRegion::DashboardGroups => {
                let total = self.proxies.catalog.groups.len().max(1);
                let step = if delta > 0 { 1 } else { -1 };
                self.overview.groups_scroll =
                    shift_scroll(self.overview.groups_scroll, total, step);
            }
            ScrollRegion::RequestsDetail => {
                self.requests.detail_scroll = shift_scroll(self.requests.detail_scroll, 256, delta);
            }
            ScrollRegion::ThemeColors => self.move_theme_cursor(delta.signum()),
            ScrollRegion::ToolsMenu => {
                self.tools.move_menu(delta);
            }
            ScrollRegion::ToolsNetwork => {
                shift_index(
                    &mut self.tools.network_selected,
                    NETWORK_SETTING_COUNT,
                    delta,
                );
            }
            ScrollRegion::ToolsRules => {
                let len = self.tools.rule_count();
                shift_index(&mut self.tools.rule_selected, len, delta);
            }
            ScrollRegion::ToolsProviders => {
                let len = self.tools.provider_count();
                shift_index(&mut self.tools.provider_selected, len, delta);
            }
            ScrollRegion::ToolsGeo => {
                shift_index(&mut self.tools.geo_selected, GeoAssetKind::ALL.len(), delta);
            }
            ScrollRegion::ToolsLogs => {
                let len = self.logs.matching_entries().count();
                if delta < 0 {
                    self.logs.follow_tail = false;
                }
                shift_index(&mut self.logs.selected, len, delta);
                if len > 0 && self.logs.selected + 1 >= len {
                    self.logs.follow_tail = true;
                }
            }
            ScrollRegion::ToolsTailnetPeers => {
                let len = self
                    .tailnet_status
                    .as_ref()
                    .map_or(0, |status| status.peers.len());
                shift_index(&mut self.tools.tailnet_selected, len, delta);
            }
            ScrollRegion::ToolsTailnetSettings => {
                shift_index(
                    &mut self.tools.tailnet_setting_selected,
                    crate::views::tailnet::TAILNET_SETTING_COUNT,
                    delta,
                );
            }
            ScrollRegion::ToolsMitmExchanges => {
                let len = self
                    .mitm_status
                    .as_ref()
                    .map_or(0, |status| status.recent_exchanges.len());
                shift_index(&mut self.tools.mitm_selected, len, delta);
            }
            ScrollRegion::ToolsMitmModules => {
                shift_index(
                    &mut self.tools.mitm_module_selected,
                    self.mitm_modules.len(),
                    delta,
                );
            }
            ScrollRegion::ToolsMitmHostnames => {
                shift_index(
                    &mut self.tools.mitm_hostname_selected,
                    self.mitm_config.hostname.len(),
                    delta,
                );
            }
            ScrollRegion::ToolsOverrides => {
                let len = crate::views::config_overrides::fields_for_subpage(
                    self.tools.subpage,
                    self.tools.dns_tab,
                )
                .len();
                shift_index(&mut self.tools.config_overrides_selected, len, delta);
            }
            ScrollRegion::ToolsInfo if self.tools.subpage == ToolsSubpage::About => {
                self.move_about(delta.signum())
            }
            ScrollRegion::ToolsInfo => {
                self.tools.info_scroll = shift_scroll(self.tools.info_scroll, 64, delta);
            }
        }
    }

    fn confirm_current_view(&mut self, effects: &mut Vec<Effect>) {
        match self.active_tab {
            Tab::Dashboard | Tab::Traffic => {}
            Tab::Proxies => {
                self.proxies.focus = ProxyPaneFocus::Nodes;
                if self.proxies.view_mode == ProxiesViewMode::List
                    && let Some(group) =
                        self.proxies.catalog.groups.get(self.proxies.selected_group)
                    && self.proxies.collapsed_groups.remove(&group.name)
                {
                    self.proxies.reveal_group = true;
                    return;
                }
                self.activate_selected_proxy(effects);
            }
            Tab::Profiles => {
                self.activate_selected_profile(effects);
            }
            Tab::Requests => {
                self.requests.detail_open = true;
                self.requests.detail_scroll = 0;
                if self.requests.left_tab == RequestsLeftTab::Http {
                    self.trigger_load_selected_http_detail(effects);
                }
            }
            Tab::Tools => match self.tools.subpage {
                ToolsSubpage::Menu => {
                    let idx = self.tools.menu_selected;
                    self.activate_tools_menu_row(idx, effects);
                }
                ToolsSubpage::Network => self.toggle_selected_network_setting(effects),
                ToolsSubpage::Resources => match self.tools.resources_tab {
                    ResourcesTab::Rules => self.toggle_selected_rule(effects),
                    ResourcesTab::Providers => self.update_selected_provider(effects),
                    ResourcesTab::Geo => {
                        let kind = GeoAssetKind::ALL
                            .get(self.tools.geo_selected)
                            .copied()
                            .unwrap_or(GeoAssetKind::Mmdb);
                        effects.push(Effect::UpdateGeoItem(kind));
                    }
                },
                ToolsSubpage::Logs => {
                    if let Some(entry) = self.logs.matching_entries().nth(self.logs.selected) {
                        self.modal = Some(ModalState::LogDetail {
                            entry: entry.clone(),
                            scroll: 0,
                        });
                    }
                }
                ToolsSubpage::Tailscale => match self.tools.tailnet_tab {
                    TailnetTab::Peers => {
                        if let Some(peer) =
                            self.tailnet_peer_at_display_index(self.tools.tailnet_selected)
                        {
                            let peer_id = peer.id.clone();
                            self.modal = Some(ModalState::TailnetPeerDetail { peer_id });
                        }
                    }
                    TailnetTab::Settings => self.activate_selected_tailnet_setting(effects),
                },
                ToolsSubpage::MitmCapture => self.toggle_mitm_capture(effects),
                ToolsSubpage::MitmHostnames | ToolsSubpage::MitmOptions => {
                    effects.push(Effect::SaveMitmConfig(self.mitm_config.clone()));
                }
                ToolsSubpage::General
                | ToolsSubpage::Tun
                | ToolsSubpage::Sniffer
                | ToolsSubpage::Ntp => {
                    self.activate_selected_override_field();
                }
                ToolsSubpage::Dns if self.tools.dns_tab != DnsTab::Live => {
                    self.activate_selected_override_field();
                }
                ToolsSubpage::Backup => {
                    let current_secs = self.daemon_settings.subscription_update_interval_secs;
                    let value = if current_secs == 0 {
                        String::new()
                    } else {
                        (current_secs / 3600).max(1).to_string()
                    };
                    self.modal = Some(ModalState::EditUpdateInterval { value, error: None });
                }
                _ => {}
            },
        }
    }

    fn activate_selected_proxy(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        let Some(group) = self.proxies.catalog.groups.get(self.proxies.selected_group) else {
            return;
        };
        if !group.group_type.supports_manual_select() {
            self.status = Some(StatusMessage::warning(match lang {
                UiLanguage::ZhCn => {
                    format!(
                        "策略组 '{}' ({}) 不支持手动切换",
                        group.name, group.group_type
                    )
                }
                UiLanguage::EnUs => format!(
                    "Group '{}' ({}) does not support manual selection",
                    group.name, group.group_type
                ),
            }));
            return;
        }
        let group_name = group.name.clone();
        let Some(name) = self
            .proxies
            .member_name(self.proxies.selected_group, self.proxies.selected_node)
        else {
            return;
        };
        let proxy = name.to_owned();
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("正在切换 {group_name} -> {proxy}..."),
            UiLanguage::EnUs => format!("Selecting {proxy} in {group_name}..."),
        }));
        effects.push(Effect::SelectProxy {
            group: group_name,
            proxy,
        });
    }

    fn trigger_group_delay_test(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        let Some(group) = self.proxies.catalog.groups.get(self.proxies.selected_group) else {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "未选中策略组",
                "No proxy group selected",
            )));
            return;
        };
        let group_name = group.name.clone();
        let members: Vec<String> = group.members.clone();
        if members.is_empty() {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "当前策略组为空",
                "Selected proxy group is empty",
            )));
            return;
        }
        // 先标记全部成员为 queued，待后台并发信号量放行后再经 `ProxyDelayStarted` 切为 testing。
        self.proxies.queued_proxies.clear();
        for member in &members {
            self.proxies.testing_proxies.remove(member);
            self.proxies.queued_proxies.insert(member.clone());
        }
        self.proxies.testing_group = Some(group_name.clone());
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("正在并发测速 '{group_name}'（{} 节点）...", members.len()),
            UiLanguage::EnUs => format!("Testing {} node(s) in '{group_name}'...", members.len()),
        }));
        effects.push(Effect::TestGroupDelays {
            group: group_name,
            members,
        });
    }

    fn activate_selected_profile(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.profiles.store_available {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "未配置本地 ProfileStore（只读模式）",
                "ProfileStore is not configured (read-only mode)",
            )));
            return;
        }
        let Some(entry) = self.profiles.selected_entry() else {
            return;
        };
        let id = entry.id.clone();
        let name = entry.name.clone();
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("正在构建并重载配置 '{name}'..."),
            UiLanguage::EnUs => format!("Building & reloading profile '{name}'..."),
        }));
        effects.push(Effect::ActivateProfile { id, name });
    }

    fn trigger_update_all_profiles(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        if !self.profiles.store_available {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "未配置本地 ProfileStore（只读模式）",
                "ProfileStore is not configured (read-only mode)",
            )));
            return;
        }
        let ids: Vec<String> = self
            .profiles
            .entries
            .iter()
            .filter(|entry| entry.source_url.is_some())
            .map(|entry| entry.id.clone())
            .collect();
        if ids.is_empty() {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "没有可更新的远程订阅",
                "No remote profiles to update",
            )));
            return;
        }
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("正在更新 {} 份远程订阅...", ids.len()),
            UiLanguage::EnUs => format!("Updating {} remote profile(s)...", ids.len()),
        }));
        effects.push(Effect::UpdateAllRemoteProfiles { ids });
    }

    fn toggle_selected_network_setting(&mut self, effects: &mut Vec<Effect>) {
        match self.tools.network_selected {
            0 => {
                let next = self.general.mode.next();
                self.request_set_mode(next, effects);
            }
            1 => {
                let target = !self.general.tun.enable;
                self.request_set_tun(target, effects);
            }
            2 => {
                let target = !self.sysproxy.enabled;
                self.request_set_system_proxy(target, effects);
            }
            3 => {
                let patch = GeneralPatch {
                    allow_lan: Some(!self.general.allow_lan),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            4 => {
                let patch = GeneralPatch {
                    ipv6: Some(!self.general.ipv6),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            5 => {
                let next_level = self.general.log_level.next_filter();
                let patch = GeneralPatch {
                    log_level: Some(next_level),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            6 => {
                self.modal = Some(ModalState::EditPort {
                    value: self.general.mixed_port.to_string(),
                    error: None,
                });
            }
            7 => {
                let patch = GeneralPatch {
                    tcp_concurrent: Some(!self.general.tcp_concurrent),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            8 => {
                let next_mode = match self.general.find_process_mode.to_ascii_lowercase().as_str() {
                    "strict" => "always",
                    "always" => "off",
                    _ => "strict",
                };
                let patch = GeneralPatch {
                    find_process_mode: Some(next_mode.into()),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            idx if idx >= NETWORK_RUNTIME_SETTING_COUNT => {
                let ov_idx = idx - NETWORK_RUNTIME_SETTING_COUNT;
                if let Some(&field) =
                    crate::views::config_overrides::NETWORK_OVERRIDE_FIELDS.get(ov_idx)
                {
                    self.activate_override_field(field);
                }
            }
            _ => {}
        }
    }

    fn current_selected_override_field(&self) -> Option<OverrideField> {
        match self.tools.subpage {
            ToolsSubpage::Network => {
                let idx = self.tools.network_selected;
                if idx >= NETWORK_RUNTIME_SETTING_COUNT {
                    crate::views::config_overrides::NETWORK_OVERRIDE_FIELDS
                        .get(idx - NETWORK_RUNTIME_SETTING_COUNT)
                        .copied()
                } else {
                    None
                }
            }
            ToolsSubpage::General
            | ToolsSubpage::Tun
            | ToolsSubpage::Sniffer
            | ToolsSubpage::Ntp
            | ToolsSubpage::Dns => crate::views::config_overrides::fields_for_subpage(
                self.tools.subpage,
                self.tools.dns_tab,
            )
            .get(self.tools.config_overrides_selected)
            .copied(),
            _ => None,
        }
    }

    fn activate_selected_override_field(&mut self) {
        if let Some(field) = self.current_selected_override_field() {
            self.activate_override_field(field);
        }
    }

    fn activate_override_field(&mut self, field: OverrideField) {
        if self.tools.config_overrides_saving {
            return;
        }
        if crate::views::config_overrides::try_cycle_inline(&mut self.tools.config_overrides, field)
        {
            self.tools.config_overrides_dirty = true;
            return;
        }
        let value =
            crate::views::config_overrides::initial_edit_text(&self.tools.config_overrides, field);
        self.modal = Some(ModalState::EditConfigOverride {
            field,
            value,
            error: None,
        });
    }

    fn reset_selected_override_field(&mut self) {
        if self.tools.config_overrides_saving {
            return;
        }
        let lang = self.language;
        let Some(field) = self.current_selected_override_field() else {
            return;
        };
        if crate::views::config_overrides::reset_field(&mut self.tools.config_overrides, field) {
            self.tools.config_overrides_dirty = true;
            let meta = crate::views::config_overrides::field_meta(field);
            self.status = Some(StatusMessage::info(match lang {
                UiLanguage::ZhCn => {
                    format!("已重置 {}（跟随订阅，按 s 保存生效）", meta.yaml_key)
                }
                UiLanguage::EnUs => {
                    format!("Reset {} to Follow (press s to save)", meta.yaml_key)
                }
            }));
        }
    }

    fn request_save_config_overrides(&mut self, effects: &mut Vec<Effect>) {
        if self.tools.config_overrides_saving {
            return;
        }
        let lang = self.language;
        let conflicts = validate_port_conflicts(&self.tools.config_overrides.general);
        if !conflicts.is_empty() {
            self.status = Some(StatusMessage::error(match lang {
                UiLanguage::ZhCn => format!("端口冲突，无法保存：{}", conflicts.join("; ")),
                UiLanguage::EnUs => format!("Port conflict, cannot save: {}", conflicts.join("; ")),
            }));
            return;
        }
        self.tools.config_overrides_saving = true;
        self.status = Some(StatusMessage::info(t(
            lang,
            "正在写入 overrides.yaml 并重建重载...",
            "Saving overrides.yaml and reloading...",
        )));
        effects.push(Effect::SaveConfigOverrides(Box::new(
            self.tools.config_overrides.clone(),
        )));
    }

    fn toggle_selected_rule(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        let Some(rule) = self.tools.filtered_rules().nth(self.tools.rule_selected) else {
            return;
        };
        let mut toggles = HashMap::new();
        toggles.insert(rule.index, !rule.disabled);
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!(
                "正在{}规则 #{}...",
                if rule.disabled { "启用" } else { "禁用" },
                rule.index
            ),
            UiLanguage::EnUs => format!(
                "{} rule #{}...",
                if rule.disabled {
                    "Enabling"
                } else {
                    "Disabling"
                },
                rule.index
            ),
        }));
        effects.push(Effect::SetRulesDisabled(toggles));
    }

    fn update_selected_provider(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        let Some(row) = self.tools.provider_rows().nth(self.tools.provider_selected) else {
            return;
        };
        let name = row.item.name.clone();
        match row.kind {
            ProviderKind::Proxy => {
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在更新代理集 '{name}'..."),
                    UiLanguage::EnUs => format!("Updating proxy provider '{name}'..."),
                }));
                effects.push(Effect::UpdateProxyProvider { name });
            }
            ProviderKind::Rule => {
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在更新规则集 '{name}'..."),
                    UiLanguage::EnUs => format!("Updating rule provider '{name}'..."),
                }));
                effects.push(Effect::UpdateRuleProvider { name });
            }
        }
    }

    fn healthcheck_selected_provider(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        let Some(row) = self.tools.provider_rows().nth(self.tools.provider_selected) else {
            return;
        };
        if row.kind != ProviderKind::Proxy {
            self.status = Some(StatusMessage::warning(t(
                lang,
                "健康检查仅支持代理集",
                "Healthcheck is only available for proxy providers",
            )));
            return;
        }
        let name = row.item.name.clone();
        self.status = Some(StatusMessage::info(match lang {
            UiLanguage::ZhCn => format!("正在健康检查代理集 '{name}'..."),
            UiLanguage::EnUs => format!("Healthchecking proxy provider '{name}'..."),
        }));
        effects.push(Effect::HealthcheckProxyProvider { name });
    }

    fn confirm_modal(&mut self, effects: &mut Vec<Effect>) {
        self.submit_form(effects, false);
    }

    fn submit_form(&mut self, effects: &mut Vec<Effect>, confirmed: bool) {
        let lang = self.language;
        let Some(modal) = self.modal.clone() else {
            return;
        };
        match modal {
            ModalState::NodeSync(_) => {
                self.node_action(crate::node_sync::NodeAction::Open, effects)
            }
            ModalState::Help { .. }
            | ModalState::TrafficItemDetail { .. }
            | ModalState::ValidationWarnings { .. }
            | ModalState::ProfilePreview { .. }
            | ModalState::RuleSetPreview { .. }
            | ModalState::LogDetail { .. }
            | ModalState::TailnetPeerDetail { .. }
            | ModalState::TailnetLoginUrl { .. }
            | ModalState::MemoryDetail { .. }
            | ModalState::ProfileDetail { .. }
            | ModalState::ServiceStatusDetail { .. } => {
                self.modal = None;
            }
            ModalState::TrafficRankDetail {
                dimension,
                query,
                selected,
                ..
            } => {
                let items = self.filtered_traffic_rank_items(dimension, &query);
                if let Some(item) = items.get(selected) {
                    let name = item.name.clone();
                    self.modal = Some(ModalState::TrafficItemDetail {
                        dimension,
                        name: name.clone(),
                        detail: None,
                        loading: true,
                        scroll: 0,
                    });
                    effects.push(Effect::LoadTrafficItemDetail {
                        dimension: dimension.to_domain(),
                        name,
                        range: self.traffic_view.range,
                        period_offset: self.traffic_view.period_offset,
                        bucket_index: self.traffic_view.selected_bucket,
                    });
                } else {
                    self.modal = None;
                }
            }
            ModalState::GeoUrlEdit { kind, input, .. } => {
                let trimmed = input.trim();
                let url = if trimmed.is_empty() {
                    None
                } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                    Some(trimmed.to_owned())
                } else {
                    if let Some(ModalState::GeoUrlEdit { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(
                                lang,
                                "URL 必须以 http:// 或 https:// 开头（留空重置默认）",
                                "URL must start with http:// or https:// (empty to reset)",
                            )
                            .into(),
                        );
                    }
                    return;
                };
                self.modal = None;
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在保存 {} URL 覆写...", kind.as_ipc_type()),
                    UiLanguage::EnUs => format!("Saving {} URL override...", kind.as_ipc_type()),
                }));
                effects.push(Effect::SetGeoUrlOverride { kind, url });
            }
            ModalState::LogExport { path, .. } => {
                let trimmed = path.trim();
                if trimmed.is_empty()
                    || std::path::Path::new(trimmed)
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    if let Some(ModalState::LogExport { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(
                                lang,
                                "路径不能为空且禁止包含 '..' 目录穿越",
                                "Path must be non-empty and must not contain '..'",
                            )
                            .into(),
                        );
                    }
                    return;
                }
                let entries: Vec<LogEntry> = self.logs.matching_entries().cloned().collect();

                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在导出日志到本地文件...",
                    "Exporting logs to local file...",
                )));
                effects.push(Effect::ExportLogs {
                    path: trimmed.to_owned(),
                    entries,
                });
            }
            ModalState::ProxyGroupPicker { selected, .. } => {
                if selected < self.proxies.catalog.groups.len() {
                    self.proxies.selected_group = selected;
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                    if let Some(group) = self.proxies.catalog.groups.get(selected) {
                        self.proxies.collapsed_groups.remove(&group.name);
                    }
                }
                self.modal = None;
            }
            ModalState::CommandPalette { selected, .. } => self.activate_result(selected, effects),
            ModalState::Confirm { action, .. } => {
                if matches!(action, ConfirmAction::InspectDeleteProfile { .. }) {
                    return;
                }
                self.modal = None;
                match action {
                    ConfirmAction::Upgrade(plan) => self.confirm_upgrade(*plan),
                    ConfirmAction::StopEngine => {
                        if self.connected && self.is_engine_running() {
                            self.status = Some(StatusMessage::info(t(
                                lang,
                                "正在停止核心引擎...",
                                "Stopping core engine...",
                            )));
                            effects.push(Effect::SetEngineRunning { enable: false });
                        }
                    }
                    ConfirmAction::ClearTailnetKey => self.clear_tailnet_auth_key(effects),
                    ConfirmAction::SubmitForm(form) => {
                        self.modal = Some(*form);
                        self.submit_form(effects, true);
                    }
                    ConfirmAction::DiscardYaml(_) => {
                        self.status = Some(StatusMessage::info(t(
                            lang,
                            "已放弃草稿",
                            "Draft discarded",
                        )));
                    }
                    ConfirmAction::DiscardOverrides => {
                        self.tools.config_overrides_dirty = false;
                        effects.push(Effect::LoadConfigOverrides);
                    }
                    ConfirmAction::InspectDeleteProfile { .. } => (),
                    ConfirmAction::DeleteProfile { id, name, version } => {
                        self.status = Some(StatusMessage::info(match lang {
                            UiLanguage::ZhCn => format!("正在删除配置 '{name}'..."),
                            UiLanguage::EnUs => format!("Deleting profile '{name}'..."),
                        }));
                        effects.push(Effect::DeleteProfile { id, version });
                    }
                    ConfirmAction::CloseAllConnections => {
                        self.status = Some(StatusMessage::info(t(
                            lang,
                            "正在断开全部活跃连接...",
                            "Closing all connections...",
                        )));
                        effects.push(Effect::CloseAllConnections);
                    }
                    ConfirmAction::EnableMitm => {
                        self.mitm_config.enable = true;
                        self.tools.mitm_config_dirty = true;
                        self.status = Some(StatusMessage::info(t(
                            lang,
                            "正在启用 HTTPS 解密并保存配置...",
                            "Enabling HTTPS decryption...",
                        )));
                        effects.push(Effect::SaveMitmConfig(self.mitm_config.clone()));
                    }
                    ConfirmAction::RegenerateMitmCa => {
                        self.generate_mitm_ca(effects);
                    }
                    ConfirmAction::TailnetLogout => {
                        self.status = Some(StatusMessage::info(t(
                            lang,
                            "正在登出 Tailscale...",
                            "Signing out of Tailscale...",
                        )));
                        effects.push(Effect::TailnetLogout);
                    }
                    ConfirmAction::TailnetDisable => {
                        self.status = Some(StatusMessage::info(t(
                            lang,
                            "正在停用 Tailscale...",
                            "Turning off Tailscale...",
                        )));
                        effects.push(Effect::UpdateTailnetConfig(TailnetConfigUpdate {
                            enable: Some(false),
                            ..TailnetConfigUpdate::default()
                        }));
                    }
                }
            }
            ModalState::ImportProfile { name, source, .. } => {
                let trimmed_name = name.trim();
                let trimmed_source = source.trim();
                if trimmed_name.is_empty() || trimmed_source.is_empty() {
                    if let Some(ModalState::ImportProfile { error, focus, .. }) = &mut self.modal {
                        *focus = if trimmed_name.is_empty() {
                            ImportField::Name
                        } else {
                            ImportField::Source
                        };
                        *error = Some(
                            t(
                                lang,
                                "名称与订阅 URL / 本地路径均不能为空",
                                "Both name and URL/path are required",
                            )
                            .into(),
                        );
                    }
                    return;
                }

                let lower = trimmed_source.to_ascii_lowercase();
                if lower.starts_with("http://") || lower.starts_with("https://") {
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在导入远程订阅 '{trimmed_name}'..."),
                        UiLanguage::EnUs => format!("Importing subscription '{trimmed_name}'..."),
                    }));
                    effects.push(Effect::ImportProfileUrl {
                        name: trimmed_name.to_owned(),
                        url: trimmed_source.to_owned(),
                    });
                } else {
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在导入本地配置 '{trimmed_name}'..."),
                        UiLanguage::EnUs => format!("Importing local file '{trimmed_name}'..."),
                    }));
                    effects.push(Effect::ImportProfileFile {
                        name: trimmed_name.to_owned(),
                        path: trimmed_source.to_owned(),
                    });
                }
            }
            ModalState::DnsQuery {
                domain,
                record_type,
                ..
            } => {
                let trimmed_domain = domain.trim();
                let trimmed_type = record_type.trim();
                if trimmed_domain.is_empty() || trimmed_domain.contains(['/', ' ']) {
                    if let Some(ModalState::DnsQuery { error, focus, .. }) = &mut self.modal {
                        *focus = DnsQueryField::Domain;
                        *error = Some(
                            t(lang, "请输入要查询的域名", "Please enter a domain name").into(),
                        );
                    }
                    return;
                }
                let rtype = if trimmed_type.is_empty() {
                    "A".to_owned()
                } else {
                    trimmed_type.to_ascii_uppercase()
                };
                self.modal = None;
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在查询 DNS: {trimmed_domain} ({rtype})..."),
                    UiLanguage::EnUs => format!("Querying DNS: {trimmed_domain} ({rtype})..."),
                }));
                effects.push(Effect::DnsQuery {
                    domain: trimmed_domain.to_owned(),
                    record_type: rtype,
                });
            }
            ModalState::EditPort { value, .. } => {
                let parsed = value.trim().parse::<u16>();
                match parsed {
                    Ok(port) => {
                        self.status = Some(StatusMessage::info(match lang {
                            UiLanguage::ZhCn => format!("正在修改混合端口为 {port}..."),
                            UiLanguage::EnUs => format!("Updating mixed-port to {port}..."),
                        }));
                        effects.push(Effect::PatchGeneral(GeneralPatch {
                            mixed_port: Some(port),
                            ..GeneralPatch::default()
                        }));
                    }
                    Err(_) => {
                        if let Some(ModalState::EditPort { error, .. }) = &mut self.modal {
                            *error = Some(
                                t(
                                    lang,
                                    "端口必须为 0 到 65535 之间的整数",
                                    "Port must be an integer between 0 and 65535",
                                )
                                .into(),
                            );
                        }
                    }
                }
            }
            ModalState::EditConfigOverride { field, value, .. } => {
                let res = crate::views::config_overrides::apply_edit_text(
                    &mut self.tools.config_overrides,
                    field,
                    &value,
                    lang,
                );
                match res {
                    Ok(()) => {
                        self.tools.config_overrides_dirty = true;
                        self.modal = None;
                        let meta = crate::views::config_overrides::field_meta(field);
                        self.status = Some(StatusMessage::info(match lang {
                            UiLanguage::ZhCn => {
                                format!("已更新 {}（按 s 保存并热重载）", meta.yaml_key)
                            }
                            UiLanguage::EnUs => {
                                format!("Updated {} (press s to save & reload)", meta.yaml_key)
                            }
                        }));
                    }
                    Err(msg) => {
                        if let Some(ModalState::EditConfigOverride { error, .. }) = &mut self.modal
                        {
                            *error = Some(msg);
                        }
                    }
                }
            }
            ModalState::LoadingProfile { .. } => {}
            ModalState::EditOverridesYaml { editor } => self.save_yaml(*editor, effects),
            ModalState::TailnetEditField { field, value, .. } => {
                let trimmed = value.trim();
                let mut update = TailnetConfigUpdate::default();
                let err_msg: Option<String> = match field {
                    TailnetSettingField::Hostname => {
                        update.hostname = Some(trimmed.to_owned());
                        None
                    }
                    TailnetSettingField::ControlUrl => {
                        match validate_tailnet_control_url(trimmed) {
                            Ok(()) => {
                                update.control_url = Some(trimmed.to_owned());
                                None
                            }
                            Err(msg) => Some(msg.to_owned()),
                        }
                    }
                    TailnetSettingField::AuthKey => {
                        if trimmed.is_empty() {
                            // 留空提交保留既有密钥，防止无意清空（清空使用独立 [清除] 按钮）。
                            self.modal = None;
                            return;
                        } else if trimmed.chars().any(char::is_whitespace) {
                            Some(
                                t(
                                    lang,
                                    "auth-key 不能包含空白字符",
                                    "auth-key must not contain whitespace",
                                )
                                .into(),
                            )
                        } else {
                            update.auth_key = AuthKeyUpdate::Set(trimmed.to_owned());
                            None
                        }
                    }
                    TailnetSettingField::DialerProxy => {
                        match validate_tailnet_dialer_proxy(trimmed) {
                            Ok(()) => {
                                update.dialer_proxy = Some(trimmed.to_owned());
                                None
                            }
                            Err(msg) => Some(msg.to_owned()),
                        }
                    }
                    TailnetSettingField::InterfaceName => {
                        update.interface_name = Some(trimmed.to_owned());
                        None
                    }
                    TailnetSettingField::RoutingMark => {
                        if trimmed.is_empty() {
                            update.routing_mark = Some(0);
                            None
                        } else {
                            match trimmed.parse::<u32>() {
                                Ok(mark) => {
                                    update.routing_mark = Some(mark);
                                    None
                                }
                                Err(_) => Some(
                                    t(
                                        lang,
                                        "routing-mark 必须为 0..=4294967295 的整数",
                                        "routing-mark must be a valid u32 integer",
                                    )
                                    .into(),
                                ),
                            }
                        }
                    }
                    TailnetSettingField::InboundTcp => match parse_tailnet_port_list(trimmed) {
                        Ok(tcp) => {
                            let next = TailnetInboundPorts {
                                tcp,
                                udp: self.tailnet_config.inbound.udp.clone(),
                            };
                            match validate_tailnet_inbound(&next) {
                                Ok(()) => {
                                    update.inbound = Some(next);
                                    None
                                }
                                Err(msg) => Some(msg),
                            }
                        }
                        Err(msg) => Some(msg),
                    },
                    TailnetSettingField::InboundUdp => match parse_tailnet_port_list(trimmed) {
                        Ok(udp) => {
                            let next = TailnetInboundPorts {
                                tcp: self.tailnet_config.inbound.tcp.clone(),
                                udp,
                            };
                            match validate_tailnet_inbound(&next) {
                                Ok(()) => {
                                    update.inbound = Some(next);
                                    None
                                }
                                Err(msg) => Some(msg),
                            }
                        }
                        Err(msg) => Some(msg),
                    },
                };

                if let Some(msg) = err_msg {
                    if let Some(ModalState::TailnetEditField { error, .. }) = &mut self.modal {
                        *error = Some(msg);
                    }
                    return;
                }

                self.modal = None;
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在保存 Tailscale 配置...",
                    "Saving Tailscale configuration...",
                )));
                effects.push(Effect::UpdateTailnetConfig(update));
            }
            ModalState::EditUpdateInterval { value, .. } => {
                let parsed = value.trim().parse::<u64>();
                match parsed {
                    Ok(hours) if hours <= 720 => {
                        let secs = hours.saturating_mul(3600);
                        self.modal = None;
                        self.status = Some(StatusMessage::info(t(
                            lang,
                            "正在保存订阅自动更新间隔...",
                            "Saving subscription auto-update interval...",
                        )));
                        effects.push(Effect::ChangeDaemonSetting(
                            cordtui_domain::DaemonSetting::SubscriptionInterval(secs),
                        ));
                    }
                    _ => {
                        if let Some(ModalState::EditUpdateInterval { error, .. }) = &mut self.modal
                        {
                            *error = Some(
                                t(
                                    lang,
                                    "请输入 0 到 720 之间的整数小时（0 表示关闭）",
                                    "Enter integer hours between 0 and 720 (0 = off)",
                                )
                                .into(),
                            );
                        }
                    }
                }
            }
            ModalState::BackupExport { path, scope, .. } => {
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    if let Some(ModalState::BackupExport { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(
                                lang,
                                "请输入归档输出路径",
                                "Archive output path is required",
                            )
                            .into(),
                        );
                    }
                    return;
                }
                if scope.is_empty() {
                    if let Some(ModalState::BackupExport { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(
                                lang,
                                "请至少勾选一项备份范围",
                                "Select at least one backup scope",
                            )
                            .into(),
                        );
                    }
                    return;
                }
                if let Some(ModalState::BackupExport { error, .. }) = &mut self.modal {
                    *error = None;
                }
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在导出本地备份归档...",
                    "Exporting local backup archive...",
                )));
                effects.push(Effect::ExportBackup(BackupExportRequest {
                    path: PathBuf::from(trimmed),
                    scope,
                }));
            }
            ModalState::BackupRestore {
                path,
                scope,
                strategy,
                inspect,
                ..
            } => {
                if inspect.is_none() {
                    self.request_inspect_backup(effects);
                    return;
                }
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    if let Some(ModalState::BackupRestore { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(lang, "请输入归档文件路径", "Archive file path is required").into(),
                        );
                    }
                    return;
                }
                if scope.is_empty() {
                    if let Some(ModalState::BackupRestore { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(
                                lang,
                                "请至少勾选一项恢复范围",
                                "Select at least one restore scope",
                            )
                            .into(),
                        );
                    }
                    return;
                }
                if !confirmed {
                    let mut zh = Vec::new();
                    let mut en = Vec::new();
                    if scope.profiles {
                        zh.push(if strategy == RestoreStrategy::Replace {
                            "全部配置和来源（删除额外项）"
                        } else {
                            "同 ID 配置和来源"
                        });
                        en.push(if strategy == RestoreStrategy::Replace {
                            "all profiles and sources (remove extras)"
                        } else {
                            "matching profiles and sources"
                        });
                    }
                    if scope.overrides {
                        zh.push("覆写");
                        en.push("overrides");
                    }
                    if scope.daemon_settings {
                        zh.push("守护进程设置");
                        en.push("daemon settings");
                    }
                    self.ask_form(
                        &format!("将覆盖{}，可能中断代理。", zh.join("、")),
                        &format!(
                            "Overwrite {}. Proxy traffic may be interrupted.",
                            en.join(", ")
                        ),
                    );
                    return;
                }
                if let Some(ModalState::BackupRestore { error, .. }) = &mut self.modal {
                    *error = None;
                }
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在校验并恢复本地备份...",
                    "Validating and restoring local backup...",
                )));
                effects.push(Effect::RestoreBackup(BackupRestoreRequest {
                    path: PathBuf::from(trimmed),
                    scope,
                    strategy,
                }));
            }
            ModalState::MitmExportCa { path, .. } => {
                let trimmed = path.trim().to_owned();
                if trimmed.is_empty() || trimmed.contains("..") {
                    if let Some(ModalState::MitmExportCa { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(
                                lang,
                                "路径不能为空且禁止包含 '..'",
                                "Path must be non-empty and must not contain '..'",
                            )
                            .into(),
                        );
                    }
                } else {
                    self.modal = None;
                    effects.push(Effect::ExportMitmCa { path: trimmed });
                }
            }
            ModalState::MitmEditHostname { index, value, .. } => {
                let trimmed = value.trim().to_owned();
                if trimmed.is_empty() || trimmed.contains(' ') {
                    if let Some(ModalState::MitmEditHostname { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(
                                lang,
                                "主机名不能为空且不能包含空格",
                                "Hostname must not be empty or contain spaces",
                            )
                            .into(),
                        );
                    }
                } else {
                    match index {
                        Some(idx) if idx < self.mitm_config.hostname.len() => {
                            self.mitm_config.hostname[idx] = trimmed;
                        }
                        _ => {
                            self.mitm_config.hostname.push(trimmed);
                            self.tools.mitm_hostname_selected =
                                self.mitm_config.hostname.len().saturating_sub(1);
                        }
                    }
                    self.tools.mitm_config_dirty = true;
                    self.mitm_validation_issues.clear();
                    self.modal = None;
                }
            }
            ModalState::MitmRunScript { name, .. } => {
                let trimmed = name.trim().to_owned();
                if trimmed.is_empty() {
                    if let Some(ModalState::MitmRunScript { error, .. }) = &mut self.modal {
                        *error = Some(
                            t(lang, "脚本名称不能为空", "Script name must not be empty").into(),
                        );
                    }
                } else {
                    self.modal = None;
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在执行脚本 {trimmed}..."),
                        UiLanguage::EnUs => format!("Running script {trimmed}..."),
                    }));
                    effects.push(Effect::RunMitmScript(trimmed));
                }
            }
            ModalState::EditProfile {
                original,
                id,
                name,
                source_url,
                auto_update,
                interval_minutes,
                age_key_input,
                clear_age_key,
                ..
            } => {
                let trimmed_name = name.trim();
                if trimmed_name.is_empty() {
                    if let Some(ModalState::EditProfile { focus, error, .. }) = &mut self.modal {
                        *focus = EditProfileField::Name;
                        *error =
                            Some(t(lang, "配置名称不能为空", "Profile name is required").into());
                    }
                    return;
                }
                let trimmed_url = source_url.trim();
                let url_patch = if trimmed_url.is_empty() {
                    None
                } else {
                    let lower = trimmed_url.to_ascii_lowercase();
                    let authority = lower
                        .strip_prefix("https://")
                        .or_else(|| lower.strip_prefix("http://"))
                        .and_then(|s| s.split(['/', '?', '#']).next());
                    if authority.is_none_or(str::is_empty)
                        || trimmed_url.chars().any(char::is_whitespace)
                    {
                        if let Some(ModalState::EditProfile { focus, error, .. }) = &mut self.modal
                        {
                            *focus = EditProfileField::SourceUrl;
                            *error = Some(
                                t(
                                    lang,
                                    "请输入有效的 HTTP 或 HTTPS 订阅地址",
                                    "Enter a valid HTTP or HTTPS URL",
                                )
                                .into(),
                            );
                        }
                        return;
                    }
                    Some(trimmed_url.to_owned())
                };
                let interval_patch = {
                    let t_min = interval_minutes.trim();
                    if t_min.is_empty() {
                        Some(None)
                    } else {
                        match t_min.parse::<u32>() {
                            Ok(m) if (1..=43_200).contains(&m) => Some(Some(m)),
                            _ => {
                                if let Some(ModalState::EditProfile { focus, error, .. }) =
                                    &mut self.modal
                                {
                                    *focus = EditProfileField::IntervalMinutes;
                                    *error = Some(
                                        t(
                                            lang,
                                            "更新间隔须为 1 到 43200 之间的整数分钟（或留空）",
                                            "Interval must be 1..43200 minutes (or blank)",
                                        )
                                        .into(),
                                    );
                                }
                                return;
                            }
                        }
                    }
                };
                if clear_age_key && !confirmed {
                    self.ask_form(
                        "保存并删除此配置的 Age 私钥，无法撤销。",
                        "Save changes and permanently remove this profile’s Age key.",
                    );
                    return;
                }
                let age_key = if clear_age_key {
                    AgeKeyPatch::Clear
                } else if !age_key_input.trim().is_empty() {
                    AgeKeyPatch::Set(age_key_input.trim().to_owned())
                } else {
                    AgeKeyPatch::Keep
                };
                let patch = ProfilePatch {
                    name: (original.name != trimmed_name).then(|| trimmed_name.to_owned()),
                    source_url: url_patch.filter(|s| original.source_url.as_ref() != Some(s)),
                    auto_update: (auto_update != original.auto_update).then_some(auto_update),
                    auto_update_interval_minutes: interval_patch
                        .filter(|value| *value != original.auto_update_interval_minutes),
                    age_key,
                };
                self.status = Some(StatusMessage::info(match lang {
                    UiLanguage::ZhCn => format!("正在保存配置 '{trimmed_name}'..."),
                    UiLanguage::EnUs => format!("Saving profile '{trimmed_name}'..."),
                }));
                effects.push(Effect::UpdateProfileMeta { id, patch });
            }
            ModalState::ExportProfile { id, path, .. } => {
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    if let Some(ModalState::ExportProfile { error, .. }) = &mut self.modal {
                        *error =
                            Some(t(lang, "请输入导出文件路径", "Export path is required").into());
                    }
                    return;
                }
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在导出配置 YAML...",
                    "Exporting profile YAML...",
                )));
                effects.push(Effect::ExportProfileYaml {
                    id,
                    path: PathBuf::from(trimmed),
                });
            }
        }
    }

    fn request_inspect_backup(&mut self, effects: &mut Vec<Effect>) {
        let lang = self.language;
        let Some(ModalState::BackupRestore {
            path,
            inspect,
            inspecting,
            error,
            ..
        }) = &mut self.modal
        else {
            return;
        };
        let trimmed = path.trim().to_owned();
        if trimmed.is_empty() {
            *error = Some(t(lang, "请输入归档文件路径", "Archive file path is required").into());
            return;
        }
        *inspect = None;
        *inspecting = true;
        *error = None;
        effects.push(Effect::InspectBackup(PathBuf::from(trimmed)));
    }

    fn execute_command(&mut self, command: CommandId, effects: &mut Vec<Effect>) {
        let lang = self.language;
        match command {
            CommandId::CheckUpdates | CommandId::Upgrade(_) | CommandId::ToggleAutoCheck => {
                self.active_tab = Tab::Tools;
                self.set_tools_subpage(ToolsSubpage::About, effects);
                match command {
                    CommandId::Upgrade(scope) => self.request_upgrade(scope),
                    CommandId::CheckUpdates => effects.extend(self.check_releases(true)),
                    _ => effects.extend(self.reduce(Action::ToggleAutoCheck)),
                }
            }
            CommandId::CopyEnv => effects.extend(self.reduce(Action::CopyEnv)),
            CommandId::General | CommandId::About => {
                self.active_tab = Tab::Tools;
                self.set_tools_subpage(
                    if command == CommandId::General {
                        ToolsSubpage::General
                    } else {
                        ToolsSubpage::About
                    },
                    effects,
                );
            }
            CommandId::GoRequests => self.switch_tab(Tab::Requests, effects),
            CommandId::GoTraffic => self.switch_tab(Tab::Traffic, effects),
            CommandId::GoLogs => {
                self.active_tab = Tab::Tools;
                self.set_tools_subpage(ToolsSubpage::Logs, effects);
            }
            CommandId::GoDns => {
                self.active_tab = Tab::Tools;
                self.set_tools_subpage(ToolsSubpage::Dns, effects);
            }
            CommandId::DnsQueryModal => {
                self.modal = Some(ModalState::DnsQuery {
                    domain: String::new(),
                    record_type: "A".into(),
                    focus: DnsQueryField::Domain,
                    error: None,
                });
            }
            CommandId::ModeRule => self.request_set_mode(TunnelMode::Rule, effects),
            CommandId::ModeGlobal => self.request_set_mode(TunnelMode::Global, effects),
            CommandId::ModeDirect => self.request_set_mode(TunnelMode::Direct, effects),
            CommandId::TunOn => self.request_set_tun(true, effects),
            CommandId::TunOff => self.request_set_tun(false, effects),
            CommandId::TunToggle => {
                let next = !self.general.tun.enable;
                self.request_set_tun(next, effects);
            }
            CommandId::SysProxyOn => self.request_set_system_proxy(true, effects),
            CommandId::SysProxyOff => self.request_set_system_proxy(false, effects),
            CommandId::SysProxyToggle => {
                let next = !self.sysproxy.enabled;
                self.request_set_system_proxy(next, effects);
            }
            CommandId::DelayGroup => self.trigger_group_delay_test(effects),
            CommandId::ProfileReload => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "未配置本地 ProfileStore（只读模式）",
                        "ProfileStore is not configured (read-only mode)",
                    )));
                    return;
                }
                let target = self
                    .profiles
                    .entries
                    .iter()
                    .find(|e| e.active)
                    .or_else(|| self.profiles.selected_entry());
                if let Some(entry) = target {
                    let id = entry.id.clone();
                    let name = entry.name.clone();
                    self.status = Some(StatusMessage::info(match lang {
                        UiLanguage::ZhCn => format!("正在重载配置 '{name}'..."),
                        UiLanguage::EnUs => format!("Reloading profile '{name}'..."),
                    }));
                    effects.push(Effect::ActivateProfile { id, name });
                } else {
                    self.status = Some(StatusMessage::warning(t(
                        lang,
                        "暂无可重载的配置",
                        "No profile available to reload",
                    )));
                }
            }
            CommandId::ProfileNodeSync => self.open_node_sync(None, effects),
            CommandId::ProfileUpdateAll => self.trigger_update_all_profiles(effects),
            CommandId::CacheFlushDns => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在清理 DNS 缓存...",
                    "Flushing DNS cache...",
                )));
                effects.push(Effect::FlushDnsCache);
            }
            CommandId::CacheFlushFakeip => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在清理 Fake-IP 缓存...",
                    "Flushing Fake-IP cache...",
                )));
                effects.push(Effect::FlushFakeipCache);
            }
            CommandId::GeoUpdate => {
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在更新 GeoIP / GeoSite 数据库...",
                    "Updating GeoIP / GeoSite databases...",
                )));
                effects.push(Effect::UpdateGeo);
            }
            CommandId::ConnectionsCloseAll => {
                effects.extend(self.reduce(Action::RequestCloseAllConnections));
            }
            CommandId::LangZh => {
                self.language = UiLanguage::ZhCn;
                self.status = Some(StatusMessage::success("界面语言已切换为简体中文"));
            }
            CommandId::LangEn => {
                self.language = UiLanguage::EnUs;
                self.status = Some(StatusMessage::success("Language switched to English"));
            }
            CommandId::LangToggle => {
                let next = self.language.toggle();
                self.language = next;
                self.status = Some(StatusMessage::success(match next {
                    UiLanguage::ZhCn => "界面语言已切换为简体中文",
                    UiLanguage::EnUs => "Language switched to English",
                }));
            }
            CommandId::ProbeRefresh => {
                if self.probe_exit_ip_enabled {
                    self.overview.exit_ip_probing = true;
                    self.start_service_probe_run();
                }
                self.status = Some(StatusMessage::info(t(
                    lang,
                    "正在刷新出口 IP 与服务延迟探针...",
                    "Refreshing exit IP & service probes...",
                )));
                effects.push(Effect::LoadDashboardProbes);
            }
            CommandId::Quit => {
                self.should_quit = true;
            }
        }
    }
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_rfc3339() -> String {
    let secs = now_unix_secs();
    let date = theme::format_unix_date(secs);
    let time = theme::format_duration_hms(secs % 86_400);
    format!("{date}T{time}Z")
}

fn clamp_index(selected: &mut usize, len: usize) {
    if len == 0 {
        *selected = 0;
    } else if *selected >= len {
        *selected = len - 1;
    }
}

fn shift_index(selected: &mut usize, len: usize, delta: isize) {
    if len == 0 {
        *selected = 0;
        return;
    }
    let next = if delta >= 0 {
        selected.saturating_add(delta as usize).min(len - 1)
    } else {
        selected.saturating_sub(delta.unsigned_abs())
    };
    *selected = next;
}

fn shift_scroll(current: usize, len: usize, delta: isize) -> usize {
    let max_offset = len.saturating_sub(1);
    if delta >= 0 {
        current.saturating_add(delta as usize).min(max_offset)
    } else {
        current.saturating_sub(delta.unsigned_abs())
    }
}

/// 命令面板模糊打分：支持前缀匹配、子串匹配、分词匹配与顺序子序列匹配。
fn fuzzy_score(query: &str, name: &str, desc: &str, keywords: &str) -> Option<i32> {
    let name_l = name.to_lowercase();
    let desc_l = desc.to_lowercase();
    let kw_l = keywords.to_lowercase();

    if name_l == query {
        return Some(1000);
    }
    if name_l.starts_with(query) {
        return Some(800 - (name_l.len() as i32));
    }
    if let Some(pos) = name_l.find(query) {
        return Some(600 - pos as i32);
    }
    if let Some(pos) = kw_l.find(query) {
        return Some(450 - pos as i32);
    }
    if let Some(pos) = desc_l.find(query) {
        return Some(350 - pos as i32);
    }
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.len() > 1 {
        let combined = format!("{name_l} {kw_l} {desc_l}");
        if tokens.iter().all(|tok| combined.contains(tok)) {
            return Some(300);
        }
    }
    if let Some(sub_score) = subsequence_score(query, &name_l) {
        return Some(200 + sub_score);
    }
    if let Some(sub_score) = subsequence_score(query, &kw_l) {
        return Some(100 + sub_score);
    }
    None
}

fn subsequence_score(needle: &str, haystack: &str) -> Option<i32> {
    let mut hay_chars = haystack.chars().enumerate();
    let mut score = 0i32;
    let mut prev_pos: Option<usize> = None;
    for ch in needle.chars() {
        let (pos, _) = hay_chars.find(|&(_, c)| c == ch)?;
        if let Some(prev) = prev_pos {
            if pos == prev + 1 {
                score += 10;
            }
        } else if pos == 0 {
            score += 15;
        }
        prev_pos = Some(pos);
    }
    Some(score - haystack.len() as i32)
}

fn stream_reconnecting_notice(lang: UiLanguage, kind: &str, attempt: u32, reason: &str) -> String {
    match lang {
        UiLanguage::ZhCn => format!("{kind}流重连中 (#{attempt}): {reason}"),
        UiLanguage::EnUs => format!("Reconnecting {kind} (#{attempt}): {reason}"),
    }
}

fn stream_closed_notice(lang: UiLanguage, kind: &str, msg: &str) -> String {
    match lang {
        UiLanguage::ZhCn => format!("{kind}已断开：{msg}"),
        UiLanguage::EnUs => format!("{kind} closed: {msg}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_commands_matches_subsequence_and_prefix() {
        let matches = AppState::filtered_commands("mr");
        assert!(matches.iter().any(|c| c.id == CommandId::ModeRule));

        let matches = AppState::filtered_commands("flush-dns");
        assert_eq!(matches[0].id, CommandId::CacheFlushDns);

        let matches = AppState::filtered_commands("lang en");
        assert_eq!(matches[0].id, CommandId::LangEn);

        let matches = AppState::filtered_commands("logs");
        assert_eq!(matches[0].id, CommandId::GoLogs);
    }

    #[test]
    fn log_buffer_respects_capacity() {
        let mut logs = LogsState::new(3);
        for i in 0..5 {
            logs.push(LogEntry {
                timestamp_rfc3339: None,
                level: LogLevel::Info,
                message: format!("msg-{i}"),
            });
        }
        assert_eq!(logs.buffer.len(), 3);
        assert_eq!(logs.buffer[0].message, "msg-2");
        assert_eq!(logs.buffer[2].message, "msg-4");
    }

    #[test]
    fn traffic_resync_refreshes_current_page_without_erasing_user_feedback() {
        let mut state = AppState::new(
            &TuiConfig::default(),
            true,
            BackendCapabilities::daemon_native(),
        );
        state.active_tab = Tab::Requests;
        state.apply_backend_event(BackendEvent::TrafficStream(StreamEvent::Reconnecting {
            attempt: 1,
            reason: "offline".into(),
        }));
        assert!(!state.connected && state.stream_notice().is_some());
        state.apply_backend_event(BackendEvent::VersionLoaded(Err(BackendError::Timeout {
            timeout_ms: 100,
        })));
        let effects =
            state.apply_backend_event(BackendEvent::TrafficStream(StreamEvent::ResyncRequired));
        assert!(state.connected && state.status.is_none() && state.stream_notice().is_none());
        assert!(matches!(
            effects.as_slice(),
            [Effect::RefreshTab(Tab::Requests)]
        ));
        state.apply_backend_event(BackendEvent::ProfilesLoaded(Err(BackendError::Timeout {
            timeout_ms: 100,
        })));
        let saved = StatusMessage::success("Saved");
        state.status = Some(saved.clone());
        state.apply_backend_event(BackendEvent::ProfilesLoaded(Ok(vec![])));
        assert_eq!(state.status, Some(saved));
        assert!(state.profiles.loaded && state.profiles.load_error.is_none());
    }

    #[test]
    fn mark_connected_clears_initial_connecting_status_and_preserves_other_messages() {
        let zh_cfg = TuiConfig {
            language: UiLanguage::ZhCn,
            ..TuiConfig::default()
        };
        let mut zh_state = AppState::new(&zh_cfg, false, BackendCapabilities::default());
        assert_eq!(
            zh_state.status,
            Some(StatusMessage::info(CONNECTING_STATUS_ZH))
        );
        zh_state.mark_connected();
        assert!(zh_state.connected);
        assert!(zh_state.status.is_none());

        let en_cfg = TuiConfig {
            language: UiLanguage::EnUs,
            ..TuiConfig::default()
        };
        let mut en_state = AppState::new(&en_cfg, false, BackendCapabilities::default());
        assert_eq!(
            en_state.status,
            Some(StatusMessage::info(CONNECTING_STATUS_EN))
        );
        en_state.language = UiLanguage::ZhCn;
        en_state.mark_connected();
        assert!(en_state.connected);
        assert!(en_state.status.is_none());

        let mut custom_state = AppState::new(&zh_cfg, false, BackendCapabilities::default());
        custom_state.status = Some(StatusMessage::info("正在刷新仪表盘..."));
        custom_state.mark_connected();
        assert_eq!(
            custom_state.status,
            Some(StatusMessage::info("正在刷新仪表盘..."))
        );
    }
}
