use cordtui_tui::{action::FormFocus, *};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
fn press(s: &mut AppState, key: KeyCode) -> Vec<Effect> {
    s.reduce(map_key_event(s, KeyEvent::new(key, KeyModifiers::NONE)))
}
fn sample() -> AppState {
    AppState::new(&TuiConfig::default(), true, Default::default())
}
#[test]
fn port_buttons_are_reachable_without_editing_or_saving_on_cancel() {
    use FormFocus::*;
    use KeyCode::*;
    let mut s = sample();
    s.modal = Some(ModalState::EditPort {
        value: "9000".into(),
        error: None,
    });
    for (key, expected) in [
        (Tab, Cancel),
        (Tab, Submit),
        (Tab, Field),
        (BackTab, Submit),
        (Left, Cancel),
        (Right, Submit),
        (BackTab, Cancel),
        (BackTab, Field),
    ] {
        assert!(press(&mut s, key).is_empty());
        assert_eq!(s.form_focus, expected);
    }
    press(&mut s, Tab);
    press(&mut s, Char('9'));
    assert!(!s.is_text_input_active());
    assert!(matches!(&s.modal,Some(ModalState::EditPort{value,..}) if value=="9000"));
    assert!(press(&mut s, Enter).is_empty());
    assert!(s.modal.is_none());
}
fn profile() -> AppState {
    let mut s = sample();
    s.profiles.store_available = true;
    s.profiles.entries = vec![cordtui_domain::ProfileEntry {
        id: "1".into(),
        name: "Local".into(),
        source_url: None,
        updated_at_rfc3339: None,
        active: true,
        subscription_info: None,
        auto_update: None,
        auto_update_interval_minutes: None,
        has_age_key: false,
    }];
    assert!(
        s.reduce(Action::OpenEditProfileModal)
            .iter()
            .any(|e| matches!(e, Effect::LoadDaemonSettings))
    );
    s
}
#[test]
fn profile_fields_follow_the_grid_and_settings_do_not_steal_focus() {
    use action::EditProfileField::*;
    use ratatui::{Terminal, backend::TestBackend};
    let mut s = profile();
    for (w, h) in [(80, 24), (60, 20), (120, 36), (160, 45), (80, 24)] {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut hits = HitMap::new();
        terminal.draw(|f| render(f, &mut s, &mut hits)).unwrap();
        let body = hits
            .entries()
            .iter()
            .find(|x| x.1 == MouseTarget::ModalBody)
            .unwrap()
            .0;
        for (i, field) in [Name, SourceUrl, AutoUpdate, IntervalMinutes, AgeKey]
            .into_iter()
            .enumerate()
        {
            let (x, y) = hits
                .center_of(&MouseTarget::EditProfileInput(field))
                .unwrap();
            if h >= 24 {
                assert_eq!(body.height, 21);
                assert_eq!(y, body.y + 3 + 3 * i as u16);
            }
            if field == SourceUrl {
                let buf = terminal.backend().buffer();
                assert_ne!(buf[(x, y)].bg, buf[(x, y - 1)].bg);
                assert_eq!(buf[(body.x + 3, y)].symbol(), "|");
            }
        }
        assert!(hits.center_of(&MouseTarget::ModalConfirm).is_some());
    }
    for _ in 0..5 {
        press(&mut s, KeyCode::Tab);
    }
    assert_eq!(s.form_focus, FormFocus::Cancel);
    press(&mut s, KeyCode::Tab);
    press(&mut s, KeyCode::Tab);
    press(&mut s, KeyCode::Char('x'));
    s.apply_backend_event(BackendEvent::DaemonSettingsLoaded(Ok(Default::default())));
    assert!(
        matches!(s.modal,Some(ModalState::EditProfile{ref name,focus:Name,..}) if name=="Localx")
    );
}
#[test]
fn profile_rejects_invalid_drafts_and_accepts_interval_bounds() {
    use action::EditProfileField::*;
    for (field, value, valid) in [
        (Name, "", false),
        (SourceUrl, "https://", false),
        (SourceUrl, "invalid", false),
        (IntervalMinutes, "0", false),
        (IntervalMinutes, "43201", false),
        (IntervalMinutes, "1", true),
        (IntervalMinutes, "43200", true),
    ] {
        let mut s = profile();
        s.reduce(Action::SelectEditProfileField(field));
        s.reduce(Action::InputClear);
        s.reduce(Action::Paste(value.into()));
        s.reduce(Action::SelectEditProfileField(AgeKey));
        let effects = press(&mut s, KeyCode::Enter);
        assert_eq!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::UpdateProfileMeta { .. })),
            valid
        );
        if !valid {
            assert!(
                matches!(s.modal,Some(ModalState::EditProfile{focus,error:Some(_),..}) if focus==field)
            );
        }
    }
}
