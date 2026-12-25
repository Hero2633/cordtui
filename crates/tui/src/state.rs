//! TEA 状态机（`AppState`）与纯归约函数（`reduce` / `apply_backend_event`）。
//! 本模块不做任何网络或终端 I/O，所有异步操作均以 `Vec<Effect>` 返回。

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use cordtui_domain::{
    BackendCapabilities, ConfigReloadSource, ConnectionItem, ConnectionSnapshot,
    ConnectionSortField, CoreVersion, GeneralConfig, GeneralPatch, LogEntry, LogLevel,
    MemorySample, ProfileEntry, ProviderCatalog, ProviderItem, ProxyCatalog, ProxyMemberView,
    ProxySortOrder, RuleItem, StreamEvent, TrafficSample, TunPatch, TunnelMode,
};

use crate::TuiConfig;
use crate::action::{
    Action, BackendEvent, COMMAND_SPECS, CommandId, CommandSpec, ConfirmAction, Effect,
    ImportField, ModalState, SettingsSection, Tab,
};
use crate::hit_map::ScrollRegion;

/// Overview 速率 Sparkline 历史采样窗口长度。
pub const SPARKLINE_HISTORY_CAPACITY: usize = 60;
/// 常规设置列表条目数量。
pub const GENERAL_SETTING_COUNT: usize = 7;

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
    pub current_traffic: TrafficSample,
    pub current_memory: MemorySample,
    pub up_history: VecDeque<u64>,
    pub down_history: VecDeque<u64>,
    pub session_upload_total: u64,
    pub session_download_total: u64,
}

impl OverviewState {
    pub fn push_traffic(&mut self, sample: TrafficSample) {
        self.current_traffic = sample;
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
    #[default]
    Groups,
    Nodes,
}

#[derive(Debug, Clone, Default)]
pub struct ProxiesState {
    pub catalog: ProxyCatalog,
    pub focus: ProxyPaneFocus,
    pub selected_group: usize,
    pub group_scroll: usize,
    pub selected_node: usize,
    pub node_scroll: usize,
    pub sort: ProxySortOrder,
    pub search_query: String,
    pub searching: bool,
    pub testing_proxies: HashSet<String>,
    pub testing_group: Option<String>,
}

impl ProxiesState {
    pub fn current_group_name(&self) -> Option<&str> {
        self.catalog
            .groups
            .get(self.selected_group)
            .map(|g| g.name.as_str())
    }

    pub fn current_members(&self) -> Vec<ProxyMemberView> {
        let Some(name) = self.current_group_name() else {
            return Vec::new();
        };
        self.catalog
            .members_for_group(name, &self.search_query, self.sort)
    }

    pub fn clamp_selection(&mut self) {
        clamp_index(&mut self.selected_group, self.catalog.groups.len());
        let members_len = self.current_members().len();
        clamp_index(&mut self.selected_node, members_len);
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProfilesState {
    pub store_available: bool,
    pub entries: Vec<ProfileEntry>,
    pub selected: usize,
    pub scroll: usize,
    pub search_query: String,
    pub searching: bool,
}

impl ProfilesState {
    pub fn filtered_entries(&self) -> Vec<&ProfileEntry> {
        let query = self.search_query.trim().to_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry
                        .source_url
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&query)
            })
            .collect()
    }

    pub fn selected_entry(&self) -> Option<&ProfileEntry> {
        self.filtered_entries().get(self.selected).copied()
    }

    pub fn clamp_selection(&mut self) {
        let len = self.filtered_entries().len();
        clamp_index(&mut self.selected, len);
    }
}

#[derive(Debug, Clone, Default)]
pub struct ConnectionsState {
    pub snapshot: ConnectionSnapshot,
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

    pub fn apply_snapshot(&mut self, next: ConnectionSnapshot, now: Instant) {
        if self.paused {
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
        self.snapshot = next;
        self.clamp_selection();
    }

    pub fn visible_rows(&self) -> Vec<&ConnectionItem> {
        self.snapshot.filtered_sorted_with_rates(
            &self.search_query,
            self.sort,
            self.descending,
            &self.rates,
        )
    }

    pub fn selected_connection(&self) -> Option<&ConnectionItem> {
        self.visible_rows().get(self.selected).copied()
    }

    pub fn clamp_selection(&mut self) {
        let len = self.visible_rows().len();
        clamp_index(&mut self.selected, len);
    }
}

#[derive(Debug, Clone)]
pub struct LogsState {
    pub buffer: VecDeque<LogEntry>,
    pub capacity: usize,
    pub min_level: LogLevel,
    pub paused: bool,
    pub search_query: String,
    pub searching: bool,
    pub scroll: usize,
    pub follow_tail: bool,
}

impl LogsState {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            buffer: VecDeque::with_capacity(cap.min(4096)),
            capacity: cap,
            min_level: LogLevel::Info,
            paused: false,
            search_query: String::new(),
            searching: false,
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

    pub fn filtered_entries(&self) -> Vec<&LogEntry> {
        self.buffer
            .iter()
            .filter(|entry| entry.matches(self.min_level, &self.search_query))
            .collect()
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

#[derive(Debug, Clone, Default)]
pub struct SettingsState {
    pub section: SettingsSection,
    pub general_selected: usize,
    pub rules: Vec<RuleItem>,
    pub rule_selected: usize,
    pub rule_scroll: usize,
    pub rule_search: String,
    pub rule_searching: bool,
    pub providers: ProviderCatalog,
    pub provider_selected: usize,
    pub provider_scroll: usize,
}

impl SettingsState {
    pub fn filtered_rules(&self) -> Vec<&RuleItem> {
        self.rules
            .iter()
            .filter(|rule| rule.matches(&self.rule_search))
            .collect()
    }

    pub fn provider_rows(&self) -> Vec<ProviderRow<'_>> {
        let mut rows =
            Vec::with_capacity(self.providers.proxies.len() + self.providers.rules.len());
        for item in &self.providers.proxies {
            rows.push(ProviderRow {
                kind: ProviderKind::Proxy,
                item,
            });
        }
        for item in &self.providers.rules {
            rows.push(ProviderRow {
                kind: ProviderKind::Rule,
                item,
            });
        }
        rows
    }

    pub fn clamp_selection(&mut self) {
        clamp_index(&mut self.general_selected, GENERAL_SETTING_COUNT);
        let rules_len = self.filtered_rules().len();
        clamp_index(&mut self.rule_selected, rules_len);
        let providers_len = self.providers.proxies.len() + self.providers.rules.len();
        clamp_index(&mut self.provider_selected, providers_len);
    }
}

/// TUI 顶层统一状态树。
#[derive(Debug, Clone)]
pub struct AppState {
    pub active_tab: Tab,
    pub should_quit: bool,
    pub connected: bool,
    pub stream_notice: Option<String>,
    pub core_version: CoreVersion,
    pub general: GeneralConfig,
    pub capabilities: BackendCapabilities,
    pub modal: Option<ModalState>,
    pub status: Option<StatusMessage>,
    pub terminal_size: (u16, u16),
    pub overview: OverviewState,
    pub proxies: ProxiesState,
    pub profiles: ProfilesState,
    pub connections: ConnectionsState,
    pub logs: LogsState,
    pub settings: SettingsState,
}

impl AppState {
    pub fn new(
        config: &TuiConfig,
        has_profile_store: bool,
        capabilities: BackendCapabilities,
    ) -> Self {
        Self {
            active_tab: Tab::Overview,
            should_quit: false,
            connected: false,
            stream_notice: None,
            core_version: CoreVersion::default(),
            general: GeneralConfig::default(),
            capabilities,
            modal: None,
            status: Some(StatusMessage::info("Connecting to core...")),
            terminal_size: (120, 36),
            overview: OverviewState::default(),
            proxies: ProxiesState::default(),
            profiles: ProfilesState {
                store_available: has_profile_store,
                ..ProfilesState::default()
            },
            connections: ConnectionsState::new(),
            logs: LogsState::new(config.log_buffer_capacity),
            settings: SettingsState::default(),
        }
    }

