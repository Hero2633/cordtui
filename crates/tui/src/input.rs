//! 将 `crossterm` 键盘与鼠标事件统一归一化为 `Action`。
//! 支持全键盘快捷键与 FlClash 桌面级鼠标单击/双击/滚轮交互。

use std::time::Instant;

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::action::{Action, ModalState, SettingsSection, Tab};
use crate::hit_map::{DoubleClickTracker, HitMap, MouseTarget};
use crate::state::AppState;

/// 鼠标滚轮默认步长（行）。
pub const MOUSE_SCROLL_STEP: isize = 3;

/// 将终端按键事件映射为 TEA `Action`。
pub fn map_key_event(state: &AppState, key: KeyEvent) -> Action {
    // 忽略松开事件，避免部分终端重复触发按键动作。
    if key.kind == KeyEventKind::Release {
        return Action::Noop;
    }

    // Ctrl+C 在任何状态下强制安全退出。
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
    {
        return Action::ForceQuit;
    }

    // 弹窗打开时优先由弹窗消费按键。
    if let Some(modal) = &state.modal {
        return map_modal_key(modal, key);
    }

    // 行内搜索输入模式。
    if state.is_searching() {
        return map_search_input_key(key);
    }

    // Ctrl 组合全局快捷键。
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('p') | KeyCode::Char('P') => Action::OpenCommandPalette,
            KeyCode::Char('u') | KeyCode::Char('U') => Action::PageUp,
            KeyCode::Char('d') | KeyCode::Char('D') => Action::PageDown,
            _ => Action::Noop,
        };
    }

    // 常规全局快捷键。
    match key.code {
        KeyCode::Char(c @ '1'..='6') => {
            if let Some(tab) = Tab::from_number((c as u8) - b'0') {
                return Action::SwitchTab(tab);
            }
        }
        KeyCode::Tab => return Action::NextTab,
        KeyCode::BackTab => return Action::PrevTab,
        KeyCode::Char(':') => return Action::OpenCommandPalette,
        KeyCode::Char('?') => return Action::ToggleHelpModal,
        KeyCode::Char('m') => return Action::CycleMode,
        KeyCode::Char('r') => return Action::RefreshCurrentView,
        KeyCode::Esc => return Action::DismissOverlay,
        KeyCode::Char('q') => return Action::Quit,
        _ => {}
    }

    // 页面专属快捷键（优先于通用导航，例如 Settings 的 `g` 用于更新 Geo）。
    let page_action = map_page_specific_key(state, key);
    if page_action != Action::Noop {
        return page_action;
    }

    // 通用列表与网格导航。
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => Action::MoveUp,
        KeyCode::Down | KeyCode::Char('j') => Action::MoveDown,
        KeyCode::PageUp => Action::PageUp,
        KeyCode::PageDown => Action::PageDown,
        KeyCode::Home | KeyCode::Char('g') => Action::JumpTop,
        KeyCode::End | KeyCode::Char('G') => Action::JumpBottom,
        KeyCode::Left | KeyCode::Char('h') => Action::FocusLeft,
        KeyCode::Right | KeyCode::Char('l') => Action::FocusRight,
        KeyCode::Char('/') => Action::EnterSearch,
        KeyCode::Enter => Action::Confirm,
        _ => Action::Noop,
    }
}

