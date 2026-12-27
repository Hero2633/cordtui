//! 用合成版本和真实命中表验证升级入口，不启动安装程序。
use cordtui_domain::{CoreRuntimeInfo, UiLanguage, release::*};
use cordtui_tui::{preferences::Palette, *};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use std::time::Instant;

fn release(tag: &str) -> Check {
    let mut check = Check::default();
    check.finish(
        Ok(Release {
            tag: tag.into(),
            digests: vec![],
        }),
        state::now_unix_secs(),
    );
    check
}

fn about(lang: UiLanguage) -> AppState {
    let mut s = AppState::new(
        &TuiConfig {
            language: lang,
            ..Default::default()
        },
        true,
        Default::default(),
    );
    s.connected = true;
    s.general.mixed_port = 1080;
    s.runtime_info = Some(CoreRuntimeInfo {
        daemon_version: Some(env!("CARGO_PKG_VERSION").into()),
        ..Default::default()
    });
    s.core_version.version = "0.1.1+3".into();
    s.release_checks = [release("v1.2.0"), release("v0.1.1+10")];
    s.reduce(Action::OpenToolsSubpage(ToolsSubpage::About));
    s
}

fn draw(s: &mut AppState, size: (u16, u16)) -> (String, HitMap) {
    s.terminal_size = size;
    let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
    let mut hits = HitMap::new();
    terminal.draw(|f| render(f, s, &mut hits)).unwrap();
    let text = terminal
        .backend()
        .buffer()
        .content
        .chunks(size.0.into())
        .map(|line| line.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    (text, hits)
}

fn press(s: &mut AppState, code: KeyCode) -> Vec<Effect> {
    let action = map_key_event(s, KeyEvent::new(code, KeyModifiers::NONE));
    s.reduce(action)
}

fn click(hits: &HitMap, point: (u16, u16), tracker: &mut DoubleClickTracker) -> Action {
    map_mouse_event(
        hits,
        tracker,
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: point.0,
            row: point.1,
            modifiers: KeyModifiers::NONE,
        },
        Instant::now(),
    )
}

fn pending(s: &AppState) -> &UpgradePlan {
    let Some(ModalState::Confirm {
        action: ConfirmAction::Upgrade(plan),
        focus_confirm: false,
        ..
    }) = &s.modal
    else {
        panic!("expected confirmation with Cancel focused")
    };
    plan
}

