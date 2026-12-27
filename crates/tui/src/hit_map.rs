//! 鼠标命中区域注册表（`HitMap`）与 300ms 双击检测。
//! 每帧渲染前清空并按绘制顺序注册 `(Rect, MouseTarget)`，命中检测倒序遍历以保证弹窗最顶层拦截。

use std::time::{Duration, Instant};

use cordtui_domain::{
    GeoAssetKind, LogLevel, RestoreStrategy, TrafficRange, TunnelMode, UiLanguage,
};
use ratatui::layout::Rect;

use crate::action::{
    BackupScopeTarget, DashboardActivityTab, DnsQueryField, DnsTab, EditProfileField, ImportField,
    RequestsLeftTab, ResourcesTab, Tab, TailnetTab, TrafficRankDimension,
};

/// 双击判定最大时间间隔。
pub const DOUBLE_CLICK_THRESHOLD: Duration = Duration::from_millis(300);

/// 滚轮事件对应的可滚动区域。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollRegion {
    ProxyGroups,
    ProxyNodes,
    Profiles,
    RequestsConnections,
    RequestsHttp,
    RequestsDns,
    DashboardGroups,
    RequestsDetail,
    ToolsMenu,
    ThemeColors,
    ToolsNetwork,
    ToolsRules,
    ToolsProviders,
    ToolsGeo,
    ToolsLogs,
    ToolsTailnetPeers,
    ToolsTailnetSettings,
    ToolsMitmExchanges,
    ToolsMitmModules,
    ToolsMitmHostnames,
    ToolsOverrides,
    ToolsInfo,
    ModalList,
}