fn map_modal_key(modal: &ModalState, key: KeyEvent) -> Action {
    match modal {
        ModalState::CommandPalette { .. } => {
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                return match key.code {
                    KeyCode::Char('u') => Action::InputClear,
                    KeyCode::Char('n') => Action::MoveDown,
                    KeyCode::Char('p') => Action::MoveUp,
                    _ => Action::Noop,
                };
            }
            match key.code {
                KeyCode::Esc => Action::ModalCancel,
                KeyCode::Enter => Action::ModalConfirm,
                KeyCode::Up => Action::MoveUp,
                KeyCode::Down => Action::MoveDown,
                KeyCode::PageUp => Action::PageUp,
                KeyCode::PageDown => Action::PageDown,
                KeyCode::Backspace => Action::InputBackspace,
                KeyCode::Char(ch) => Action::InputChar(ch),
                _ => Action::Noop,
            }
        }
        ModalState::ImportProfile { .. } => {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('u') {
                return Action::InputClear;
            }
            match key.code {
                KeyCode::Esc => Action::ModalCancel,
                KeyCode::Enter => Action::ModalConfirm,
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                    Action::ModalSwitchField
                }
                KeyCode::Backspace => Action::InputBackspace,
                KeyCode::Char(ch) => Action::InputChar(ch),
                _ => Action::Noop,
            }
        }
        ModalState::EditPort { .. } => {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('u') {
                return Action::InputClear;
            }
            match key.code {
                KeyCode::Esc => Action::ModalCancel,
                KeyCode::Enter => Action::ModalConfirm,
                KeyCode::Backspace => Action::InputBackspace,
                KeyCode::Char(ch) => Action::InputChar(ch),
                _ => Action::Noop,
            }
        }
        ModalState::Confirm { focus_confirm, .. } => match key.code {
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => Action::ModalCancel,
            KeyCode::Char('y') | KeyCode::Char('Y') => Action::ModalConfirm,
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                Action::ModalSwitchField
            }
            KeyCode::Char('h') => Action::FocusLeft,
            KeyCode::Char('l') => Action::FocusRight,
            KeyCode::Enter => {
                if *focus_confirm {
                    Action::ModalConfirm
                } else {
                    Action::ModalCancel
                }
            }
            _ => Action::Noop,
        },
        ModalState::Help { .. } => match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter | KeyCode::Char('q') => {
                Action::ModalCancel
            }
            KeyCode::Up | KeyCode::Char('k') => Action::MoveUp,
            KeyCode::Down | KeyCode::Char('j') => Action::MoveDown,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::Home | KeyCode::Char('g') => Action::JumpTop,
            KeyCode::End | KeyCode::Char('G') => Action::JumpBottom,
            _ => Action::Noop,
        },
        ModalState::ValidationWarnings { .. } => match key.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => Action::ModalCancel,
            KeyCode::Up | KeyCode::Char('k') => Action::MoveUp,
            KeyCode::Down | KeyCode::Char('j') => Action::MoveDown,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::Home | KeyCode::Char('g') => Action::JumpTop,
            KeyCode::End | KeyCode::Char('G') => Action::JumpBottom,
            _ => Action::Noop,
        },
    }
}

fn map_search_input_key(key: KeyEvent) -> Action {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('u') => Action::InputClear,
            _ => Action::Noop,
        };
    }
    match key.code {
        KeyCode::Esc => Action::DismissOverlay,
        KeyCode::Enter => Action::Confirm,
        KeyCode::Backspace => Action::InputBackspace,
        KeyCode::Up => Action::MoveUp,
        KeyCode::Down => Action::MoveDown,
        KeyCode::Char(ch) => Action::InputChar(ch),
        _ => Action::Noop,
    }
}