#[test]
fn two_rows_and_all_six_actions_fit_both_languages_at_every_size() {
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        for palette in [Palette::Obsidian, Palette::Light] {
            let mut s = about(lang);
            s.preferences.palette = palette;
            for size in [
                (60, 20),
                (80, 24),
                (100, 30),
                (120, 36),
                (140, 42),
                (160, 45),
                (200, 55),
            ] {
                let (text, hits) = draw(&mut s, size);
                for word in [
                    "v1.2.0",
                    "v0.1.1+3",
                    "v0.1.1+10",
                    "cordd",
                    "GPL-3.0-or-later",
                    "github.com/Hero2633/cordtui",
                    "github.com/concord-net/concord",
                ] {
                    assert!(text.contains(word), "{size:?}: {word}\n{text}");
                }
                for target in [
                    MouseTarget::CheckRelease,
                    MouseTarget::Upgrade(UpgradeScope::Pair),
                    MouseTarget::Upgrade(UpgradeScope::Core),
                    MouseTarget::Upgrade(UpgradeScope::All),
                    MouseTarget::ToggleAutoCheck,
                    MouseTarget::CopyEnv,
                ] {
                    let pos = hits.center_of(&target).unwrap();
                    assert_eq!(hits.hit_test(pos.0, pos.1), Some(&target));
                    let action = click(&hits, pos, &mut DoubleClickTracker::new());
                    let mut next = s.clone();
                    let effects = next.reduce(action);
                    match target {
                        MouseTarget::Upgrade(scope) => {
                            let plan = pending(&next);
                            if scope == UpgradeScope::Core {
                                assert_eq!(plan.core.as_deref(), Some("v0.1.1+10"));
                            } else {
                                assert_eq!(plan.pair.as_deref(), Some("v1.2.0"));
                                assert!(plan.core.is_none());
                            }
                            let (modal, overlay) = draw(&mut next, size);
                            assert!(modal.contains("cordd"));
                            assert!(overlay.center_of(&MouseTarget::ModalConfirm).is_some());
                            assert!(overlay.center_of(&MouseTarget::ModalCancel).is_some());
                            assert_ne!(overlay.hit_test(pos.0, pos.1), Some(&target));
                            assert_ne!(
                                overlay.scroll_target(pos.0, pos.1),
                                Some(ScrollRegion::ToolsInfo)
                            );
                            press(&mut next, KeyCode::Enter);
                            assert!(next.modal.is_none() && !next.should_quit);
                        }
                        MouseTarget::CheckRelease => assert_eq!(
                            effects
                                .iter()
                                .filter(|e| matches!(e, Effect::CheckRelease(..)))
                                .count(),
                            2
                        ),
                        MouseTarget::ToggleAutoCheck => {
                            assert!(next.preferences.disable_auto_check)
                        }
                        MouseTarget::CopyEnv => assert!(next.modal.is_some()),
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
}

#[test]
fn keyboard_palette_and_mouse_share_cancel_and_revalidate_before_exit() {
    let mut s = about(UiLanguage::EnUs);
    press(&mut s, KeyCode::Right);
    press(&mut s, KeyCode::Enter);
    let plan = pending(&s).clone();
    press(&mut s, KeyCode::Enter);
    assert!(!s.should_quit && s.modal.is_none());
    press(&mut s, KeyCode::Char(':'));
    for c in "upgradeCordtui".chars() {
        press(&mut s, KeyCode::Char(c));
    }
    press(&mut s, KeyCode::Enter);
    assert_eq!(&plan, pending(&s));
    press(&mut s, KeyCode::Esc);
    assert!(s.modal.is_none() && !s.should_quit);
    let (_, hits) = draw(&mut s, (60, 20));
    let pos = hits
        .center_of(&MouseTarget::Upgrade(UpgradeScope::Pair))
        .unwrap();
    let mut tracker = DoubleClickTracker::new();
    s.reduce(click(&hits, pos, &mut tracker));
    assert_eq!(&plan, pending(&s));
    let (_, overlay) = draw(&mut s, (60, 20));
    let yes = overlay.center_of(&MouseTarget::ModalConfirm).unwrap();
    tracker.register_click(yes.0, yes.1, Instant::now());
    assert_eq!(click(&overlay, yes, &mut tracker), Action::Noop);
    s.release_checks[0] = release("v1.2.1");
    s.reduce(Action::ModalConfirm);
    assert!(!s.should_quit && s.modal.is_none());
    s.reduce(Action::RequestUpgrade(UpgradeScope::All));
    assert_eq!(pending(&s).pair.as_deref(), Some("v1.2.1"));
    press(&mut s, KeyCode::Tab);
    press(&mut s, KeyCode::Enter);
    assert!(s.should_quit && s.modal.is_none());
    s.reduce(Action::RequestUpgrade(UpgradeScope::All));
    assert!(s.modal.is_none());
}

#[test]
fn repair_cannot_downgrade_either_binary_or_reuse_failed_or_ambiguous_checks() {
    let mut s = about(UiLanguage::EnUs);
    s.runtime_info.as_mut().unwrap().daemon_version = Some("0.1.0".into());
    s.release_checks[0] = release(env!("CARGO_PKG_VERSION"));
    let (text, _) = draw(&mut s, (60, 20));
    assert!(text.contains("Pair mismatch") && text.contains("Repair pair"));
    s.reduce(Action::RequestUpgrade(UpgradeScope::Pair));
    assert!(pending(&s).pair.is_some());
    press(&mut s, KeyCode::Esc);
    s.runtime_info.as_mut().unwrap().daemon_version = Some("2.0.0".into());
    s.reduce(Action::RequestUpgrade(UpgradeScope::Pair));
    assert!(s.modal.is_none());
    s.runtime_info.as_mut().unwrap().daemon_version = None;
    let (text, _) = draw(&mut s, (60, 20));
    assert!(text.contains("Pair unconfirmed"));
    s.core_version.version = "0.1.1".into();
    s.reduce(Action::RequestUpgrade(UpgradeScope::Core));
    assert!(s.modal.is_none());
    assert!(draw(&mut s, (60, 20)).0.contains("Build unverified"));
    s.core_version.version = "0.1.0".into();
    s.release_checks[1].finish(Err(CheckError::RateLimited), state::now_unix_secs());
    let (text, _) = draw(&mut s, (60, 20));
    assert!(
        text.contains("v0.1.1+10") && text.contains("Rate limit") && text.contains("Check failed")
    );
    s.reduce(Action::RequestUpgrade(UpgradeScope::Core));
    assert!(s.modal.is_none());
    s.release_checks[1] = release("v0.1.1+10");
    s.release_checks[1].success_at = Some(1);
    s.reduce(Action::RequestUpgrade(UpgradeScope::Core));
    assert!(s.modal.is_none());
    s.release_checks[1] = release("v0.1.1+10");
    s.apply_backend_event(BackendEvent::ClientReplaced);
    assert!(draw(&mut s, (60, 20)).0.contains("Restart required"));
    s.reduce(Action::RequestUpgrade(UpgradeScope::Core));
    assert!(s.modal.is_none());
}

#[test]
fn wheel_keys_and_manual_checks_remain_available_when_automatic_checks_are_off() {
    let mut s = about(UiLanguage::EnUs);
    press(&mut s, KeyCode::End);
    press(&mut s, KeyCode::Char('k'));
    assert!(matches!(
        press(&mut s, KeyCode::Enter).as_slice(),
        [Effect::Persist(_)]
    ));
    assert!(s.preferences.disable_auto_check);
    press(&mut s, KeyCode::Home);
    s.reduce(Action::Scroll {
        region: ScrollRegion::ToolsInfo,
        delta: 3,
    });
    press(&mut s, KeyCode::Down);
    press(&mut s, KeyCode::Enter);
    assert_eq!(pending(&s).core.as_deref(), Some("v0.1.1+10"));
    press(&mut s, KeyCode::Esc);
    press(&mut s, KeyCode::Char('e'));
    assert!(matches!(s.modal, Some(ModalState::RuleSetPreview { .. })));
    press(&mut s, KeyCode::Esc);
    assert!(!press(&mut s, KeyCode::Char('u')).is_empty());
    assert!(press(&mut s, KeyCode::Char('u')).is_empty());
    assert!(s.release_checks.iter().all(|c| c.checking));
}

#[test]
fn configuration_edits_and_in_flight_writes_survive_attempted_upgrade() {
    let mut s = about(UiLanguage::EnUs);
    s.tools.config_overrides_dirty = true;
    s.reduce(Action::RequestUpgrade(UpgradeScope::Pair));
    assert!(s.tools.config_overrides_dirty && !s.should_quit && s.modal.is_none());
    s.tools.config_overrides_dirty = false;
    s.reduce(Action::RequestUpgrade(UpgradeScope::Pair));
    pending(&s);
    s.tools.config_overrides_saving = true;
    press(&mut s, KeyCode::Char('y'));
    assert!(s.tools.config_overrides_saving && !s.should_quit && s.modal.is_none());
}

#[test]
fn only_an_exact_verified_combination_can_add_the_core_to_upgrade_all() {
    let mut s = about(UiLanguage::EnUs);
    s.core_version.version = "0.1.0".into();
    s.runtime_info.as_mut().unwrap().daemon_version = Some("0.1.3".into());
    s.release_checks = [Check::default(), release("v0.1.1+3")];
    s.reduce(Action::RequestUpgrade(UpgradeScope::All));
    if cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
        assert_eq!(pending(&s).core.as_deref(), Some("v0.1.1+3"));
        press(&mut s, KeyCode::Esc);
    } else {
        assert!(s.modal.is_none());
    }
    s.release_checks[1] = release("v0.1.1+4");
    s.reduce(Action::RequestUpgrade(UpgradeScope::All));
    assert!(s.modal.is_none());
    s.reduce(Action::RequestUpgrade(UpgradeScope::Core));
    assert_eq!(pending(&s).core.as_deref(), Some("v0.1.1+4"));
    assert!(
        matches!(&s.modal,Some(ModalState::Confirm{message,..}) if message.contains("Pending") && message.contains("interrupts"))
    );
}