    /// 判断当前是否处于文本编辑态（搜索输入或文本弹窗），用于屏蔽单键快捷操作。
    pub fn is_text_input_active(&self) -> bool {
        if let Some(modal) = &self.modal {
            return matches!(
                modal,
                ModalState::CommandPalette { .. }
                    | ModalState::ImportProfile { .. }
                    | ModalState::EditPort { .. }
            );
        }
        self.is_searching()
    }

    /// 判断当前页面是否开启了行内搜索模式。
    pub fn is_searching(&self) -> bool {
        match self.active_tab {
            Tab::Proxies => self.proxies.searching,
            Tab::Profiles => self.profiles.searching,
            Tab::Connections => self.connections.searching,
            Tab::Logs => self.logs.searching,
            Tab::Settings => self.settings.rule_searching,
            Tab::Overview => false,
        }
    }

    fn active_search_mut(&mut self) -> Option<&mut String> {
        match self.active_tab {
            Tab::Proxies if self.proxies.searching => Some(&mut self.proxies.search_query),
            Tab::Profiles if self.profiles.searching => Some(&mut self.profiles.search_query),
            Tab::Connections if self.connections.searching => {
                Some(&mut self.connections.search_query)
            }
            Tab::Logs if self.logs.searching => Some(&mut self.logs.search_query),
            Tab::Settings if self.settings.rule_searching => Some(&mut self.settings.rule_search),
            _ => None,
        }
    }