fn map_page_specific_key(state: &AppState, key: KeyEvent) -> Action {
    match state.active_tab {
        Tab::Overview => match key.code {
            KeyCode::Char('T') | KeyCode::Char(' ') => Action::ToggleTun,
            KeyCode::Char('L') => Action::ToggleAllowLan,
            KeyCode::Char('p') => Action::RefreshProbes,
            _ => Action::Noop,
        },
        Tab::Proxies => match key.code {
            KeyCode::Char('[') => Action::PrevProxyGroup,
            KeyCode::Char(']') => Action::NextProxyGroup,
            KeyCode::Char('t') => Action::TestSelectedProxyDelay,
            KeyCode::Char('T') => Action::TestCurrentGroupDelays,
            KeyCode::Char('u') => Action::UnfixCurrentGroup,
            KeyCode::Char('s') => Action::CycleProxySort,
            _ => Action::Noop,
        },
        Tab::Profiles => match key.code {
            KeyCode::Char('a') => Action::OpenImportProfileModal,
            KeyCode::Char('u') => Action::UpdateSelectedProfile,
            KeyCode::Char('U') => Action::UpdateAllProfiles,
            KeyCode::Char('v') => Action::ValidateSelectedProfile,
            KeyCode::Char('d') => Action::RequestDeleteSelectedProfile,
            _ => Action::Noop,
        },
        Tab::Connections => match key.code {
            KeyCode::Char('x') => Action::CloseSelectedConnection,
            KeyCode::Char('X') => Action::RequestCloseAllConnections,
            KeyCode::Char('s') => Action::CycleConnectionSort,
            KeyCode::Char(' ') => Action::ToggleConnectionsPause,
            _ => Action::Noop,
        },
        Tab::Logs => match key.code {
            KeyCode::Char(' ') => Action::ToggleLogsPause,
            KeyCode::Char('f') => Action::CycleLogMinLevel,
            KeyCode::Char('c') => Action::ClearLogs,
            _ => Action::Noop,
        },
        Tab::Settings => match key.code {
            KeyCode::Char(' ') => Action::ToggleCurrentSettingOrRule,
            KeyCode::Char('g') => Action::UpdateGeo,
            KeyCode::Char('f') => Action::FlushAllCaches,
            KeyCode::Char('u') if state.settings.section == SettingsSection::Providers => {
                Action::UpdateSelectedProvider
            }
            KeyCode::Char('t') if state.settings.section == SettingsSection::Providers => {
                Action::HealthcheckSelectedProvider
            }
            _ => Action::Noop,
        },
    }
}

