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