/// 页面中所有支持鼠标点击或区域拦截的交互目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MouseTarget {
    Palette(crate::preferences::Palette),
    Density(crate::preferences::Density),
    RefreshMode(crate::preferences::RefreshMode),
    ShowToday(bool),
    ToggleExitFlag,
    CheckRelease,
    Upgrade(crate::UpgradeScope),
    ToggleAutoCheck,
    CopyEnv,
    Shortcut(usize),
    /// 弹窗全屏遮罩：倒序遍历时优先命中并拦截所有底层点击与滚轮。
    ModalBackdrop,
    /// 弹窗内部非交互区域：防止点击弹窗内部空白时误关弹窗。
    FormInput,
    ModalBody,
    /// 弹窗内可滚动列表或正文区。
    ModalScrollable,
    YamlLine {
        line: usize,
        x: u16,
        offset: usize,
    },
    /// 弹窗确认/提交按钮。
    ModalConfirm,
    /// 弹窗取消/关闭按钮。
    ModalCancel,
    /// 命令面板候选项（按当前过滤后列表下标）。
    CommandPaletteRow(usize),
    CommandScope(crate::action::SearchScope),
    /// 导入配置弹窗输入框切换。
    ImportNameInput,
    ImportSourceInput,
    /// DNS 查询弹窗输入框切换。
    DnsQueryInput(DnsQueryField),

    /// 全局导航与顶栏/底栏按钮。
    Tab(Tab),
    RefreshButton,
    ToggleLanguageButton,
    HelpButton,
    CommandPaletteButton,
    QuitButton,

    /// Dashboard 4 行卡片交互目标。
    OverviewToggleEngine,
    OverviewRefreshExitIp,
    ModeOption(TunnelMode),
    SystemProxyToggle,
    OverviewAllowLanToggle,
    OverviewTunToggle,
    OverviewUpdateActiveProfile,
    OverviewRefreshProbes,
    OverviewProfileCard,
    OverviewServicesCard,
    OverviewMemoryCard,
    OverviewReleaseMemoryButton,
    OverviewRefreshMemoryDetailButton,
    OverviewRetestService(usize),
    OverviewGroupsScrollPrev,
    OverviewGroupsScrollNext,
    DashboardActivityTab(DashboardActivityTab),
    OverviewConnectionsCard,
    OverviewDnsCard,
    OverviewProxyGroupCard(String),

    /// 滚动容器（在列表行/卡片之前注册，用于空白处滚轮定位）。
    ScrollArea(ScrollRegion),

    /// Proxies 页面操作按钮、横向策略组胶囊、折叠列表与节点卡片。
    ProxiesTestAllButton,
    ProxiesLocateButton,
    ProxiesSortButton,
    ProxiesSearchButton,
    ProxiesUnfixButton,
    ProxiesViewModeButton,
    ProxiesLayoutButton,
    ProxiesCardSizeButton,
    ProxiesHideTimeoutButton,
    ProxiesGroupPickerButton,
    ProxyGroupPickerRow(usize),
    ProxyGroupRow(usize),
    ProxyGroupHeaderToggle(usize),
    ProxyGroupLocate(usize),
    ProxyGroupTest(usize),
    ProxyNodeRow(usize),
    ProxyGroupNodeRow {
        group_index: usize,
        node_index: usize,
    },
    ProxyNodeDelayButton {
        group_index: usize,
        node_index: usize,
    },

    /// Profiles 页面操作按钮与订阅卡片。
    ProfilesImportButton,
    ProfilesImportFileButton,
    ProfilesUpdateAllButton,
    ProfilesValidateButton,
    ProfileRow(usize),
    ProfileActivate(usize),
    ProfileNodeSync(usize),
    NodeSync(crate::node_sync::NodeAction),
    ProfileCardUpdate(usize),
    ProfileCardValidate(usize),
    ProfileCardDelete(usize),
    ProfileEditButton,
    ProfileExtensionButton,
    ProfileLinksButton,
    ProfilePreviewButton,
    ProfileExportButton,
    ProfileMoveUpButton,
    ProfileMoveDownButton,
    EditProfileInput(EditProfileField),
    EditProfileClearAgeKey,

    /// Requests 页面操作按钮与双栏交互。
    RequestsLeftTab(RequestsLeftTab),
    RequestsNewDnsQueryButton,
    RequestsHotHostSort(bool),
    RequestsHotHostRow(String),
    RequestsHttpRow(usize),
    RequestsToggleDetailButton,
    RequestsFilterByHost(String),
    RequestsClearFilterButton,
    RequestsJumpRelatedConnection {
        connection_id: Option<u64>,
        host: String,
    },
    RequestsLoadHttpBody {
        id: i64,
        response: bool,
    },
    ConnectionsSortButton,
    ConnectionHistoryButton,
    ConnectionsPauseButton,
    ConnectionsSearchButton,
    ConnectionsCloseAllButton,
    ConnectionCloseSelectedButton,
    ConnectionRow(usize),
    DnsRecordRow(usize),

    /// Traffic 页面周期分段胶囊、翻页按钮、单柱下钻与排行明细入口。
    TrafficRangeOption(TrafficRange),
    TrafficPeriodPrev,
    TrafficPeriodNext,
    TrafficBucketBar(usize),
    TrafficClearBucketButton,
    TrafficRankDetailButton(TrafficRankDimension),
    TrafficRankItemRow {
        dimension: TrafficRankDimension,
        name: String,
    },
    TrafficRankModalRow(usize),

    /// Tools 分组主菜单与二级子页交互目标。
    ToolsBackButton,
    ToolsMenuRow(usize),
    ToolsLanguageOption(UiLanguage),
    ToolsResourcesTab(ResourcesTab),
    ToolsModeOption(TunnelMode),
    ToolsNetworkRow(usize),
    ToolsRuleRow(usize),
    ToolsProviderRow(usize),
    ToolsProviderUpdate(usize),
    ToolsProviderHealthcheck(usize),
    ToolsProviderEditor(bool),
    ToolsProviderPreview(usize),
    ToolsUpdateAllResourcesButton,
    ToolsGeoRow(usize),
    ToolsGeoUpdate(GeoAssetKind),
    ToolsGeoEditUrl(GeoAssetKind),
    ToolsGeoResetUrl(GeoAssetKind),
    ToolsGeoToggleAutoUpdate,
    ToolsGeoCycleInterval,
    ToolsFlushCacheButton,
    ToolsFlushDnsButton,
    ToolsFlushFakeipButton,
    ToolsUpdateGeoButton,
    ToolsReloadActiveProfileButton,
    ToolsUpdateAllProfilesButton,

    /// Tools -> Logs 页面级别直选胶囊与操作按钮。
    LogLevelFilter(LogLevel),
    LogExactLevelFilter(Option<LogLevel>),
    LogsCoreLevelButton,
    LogsExportButton,
    LogEntryRow(usize),
    LogsPauseButton,
    LogsSearchButton,
    LogsClearButton,

    /// Tools -> Core -> Tailscale 交互目标。
    ToolsTailnetTab(TailnetTab),
    ToolsTailnetToggleEnableButton,
    ToolsTailnetLoginButton,
    ToolsTailnetLoginUrlButton,
    ToolsTailnetLogoutButton,
    ToolsTailnetPeerRow(usize),
    ToolsTailnetClearExitButton,
    ToolsTailnetSettingRow(usize),
    ToolsTailnetAuthKeyClearButton,
    ToolsTailnetPeerPingButton(String),
    ToolsTailnetPeerToggleExitButton(String),

    /// Tools -> MITM 交互目标。
    ToolsMitmToggleCaptureButton,
    ToolsMitmToggleEnableButton,
    ToolsMitmGenerateCaButton,
    ToolsMitmExportCaButton,
    ToolsMitmCheckTrustButton,
    ToolsMitmExchangeRow(usize),
    ToolsMitmModuleRow(usize),
    ToolsMitmFetchAllModulesButton,
    ToolsMitmFetchSelectedModuleButton,
    ToolsMitmRunScriptButton,
    ToolsMitmHostnameRow(usize),
    ToolsMitmAddHostnameButton,
    ToolsMitmEditHostnameButton,
    ToolsMitmDeleteHostnameButton,
    ToolsMitmValidateHostnamesButton,
    ToolsMitmOptionRow(usize),
    ToolsMitmApplyConfigButton,

    /// Tools -> 设置 -> 订阅自动更新间隔（秒数预设与自定义弹窗按钮）。
    ToolsUpdateIntervalPreset(u64),
    ToolsUpdateIntervalCustom,

    /// Tools -> 设置 -> 本地备份与恢复交互目标。
    ToolsBackupExportButton,
    ToolsBackupRestoreButton,
    BackupExportPathInput,
    BackupRestorePathInput,
    BackupScopeToggle(BackupScopeTarget),
    BackupStrategyOption(RestoreStrategy),
    BackupInspectButton,

    /// Tools -> 核心覆写配置子页（General / Network / TUN / DNS / Sniffer / NTP）交互目标。
    ToolsDnsTab(DnsTab),
    ToolsOverrideRow(usize),
    ToolsOverrideSaveButton,
    ToolsOverrideReloadButton,
    ToolsOverrideResetButton,
    ToolsOverrideYamlButton,
}

