use super::*;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::{Terminal, backend::TestBackend};

fn screen(app: &mut Preview, w: u16, h: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|frame| app.draw(frame)).unwrap();
    let buf = t.backend().buffer();
    let mut text = String::new();
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let s = buf[(x, y)].symbol();
            text.push_str(s);
            x += cordtui_tui::theme::display_width(s).max(1) as u16;
        }
        text.push('\n');
    }
    text
}
fn key(k: KeyCode) -> Event {
    Event::Key(KeyEvent::new(k, KeyModifiers::NONE))
}
fn mouse(kind: MouseEventKind, r: Rect) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column: r.x,
        row: r.y,
        modifiers: KeyModifiers::NONE,
    })
}
fn click(app: &mut Preview, a: Action) {
    let r = app
        .hits
        .targets
        .iter()
        .rev()
        .find(|(_, t)| *t == a)
        .unwrap()
        .0;
    assert!(app.event(mouse(MouseEventKind::Down(MouseButton::Left), r)));
}

#[test]
fn all_locales_and_breakpoints_keep_selected_items_visible() {
    for skin in Skin::ALL {
        for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
            let mut app = Preview::new(skin, lang);
            for (w, h) in [
                (60, 20),
                (80, 24),
                (100, 30),
                (120, 36),
                (140, 42),
                (160, 45),
                (200, 55),
                (96, 33),
                (120, 20),
            ] {
                for page in Page::ALL {
                    app.reduce(Action::Go(page));
                    for i in 0..app.count() {
                        app.focus[page as usize] = i;
                        let text = screen(&mut app, w, h);
                        assert!(text.contains('▸'), "{skin:?} {page:?} {w} {h} {i}\n{text}");
                        assert!(!text.contains(".."), "{text}");
                        assert!(
                            app.hits
                                .targets
                                .iter()
                                .all(|(r, _)| !r.is_empty() && r.right() <= w && r.bottom() <= h),
                            "{text}"
                        );
                        match page {
                            Page::Dashboard => {
                                for name in [
                                    "Google",
                                    "GitHub",
                                    "YouTube",
                                    "OpenAI",
                                    "203.0.113.42",
                                    "TUN",
                                    app.t(("系统代理", "System proxy")),
                                ] {
                                    assert!(text.contains(name), "{text}");
                                }
                            }
                            Page::Proxies => assert!(
                                text.contains(&app.nodes[i].name) && text.contains("HK-01"),
                                "{text}"
                            ),
                            Page::General => assert!(
                                text.contains(FIELDS[i].key)
                                    && text.contains(app.t(FIELDS[i].label)),
                                "{text}"
                            ),
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn focus_is_independent_of_active_and_survives_switches() {
    for skin in Skin::ALL {
        let mut app = Preview::new(skin, UiLanguage::ZhCn);
        app.event(key(KeyCode::Tab));
        let text = screen(&mut app, 80, 24);
        for s in ["✓ 生效", "超时", "排队中", "▸"] {
            assert!(text.contains(s));
        }
        let area = app.hits.scroll;
        assert!(!app.event(mouse(MouseEventKind::ScrollDown, Rect::default())));
        assert!(app.event(mouse(MouseEventKind::ScrollDown, area)));
        assert_eq!(app.cursor(), 1 + app.stride);
        assert_eq!(app.active, 0);
        app.event(key(KeyCode::Enter));
        let current = app.active;
        screen(&mut app, 80, 24);
        click(&mut app, Action::Test(2));
        assert_eq!(app.active, current);
        assert!(matches!(app.nodes[2].delay, Delay::Ms(_)));
        screen(&mut app, 80, 24);
        click(&mut app, Action::Use(1));
        assert_eq!(app.active, 1);
        app.event(key(KeyCode::End));
        app.event(key(KeyCode::Char('e')));
        app.event(key(KeyCode::Char('b')));
        app.event(key(KeyCode::Char('6')));
        app.event(key(KeyCode::BackTab));
        assert_eq!(app.cursor(), 11);
        app.event(key(KeyCode::Char('L')));
        assert_eq!(app.cursor(), 1);
        assert!(screen(&mut app, 120, 36).contains("✓ Active"));
    }
}
#[test]
fn modal_blocks_scroll_and_clicks_and_keeps_invalid_draft() {
    for skin in Skin::ALL {
        let mut app = Preview::new(skin, UiLanguage::EnUs);
        app.reduce(Action::Go(Page::General));
        screen(&mut app, 80, 24);
        click(&mut app, Action::Edit(1));
        for c in "7890".chars() {
            app.event(key(KeyCode::Char(c)));
        }
        app.event(key(KeyCode::Enter));
        let text = screen(&mut app, 80, 24);
        assert!(text.contains("Conflict") && text.contains("7890▏"));
        assert!(!app.event(mouse(MouseEventKind::ScrollDown, app.hits.scroll)));
        app.event(mouse(
            MouseEventKind::Down(MouseButton::Left),
            Rect::new(3, 2, 1, 1),
        ));
        assert_eq!(app.page, Page::General);
        assert_eq!(app.cursor(), 1);
        assert!(app.overlay.is_none());
        assert_eq!(app.draft, app.saved);
        app.event(key(KeyCode::Enter));
        for c in "65536".chars() {
            app.event(key(KeyCode::Char(c)));
        }
        app.event(key(KeyCode::Enter));
        assert!(screen(&mut app, 60, 20).contains("Conflict"));
        click(&mut app, Action::Erase);
        app.event(key(KeyCode::Enter));
        assert_eq!(app.draft[1], Some(6553));
        assert!(screen(&mut app, 80, 24).contains("Pending"));
        click(&mut app, Action::Save);
        assert_eq!(app.draft, app.saved);
        app.event(key(KeyCode::Char('r')));
        assert_eq!(app.draft[1], None);
    }
}
#[test]
fn folding_hover_and_keyboard_match_mouse() {
    let mut app = Preview::new(Skin::Ember, UiLanguage::ZhCn);
    screen(&mut app, 120, 36);
    click(&mut app, Action::Use(1));
    assert_eq!(app.mode, 1);
    app.event(key(KeyCode::Char('m')));
    assert_eq!(app.mode, 2);
    click(&mut app, Action::Go(Page::General));
    screen(&mut app, 120, 36);
    click(&mut app, Action::Group(0));
    assert!(app.collapsed);
    app.event(key(KeyCode::Enter));
    assert!(!app.collapsed);
    screen(&mut app, 120, 36);
    let hover = mouse(MouseEventKind::Moved, app.hits.scroll);
    assert!(app.event(hover.clone()));
    assert!(!app.event(hover));
    assert!(!app.event(key(KeyCode::Char('z'))));
    app.event(key(KeyCode::Char(']')));
    app.event(key(KeyCode::Enter));
    assert_eq!(app.draft[3], Some(1));
    assert!(screen(&mut app, 40, 12).contains("60×20"));
}
