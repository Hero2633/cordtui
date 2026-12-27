//! 将 `crossterm` 键盘与鼠标事件统一归一化为 `Action`。
//! 支持全键盘快捷键与 FlClash 桌面级鼠标单击/双击/滚轮交互。

use std::time::Instant;

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::action::{
    Action, BackupExportField, BackupRestoreField, BackupScopeTarget, EditProfileField,
    ImportField, ModalState, ResourcesTab, Tab, ToolsSubpage,
};
use crate::hit_map::{DoubleClickTracker, HitMap, MouseTarget};
use crate::state::AppState;

/// 鼠标滚轮默认步长（行）。
pub const MOUSE_SCROLL_STEP: isize = 3;

/// 将终端按键事件映射为 TEA `Action`。
pub fn map_key_event(state: &AppState, key: KeyEvent) -> Action {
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
        if let Some((first, last)) = modal.form_edges() {
            use crate::action::FormFocus::*;
            let yaml = matches!(modal, ModalState::EditOverridesYaml { .. });
            let focus = state.form_focus;
            let buttons = matches!(focus, Cancel | Submit);
            let back = matches!(key.code, KeyCode::BackTab | KeyCode::Up)
                || key.code == KeyCode::Tab && key.modifiers.contains(KeyModifiers::SHIFT);
            let tab = matches!(key.code, KeyCode::Tab | KeyCode::BackTab);
            if tab || ((!yaml || buttons) && matches!(key.code, KeyCode::Up | KeyCode::Down)) {
                let clear = matches!(
                    modal,
                    ModalState::EditProfile {
                        has_existing_age_key: true,
                        ..
                    }
                );
                let inspect = matches!(modal, ModalState::BackupRestore { .. });
                return match (focus, back) {
                    (Field, true) if first => Action::FocusForm(Submit),
                    (Field, false) if last && clear => Action::FocusForm(Auxiliary),
                    (Field, false) if last => Action::FocusForm(Cancel),
                    (Field, false) if first && inspect => Action::FocusForm(Auxiliary),
                    (Field, true)
                        if matches!(
                            modal,
                            ModalState::BackupRestore {
                                focus: BackupRestoreField::ScopeProfiles,
                                ..
                            }
                        ) =>
                    {
                        Action::FocusForm(Auxiliary)
                    }
                    (Field, true)
                        if !matches!(
                            modal,
                            ModalState::ImportProfile { .. } | ModalState::DnsQuery { .. }
                        ) =>
                    {
                        Action::MoveUp
                    }
                    (Field, _) => Action::ModalSwitchField,
                    (Cancel, true) if clear => Action::FocusForm(Auxiliary),
                    (Cancel, true) | (Submit, false) => Action::FocusForm(Field),
                    (Cancel, false) => Action::FocusForm(Submit),
                    (Submit, true) => Action::FocusForm(Cancel),
                    (Auxiliary, _) if inspect => Action::SelectBackupRestoreField(if back {
                        BackupRestoreField::Path
                    } else {
                        BackupRestoreField::ScopeProfiles
                    }),
                    (Auxiliary, true) => Action::FocusForm(Field),
                    (Auxiliary, false) => Action::FocusForm(Cancel),
                };
            }
            if focus != Field {
                return match key.code {
                    KeyCode::Left | KeyCode::Right if buttons => {
                        Action::FocusForm(if focus == Cancel { Submit } else { Cancel })
                    }
                    KeyCode::Esc => Action::ModalCancel,
                    KeyCode::Enter | KeyCode::Char(' ') if focus == Cancel => Action::ModalCancel,
                    KeyCode::Enter | KeyCode::Char(' ') if focus == Auxiliary => {
                        if matches!(modal, ModalState::BackupRestore { .. }) {
                            Action::InspectBackupArchive
                        } else {
                            Action::ToggleClearProfileAgeKey
                        }
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => Action::ModalConfirm,
                    KeyCode::Char('s' | 'S')
                        if yaml && key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        Action::ModalConfirm
                    }
                    _ => Action::Noop,
                };
            }
        }
        return map_modal_key(modal, key);
    }

    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('p' | 'P'))
        && state.recording.is_none()
    {
        return Action::OpenCommandPalette;
    }

    // 行内搜索输入模式。
    if state.is_searching() {
        return map_search_input_key(key);
    }

    if state.active_tab == Tab::Tools
        && state.tools.subpage == ToolsSubpage::Keybindings
        && state.recording.is_some()
    {
        return match key.code {
            KeyCode::Esc => Action::CancelShortcut,
            KeyCode::Delete | KeyCode::Backspace => Action::BindShortcut(String::new()),
            _ => Action::BindShortcut(
                crate::preferences::key_name(key).unwrap_or_else(|| "?".into()),
            ),
        };
    }
    if let Some(action) = state.preferences.lookup(key) {
        return action;
    }
    // Ctrl 组合全局快捷键。
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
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
        KeyCode::Char('R') if is_override_editor_active(state) => return Action::ReloadOverrides,
        KeyCode::Char('r') if !is_override_editor_active(state) => {
            return Action::RefreshCurrentView;
        }
        KeyCode::Esc => return Action::DismissOverlay,
        KeyCode::Char('q') => return Action::Quit,
        _ => {}
    }

    // 页面专属快捷键。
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
        ModalState::NodeSync(dialog) => {
            use crate::node_sync::NodeAction::*;
            Action::NodeSync(match key.code {
                KeyCode::Esc => Back,
                KeyCode::Enter => Open,
                KeyCode::Up => Move(-1),
                KeyCode::Down => Move(1),
                KeyCode::PageUp => Move(-8),
                KeyCode::PageDown => Move(8),
                KeyCode::Home => Home,
                KeyCode::End => End,
                KeyCode::Backspace => Erase,
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => Clear,
                KeyCode::Char(_)
                    if key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    return Action::Noop;
                }
                KeyCode::Char(c) if dialog.cursor.searching => Text(c),
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Right | KeyCode::Left => Focus,
                KeyCode::Char('y') if dialog.confirming => Confirm,
                KeyCode::Char('n') if dialog.confirming => Back,
                KeyCode::Char('j') => Move(1),
                KeyCode::Char('k') => Move(-1),
                KeyCode::Char('K') => Promote,
                KeyCode::Char('J') => Demote,
                KeyCode::Char(' ') => Toggle,
                KeyCode::Char('p') => Pause,
                KeyCode::Char('u') => One,
                KeyCode::Char('U') => All,
                KeyCode::Char('a') => Sources,
                KeyCode::Char('d') => Unlink,
                KeyCode::Char('/') => Search,
                KeyCode::Char('s') => Apply,
                KeyCode::Char('r') => Reload,
                _ => return Action::Noop,
            })
        }
        ModalState::CommandPalette { .. }
            if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) =>
        {
            Action::CycleCommandScope(key.code == KeyCode::BackTab)
        }
        ModalState::CommandPalette { .. } if key.code == KeyCode::Home => Action::JumpTop,
        ModalState::CommandPalette { .. } if key.code == KeyCode::End => Action::JumpBottom,
        ModalState::TrafficRankDetail { .. }
        | ModalState::GeoUrlEdit { .. }
        | ModalState::LogExport { .. }
        | ModalState::CommandPalette { .. } => {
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
        ModalState::ImportProfile { .. } | ModalState::DnsQuery { .. } => {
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
        ModalState::EditPort { .. }
        | ModalState::EditUpdateInterval { .. }
        | ModalState::MitmExportCa { .. }
        | ModalState::MitmEditHostname { .. }
        | ModalState::MitmRunScript { .. }
        | ModalState::TailnetEditField { .. }
        | ModalState::EditConfigOverride { .. } => {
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
        ModalState::LoadingProfile { .. } => {
            if key.code == KeyCode::Esc {
                Action::ModalCancel
            } else {
                Action::Noop
            }
        }
        ModalState::EditOverridesYaml { .. } => {
            use crate::editor::Edit;
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                return match key.code {
                    KeyCode::Char('s') | KeyCode::Char('S') => Action::ModalConfirm,
                    KeyCode::Home => Action::EditYaml(Edit::First),
                    KeyCode::End => Action::EditYaml(Edit::Last),
                    KeyCode::Char('u') => Action::InputClear,
                    _ => Action::Noop,
                };
            }
            match key.code {
                KeyCode::Esc => Action::ModalCancel,
                KeyCode::Enter => Action::InputChar('\n'),
                KeyCode::Up => Action::EditYaml(Edit::Vertical(-1)),
                KeyCode::Down => Action::EditYaml(Edit::Vertical(1)),
                KeyCode::Left => Action::EditYaml(Edit::Left),
                KeyCode::Right => Action::EditYaml(Edit::Right),
                KeyCode::Home => Action::EditYaml(Edit::Home),
                KeyCode::End => Action::EditYaml(Edit::End),
                KeyCode::Delete => Action::EditYaml(Edit::Delete),
                KeyCode::PageUp => Action::EditYaml(Edit::Page(-1)),
                KeyCode::PageDown => Action::EditYaml(Edit::Page(1)),
                KeyCode::Backspace => Action::InputBackspace,
                KeyCode::Char(ch) => Action::InputChar(ch),
                _ => Action::Noop,
            }
        }
        ModalState::BackupExport { focus, .. } => {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('u') {
                return Action::InputClear;
            }
            match key.code {
                KeyCode::Esc => Action::ModalCancel,
                KeyCode::Enter => Action::ModalConfirm,
                KeyCode::Tab | KeyCode::Down => Action::ModalSwitchField,
                KeyCode::BackTab | KeyCode::Up => Action::MoveUp,
                KeyCode::Char(' ') => match focus {
                    BackupExportField::ScopeProfiles => {
                        Action::ToggleBackupScope(BackupScopeTarget::Profiles)
                    }
                    BackupExportField::ScopeOverrides => {
                        Action::ToggleBackupScope(BackupScopeTarget::Overrides)
                    }
                    BackupExportField::ScopeSettings => {
                        Action::ToggleBackupScope(BackupScopeTarget::DaemonSettings)
                    }
                    BackupExportField::Path => Action::InputChar(' '),
                },
                KeyCode::Backspace => Action::InputBackspace,
                KeyCode::Char(ch) if *focus == BackupExportField::Path => Action::InputChar(ch),
                _ => Action::Noop,
            }
        }
        ModalState::BackupRestore { focus, .. } => {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('u') {
                return Action::InputClear;
            }
            match key.code {
                KeyCode::Esc => Action::ModalCancel,
                KeyCode::Enter => Action::ModalConfirm,
                KeyCode::Tab | KeyCode::Down => Action::ModalSwitchField,
                KeyCode::BackTab | KeyCode::Up => Action::MoveUp,
                KeyCode::Left | KeyCode::Right if *focus == BackupRestoreField::Strategy => {
                    Action::ToggleRestoreStrategy
                }
                KeyCode::Char(' ') => match focus {
                    BackupRestoreField::ScopeProfiles => {
                        Action::ToggleBackupScope(BackupScopeTarget::Profiles)
                    }
                    BackupRestoreField::ScopeOverrides => {
                        Action::ToggleBackupScope(BackupScopeTarget::Overrides)
                    }
                    BackupRestoreField::ScopeSettings => {
                        Action::ToggleBackupScope(BackupScopeTarget::DaemonSettings)
                    }
                    BackupRestoreField::Strategy => Action::ToggleRestoreStrategy,
                    BackupRestoreField::Path => Action::InputChar(' '),
                },
                KeyCode::Char('v') if *focus != BackupRestoreField::Path => {
                    Action::InspectBackupArchive
                }
                KeyCode::Backspace => Action::InputBackspace,
                KeyCode::Char(ch) if *focus == BackupRestoreField::Path => Action::InputChar(ch),
                _ => Action::Noop,
            }
        }
        ModalState::TailnetPeerDetail { peer_id } => match key.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => Action::ModalCancel,
            KeyCode::Char('p') => Action::PingTailnetPeerById(peer_id.clone()),
            KeyCode::Char('x') | KeyCode::Char(' ') => {
                Action::ToggleTailnetExitNodeById(peer_id.clone())
            }
            _ => Action::Noop,
        },
        ModalState::TailnetLoginUrl { .. } => match key.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => Action::ModalCancel,
            KeyCode::Char('l') => Action::RequestTailnetLogin,
            _ => Action::Noop,
        },
        ModalState::Confirm { focus_confirm, .. } => match key.code {
            KeyCode::Up => Action::MoveUp,
            KeyCode::Down => Action::MoveDown,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::PageUp => Action::PageUp,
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
        ModalState::Help { .. }
        | ModalState::TrafficItemDetail { .. }
        | ModalState::LogDetail { .. }
        | ModalState::RuleSetPreview { .. }
        | ModalState::MemoryDetail { .. }
        | ModalState::ProfileDetail { .. }
        | ModalState::ServiceStatusDetail { .. } => match key.code {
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
        ModalState::ProxyGroupPicker { .. } => match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Action::ModalCancel,
            KeyCode::Up | KeyCode::Char('k') => Action::MoveUp,
            KeyCode::Down | KeyCode::Char('j') => Action::MoveDown,
            KeyCode::Home | KeyCode::Char('g') => Action::JumpTop,
            KeyCode::End | KeyCode::Char('G') => Action::JumpBottom,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::Enter => Action::ModalConfirm,
            _ => Action::Noop,
        },
        ModalState::ValidationWarnings { .. } | ModalState::ProfilePreview { .. } => {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => Action::ModalCancel,
                KeyCode::Up | KeyCode::Char('k') => Action::MoveUp,
                KeyCode::Down | KeyCode::Char('j') => Action::MoveDown,
                KeyCode::PageUp => Action::PageUp,
                KeyCode::PageDown => Action::PageDown,
                KeyCode::Home | KeyCode::Char('g') => Action::JumpTop,
                KeyCode::End | KeyCode::Char('G') => Action::JumpBottom,
                _ => Action::Noop,
            }
        }
        ModalState::EditProfile { focus, .. } => {
            if key.code == KeyCode::PageDown {
                return Action::PageDown;
            }
            if key.code == KeyCode::PageUp {
                return Action::PageUp;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('u') {
                return Action::InputClear;
            }
            match key.code {
                KeyCode::Esc => Action::ModalCancel,
                KeyCode::Enter => Action::ModalConfirm,
                KeyCode::Tab | KeyCode::Down => Action::ModalSwitchField,
                KeyCode::BackTab | KeyCode::Up => Action::MoveUp,
                KeyCode::Char(' ') if *focus == EditProfileField::AutoUpdate => {
                    Action::CycleProfileAutoUpdate
                }
                KeyCode::Backspace => Action::InputBackspace,
                KeyCode::Char(ch) if *focus != EditProfileField::AutoUpdate => {
                    Action::InputChar(ch)
                }
                _ => Action::Noop,
            }
        }
        ModalState::ExportProfile { .. } => {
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
        Tab::Dashboard => match key.code {
            KeyCode::Char('a') => Action::OpenImportProfileModal {
                prefer_local_file: false,
            },
            KeyCode::Char('f') => Action::ToggleExitFlag,
            KeyCode::Char('e') => Action::ToggleLanguage,
            KeyCode::Char('M') => Action::OpenMemoryDetailModal,
            KeyCode::Char('P') => Action::OpenProfileDetailModal,
            KeyCode::Char('S') => Action::OpenServiceStatusModal,
            KeyCode::Char('i') => Action::RefreshExitIp,
            KeyCode::Char('y') => Action::ToggleSystemProxy,
            KeyCode::Char('u') => Action::UpdateActiveProfile,
            KeyCode::Char('E') => Action::ToggleEngine,
            KeyCode::Char('T') | KeyCode::Char(' ') => Action::ToggleTun,
            KeyCode::Char('L') => Action::ToggleAllowLan,
            KeyCode::Char('p') => Action::RefreshProbes,
            _ => Action::Noop,
        },
        Tab::Proxies => match key.code {
            KeyCode::Char('[') => Action::PrevProxyGroup,
            KeyCode::Char(']') => Action::NextProxyGroup,
            KeyCode::Char('L') => Action::LocateActiveProxy,
            KeyCode::Char('t') => Action::TestSelectedProxyDelay,
            KeyCode::Char('T') => Action::TestCurrentGroupDelays,
            KeyCode::Char('u') => Action::UnfixCurrentGroup,
            KeyCode::Char('s') => Action::CycleProxySort,
            KeyCode::Char('v') => Action::ToggleProxiesViewMode,
            KeyCode::Char('d') => Action::CycleProxiesLayout,
            KeyCode::Char('c') => Action::CycleProxiesCardSize,
            KeyCode::Char('H') => Action::ToggleHideTimeoutProxies,
            KeyCode::Char('p') => Action::OpenProxyGroupPicker,
            _ => Action::Noop,
        },
        Tab::Profiles => match key.code {
            KeyCode::Char('n') => Action::OpenNodeSync(Some(state.profiles.selected)),
            KeyCode::Char('a') => Action::OpenImportProfileModal {
                prefer_local_file: false,
            },
            KeyCode::Char('u') => Action::UpdateSelectedProfile,
            KeyCode::Char('U') => Action::UpdateAllProfiles,
            KeyCode::Char('v') => Action::ValidateSelectedProfile,
            KeyCode::Char('d') => Action::RequestDeleteSelectedProfile,
            KeyCode::Char('e') => Action::OpenEditProfileModal,
            KeyCode::Char('E') => Action::OpenProfileExtension,
            KeyCode::Char('S') => Action::ShowProfileLinks,
            KeyCode::Char('p') => Action::RequestPreviewSelectedProfile,
            KeyCode::Char('x') => Action::OpenExportProfileModal,
            KeyCode::Char('K') | KeyCode::Char('[') => Action::MoveProfileOrder(-1),
            KeyCode::Char('J') | KeyCode::Char(']') => Action::MoveProfileOrder(1),
            _ => Action::Noop,
        },
        Tab::Requests => match key.code {
            KeyCode::Char('x') => Action::CloseSelectedConnection,
            KeyCode::Char('X') => Action::RequestCloseAllConnections,
            KeyCode::Char('s') => Action::CycleConnectionSort,
            KeyCode::Char('b') => Action::ToggleConnectionHistory,
            KeyCode::Char(' ') => Action::ToggleConnectionsPause,
            KeyCode::Char('n') => Action::OpenDnsQueryModal,
            KeyCode::Char('i') => Action::ToggleRequestsDetail,
            KeyCode::Char('c') => Action::ClearRequestsFilter,
            _ => Action::Noop,
        },
        Tab::Traffic => match key.code {
            KeyCode::Left => Action::StepTrafficBucket(-1),
            KeyCode::Right => Action::StepTrafficBucket(1),
            KeyCode::Backspace => Action::ClearTrafficBucket,
            KeyCode::Char('a') => {
                Action::OpenTrafficRankDetail(crate::action::TrafficRankDimension::Apps)
            }
            KeyCode::Char('d') => {
                Action::OpenTrafficRankDetail(crate::action::TrafficRankDimension::Domains)
            }
            KeyCode::Char('n') => {
                Action::OpenTrafficRankDetail(crate::action::TrafficRankDimension::Nodes)
            }
            KeyCode::Char('v') => Action::CycleTrafficRange,
            KeyCode::Char('[') => Action::TrafficPeriodPrev,
            KeyCode::Char(']') => Action::TrafficPeriodNext,
            _ => Action::Noop,
        },
        Tab::Tools => match state.tools.subpage {
            ToolsSubpage::Theme => match key.code {
                KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Right => Action::CyclePalette,
                KeyCode::Char('d') => Action::ToggleToday,
                KeyCode::Char('c') => Action::SetDensity(state.preferences.density.next()),
                KeyCode::Char('f') => Action::SetRefreshMode(state.preferences.refresh_mode.next()),
                _ => Action::Noop,
            },
            ToolsSubpage::About => match key.code {
                KeyCode::Char('u') => Action::CheckRelease,
                KeyCode::Char('e') => Action::CopyEnv,
                KeyCode::Enter | KeyCode::Char(' ') => state.about_action(),
                _ => Action::Noop,
            },
            ToolsSubpage::Keybindings
                if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) =>
            {
                Action::ChooseShortcut(
                    state
                        .tools
                        .info_scroll
                        .min(crate::preferences::SHORTCUTS.len() - 1),
                )
            }
            ToolsSubpage::Logs => match key.code {
                KeyCode::Char('e') => Action::OpenLogExportModal,
                KeyCode::Char('L') => Action::CycleCoreLogLevel,
                KeyCode::Char(' ') => Action::ToggleLogsPause,
                KeyCode::Char('f') => Action::CycleLogMinLevel,
                KeyCode::Char('c') => Action::ClearLogs,
                _ => Action::Noop,
            },
            ToolsSubpage::Dns => match key.code {
                KeyCode::Char('n') => Action::OpenDnsQueryModal,
                KeyCode::Char('f') => Action::FlushAllCaches,
                KeyCode::Char('h') | KeyCode::Left => Action::CycleDnsTab { forward: false },
                KeyCode::Char('l') | KeyCode::Right => Action::CycleDnsTab { forward: true },
                KeyCode::Char(' ') => Action::ToggleCurrentToolItem,
                KeyCode::Char('r') | KeyCode::Backspace | KeyCode::Delete => {
                    Action::ResetSelectedOverride
                }
                KeyCode::Char('s') => Action::SaveConfigOverrides,
                KeyCode::Char('y') => Action::OpenOverridesYamlModal,
                _ => Action::Noop,
            },
            ToolsSubpage::Resources => match key.code {
                KeyCode::Char(c @ ('a' | 'i'))
                    if state.tools.resources_tab == ResourcesTab::Providers =>
                {
                    Action::OpenProviderEditor(c == 'a')
                }
                KeyCode::Char('U') => Action::UpdateAllResources,
                KeyCode::Char('p') if state.tools.resources_tab == ResourcesTab::Providers => {
                    Action::PreviewSelectedProvider
                }
                KeyCode::Char('a') if state.tools.resources_tab == ResourcesTab::Geo => {
                    Action::ToggleGeoAutoUpdate
                }
                KeyCode::Char('i') if state.tools.resources_tab == ResourcesTab::Geo => {
                    Action::CycleGeoUpdateInterval
                }
                KeyCode::Char('e') if state.tools.resources_tab == ResourcesTab::Geo => {
                    Action::OpenGeoUrlEdit(
                        cordtui_domain::GeoAssetKind::ALL[state.tools.geo_selected],
                    )
                }
                KeyCode::Char(' ') => Action::ToggleCurrentToolItem,
                KeyCode::Char('g') => Action::UpdateGeo,
                KeyCode::Char('u') if state.tools.resources_tab == ResourcesTab::Providers => {
                    Action::UpdateSelectedProvider
                }
                KeyCode::Char('t') if state.tools.resources_tab == ResourcesTab::Providers => {
                    Action::HealthcheckSelectedProvider
                }
                _ => Action::Noop,
            },
            ToolsSubpage::Network => match key.code {
                KeyCode::Char(' ') => Action::ToggleCurrentToolItem,
                KeyCode::Char('f') => Action::FlushAllCaches,
                KeyCode::Char('g') => Action::UpdateGeo,
                KeyCode::Char('r') | KeyCode::Backspace | KeyCode::Delete => {
                    Action::ResetSelectedOverride
                }
                KeyCode::Char('s') => Action::SaveConfigOverrides,
                KeyCode::Char('y') => Action::OpenOverridesYamlModal,
                _ => Action::Noop,
            },
            ToolsSubpage::General
            | ToolsSubpage::Tun
            | ToolsSubpage::Sniffer
            | ToolsSubpage::Ntp => match key.code {
                KeyCode::Char(' ') => Action::ToggleCurrentToolItem,
                KeyCode::Char('r') | KeyCode::Backspace | KeyCode::Delete => {
                    Action::ResetSelectedOverride
                }
                KeyCode::Char('s') => Action::SaveConfigOverrides,
                KeyCode::Char('y') => Action::OpenOverridesYamlModal,
                _ => Action::Noop,
            },
            ToolsSubpage::Menu => match key.code {
                KeyCode::Char(' ') => Action::ToggleCurrentToolItem,
                KeyCode::Char('f') => Action::FlushAllCaches,
                KeyCode::Char('g') => Action::UpdateGeo,
                _ => Action::Noop,
            },
            ToolsSubpage::Tailscale => match key.code {
                KeyCode::Char(' ') => Action::ToggleCurrentToolItem,
                KeyCode::Char('v') | KeyCode::Char('[') | KeyCode::Char(']') => {
                    Action::ToggleTailnetTab
                }
                KeyCode::Char('e') => Action::ToggleTailnetEnable,
                KeyCode::Char('c') => Action::ClearTailnetExitNode,
                KeyCode::Char('p') => Action::PingSelectedTailnetPeer,
                KeyCode::Char('l') => Action::RequestTailnetLogin,
                KeyCode::Char('u') => Action::OpenTailnetLoginUrlModal,
                KeyCode::Char('o') => Action::RequestTailnetLogout,
                KeyCode::Char('x') => Action::ToggleCurrentToolItem,
                _ => Action::Noop,
            },
            ToolsSubpage::MitmCapture => match key.code {
                KeyCode::Char(' ') => Action::ToggleMitmCapture,
                KeyCode::Char('e') => Action::RequestToggleMitmEnable,
                _ => Action::Noop,
            },
            ToolsSubpage::MitmCertificate => match key.code {
                KeyCode::Char('g') => Action::RequestGenerateMitmCa,
                KeyCode::Char('x') => Action::OpenMitmExportCaModal,
                KeyCode::Char('c') => Action::CheckMitmTrust,
                _ => Action::Noop,
            },
            ToolsSubpage::MitmModules => match key.code {
                KeyCode::Char('u') => Action::FetchMitmModules(None),
                KeyCode::Char('U') => Action::FetchMitmModules(None),
                KeyCode::Char('s') => Action::OpenMitmRunScriptModal,
                KeyCode::Char('r') => Action::LoadMitmModules,
                _ => Action::Noop,
            },
            ToolsSubpage::MitmHostnames => match key.code {
                KeyCode::Char('a') => Action::OpenMitmAddHostnameModal,
                KeyCode::Char('e') => Action::OpenMitmEditHostnameModal,
                KeyCode::Char('d') => Action::DeleteSelectedMitmHostname,
                KeyCode::Char('v') => Action::ValidateMitmHostnames,
                KeyCode::Char('K') => Action::MoveMitmHostname { delta: -1 },
                KeyCode::Char('J') => Action::MoveMitmHostname { delta: 1 },
                _ => Action::Noop,
            },
            ToolsSubpage::MitmOptions => match key.code {
                KeyCode::Char(' ') => Action::ToggleCurrentToolItem,
                _ => Action::Noop,
            },
            ToolsSubpage::Backup => match key.code {
                KeyCode::Char('e') => Action::OpenBackupExportModal,
                KeyCode::Char('i') => Action::OpenBackupRestoreModal,
                _ => Action::Noop,
            },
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
                MouseTarget::TrafficBucketBar(i) => Action::ToggleTrafficBucket(*i),
                MouseTarget::TrafficClearBucketButton => Action::ClearTrafficBucket,
                MouseTarget::TrafficRankItemRow { dimension, name } => {
                    Action::OpenTrafficItemDetail {
                        dimension: *dimension,
                        name: name.clone(),
                    }
                }
                MouseTarget::TrafficRankModalRow(i) => Action::SelectTrafficRankModalRow {
                    index: *i,
                    activate: true,
                },
                MouseTarget::ToolsProviderEditor(template) => Action::OpenProviderEditor(*template),
                MouseTarget::ToolsProviderPreview(i) => Action::PreviewProviderByIndex(*i),
                MouseTarget::ToolsUpdateAllResourcesButton => Action::UpdateAllResources,
                MouseTarget::ToolsGeoRow(i) => Action::SelectGeoRow(*i),
                MouseTarget::ToolsGeoUpdate(k) => Action::UpdateGeoItem(*k),
                MouseTarget::ToolsGeoEditUrl(k) => Action::OpenGeoUrlEdit(*k),
                MouseTarget::ToolsGeoResetUrl(k) => Action::ResetGeoUrl(*k),
                MouseTarget::ToolsGeoToggleAutoUpdate => Action::ToggleGeoAutoUpdate,
                MouseTarget::ToolsGeoCycleInterval => Action::CycleGeoUpdateInterval,
                MouseTarget::LogExactLevelFilter(l) => Action::SetLogExactLevel(*l),
                MouseTarget::LogsCoreLevelButton => Action::CycleCoreLogLevel,
                MouseTarget::LogsExportButton => Action::OpenLogExportModal,
                MouseTarget::LogEntryRow(i) => Action::SelectLogRow {
                    index: *i,
                    open_detail: true,
                },
                MouseTarget::Palette(p) => Action::SetPalette(*p),
                MouseTarget::Density(d) => Action::SetDensity(*d),
                MouseTarget::RefreshMode(mode) => Action::SetRefreshMode(*mode),
                MouseTarget::ToggleExitFlag => Action::ToggleExitFlag,
                MouseTarget::ShowToday(today) => Action::ShowToday(*today),
                MouseTarget::Shortcut(i) => Action::ChooseShortcut(*i),
                MouseTarget::CopyEnv => Action::CopyEnv,
                MouseTarget::CheckRelease => Action::CheckRelease,
                MouseTarget::ToggleAutoCheck if is_double => Action::Noop,
                MouseTarget::ToggleAutoCheck => Action::ToggleAutoCheck,
                MouseTarget::Upgrade(scope) => Action::RequestUpgrade(*scope),
                MouseTarget::ModalBackdrop => Action::DismissOverlay,
                MouseTarget::ModalBody | MouseTarget::ModalScrollable => Action::Noop,
                MouseTarget::YamlLine { line, x, offset } => {
                    Action::EditYaml(crate::editor::Edit::Point {
                        line: *line,
                        column: offset + usize::from(mouse.column.saturating_sub(*x)),
                    })
                }
                // 弹窗可能恰好盖住上一次点击的位置，第二次按下不能代替确认。
                MouseTarget::ModalConfirm if is_double => Action::Noop,
                MouseTarget::FormInput => Action::FocusForm(crate::action::FormFocus::Field),
                MouseTarget::ModalConfirm => Action::ModalConfirm,
                MouseTarget::ModalCancel => Action::ModalCancel,
                MouseTarget::CommandPaletteRow(idx) => Action::ModalSelectCommand(*idx),
                MouseTarget::CommandScope(scope) => Action::FilterCommands(*scope),
                MouseTarget::ImportNameInput => Action::SelectImportField(ImportField::Name),
                MouseTarget::ImportSourceInput => Action::SelectImportField(ImportField::Source),
                MouseTarget::DnsQueryInput(field) => Action::SelectDnsQueryField(*field),

                // 全局侧边栏与顶/底栏
                MouseTarget::Tab(tab) => Action::SwitchTab(*tab),
                MouseTarget::RefreshButton => Action::RefreshCurrentView,
                MouseTarget::ToggleLanguageButton => Action::ToggleLanguage,
                MouseTarget::HelpButton => Action::ToggleHelpModal,
                MouseTarget::CommandPaletteButton => Action::OpenCommandPalette,
                MouseTarget::QuitButton => Action::Quit,

                // Dashboard 4 行卡片交互
                MouseTarget::OverviewToggleEngine => Action::ToggleEngine,
                MouseTarget::OverviewRefreshExitIp => Action::RefreshExitIp,
                MouseTarget::ModeOption(mode) => Action::SetMode(*mode),
                MouseTarget::SystemProxyToggle => Action::ToggleSystemProxy,
                MouseTarget::OverviewAllowLanToggle => Action::ToggleAllowLan,
                MouseTarget::OverviewTunToggle => Action::ToggleTun,
                MouseTarget::OverviewUpdateActiveProfile => Action::UpdateActiveProfile,
                MouseTarget::OverviewRefreshProbes => Action::RefreshServiceProbes,
                MouseTarget::OverviewProfileCard => Action::OpenProfileDetailModal,
                MouseTarget::OverviewServicesCard => Action::OpenServiceStatusModal,
                MouseTarget::OverviewMemoryCard => Action::OpenMemoryDetailModal,
                MouseTarget::OverviewReleaseMemoryButton => Action::ReleaseCoreMemory,
                MouseTarget::OverviewRefreshMemoryDetailButton => Action::RefreshCoreMemoryDetail,
                MouseTarget::OverviewRetestService(idx) => Action::RetestServiceProbe(*idx),
                MouseTarget::OverviewGroupsScrollPrev => Action::ScrollDashboardGroups(-1),
                MouseTarget::OverviewGroupsScrollNext => Action::ScrollDashboardGroups(1),
                MouseTarget::DashboardActivityTab(tab) => Action::SetDashboardActivityTab(*tab),
                MouseTarget::OverviewConnectionsCard => Action::JumpToRequests { dns_tab: false },
                MouseTarget::OverviewDnsCard => Action::JumpToRequests { dns_tab: true },
                MouseTarget::OverviewProxyGroupCard(group) => {
                    Action::JumpToProxyGroup(group.clone())
                }

                // Proxies：单击节点卡片即选中并立即切换，单击延迟数字仅单测该节点
                MouseTarget::ProxiesTestAllButton => Action::TestCurrentGroupDelays,
                MouseTarget::ProxiesLocateButton => Action::LocateActiveProxy,
                MouseTarget::ProxiesSortButton => Action::CycleProxySort,
                MouseTarget::ProxiesSearchButton => Action::EnterSearch,
                MouseTarget::ProxiesUnfixButton => Action::UnfixCurrentGroup,
                MouseTarget::ProxiesViewModeButton => Action::ToggleProxiesViewMode,
                MouseTarget::ProxiesLayoutButton => Action::CycleProxiesLayout,
                MouseTarget::ProxiesCardSizeButton => Action::CycleProxiesCardSize,
                MouseTarget::ProxiesHideTimeoutButton => Action::ToggleHideTimeoutProxies,
                MouseTarget::ProxiesGroupPickerButton => Action::OpenProxyGroupPicker,
                MouseTarget::ProxyGroupPickerRow(index) => Action::PickProxyGroup(*index),
                MouseTarget::ProxyGroupRow(index) => Action::SelectProxyGroup { index: *index },
                MouseTarget::ProxyGroupHeaderToggle(index) => {
                    Action::ToggleProxyGroupCollapsed { index: *index }
                }
                MouseTarget::ProxyGroupLocate(group_index) => Action::LocateProxyInGroup {
                    group_index: *group_index,
                },
                MouseTarget::ProxyGroupTest(index) => {
                    Action::TestProxyGroupByIndex { index: *index }
                }
                MouseTarget::ProxyNodeRow(index) => Action::SelectProxyNode {
                    index: *index,
                    activate: true,
                },
                MouseTarget::ProxyGroupNodeRow {
                    group_index,
                    node_index,
                } => Action::SelectProxyInGroup {
                    group_index: *group_index,
                    node_index: *node_index,
                    activate: true,
                },
                MouseTarget::ProxyNodeDelayButton {
                    group_index,
                    node_index,
                } => Action::TestProxyNodeDelay {
                    group_index: *group_index,
                    node_index: *node_index,
                },

                // Profiles
                MouseTarget::ProfilesImportButton => Action::OpenImportProfileModal {
                    prefer_local_file: false,
                },
                MouseTarget::ProfilesImportFileButton => Action::OpenImportProfileModal {
                    prefer_local_file: true,
                },
                MouseTarget::ProfilesUpdateAllButton => Action::UpdateAllProfiles,
                MouseTarget::ProfilesValidateButton => Action::ValidateSelectedProfile,
                MouseTarget::NodeSync(action) => Action::NodeSync(*action),
                MouseTarget::ProfileNodeSync(index) => Action::OpenNodeSync(Some(*index)),
                MouseTarget::ProfileActivate(index) => Action::SelectProfile {
                    index: *index,
                    activate: true,
                },
                MouseTarget::ProfileRow(index) => Action::SelectProfile {
                    index: *index,
                    activate: is_double,
                },
                MouseTarget::ProfileCardUpdate(index) => Action::UpdateProfileByIndex(*index),
                MouseTarget::ProfileCardValidate(index) => Action::ValidateProfileByIndex(*index),
                MouseTarget::ProfileCardDelete(index) => {
                    Action::RequestDeleteProfileByIndex(*index)
                }
                MouseTarget::ProfileEditButton => Action::OpenEditProfileModal,
                MouseTarget::ProfileExtensionButton => Action::OpenProfileExtension,
                MouseTarget::ProfileLinksButton => Action::ShowProfileLinks,
                MouseTarget::ProfilePreviewButton => Action::RequestPreviewSelectedProfile,
                MouseTarget::ProfileExportButton => Action::OpenExportProfileModal,
                MouseTarget::ProfileMoveUpButton => Action::MoveProfileOrder(-1),
                MouseTarget::ProfileMoveDownButton => Action::MoveProfileOrder(1),
                MouseTarget::EditProfileInput(field) => {
                    if *field == EditProfileField::AutoUpdate {
                        Action::CycleProfileAutoUpdate
                    } else {
                        Action::SelectEditProfileField(*field)
                    }
                }
                MouseTarget::EditProfileClearAgeKey => Action::ToggleClearProfileAgeKey,

                // Requests
                MouseTarget::RequestsLeftTab(tab) => Action::SetRequestsLeftTab(*tab),
                MouseTarget::RequestsNewDnsQueryButton => Action::OpenDnsQueryModal,
                MouseTarget::RequestsHotHostSort(by_traffic) => {
                    Action::SetHotHostsSortByTraffic(*by_traffic)
                }
                MouseTarget::RequestsHotHostRow(host) => Action::FilterRequestsByHost(host.clone()),
                MouseTarget::RequestsHttpRow(index) => Action::SelectHttpExchange { index: *index },
                MouseTarget::RequestsToggleDetailButton => Action::ToggleRequestsDetail,
                MouseTarget::RequestsFilterByHost(host) => {
                    Action::FilterRequestsByHost(host.clone())
                }
                MouseTarget::RequestsClearFilterButton => Action::ClearRequestsFilter,
                MouseTarget::RequestsJumpRelatedConnection {
                    connection_id,
                    host,
                } => Action::JumpToRelatedConnection {
                    connection_id: *connection_id,
                    host: host.clone(),
                },
                MouseTarget::RequestsLoadHttpBody { id, response } => {
                    Action::LoadMitmExchangeBody {
                        id: *id,
                        response: *response,
                    }
                }
                MouseTarget::ConnectionsSortButton => Action::CycleConnectionSort,
                MouseTarget::ConnectionHistoryButton => Action::ToggleConnectionHistory,
                MouseTarget::ConnectionsPauseButton => Action::ToggleConnectionsPause,
                MouseTarget::ConnectionsSearchButton => Action::EnterSearch,
                MouseTarget::ConnectionsCloseAllButton => Action::RequestCloseAllConnections,
                MouseTarget::ConnectionCloseSelectedButton => Action::CloseSelectedConnection,
                MouseTarget::ConnectionRow(index) => Action::SelectConnection { index: *index },
                MouseTarget::DnsRecordRow(index) => Action::SelectDnsRecord { index: *index },

                // Traffic
                MouseTarget::TrafficRangeOption(range) => Action::SetTrafficRange(*range),
                MouseTarget::TrafficPeriodPrev => Action::TrafficPeriodPrev,
                MouseTarget::TrafficPeriodNext => Action::TrafficPeriodNext,
                MouseTarget::TrafficRankDetailButton(dim) => Action::OpenTrafficRankDetail(*dim),

                // Tools
                MouseTarget::ToolsBackButton => Action::ToolsBackToMenu,
                MouseTarget::ToolsMenuRow(index) => Action::SelectToolsMenuRow {
                    index: *index,
                    activate: true,
                },
                MouseTarget::ToolsLanguageOption(lang) => Action::SetLanguage(*lang),
                MouseTarget::ToolsResourcesTab(tab) => Action::SetResourcesTab(*tab),
                MouseTarget::ToolsModeOption(mode) => Action::SetMode(*mode),
                MouseTarget::ToolsNetworkRow(index) => Action::SelectNetworkRow {
                    index: *index,
                    activate: true,
                },
                MouseTarget::ToolsRuleRow(index) => Action::SelectRuleRow {
                    index: *index,
                    activate: true,
                },
                MouseTarget::ToolsProviderRow(index) => Action::SelectProviderRow { index: *index },
                MouseTarget::ToolsProviderUpdate(index) => Action::UpdateProviderByIndex(*index),
                MouseTarget::ToolsProviderHealthcheck(index) => {
                    Action::HealthcheckProviderByIndex(*index)
                }
                MouseTarget::ToolsFlushCacheButton => Action::FlushAllCaches,
                MouseTarget::ToolsFlushDnsButton => Action::FlushDnsCache,
                MouseTarget::ToolsFlushFakeipButton => Action::FlushFakeipCache,
                MouseTarget::ToolsUpdateGeoButton => Action::UpdateGeo,
                MouseTarget::ToolsReloadActiveProfileButton => Action::ReloadActiveProfile,
                MouseTarget::ToolsUpdateAllProfilesButton => Action::UpdateAllProfiles,

                // Tools -> Logs
                MouseTarget::LogLevelFilter(level) => Action::SetLogMinLevel(*level),
                MouseTarget::LogsPauseButton => Action::ToggleLogsPause,
                MouseTarget::LogsSearchButton => Action::EnterSearch,
                MouseTarget::LogsClearButton => Action::ClearLogs,

                // Tools -> Tailscale & MITM
                MouseTarget::ToolsTailnetTab(tab) => Action::SwitchTailnetTab(*tab),
                MouseTarget::ToolsTailnetToggleEnableButton => Action::ToggleTailnetEnable,
                MouseTarget::ToolsTailnetLoginButton => Action::RequestTailnetLogin,
                MouseTarget::ToolsTailnetLoginUrlButton => Action::OpenTailnetLoginUrlModal,
                MouseTarget::ToolsTailnetLogoutButton => Action::RequestTailnetLogout,
                MouseTarget::ToolsTailnetPeerRow(index) => Action::OpenTailnetPeerDetail(*index),
                MouseTarget::ToolsTailnetClearExitButton => Action::ClearTailnetExitNode,
                MouseTarget::ToolsTailnetSettingRow(index) => Action::SelectTailnetSetting {
                    index: *index,
                    activate: true,
                },
                MouseTarget::ToolsTailnetAuthKeyClearButton => Action::ClearTailnetAuthKey,
                MouseTarget::ToolsTailnetPeerPingButton(peer_id) => {
                    Action::PingTailnetPeerById(peer_id.clone())
                }
                MouseTarget::ToolsTailnetPeerToggleExitButton(peer_id) => {
                    Action::ToggleTailnetExitNodeById(peer_id.clone())
                }
                MouseTarget::ToolsMitmToggleCaptureButton => Action::ToggleMitmCapture,
                MouseTarget::ToolsMitmToggleEnableButton => Action::RequestToggleMitmEnable,
                MouseTarget::ToolsMitmGenerateCaButton => Action::RequestGenerateMitmCa,
                MouseTarget::ToolsMitmExportCaButton => Action::OpenMitmExportCaModal,
                MouseTarget::ToolsMitmCheckTrustButton => Action::CheckMitmTrust,
                MouseTarget::ToolsMitmExchangeRow(index) => Action::SelectMitmExchange(*index),
                MouseTarget::ToolsMitmModuleRow(index) => Action::SelectMitmModule(*index),
                MouseTarget::ToolsMitmFetchAllModulesButton => Action::FetchMitmModules(None),
                MouseTarget::ToolsMitmFetchSelectedModuleButton => {
                    Action::FetchMitmModules(Some(String::new()))
                }
                MouseTarget::ToolsMitmRunScriptButton => Action::OpenMitmRunScriptModal,
                MouseTarget::ToolsMitmHostnameRow(index) => Action::SelectMitmHostname(*index),
                MouseTarget::ToolsMitmAddHostnameButton => Action::OpenMitmAddHostnameModal,
                MouseTarget::ToolsMitmEditHostnameButton => Action::OpenMitmEditHostnameModal,
                MouseTarget::ToolsMitmDeleteHostnameButton => Action::DeleteSelectedMitmHostname,
                MouseTarget::ToolsMitmValidateHostnamesButton => Action::ValidateMitmHostnames,
                MouseTarget::ToolsMitmOptionRow(index) => Action::ToggleMitmOption(*index),
                MouseTarget::ToolsMitmApplyConfigButton => Action::ApplyMitmConfig,
                MouseTarget::ToolsUpdateIntervalPreset(secs) => {
                    Action::SetSubscriptionUpdateInterval(*secs)
                }
                MouseTarget::ToolsUpdateIntervalCustom => Action::OpenUpdateIntervalModal,
                MouseTarget::ToolsBackupExportButton => Action::OpenBackupExportModal,
                MouseTarget::ToolsBackupRestoreButton => Action::OpenBackupRestoreModal,
                MouseTarget::BackupExportPathInput => {
                    Action::SelectBackupExportField(BackupExportField::Path)
                }
                MouseTarget::BackupRestorePathInput => {
                    Action::SelectBackupRestoreField(BackupRestoreField::Path)
                }
                MouseTarget::BackupScopeToggle(target) => Action::ToggleBackupScope(*target),
                MouseTarget::BackupStrategyOption(strategy) => {
                    Action::SetRestoreStrategy(*strategy)
                }
                MouseTarget::BackupInspectButton => Action::InspectBackupArchive,
                MouseTarget::ToolsDnsTab(tab) => Action::SwitchDnsTab(*tab),
                MouseTarget::ToolsOverrideRow(index) => Action::SelectOverrideRow {
                    index: *index,
                    activate: true,
                },
                MouseTarget::ToolsOverrideSaveButton => Action::SaveConfigOverrides,
                MouseTarget::ToolsOverrideReloadButton => Action::ReloadOverrides,
                MouseTarget::ToolsOverrideResetButton => Action::ResetSelectedOverride,
                MouseTarget::ToolsOverrideYamlButton => Action::OpenOverridesYamlModal,
                MouseTarget::ScrollArea(_) => Action::Noop,
            }
        }
        _ => Action::Noop,
    }
}

fn is_override_editor_active(state: &AppState) -> bool {
    if state.active_tab != Tab::Tools {
        return false;
    }
    match state.tools.subpage {
        ToolsSubpage::General | ToolsSubpage::Tun | ToolsSubpage::Sniffer | ToolsSubpage::Ntp => {
            true
        }
        ToolsSubpage::Dns => state.tools.dns_tab != crate::action::DnsTab::Live,
        ToolsSubpage::Network => {
            state.tools.network_selected >= crate::state::NETWORK_RUNTIME_SETTING_COUNT
        }
        _ => false,
    }
}