/// 将终端鼠标事件依据当前帧 `HitMap` 与双击检测器映射为 `Action`。
pub fn map_mouse_event(
    hit_map: &HitMap,
    double_click: &mut DoubleClickTracker,
    mouse: MouseEvent,
    now: Instant,
) -> Action {
    match mouse.kind {
        MouseEventKind::ScrollUp => {
            hit_map
                .scroll_target(mouse.column, mouse.row)
                .map_or(Action::Noop, |region| Action::Scroll {
                    region,
                    delta: -MOUSE_SCROLL_STEP,
                })
        }
        MouseEventKind::ScrollDown => {
            hit_map
                .scroll_target(mouse.column, mouse.row)
                .map_or(Action::Noop, |region| Action::Scroll {
                    region,
                    delta: MOUSE_SCROLL_STEP,
                })
        }
        MouseEventKind::Down(MouseButton::Left) => {
            let is_double = double_click.register_click(mouse.column, mouse.row, now);
            let Some(target) = hit_map.hit_test(mouse.column, mouse.row) else {
                return Action::Noop;
            };
            match target {
                MouseTarget::ModalBackdrop => Action::DismissOverlay,
                MouseTarget::ModalBody | MouseTarget::ModalScrollable => Action::Noop,
                MouseTarget::ModalConfirm => Action::ModalConfirm,
                MouseTarget::ModalCancel => Action::ModalCancel,
                MouseTarget::CommandPaletteRow(idx) => Action::ModalSelectCommand(*idx),
                MouseTarget::ImportNameInput => {
                    Action::SelectImportField(crate::action::ImportField::Name)
                }
                MouseTarget::ImportSourceInput => {
                    Action::SelectImportField(crate::action::ImportField::Source)
                }

                // 全局侧边栏与顶/底栏
                MouseTarget::Tab(tab) => Action::SwitchTab(*tab),
                MouseTarget::RefreshButton => Action::RefreshCurrentView,
                MouseTarget::ToggleLanguageButton => Action::ToggleLanguage,
                MouseTarget::HelpButton => Action::ToggleHelpModal,
                MouseTarget::CommandPaletteButton => Action::OpenCommandPalette,
                MouseTarget::QuitButton => Action::Quit,

                // Dashboard 4 行卡片交互
                MouseTarget::OverviewRefreshExitIp => Action::RefreshExitIp,
                MouseTarget::ModeOption(mode) => Action::SetMode(*mode),
                MouseTarget::OverviewAllowLanToggle => Action::ToggleAllowLan,
                MouseTarget::OverviewTunToggle => Action::ToggleTun,
                MouseTarget::OverviewIpv6Toggle => Action::ToggleIpv6,
                MouseTarget::OverviewUpdateActiveProfile => Action::UpdateActiveProfile,
                MouseTarget::OverviewRefreshProbes => Action::RefreshServiceProbes,
                MouseTarget::OverviewConnectionsCard => Action::JumpToConnections,
                MouseTarget::OverviewProxyGroupCard(group) => {
                    Action::JumpToProxyGroup(group.clone())
                }

                // Proxies：单击节点卡片即选中并立即切换（FlClash 桌面手感）
                MouseTarget::ProxiesTestAllButton => Action::TestCurrentGroupDelays,
                MouseTarget::ProxiesSortButton => Action::CycleProxySort,
                MouseTarget::ProxiesSearchButton => Action::EnterSearch,
                MouseTarget::ProxiesUnfixButton => Action::UnfixCurrentGroup,
                MouseTarget::ProxyGroupRow(index) => Action::SelectProxyGroup { index: *index },
                MouseTarget::ProxyNodeRow(index) => Action::SelectProxyNode {
                    index: *index,
                    activate: true,
                },

                // Profiles
                MouseTarget::ProfilesImportButton => Action::OpenImportProfileModal,
                MouseTarget::ProfilesUpdateAllButton => Action::UpdateAllProfiles,
                MouseTarget::ProfilesValidateButton => Action::ValidateSelectedProfile,
                MouseTarget::ProfileRow(index) => Action::SelectProfile {
                    index: *index,
                    activate: is_double,
                },
                MouseTarget::ProfileCardUpdate(index) => Action::UpdateProfileByIndex(*index),
                MouseTarget::ProfileCardValidate(index) => Action::ValidateProfileByIndex(*index),
                MouseTarget::ProfileCardDelete(index) => {
                    Action::RequestDeleteProfileByIndex(*index)
                }

                // Connections
                MouseTarget::ConnectionsSortButton => Action::CycleConnectionSort,
                MouseTarget::ConnectionsPauseButton => Action::ToggleConnectionsPause,
                MouseTarget::ConnectionsSearchButton => Action::EnterSearch,
                MouseTarget::ConnectionsCloseAllButton => Action::RequestCloseAllConnections,
                MouseTarget::ConnectionRow(index) => Action::SelectConnection { index: *index },

                // Logs
                MouseTarget::LogLevelFilter(level) => Action::SetLogMinLevel(*level),
                MouseTarget::LogsPauseButton => Action::ToggleLogsPause,
                MouseTarget::LogsSearchButton => Action::EnterSearch,
                MouseTarget::LogsClearButton => Action::ClearLogs,

                // Tools / Settings
                MouseTarget::SettingsSectionTab(section) => Action::SelectSettingsSection(*section),
                MouseTarget::SettingsLanguageOption(lang) => Action::SetLanguage(*lang),
                MouseTarget::SettingsModeOption(mode) => Action::SetMode(*mode),
                MouseTarget::SettingsGeneralRow(index) => Action::SelectSettingsGeneral {
                    index: *index,
                    activate: true,
                },
                MouseTarget::SettingsRuleRow(index) => Action::SelectSettingsRule {
                    index: *index,
                    activate: true,
                },
                MouseTarget::SettingsProviderRow(index) => {
                    Action::SelectSettingsProvider { index: *index }
                }
                MouseTarget::SettingsFlushCacheButton => Action::FlushAllCaches,
                MouseTarget::SettingsFlushDnsButton => Action::FlushDnsCache,
                MouseTarget::SettingsFlushFakeipButton => Action::FlushFakeipCache,
                MouseTarget::SettingsUpdateGeoButton => Action::UpdateGeo,
                MouseTarget::ScrollArea(_) => Action::Noop,
            }
        }
        _ => Action::Noop,
    }
}