    /// 根据命令面板查询字符串模糊筛选并按相关性排序。
    pub fn filtered_commands(query: &str) -> Vec<&'static CommandSpec> {
        let trimmed = query.trim().to_ascii_lowercase();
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
        let mut effects = Vec::new();
        match action {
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
            Action::DismissOverlay => {
                if self.modal.is_some() {
                    self.modal = None;
                } else if self.exit_search_mode() {
                    // 退出搜索保留当前过滤结果；再次 Esc 可清除过滤或状态提示。
                } else if self.clear_active_search_query() {
                    self.status = Some(StatusMessage::info("Search filter cleared"));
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
            Action::RefreshCurrentView => {
                self.status = Some(StatusMessage::info(format!(
                    "Refreshing {}...",
                    self.active_tab.label()
                )));
                effects.push(Effect::RefreshTab(self.active_tab));
            }
            Action::EnterSearch => {
                self.enter_search_mode();
            }
            Action::InputChar(ch) => {
                self.handle_input_char(ch);
            }
            Action::InputBackspace => {
                self.handle_input_backspace();
            }
            Action::InputClear => {
                self.handle_input_clear();
            }
            Action::ModalSwitchField => {
                if let Some(modal) = &mut self.modal {
                    match modal {
                        ModalState::ImportProfile { focus, .. } => {
                            *focus = match *focus {
                                ImportField::Name => ImportField::Source,
                                ImportField::Source => ImportField::Name,
                            };
                        }
                        ModalState::Confirm { focus_confirm, .. } => {
                            *focus_confirm = !*focus_confirm;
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
            Action::ModalSelectCommand(index) => {
                if let Some(ModalState::CommandPalette { query, selected }) = &mut self.modal {
                    let count = Self::filtered_commands(query).len();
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
            Action::FocusLeft => self.handle_focus_horizontal(true),
            Action::FocusRight => self.handle_focus_horizontal(false),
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
                    self.proxies.focus = ProxyPaneFocus::Groups;
                    if self.proxies.selected_group != index {
                        self.proxies.selected_group = index;
                        self.proxies.selected_node = 0;
                        self.proxies.node_scroll = 0;
                    }
                }
            }
            Action::SelectProxyNode { index, activate } => {
                let len = self.proxies.current_members().len();
                if index < len {
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                    self.proxies.selected_node = index;
                    if activate {
                        self.activate_selected_proxy(&mut effects);
                    }
                }
            }
            Action::SelectProfile { index, activate } => {
                let len = self.profiles.filtered_entries().len();
                if index < len {
                    self.profiles.selected = index;
                    if activate {
                        self.activate_selected_profile(&mut effects);
                    }
                }
            }
            Action::SelectConnection { index } => {
                let len = self.connections.visible_rows().len();
                if index < len {
                    self.connections.selected = index;
                }
            }
            Action::SelectSettingsSection(section) => {
                self.settings.section = section;
                self.settings.rule_searching = false;
            }
            Action::SelectSettingsGeneral { index, activate } => {
                if index < GENERAL_SETTING_COUNT {
                    self.settings.section = SettingsSection::General;
                    self.settings.general_selected = index;
                    if activate {
                        self.toggle_selected_general_setting(&mut effects);
                    }
                }
            }
            Action::SelectSettingsRule { index, activate } => {
                let len = self.settings.filtered_rules().len();
                if index < len {
                    self.settings.section = SettingsSection::Rules;
                    self.settings.rule_selected = index;
                    if activate {
                        self.toggle_selected_rule(&mut effects);
                    }
                }
            }
            Action::SelectSettingsProvider { index } => {
                let len = self.settings.provider_rows().len();
                if index < len {
                    self.settings.section = SettingsSection::Providers;
                    self.settings.provider_selected = index;
                }
            }
            Action::Scroll { region, delta } => {
                self.apply_scroll(region, delta);
            }
            Action::TestSelectedProxyDelay => {
                if let Some(member) = self
                    .proxies
                    .current_members()
                    .get(self.proxies.selected_node)
                {
                    let proxy = member.name.clone();
                    self.proxies.testing_proxies.insert(proxy.clone());
                    self.status =
                        Some(StatusMessage::info(format!("Testing delay for {proxy}...")));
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
                        self.status =
                            Some(StatusMessage::info(format!("Unfixing proxy in {name}...")));
                        effects.push(Effect::UnfixProxy { group: name });
                    } else {
                        self.status = Some(StatusMessage::warning(format!(
                            "Group '{}' ({}) does not support unfix",
                            group.name, group.group_type
                        )));
                    }
                }
            }
            Action::CycleProxySort => {
                self.proxies.sort = self.proxies.sort.next();
                self.proxies.clamp_selection();
                self.status = Some(StatusMessage::info(format!(
                    "Proxy sort: {:?}",
                    self.proxies.sort
                )));
            }
            Action::OpenImportProfileModal => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(
                        "ProfileStore is not configured (read-only mode)",
                    ));
                } else {
                    self.modal = Some(ModalState::ImportProfile {
                        name: String::new(),
                        source: String::new(),
                        focus: ImportField::Name,
                        error: None,
                    });
                }
            }
            Action::UpdateSelectedProfile => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(
                        "ProfileStore is not configured (read-only mode)",
                    ));
                } else if let Some(entry) = self.profiles.selected_entry() {
                    let id = entry.id.clone();
                    let name = entry.name.clone();
                    self.status = Some(StatusMessage::info(format!("Updating profile {name}...")));
                    effects.push(Effect::UpdateProfile { id });
                }
            }
            Action::UpdateAllProfiles => {
                self.trigger_update_all_profiles(&mut effects);
            }
            Action::ValidateSelectedProfile => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(
                        "ProfileStore is not configured (read-only mode)",
                    ));
                } else if let Some(entry) = self.profiles.selected_entry() {
                    let id = entry.id.clone();
                    let name = entry.name.clone();
                    self.status =
                        Some(StatusMessage::info(format!("Validating profile {name}...")));
                    effects.push(Effect::ValidateProfile { id, name });
                }
            }
            Action::RequestDeleteSelectedProfile => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(
                        "ProfileStore is not configured (read-only mode)",
                    ));
                } else if let Some(entry) = self.profiles.selected_entry() {
                    self.modal = Some(ModalState::Confirm {
                        title: "Delete Profile".into(),
                        message: format!("Delete profile '{}' ({})?", entry.name, entry.id),
                        action: ConfirmAction::DeleteProfile {
                            id: entry.id.clone(),
                            name: entry.name.clone(),
                        },
                        focus_confirm: false,
                    });
                }
            }
            Action::CloseSelectedConnection => {
                if let Some(conn) = self.connections.selected_connection() {
                    let id = conn.id.clone();
                    self.status = Some(StatusMessage::info(format!("Closing connection {id}...")));
                    effects.push(Effect::CloseConnection { id });
                }
            }
            Action::RequestCloseAllConnections => {
                let count = self.connections.snapshot.connections.len();
                self.modal = Some(ModalState::Confirm {
                    title: "Close All Connections".into(),
                    message: format!("Close all {count} active connections?"),
                    action: ConfirmAction::CloseAllConnections,
                    focus_confirm: false,
                });
            }
            Action::CycleConnectionSort => {
                self.connections.sort = self.connections.sort.next();
                self.connections.clamp_selection();
                self.status = Some(StatusMessage::info(format!(
                    "Connections sort: {:?}",
                    self.connections.sort
                )));
            }
            Action::ToggleConnectionsPause => {
                self.connections.paused = !self.connections.paused;
                self.status = Some(StatusMessage::info(if self.connections.paused {
                    "Connections stream paused"
                } else {
                    "Connections stream resumed"
                }));
            }
            Action::ToggleLogsPause => {
                self.logs.paused = !self.logs.paused;
                if !self.logs.paused {
                    self.logs.follow_tail = true;
                }
                self.status = Some(StatusMessage::info(if self.logs.paused {
                    "Log scrolling paused"
                } else {
                    "Log scrolling resumed"
                }));
            }
            Action::CycleLogMinLevel => {
                self.logs.min_level = self.logs.min_level.next_filter();
                self.status = Some(StatusMessage::info(format!(
                    "Log min level: {}",
                    self.logs.min_level
                )));
                if self.active_tab == Tab::Logs {
                    effects.push(Effect::SyncStreams {
                        tab: Tab::Logs,
                        log_level: self.logs.min_level,
                    });
                }
            }
            Action::ClearLogs => {
                self.logs.buffer.clear();
                self.logs.scroll = 0;
                self.logs.follow_tail = true;
                self.status = Some(StatusMessage::info("Log buffer cleared"));
            }
            Action::ToggleCurrentSettingOrRule => match self.settings.section {
                SettingsSection::General => self.toggle_selected_general_setting(&mut effects),
                SettingsSection::Rules => self.toggle_selected_rule(&mut effects),
                SettingsSection::Providers => self.update_selected_provider(&mut effects),
            },
            Action::UpdateSelectedProvider => {
                self.update_selected_provider(&mut effects);
            }
            Action::HealthcheckSelectedProvider => {
                self.healthcheck_selected_provider(&mut effects);
            }
            Action::FlushAllCaches => {
                self.status = Some(StatusMessage::info("Flushing DNS & Fake-IP caches..."));
                effects.push(Effect::FlushAllCaches);
            }
            Action::FlushDnsCache => {
                self.status = Some(StatusMessage::info("Flushing DNS cache..."));
                effects.push(Effect::FlushDnsCache);
            }
            Action::FlushFakeipCache => {
                self.status = Some(StatusMessage::info("Flushing Fake-IP cache..."));
                effects.push(Effect::FlushFakeipCache);
            }
            Action::UpdateGeo => {
                self.status = Some(StatusMessage::info("Updating GeoIP / GeoSite databases..."));
                effects.push(Effect::UpdateGeo);
            }
        }
        effects
    }

    /// 消费后台任务与 WebSocket 流事件，更新状态并按需触发后续副作用。
    pub fn apply_backend_event(&mut self, event: BackendEvent) -> Vec<Effect> {
        let mut effects = Vec::new();
        match event {
            BackendEvent::VersionLoaded(Ok(version)) => {
                self.core_version = version;
                self.connected = true;
            }
            BackendEvent::VersionLoaded(Err(err)) => {
                self.connected = false;
                self.status = Some(StatusMessage::error(format!("Core error: {err}")));
            }
            BackendEvent::GeneralLoaded(Ok(general)) => {
                self.general = general;
                self.connected = true;
            }
            BackendEvent::GeneralLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(format!(
                    "Failed to load general config: {err}"
                )));
            }
            BackendEvent::GeneralPatched { patch, result } => match result {
                Ok(()) => {
                    self.general.apply_patch(&patch);
                    self.connected = true;
                    self.status = Some(StatusMessage::success("Configuration updated"));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!("Update failed: {err}")));
                }
            },
            BackendEvent::ProxiesLoaded(Ok(catalog)) => {
                self.proxies.catalog = catalog;
                self.proxies.clamp_selection();
                self.connected = true;
            }
            BackendEvent::ProxiesLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(format!(
                    "Failed to load proxies: {err}"
                )));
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
                    self.status = Some(StatusMessage::success(format!(
                        "Switched {group} -> {proxy}"
                    )));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!(
                        "Failed to switch {group} -> {proxy}: {err}"
                    )));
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
                    self.status = Some(StatusMessage::success(format!("Unfixed {group}")));
                    effects.push(Effect::RefreshTab(Tab::Proxies));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!(
                        "Failed to unfix {group}: {err}"
                    )));
                }
            },
            BackendEvent::ProxyDelayUpdated { proxy, result } => {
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
                            self.status = Some(StatusMessage::success(format!("{proxy}: {ms}ms")));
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
                self.status = Some(StatusMessage::success(format!(
                    "Group '{group}' delay test done: {succeeded}/{tested} alive"
                )));
            }
            BackendEvent::ProfilesLoaded(Ok(entries)) => {
                self.profiles.entries = entries;
                self.profiles.clamp_selection();
            }
            BackendEvent::ProfilesLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(format!(
                    "Failed to load profiles: {err}"
                )));
            }
            BackendEvent::ProfileImported(Ok(entry)) => {
                let name = entry.name.clone();
                self.profiles.entries.push(entry);
                self.profiles.clamp_selection();
                self.status = Some(StatusMessage::success(format!("Imported profile '{name}'")));
            }
            BackendEvent::ProfileImported(Err(err)) => {
                self.status = Some(StatusMessage::error(format!("Import failed: {err}")));
            }
            BackendEvent::ProfileUpdated(Ok(entry)) => {
                let name = entry.name.clone();
                if let Some(existing) = self
                    .profiles
                    .entries
                    .iter_mut()
                    .find(|item| item.id == entry.id)
                {
                    *existing = entry;
                } else {
                    self.profiles.entries.push(entry);
                }
                self.status = Some(StatusMessage::success(format!("Updated profile '{name}'")));
            }
            BackendEvent::ProfileUpdated(Err(err)) => {
                self.status = Some(StatusMessage::error(format!("Update failed: {err}")));
            }
            BackendEvent::AllProfilesUpdated {
                updated,
                failed,
                last_error,
                profiles,
            } => {
                if let Some(entries) = profiles {
                    self.profiles.entries = entries;
                    self.profiles.clamp_selection();
                }
                if failed == 0 {
                    self.status = Some(StatusMessage::success(format!(
                        "Updated {updated} remote profile(s)"
                    )));
                } else {
                    let detail = last_error.unwrap_or_else(|| "unknown error".into());
                    self.status = Some(StatusMessage::warning(format!(
                        "Updated {updated}, failed {failed} ({detail})"
                    )));
                }
            }
            BackendEvent::ProfileDeleted { id, result } => match result {
                Ok(()) => {
                    self.profiles.entries.retain(|entry| entry.id != id);
                    self.profiles.clamp_selection();
                    self.status = Some(StatusMessage::success(format!("Deleted profile {id}")));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!("Delete failed: {err}")));
                }
            },
            BackendEvent::ProfileValidated { name, result } => match result {
                Ok(report) => {
                    if report.has_warnings() {
                        self.modal = Some(ModalState::ValidationWarnings {
                            profile_name: name.clone(),
                            warnings: report.warnings,
                            scroll: 0,
                            reloaded: false,
                            ephemeral_payload: false,
                        });
                        self.status = Some(StatusMessage::warning(format!(
                            "Validation finished with warnings for '{name}'"
                        )));
                    } else {
                        self.status = Some(StatusMessage::success(format!(
                            "Profile '{name}' passed validation with 0 warnings"
                        )));
                    }
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!(
                        "Validation failed for '{name}': {err}"
                    )));
                }
            },
            BackendEvent::ProfileActivated { name, result } => match result {
                Ok((source, report, entries)) => {
                    self.profiles.entries = entries;
                    self.profiles.clamp_selection();
                    let warning_count = report.warning_count();
                    let ephemeral = matches!(source, ConfigReloadSource::Payload(_));
                    if report.has_warnings() {
                        self.modal = Some(ModalState::ValidationWarnings {
                            profile_name: name.clone(),
                            warnings: report.warnings,
                            scroll: 0,
                            reloaded: true,
                            ephemeral_payload: ephemeral,
                        });
                    }
                    self.status = Some(if ephemeral {
                        StatusMessage::warning(format!(
                            "Reloaded '{name}' via temporary payload (not persisted across restart/SIGHUP)"
                        ))
                    } else if warning_count > 0 {
                        StatusMessage::warning(format!(
                            "Activated '{name}' with {warning_count} warning(s)"
                        ))
                    } else {
                        StatusMessage::success(format!("Activated profile '{name}'"))
                    });
                    effects.push(Effect::RefreshTab(Tab::Overview));
                    effects.push(Effect::RefreshTab(Tab::Proxies));
                    effects.push(Effect::RefreshTab(Tab::Settings));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!(
                        "Activate '{name}' failed: {err}"
                    )));
                }
            },
            BackendEvent::ConnectionsSnapshotLoaded(Ok(snapshot)) => {
                self.connections.apply_snapshot(snapshot, Instant::now());
            }
            BackendEvent::ConnectionsSnapshotLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(format!(
                    "Failed to load connections: {err}"
                )));
            }
            BackendEvent::ConnectionClosed { id, result } => match result {
                Ok(()) => {
                    self.connections.snapshot.connections.retain(|c| c.id != id);
                    self.connections.clamp_selection();
                    self.status = Some(StatusMessage::success(format!("Closed connection {id}")));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!(
                        "Close connection failed: {err}"
                    )));
                }
            },
            BackendEvent::AllConnectionsClosed(result) => match result {
                Ok(()) => {
                    self.connections.snapshot.connections.clear();
                    self.connections.clamp_selection();
                    self.status = Some(StatusMessage::success("Closed all active connections"));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!(
                        "Close all connections failed: {err}"
                    )));
                }
            },
            BackendEvent::RulesLoaded(Ok(rules)) => {
                self.settings.rules = rules;
                self.settings.clamp_selection();
            }
            BackendEvent::RulesLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(format!("Failed to load rules: {err}")));
            }
            BackendEvent::RulesDisabledUpdated { toggles, result } => match result {
                Ok(()) => {
                    for rule in &mut self.settings.rules {
                        if let Some(&disabled) = toggles.get(&rule.index) {
                            rule.disabled = disabled;
                        }
                    }
                    self.status = Some(StatusMessage::success("Rule state updated"));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!("Rule toggle failed: {err}")));
                }
            },
            BackendEvent::ProvidersLoaded(Ok(providers)) => {
                self.settings.providers = providers;
                self.settings.clamp_selection();
            }
            BackendEvent::ProvidersLoaded(Err(err)) => {
                self.status = Some(StatusMessage::error(format!(
                    "Failed to load providers: {err}"
                )));
            }
            BackendEvent::ProviderActionFinished { label, result } => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(format!("{label} completed")));
                    effects.push(Effect::RefreshTab(Tab::Settings));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!("{label} failed: {err}")));
                }
            },
            BackendEvent::CacheFlushed { kind, result } => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success(format!("Flushed {kind} cache")));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!("Flush {kind} failed: {err}")));
                }
            },
            BackendEvent::GeoUpdated(result) => match result {
                Ok(()) => {
                    self.status = Some(StatusMessage::success("Geo databases updated"));
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!("Geo update failed: {err}")));
                }
            },
            BackendEvent::TrafficStream(stream_event) => match stream_event {
                StreamEvent::Data(sample) => {
                    self.connected = true;
                    self.stream_notice = None;
                    self.overview.push_traffic(sample);
                }
                StreamEvent::Reconnecting { attempt, reason } => {
                    self.stream_notice =
                        Some(format!("Reconnecting traffic (#{attempt}): {reason}"));
                }
                StreamEvent::ResyncRequired => {
                    effects.push(Effect::RefreshTab(Tab::Overview));
                }
                StreamEvent::Closed { error } => {
                    if let Some(msg) = error {
                        self.stream_notice = Some(format!("Traffic stream closed: {msg}"));
                    }
                }
            },
            BackendEvent::MemoryStream(stream_event) => match stream_event {
                StreamEvent::Data(sample) => {
                    self.connected = true;
                    self.overview.current_memory = sample;
                }
                StreamEvent::Reconnecting { attempt, reason } => {
                    self.stream_notice =
                        Some(format!("Reconnecting memory (#{attempt}): {reason}"));
                }
                StreamEvent::ResyncRequired => {}
                StreamEvent::Closed { error } => {
                    if let Some(msg) = error {
                        self.stream_notice = Some(format!("Memory stream closed: {msg}"));
                    }
                }
            },
            BackendEvent::ConnectionsStream(stream_event) => match stream_event {
                StreamEvent::Data(snapshot) => {
                    self.connected = true;
                    self.stream_notice = None;
                    self.connections.apply_snapshot(snapshot, Instant::now());
                }
                StreamEvent::Reconnecting { attempt, reason } => {
                    self.stream_notice =
                        Some(format!("Reconnecting connections (#{attempt}): {reason}"));
                }
                StreamEvent::ResyncRequired => {
                    effects.push(Effect::RefreshTab(Tab::Connections));
                }
                StreamEvent::Closed { error } => {
                    if let Some(msg) = error {
                        self.stream_notice = Some(format!("Connections stream closed: {msg}"));
                    }
                }
            },
            BackendEvent::LogStream(stream_event) => match stream_event {
                StreamEvent::Data(entry) => {
                    self.connected = true;
                    self.stream_notice = None;
                    self.logs.push(entry);
                }
                StreamEvent::Reconnecting { attempt, reason } => {
                    self.stream_notice = Some(format!("Reconnecting logs (#{attempt}): {reason}"));
                }
                StreamEvent::ResyncRequired => {}
                StreamEvent::Closed { error } => {
                    if let Some(msg) = error {
                        self.stream_notice = Some(format!("Log stream closed: {msg}"));
                    }
                }
            },
        }
        effects
    }

    fn switch_tab(&mut self, target: Tab, effects: &mut Vec<Effect>) {
        if self.active_tab == target {
            return;
        }
        self.exit_search_mode();
        self.active_tab = target;
        // 切页始终同步按需流（离开 Connections/Logs 时立即撤销订阅，进入时开启）。
        effects.push(Effect::SyncStreams {
            tab: target,
            log_level: self.logs.min_level,
        });
        effects.push(Effect::RefreshTab(target));
    }

    fn request_set_mode(&mut self, mode: TunnelMode, effects: &mut Vec<Effect>) {
        let patch = GeneralPatch {
            mode: Some(mode),
            ..GeneralPatch::default()
        };
        self.status = Some(StatusMessage::info(format!("Switching mode to {mode}...")));
        effects.push(Effect::PatchGeneral(patch));
    }

    fn request_set_tun(&mut self, enabled: bool, effects: &mut Vec<Effect>) {
        if !self.capabilities.supports_tun_toggle {
            self.status = Some(StatusMessage::warning(
                "Active backend does not support TUN toggle",
            ));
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
            "Enabling TUN..."
        } else {
            "Disabling TUN..."
        }));
        effects.push(Effect::PatchGeneral(patch));
    }

    fn enter_search_mode(&mut self) {
        match self.active_tab {
            Tab::Proxies => self.proxies.searching = true,
            Tab::Profiles => self.profiles.searching = true,
            Tab::Connections => self.connections.searching = true,
            Tab::Logs => self.logs.searching = true,
            Tab::Settings => {
                self.settings.section = SettingsSection::Rules;
                self.settings.rule_searching = true;
            }
            Tab::Overview => {}
        }
    }

    fn exit_search_mode(&mut self) -> bool {
        match self.active_tab {
            Tab::Proxies => std::mem::take(&mut self.proxies.searching),
            Tab::Profiles => std::mem::take(&mut self.profiles.searching),
            Tab::Connections => std::mem::take(&mut self.connections.searching),
            Tab::Logs => std::mem::take(&mut self.logs.searching),
            Tab::Settings => std::mem::take(&mut self.settings.rule_searching),
            Tab::Overview => false,
        }
    }

    fn clear_active_search_query(&mut self) -> bool {
        let query = match self.active_tab {
            Tab::Proxies => &mut self.proxies.search_query,
            Tab::Profiles => &mut self.profiles.search_query,
            Tab::Connections => &mut self.connections.search_query,
            Tab::Logs => &mut self.logs.search_query,
            Tab::Settings => &mut self.settings.rule_search,
            Tab::Overview => return false,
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
                    *selected = 0;
                }
                ModalState::ImportProfile {
                    name,
                    source,
                    focus,
                    error,
                } => {
                    *error = None;
                    match focus {
                        ImportField::Name => name.push(ch),
                        ImportField::Source => source.push(ch),
                    }
                }
                ModalState::EditPort { value, error } if ch.is_ascii_digit() && value.len() < 5 => {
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
                    *selected = 0;
                }
                ModalState::ImportProfile {
                    name,
                    source,
                    focus,
                    error,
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
                ModalState::EditPort { value, error } => {
                    value.pop();
                    *error = None;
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
                    *selected = 0;
                }
                ModalState::ImportProfile {
                    name,
                    source,
                    focus,
                    error,
                } => {
                    *error = None;
                    match focus {
                        ImportField::Name => name.clear(),
                        ImportField::Source => source.clear(),
                    }
                }
                ModalState::EditPort { value, error } => {
                    value.clear();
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
            Tab::Connections => self.connections.clamp_selection(),
            Tab::Settings => self.settings.clamp_selection(),
            Tab::Overview | Tab::Logs => {}
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::CommandPalette { query, selected } => {
                    let count = Self::filtered_commands(query).len();
                    shift_index(selected, count, delta);
                }
                ModalState::Help { scroll } => {
                    *scroll = shift_scroll(*scroll, 64, delta);
                }
                ModalState::ValidationWarnings {
                    warnings, scroll, ..
                } => {
                    *scroll = shift_scroll(*scroll, warnings.len(), delta);
                }
                ModalState::ImportProfile { focus, .. } => {
                    *focus = match *focus {
                        ImportField::Name => ImportField::Source,
                        ImportField::Source => ImportField::Name,
                    };
                }
                ModalState::Confirm { focus_confirm, .. } => {
                    *focus_confirm = !*focus_confirm;
                }
                ModalState::EditPort { .. } => {}
            }
            return;
        }

        match self.active_tab {
            Tab::Overview => {}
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
                    let len = self.proxies.current_members().len();
                    shift_index(&mut self.proxies.selected_node, len, delta);
                }
            },
            Tab::Profiles => {
                let len = self.profiles.filtered_entries().len();
                shift_index(&mut self.profiles.selected, len, delta);
            }
            Tab::Connections => {
                let len = self.connections.visible_rows().len();
                shift_index(&mut self.connections.selected, len, delta);
            }
            Tab::Logs => {
                let len = self.logs.filtered_entries().len();
                if delta < 0 {
                    self.logs.follow_tail = false;
                }
                self.logs.scroll = shift_scroll(self.logs.scroll, len, delta);
                if len > 0 && self.logs.scroll + 1 >= len {
                    self.logs.follow_tail = true;
                }
            }
            Tab::Settings => match self.settings.section {
                SettingsSection::General => {
                    shift_index(
                        &mut self.settings.general_selected,
                        GENERAL_SETTING_COUNT,
                        delta,
                    );
                }
                SettingsSection::Rules => {
                    let len = self.settings.filtered_rules().len();
                    shift_index(&mut self.settings.rule_selected, len, delta);
                }
                SettingsSection::Providers => {
                    let len = self.settings.provider_rows().len();
                    shift_index(&mut self.settings.provider_selected, len, delta);
                }
            },
        }
    }

    fn jump_cursor(&mut self, top: bool) {
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::CommandPalette { query, selected } => {
                    let count = Self::filtered_commands(query).len();
                    *selected = if top || count == 0 { 0 } else { count - 1 };
                }
                ModalState::Help { scroll } => {
                    *scroll = if top { 0 } else { 64 };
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
                _ => {}
            }
            return;
        }
        match self.active_tab {
            Tab::Overview => {}
            Tab::Proxies => match self.proxies.focus {
                ProxyPaneFocus::Groups => {
                    let len = self.proxies.catalog.groups.len();
                    self.proxies.selected_group = if top || len == 0 { 0 } else { len - 1 };
                    self.proxies.selected_node = 0;
                    self.proxies.node_scroll = 0;
                }
                ProxyPaneFocus::Nodes => {
                    let len = self.proxies.current_members().len();
                    self.proxies.selected_node = if top || len == 0 { 0 } else { len - 1 };
                }
            },
            Tab::Profiles => {
                let len = self.profiles.filtered_entries().len();
                self.profiles.selected = if top || len == 0 { 0 } else { len - 1 };
            }
            Tab::Connections => {
                let len = self.connections.visible_rows().len();
                self.connections.selected = if top || len == 0 { 0 } else { len - 1 };
            }
            Tab::Logs => {
                let len = self.logs.filtered_entries().len();
                if top {
                    self.logs.follow_tail = false;
                    self.logs.scroll = 0;
                } else {
                    self.logs.follow_tail = true;
                    self.logs.scroll = len.saturating_sub(1);
                }
            }
            Tab::Settings => match self.settings.section {
                SettingsSection::General => {
                    self.settings.general_selected =
                        if top { 0 } else { GENERAL_SETTING_COUNT - 1 };
                }
                SettingsSection::Rules => {
                    let len = self.settings.filtered_rules().len();
                    self.settings.rule_selected = if top || len == 0 { 0 } else { len - 1 };
                }
                SettingsSection::Providers => {
                    let len = self.settings.provider_rows().len();
                    self.settings.provider_selected = if top || len == 0 { 0 } else { len - 1 };
                }
            },
        }
    }

    fn handle_focus_horizontal(&mut self, left: bool) {
        if let Some(ModalState::Confirm { focus_confirm, .. }) = &mut self.modal {
            *focus_confirm = !left;
            return;
        }
        match self.active_tab {
            Tab::Proxies => {
                self.proxies.focus = if left {
                    ProxyPaneFocus::Groups
                } else {
                    ProxyPaneFocus::Nodes
                };
            }
            Tab::Settings => {
                self.settings.section = if left {
                    self.settings.section.prev()
                } else {
                    self.settings.section.next()
                };
                self.settings.rule_searching = false;
            }
            _ => {}
        }
    }

    fn apply_scroll(&mut self, region: ScrollRegion, delta: isize) {
        match region {
            ScrollRegion::ModalList => self.move_cursor(delta),
            ScrollRegion::ProxyGroups => {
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
            ScrollRegion::ProxyNodes => {
                let len = self.proxies.current_members().len();
                shift_index(&mut self.proxies.selected_node, len, delta);
            }
            ScrollRegion::Profiles => {
                let len = self.profiles.filtered_entries().len();
                shift_index(&mut self.profiles.selected, len, delta);
            }
            ScrollRegion::Connections => {
                let len = self.connections.visible_rows().len();
                shift_index(&mut self.connections.selected, len, delta);
            }
            ScrollRegion::Logs => {
                let len = self.logs.filtered_entries().len();
                if delta < 0 {
                    self.logs.follow_tail = false;
                }
                self.logs.scroll = shift_scroll(self.logs.scroll, len, delta);
                if len > 0 && self.logs.scroll + 1 >= len {
                    self.logs.follow_tail = true;
                }
            }
            ScrollRegion::SettingsGeneral => {
                shift_index(
                    &mut self.settings.general_selected,
                    GENERAL_SETTING_COUNT,
                    delta,
                );
            }
            ScrollRegion::SettingsRules => {
                let len = self.settings.filtered_rules().len();
                shift_index(&mut self.settings.rule_selected, len, delta);
            }
            ScrollRegion::SettingsProviders => {
                let len = self.settings.provider_rows().len();
                shift_index(&mut self.settings.provider_selected, len, delta);
            }
        }
    }

    fn confirm_current_view(&mut self, effects: &mut Vec<Effect>) {
        match self.active_tab {
            Tab::Overview => {}
            Tab::Proxies => match self.proxies.focus {
                ProxyPaneFocus::Groups => {
                    self.proxies.focus = ProxyPaneFocus::Nodes;
                }
                ProxyPaneFocus::Nodes => {
                    self.activate_selected_proxy(effects);
                }
            },
            Tab::Profiles => {
                self.activate_selected_profile(effects);
            }
            Tab::Connections => {}
            Tab::Logs => {}
            Tab::Settings => match self.settings.section {
                SettingsSection::General => self.toggle_selected_general_setting(effects),
                SettingsSection::Rules => self.toggle_selected_rule(effects),
                SettingsSection::Providers => self.update_selected_provider(effects),
            },
        }
    }

    fn activate_selected_proxy(&mut self, effects: &mut Vec<Effect>) {
        let Some(group) = self.proxies.catalog.groups.get(self.proxies.selected_group) else {
            return;
        };
        if !group.group_type.supports_manual_select() {
            self.status = Some(StatusMessage::warning(format!(
                "Group '{}' ({}) does not support manual selection",
                group.name, group.group_type
            )));
            return;
        }
        let group_name = group.name.clone();
        let members = self.proxies.current_members();
        let Some(member) = members.get(self.proxies.selected_node) else {
            return;
        };
        let proxy = member.name.clone();
        self.status = Some(StatusMessage::info(format!(
            "Selecting {proxy} in {group_name}..."
        )));
        effects.push(Effect::SelectProxy {
            group: group_name,
            proxy,
        });
    }

    fn trigger_group_delay_test(&mut self, effects: &mut Vec<Effect>) {
        let Some(group) = self.proxies.catalog.groups.get(self.proxies.selected_group) else {
            self.status = Some(StatusMessage::warning("No proxy group selected"));
            return;
        };
        let group_name = group.name.clone();
        let members: Vec<String> = group.members.clone();
        if members.is_empty() {
            self.status = Some(StatusMessage::warning("Selected proxy group is empty"));
            return;
        }
        for member in &members {
            self.proxies.testing_proxies.insert(member.clone());
        }
        self.proxies.testing_group = Some(group_name.clone());
        self.status = Some(StatusMessage::info(format!(
            "Testing {} node(s) in '{group_name}'...",
            members.len()
        )));
        effects.push(Effect::TestGroupDelays {
            group: group_name,
            members,
        });
    }

    fn activate_selected_profile(&mut self, effects: &mut Vec<Effect>) {
        if !self.profiles.store_available {
            self.status = Some(StatusMessage::warning(
                "ProfileStore is not configured (read-only mode)",
            ));
            return;
        }
        let Some(entry) = self.profiles.selected_entry() else {
            return;
        };
        let id = entry.id.clone();
        let name = entry.name.clone();
        self.status = Some(StatusMessage::info(format!(
            "Building & reloading profile '{name}'..."
        )));
        effects.push(Effect::ActivateProfile { id, name });
    }

    fn trigger_update_all_profiles(&mut self, effects: &mut Vec<Effect>) {
        if !self.profiles.store_available {
            self.status = Some(StatusMessage::warning(
                "ProfileStore is not configured (read-only mode)",
            ));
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
            self.status = Some(StatusMessage::warning("No remote profiles to update"));
            return;
        }
        self.status = Some(StatusMessage::info(format!(
            "Updating {} remote profile(s)...",
            ids.len()
        )));
        effects.push(Effect::UpdateAllRemoteProfiles { ids });
    }

    fn toggle_selected_general_setting(&mut self, effects: &mut Vec<Effect>) {
        match self.settings.general_selected {
            0 => {
                let next = self.general.mode.next();
                self.request_set_mode(next, effects);
            }
            1 => {
                let target = !self.general.tun.enable;
                self.request_set_tun(target, effects);
            }
            2 => {
                let patch = GeneralPatch {
                    allow_lan: Some(!self.general.allow_lan),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            3 => {
                let patch = GeneralPatch {
                    ipv6: Some(!self.general.ipv6),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            4 => {
                let next_level = self.general.log_level.next_filter();
                let patch = GeneralPatch {
                    log_level: Some(next_level),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            5 => {
                self.modal = Some(ModalState::EditPort {
                    value: self.general.mixed_port.to_string(),
                    error: None,
                });
            }
            6 => {
                let patch = GeneralPatch {
                    tcp_concurrent: Some(!self.general.tcp_concurrent),
                    ..GeneralPatch::default()
                };
                effects.push(Effect::PatchGeneral(patch));
            }
            _ => {}
        }
    }

    fn toggle_selected_rule(&mut self, effects: &mut Vec<Effect>) {
        let Some(rule) = self
            .settings
            .filtered_rules()
            .get(self.settings.rule_selected)
            .copied()
        else {
            return;
        };
        let mut toggles = HashMap::new();
        toggles.insert(rule.index, !rule.disabled);
        self.status = Some(StatusMessage::info(format!(
            "{} rule #{}...",
            if rule.disabled {
                "Enabling"
            } else {
                "Disabling"
            },
            rule.index
        )));
        effects.push(Effect::SetRulesDisabled(toggles));
    }

    fn update_selected_provider(&mut self, effects: &mut Vec<Effect>) {
        let rows = self.settings.provider_rows();
        let Some(row) = rows.get(self.settings.provider_selected) else {
            return;
        };
        let name = row.item.name.clone();
        match row.kind {
            ProviderKind::Proxy => {
                self.status = Some(StatusMessage::info(format!(
                    "Updating proxy provider '{name}'..."
                )));
                effects.push(Effect::UpdateProxyProvider { name });
            }
            ProviderKind::Rule => {
                self.status = Some(StatusMessage::info(format!(
                    "Updating rule provider '{name}'..."
                )));
                effects.push(Effect::UpdateRuleProvider { name });
            }
        }
    }

    fn healthcheck_selected_provider(&mut self, effects: &mut Vec<Effect>) {
        let rows = self.settings.provider_rows();
        let Some(row) = rows.get(self.settings.provider_selected) else {
            return;
        };
        if row.kind != ProviderKind::Proxy {
            self.status = Some(StatusMessage::warning(
                "Healthcheck is only available for proxy providers",
            ));
            return;
        }
        let name = row.item.name.clone();
        self.status = Some(StatusMessage::info(format!(
            "Healthchecking proxy provider '{name}'..."
        )));
        effects.push(Effect::HealthcheckProxyProvider { name });
    }

    fn confirm_modal(&mut self, effects: &mut Vec<Effect>) {
        let Some(modal) = self.modal.clone() else {
            return;
        };
        match modal {
            ModalState::Help { .. } | ModalState::ValidationWarnings { .. } => {
                self.modal = None;
            }
            ModalState::CommandPalette { query, selected } => {
                let items = Self::filtered_commands(&query);
                let Some(spec) = items.get(selected).copied() else {
                    self.modal = None;
                    return;
                };
                self.modal = None;
                self.execute_command(spec.id, effects);
            }
            ModalState::Confirm { action, .. } => {
                self.modal = None;
                match action {
                    ConfirmAction::DeleteProfile { id, name } => {
                        self.status =
                            Some(StatusMessage::info(format!("Deleting profile '{name}'...")));
                        effects.push(Effect::DeleteProfile { id });
                    }
                    ConfirmAction::CloseAllConnections => {
                        self.status = Some(StatusMessage::info("Closing all connections..."));
                        effects.push(Effect::CloseAllConnections);
                    }
                }
            }
            ModalState::ImportProfile { name, source, .. } => {
                let trimmed_name = name.trim();
                let trimmed_source = source.trim();
                if trimmed_name.is_empty() || trimmed_source.is_empty() {
                    if let Some(ModalState::ImportProfile { error, .. }) = &mut self.modal {
                        *error = Some("Both name and URL/path are required".into());
                    }
                    return;
                }
                self.modal = None;
                let lower = trimmed_source.to_ascii_lowercase();
                if lower.starts_with("http://") || lower.starts_with("https://") {
                    self.status = Some(StatusMessage::info(format!(
                        "Importing subscription '{trimmed_name}'..."
                    )));
                    effects.push(Effect::ImportProfileUrl {
                        name: trimmed_name.to_owned(),
                        url: trimmed_source.to_owned(),
                    });
                } else {
                    self.status = Some(StatusMessage::info(format!(
                        "Importing local file '{trimmed_name}'..."
                    )));
                    effects.push(Effect::ImportProfileFile {
                        name: trimmed_name.to_owned(),
                        path: trimmed_source.to_owned(),
                    });
                }
            }
            ModalState::EditPort { value, .. } => {
                let parsed = value.trim().parse::<u16>();
                match parsed {
                    Ok(port) => {
                        self.modal = None;
                        self.status = Some(StatusMessage::info(format!(
                            "Updating mixed-port to {port}..."
                        )));
                        effects.push(Effect::PatchGeneral(GeneralPatch {
                            mixed_port: Some(port),
                            ..GeneralPatch::default()
                        }));
                    }
                    Err(_) => {
                        if let Some(ModalState::EditPort { error, .. }) = &mut self.modal {
                            *error = Some("Port must be an integer between 0 and 65535".into());
                        }
                    }
                }
            }
        }
    }

    fn execute_command(&mut self, command: CommandId, effects: &mut Vec<Effect>) {
        match command {
            CommandId::ModeRule => self.request_set_mode(TunnelMode::Rule, effects),
            CommandId::ModeGlobal => self.request_set_mode(TunnelMode::Global, effects),
            CommandId::ModeDirect => self.request_set_mode(TunnelMode::Direct, effects),
            CommandId::TunOn => self.request_set_tun(true, effects),
            CommandId::TunOff => self.request_set_tun(false, effects),
            CommandId::TunToggle => {
                let next = !self.general.tun.enable;
                self.request_set_tun(next, effects);
            }
            CommandId::DelayGroup => self.trigger_group_delay_test(effects),
            CommandId::ProfileReload => {
                if !self.profiles.store_available {
                    self.status = Some(StatusMessage::warning(
                        "ProfileStore is not configured (read-only mode)",
                    ));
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
                    self.status = Some(StatusMessage::info(format!(
                        "Reloading profile '{name}'..."
                    )));
                    effects.push(Effect::ActivateProfile { id, name });
                } else {
                    self.status = Some(StatusMessage::warning("No profile available to reload"));
                }
            }
            CommandId::ProfileUpdateAll => self.trigger_update_all_profiles(effects),
            CommandId::CacheFlushDns => {
                self.status = Some(StatusMessage::info("Flushing DNS cache..."));
                effects.push(Effect::FlushDnsCache);
            }
            CommandId::CacheFlushFakeip => {
                self.status = Some(StatusMessage::info("Flushing Fake-IP cache..."));
                effects.push(Effect::FlushFakeipCache);
            }
            CommandId::GeoUpdate => {
                self.status = Some(StatusMessage::info("Updating GeoIP / GeoSite databases..."));
                effects.push(Effect::UpdateGeo);
            }
            CommandId::ConnectionsCloseAll => {
                let count = self.connections.snapshot.connections.len();
                self.modal = Some(ModalState::Confirm {
                    title: "Close All Connections".into(),
                    message: format!("Close all {count} active connections?"),
                    action: ConfirmAction::CloseAllConnections,
                    focus_confirm: false,
                });
            }
            CommandId::Quit => {
                self.should_quit = true;
            }
        }
    }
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
    let name_l = name.to_ascii_lowercase();
    let desc_l = desc.to_ascii_lowercase();
    let kw_l = keywords.to_ascii_lowercase();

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
    // 支持按空格拆词后所有词元均命中
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.len() > 1 {
        let combined = format!("{name_l} {kw_l} {desc_l}");
        if tokens.iter().all(|tok| combined.contains(tok)) {
            return Some(300);
        }
    }
    // 有序子序列匹配（如 "mr" -> "mode rule", "cfd" -> "cache flush-dns"）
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_commands_matches_subsequence_and_prefix() {
        let matches = AppState::filtered_commands("mr");
        assert!(matches.iter().any(|c| c.id == CommandId::ModeRule));

        let matches = AppState::filtered_commands("dns");
        assert_eq!(matches[0].id, CommandId::CacheFlushDns);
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
}
