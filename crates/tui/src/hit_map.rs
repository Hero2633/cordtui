//! 鼠标命中区域注册表（`HitMap`）与 300ms 双击检测。
//! 每帧渲染前清空并按绘制顺序注册 `(Rect, MouseTarget)`，命中检测倒序遍历以保证弹窗最顶层拦截。

use std::time::{Duration, Instant};

use ratatui::layout::Rect;

use crate::action::{SettingsSection, Tab};

/// 双击判定最大时间间隔。
pub const DOUBLE_CLICK_THRESHOLD: Duration = Duration::from_millis(300);

/// 滚轮事件对应的可滚动区域。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollRegion {
    ProxyGroups,
    ProxyNodes,
    Profiles,
    Connections,
    Logs,
    SettingsGeneral,
    SettingsRules,
    SettingsProviders,
    ModalList,
}

/// 页面中所有支持鼠标点击或区域拦截的交互目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MouseTarget {
    /// 弹窗全屏遮罩：倒序遍历时优先命中并拦截所有底层点击与滚轮。
    ModalBackdrop,
    /// 弹窗内部非交互区域：防止点击弹窗内部空白时误关弹窗。
    ModalBody,
    /// 弹窗内可滚动列表或正文区。
    ModalScrollable,
    /// 弹窗确认/提交按钮。
    ModalConfirm,
    /// 弹窗取消/关闭按钮。
    ModalCancel,
    /// 命令面板候选项（按当前过滤后列表下标）。
    CommandPaletteRow(usize),
    /// 导入配置弹窗输入框切换。
    ImportNameInput,
    ImportSourceInput,

    /// 顶栏快捷按钮。
    ModeBadge,
    TunBadge,
    RefreshButton,

    /// Tab 栏标签页。
    Tab(Tab),

    /// 底栏快捷按钮。
    HelpButton,
    CommandPaletteButton,

    /// 概览页快捷控制卡片。
    OverviewModeToggle,
    OverviewTunToggle,

    /// 滚动容器（在列表行之前注册，用于空白处滚轮定位）。
    ScrollArea(ScrollRegion),

    /// Proxies 页面左右栏行项（索引为当前展示列表的绝对索引）。
    ProxyGroupRow(usize),
    ProxyNodeRow(usize),

    /// Profiles 页面行项。
    ProfileRow(usize),

    /// Connections 页面行项。
    ConnectionRow(usize),

    /// Settings 子区块标签与行项。
    SettingsSectionTab(SettingsSection),
    SettingsGeneralRow(usize),
    SettingsRuleRow(usize),
    SettingsProviderRow(usize),
    SettingsFlushCacheButton,
    SettingsUpdateGeoButton,
}

/// 每帧重建的鼠标命中表。
#[derive(Debug, Default, Clone)]
pub struct HitMap {
    entries: Vec<(Rect, MouseTarget)>,
}

impl HitMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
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
                MouseTarget::ModalScrollable | MouseTarget::CommandPaletteRow(_) => {
                    return Some(ScrollRegion::ModalList);
                }
                MouseTarget::ModalBackdrop | MouseTarget::ModalBody => {
                    return None;
                }
                MouseTarget::ScrollArea(region) => return Some(*region),
                MouseTarget::ProxyGroupRow(_) => return Some(ScrollRegion::ProxyGroups),
                MouseTarget::ProxyNodeRow(_) => return Some(ScrollRegion::ProxyNodes),
                MouseTarget::ProfileRow(_) => return Some(ScrollRegion::Profiles),
                MouseTarget::ConnectionRow(_) => return Some(ScrollRegion::Connections),
                MouseTarget::SettingsGeneralRow(_) => return Some(ScrollRegion::SettingsGeneral),
                MouseTarget::SettingsRuleRow(_) => return Some(ScrollRegion::SettingsRules),
                MouseTarget::SettingsProviderRow(_) => {
                    return Some(ScrollRegion::SettingsProviders);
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
                // 命中双击后清空记录，防止快速三连击被误判为两次双击。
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
        // 第三次连击重置为新的首次点击
        assert!(!tracker.register_click(10, 5, t0 + Duration::from_millis(300)));
        // 超时后不算双击
        assert!(!tracker.register_click(10, 5, t0 + Duration::from_millis(700)));
        // 不同坐标不算双击
        assert!(!tracker.register_click(11, 5, t0 + Duration::from_millis(750)));
    }
}