impl From<ImportField> for MouseTarget {
    fn from(field: ImportField) -> Self {
        match field {
            ImportField::Name => Self::ImportNameInput,
            ImportField::Source => Self::ImportSourceInput,
        }
    }
}

/// 每帧重建的鼠标命中表。
#[derive(Debug, Default, Clone)]
pub struct HitMap {
    entries: Vec<(Rect, MouseTarget)>,
    pointer: Option<(u16, u16)>,
    pub(crate) form_focus: crate::action::FormFocus,
    disabled: Vec<Rect>,
    proxies: Vec<((usize, usize), String, String)>,
    connections: Vec<(usize, String, String, bool)>,
}

impl HitMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.disabled.clear();
        self.proxies.clear();
        self.connections.clear();
    }

    pub(crate) fn bind_proxy(&mut self, group: usize, member: usize, name: &str, proxy: &str) {
        self.proxies
            .push(((group, member), name.to_owned(), proxy.to_owned()));
    }

    pub(crate) fn bind_connection(
        &mut self,
        row: usize,
        conn: &cordtui_domain::ConnectionItem,
        closed: bool,
    ) {
        self.connections
            .push((row, conn.id.clone(), conn.start_rfc3339.clone(), closed));
    }

    /// 事件到达与节流绘制之间，测速或连接快照可能改变旧行号的含义。
    pub(crate) fn is_current(&self, state: &crate::AppState, action: &crate::Action) -> bool {
        use crate::Action;
        let view = &state.proxies;
        let (group, member) = match *action {
            Action::SelectProxyNode { index, .. } => (view.selected_group, index),
            Action::SelectProxyInGroup {
                group_index,
                node_index,
                ..
            }
            | Action::TestProxyNodeDelay {
                group_index,
                node_index,
            } => (group_index, node_index),
            Action::TestSelectedProxyDelay => (view.selected_group, view.selected_node),
            Action::Confirm
                if state.active_tab == Tab::Proxies
                    && state.modal.is_none()
                    && !view.searching
                    && !view.current_group_name().is_some_and(|g| {
                        view.view_mode == crate::ProxiesViewMode::List
                            && view.collapsed_groups.contains(g)
                    }) =>
            {
                (view.selected_group, view.selected_node)
            }
            Action::SelectConnection { .. } | Action::CloseSelectedConnection => {
                let row = match *action {
                    Action::SelectConnection { index } => index,
                    _ => state.connections.selected,
                };
                return self
                    .connections
                    .iter()
                    .find(|(i, ..)| *i == row)
                    .is_some_and(|(_, id, started, closed)| {
                        *closed == state.connections.showing_closed()
                            && state
                                .connections
                                .rows()
                                .nth(row)
                                .is_some_and(|c| c.id == *id && c.start_rfc3339 == *started)
                    });
            }
            _ => return true,
        };
        self.proxies
            .iter()
            .find(|(key, ..)| *key == (group, member))
            .is_some_and(|(_, name, proxy)| {
                view.catalog
                    .groups
                    .get(group)
                    .is_some_and(|g| g.name == *name)
                    && view.member_name(group, member) == Some(proxy.as_str())
            })
    }

    pub fn register(&mut self, rect: Rect, target: MouseTarget) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        self.entries.push((rect, target));
    }

    pub fn entries(&self) -> &[(Rect, MouseTarget)] {
        &self.entries
    }

    /// 仅在可交互区域变化时请求重绘，忽略同一按钮内的移动。
    pub fn move_pointer(&mut self, x: u16, y: u16) -> bool {
        let previous = self.hover();
        self.pointer = Some((x, y));
        previous != self.hover()
    }

    pub(crate) fn disable_hover(&mut self, rect: Rect) {
        self.disabled.push(rect);
    }

    // 重排或异步打开弹窗后，用新一帧的层级重新命中。
    pub(crate) fn hover(&self) -> Option<Rect> {
        let (x, y) = self.pointer?;
        let (rect, target) = self
            .entries
            .iter()
            .rev()
            .find(|(r, _)| rect_contains(*r, x, y))?;
        if self.disabled.contains(rect)
            || matches!(
                target,
                MouseTarget::ScrollArea(_)
                    | MouseTarget::ModalBody
                    | MouseTarget::ModalBackdrop
                    | MouseTarget::ModalScrollable
            )
        {
            return None;
        }
        Some(*rect)
    }

    pub(crate) fn paint_hover(&self, buf: &mut ratatui::buffer::Buffer) {
        use ratatui::style::{Color, Modifier};
        let Some(rect) = self.hover() else { return };
        for pos in rect.intersection(buf.area).positions() {
            let cell = &mut buf[pos];
            if (pos.x == rect.x || pos.x + 1 == rect.right()) && cell.symbol() == "|" {
                cell.fg = crate::theme::colors().accent;
                cell.modifier.insert(Modifier::BOLD);
            }
            match cell.bg {
                Color::Rgb(r, g, b) => {
                    let tint = |c: u8| {
                        if g > 160 {
                            c.saturating_sub(18)
                        } else {
                            c.saturating_add(18)
                        }
                    };
                    cell.bg = Color::Rgb(tint(r), tint(g), tint(b));
                }
                Color::Indexed(_)
                    if cell.bg != crate::theme::colors().bg_active_tint
                        && cell.bg != crate::theme::colors().accent =>
                {
                    cell.bg = crate::theme::colors().bg_active_tint;
                }
                _ => cell.modifier.insert(Modifier::BOLD),
            }
        }
    }

    pub(crate) fn reset_pointer(&mut self) {
        self.pointer = None;
    }

    /// 倒序命中检测：后绘制（层级更高）的组件优先命中。
    pub fn hit_test(&self, col: u16, row: u16) -> Option<&MouseTarget> {
        self.entries
            .iter()
            .rev()
            .find(|(rect, _)| rect_contains(*rect, col, row))
            .map(|(_, target)| target)
    }

    /// 倒序定位滚轮归属区域；遇到弹窗遮罩时立即阻断，防止滚穿底层列表。
    pub fn scroll_target(&self, col: u16, row: u16) -> Option<ScrollRegion> {
        for (rect, target) in self.entries.iter().rev() {
            if !rect_contains(*rect, col, row) {
                continue;
            }
            match target {
                MouseTarget::ModalScrollable
                | MouseTarget::YamlLine { .. }
                | MouseTarget::CommandPaletteRow(_)
                | MouseTarget::ProxyGroupPickerRow(_) => {
                    return Some(ScrollRegion::ModalList);
                }
                MouseTarget::ModalBackdrop | MouseTarget::ModalBody => {
                    return None;
                }
                MouseTarget::ScrollArea(region) => return Some(*region),
                MouseTarget::ProxyGroupRow(_) => return Some(ScrollRegion::ProxyGroups),
                MouseTarget::OverviewProxyGroupCard(_) => {
                    return Some(ScrollRegion::DashboardGroups);
                }
                MouseTarget::ProxyNodeRow(_)
                | MouseTarget::ProxyGroupHeaderToggle(_)
                | MouseTarget::ProxyGroupLocate(_)
                | MouseTarget::ProxyGroupTest(_)
                | MouseTarget::ProxyGroupNodeRow { .. }
                | MouseTarget::ProxyNodeDelayButton { .. } => {
                    return Some(ScrollRegion::ProxyNodes);
                }
                MouseTarget::ProfileRow(_)
                | MouseTarget::ProfileActivate(_)
                | MouseTarget::ProfileNodeSync(_)
                | MouseTarget::ProfileCardUpdate(_)
                | MouseTarget::ProfileCardValidate(_)
                | MouseTarget::ProfileCardDelete(_) => return Some(ScrollRegion::Profiles),
                MouseTarget::ConnectionRow(_) => return Some(ScrollRegion::RequestsConnections),
                MouseTarget::RequestsHttpRow(_) => return Some(ScrollRegion::RequestsHttp),
                MouseTarget::DnsRecordRow(_) => return Some(ScrollRegion::RequestsDns),
                MouseTarget::ToolsMenuRow(_) | MouseTarget::ToolsLanguageOption(_) => {
                    return Some(ScrollRegion::ToolsMenu);
                }
                MouseTarget::ToolsNetworkRow(_) | MouseTarget::ToolsModeOption(_) => {
                    return Some(ScrollRegion::ToolsNetwork);
                }
                MouseTarget::ToolsRuleRow(_) => return Some(ScrollRegion::ToolsRules),
                MouseTarget::ToolsProviderRow(_)
                | MouseTarget::ToolsProviderUpdate(_)
                | MouseTarget::ToolsProviderHealthcheck(_)
                | MouseTarget::ToolsProviderPreview(_) => {
                    return Some(ScrollRegion::ToolsProviders);
                }
                MouseTarget::ToolsGeoRow(_)
                | MouseTarget::ToolsGeoUpdate(_)
                | MouseTarget::ToolsGeoEditUrl(_)
                | MouseTarget::ToolsGeoResetUrl(_) => {
                    return Some(ScrollRegion::ToolsGeo);
                }
                MouseTarget::LogEntryRow(_) => {
                    return Some(ScrollRegion::ToolsLogs);
                }
                MouseTarget::ToolsTailnetPeerRow(_) => {
                    return Some(ScrollRegion::ToolsTailnetPeers);
                }
                MouseTarget::ToolsTailnetSettingRow(_) => {
                    return Some(ScrollRegion::ToolsTailnetSettings);
                }
                MouseTarget::ToolsMitmExchangeRow(_) => {
                    return Some(ScrollRegion::ToolsMitmExchanges);
                }
                _ => {}
            }
        }
        None
    }

    /// 查找指定目标的最近一次注册矩形中心坐标（供测试验证真实渲染坐标点击）。
    pub fn center_of(&self, target: &MouseTarget) -> Option<(u16, u16)> {
        self.entries
            .iter()
            .rev()
            .find(|(_, item)| item == target)
            .map(|(rect, _)| (rect.x + rect.width / 2, rect.y + rect.height / 2))
    }

    /// 查找满足条件的顶层注册矩形。
    pub fn find_rect(&self, predicate: impl Fn(&MouseTarget) -> bool) -> Option<Rect> {
        self.entries
            .iter()
            .rev()
            .find(|(_, target)| predicate(target))
            .map(|(rect, _)| *rect)
    }
}

pub fn rect_contains(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x
        && col < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

/// 300ms 同坐标左键双击检测器。
#[derive(Debug, Default, Clone)]
pub struct DoubleClickTracker {
    last_click: Option<(u16, u16, Instant)>,
}

impl DoubleClickTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一次左键单击，返回是否构成双击。
    pub fn register_click(&mut self, col: u16, row: u16, now: Instant) -> bool {
        if let Some((prev_col, prev_row, prev_time)) = self.last_click {
            if prev_col == col
                && prev_row == row
                && now.saturating_duration_since(prev_time) <= DOUBLE_CLICK_THRESHOLD
            {
                self.last_click = None;
                return true;
            }
        }
        self.last_click = Some((col, row, now));
        false
    }

    pub fn reset(&mut self) {
        self.last_click = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_rejects_a_reordered_node_and_reused_connection_id() {
        use crate::{Action, AppState, TuiConfig};
        use cordtui_domain::{MockBackend, ProxySortOrder};
        let mut state = AppState::new(&TuiConfig::default(), false, Default::default());
        let sample = MockBackend::with_sample_data().snapshot();
        state.proxies.catalog = sample.proxies.into();
        state.proxies.sort = ProxySortOrder::NameAsc;
        let mut map = HitMap::new();
        let group = &state.proxies.catalog.groups[0].name;
        let first = state.proxies.member_name(0, 0).unwrap().to_string();
        map.bind_proxy(0, 0, group, &first);
        let select = Action::SelectProxyNode {
            index: 0,
            activate: true,
        };
        assert!(map.is_current(&state, &select));
        state.proxies.catalog.groups[0]
            .members
            .retain(|n| *n != first);
        assert!(!map.is_current(&state, &select));
        assert!(!map.is_current(
            &state,
            &Action::TestProxyNodeDelay {
                group_index: 0,
                node_index: 0
            }
        ));

        state.connections.snapshot = sample.connections.into();
        state.connections.snapshot.connections.truncate(1);
        map.bind_connection(0, state.connections.selected_connection().unwrap(), false);
        assert!(map.is_current(&state, &Action::CloseSelectedConnection));
        state.connections.snapshot.connections[0]
            .start_rfc3339
            .push('Z');
        assert!(!map.is_current(&state, &Action::CloseSelectedConnection));
        map.clear();
        assert!(map.proxies.is_empty() && map.connections.is_empty());
    }

    #[test]
    fn hit_test_prefers_topmost_modal_backdrop() {
        let mut map = HitMap::new();
        map.register(Rect::new(0, 0, 80, 24), MouseTarget::Tab(Tab::Proxies));
        map.register(Rect::new(0, 0, 80, 24), MouseTarget::ModalBackdrop);
        map.register(Rect::new(20, 10, 10, 3), MouseTarget::ModalConfirm);

        assert_eq!(map.hit_test(5, 5), Some(&MouseTarget::ModalBackdrop));
        assert_eq!(map.hit_test(25, 11), Some(&MouseTarget::ModalConfirm));
        assert_eq!(map.scroll_target(5, 5), None);
    }

    #[test]
    fn double_click_requires_same_coord_within_threshold() {
        let mut tracker = DoubleClickTracker::new();
        let t0 = Instant::now();
        assert!(!tracker.register_click(10, 5, t0));
        assert!(tracker.register_click(10, 5, t0 + Duration::from_millis(250)));
        assert!(!tracker.register_click(10, 5, t0 + Duration::from_millis(300)));
        assert!(!tracker.register_click(10, 5, t0 + Duration::from_millis(700)));
        assert!(!tracker.register_click(11, 5, t0 + Duration::from_millis(750)));
    }
}

#[test]
fn hover_tracks_the_topmost_live_control_without_underlining() {
    use ratatui::{
        buffer::Buffer,
        style::{Color, Modifier},
    };
    let mut hits = HitMap::new();
    let area = Rect::new(0, 0, 10, 3);
    let button = Rect::new(6, 1, 4, 1);
    hits.register(area, MouseTarget::HelpButton);
    hits.register(button, MouseTarget::CommandPaletteButton);
    let mut buf = Buffer::empty(area);
    for cell in &mut buf.content {
        cell.bg = Color::Rgb(22, 22, 22);
    }
    assert!(hits.move_pointer(0, 0));
    assert!(!hits.move_pointer(1, 2));
    hits.paint_hover(&mut buf);
    assert!(
        buf.content
            .iter()
            .all(|c| c.bg != Color::Rgb(22, 22, 22) && !c.modifier.contains(Modifier::UNDERLINED))
    );
    assert!(hits.move_pointer(7, 1));
    assert_eq!(hits.hover(), Some(button));
    hits.disable_hover(button);
    assert_eq!(hits.hover(), None);
    hits.clear();
    hits.register(area, MouseTarget::HelpButton);
    hits.register(area, MouseTarget::ModalBackdrop);
    assert_eq!(hits.hover(), None);
    hits.clear();
    hits.register(area, MouseTarget::ScrollArea(ScrollRegion::ToolsInfo));
    assert_eq!(hits.hover(), None);
}
