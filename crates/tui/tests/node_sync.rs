//! 从真实按键和可见命中区域驱动状态机，检查受管数据、分页和迟到回包。
use std::{path::Path, time::Instant};

use cordtui_domain::{MockProfileStore, ProfileStore, UiLanguage};
use cordtui_tui::{
    node_sync::{NodeAction as N, Operation, Request},
    *,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

async fn fixture() -> (AppState, MockProfileStore, String) {
    let store = MockProfileStore::new();
    let local = store
        .import_local_file("Studio", Path::new("sample.yaml"))
        .await
        .unwrap();
    let remote = store
        .import_url("Archive", "https://example.com/source")
        .await
        .unwrap();
    store.set_nodes(
        &local.id,
        vec![
            "Alias".into(),
            "Shared".into(),
            "Fixed".into(),
            "Other".into(),
        ],
    );
    let mut upstream: Vec<_> = (0..1024).map(|n| format!("Node {n:04}")).collect();
    upstream.push("Shared".into());
    store.set_nodes(&remote.id, upstream);
    let mut s = AppState::new(&TuiConfig::default(), true, Default::default());
    s.active_tab = Tab::Profiles;
    s.apply_backend_event(BackendEvent::ProfilesLoaded(Ok(store
        .list_profiles()
        .await
        .unwrap())));
    (s, store, local.id)
}

fn key(s: &mut AppState, key: KeyCode) -> Vec<Effect> {
    let action = map_key_event(s, KeyEvent::new(key, KeyModifiers::NONE));
    s.reduce(action)
}

fn request(effects: Vec<Effect>) -> Request {
    effects
        .into_iter()
        .find_map(|e| {
            if let Effect::NodeSync(req) = e {
                Some(req)
            } else {
                None
            }
        })
        .expect("node request")
}

async fn complete(s: &mut AppState, store: &MockProfileStore, effects: Vec<Effect>) -> Vec<Effect> {
    let req = request(effects);
    s.apply_backend_event(BackendEvent::NodeSync {
        serial: req.serial,
        result: req.perform(store).await,
    })
}

fn screen(s: &mut AppState) -> HitMap {
    let mut hits = HitMap::new();
    let (w, h) = s.terminal_size;
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| render(f, s, &mut hits)).unwrap();
    if s.modal.is_some() {
        assert!(hits.scroll_target(0, 0).is_none());
    }
    hits
}

fn mouse(s: &mut AppState, target: MouseTarget, kind: MouseEventKind) -> Vec<Effect> {
    let hits = screen(s);
    let (column, row) = hits
        .entries()
        .iter()
        .filter(|(_, t)| t == &target)
        .flat_map(|(r, _)| (r.x..r.right()).map(|x| (x, r.y)))
        .find(|&(x, y)| hits.hit_test(x, y) == Some(&target))
        .unwrap_or_else(|| panic!("unreachable {target:?}, {:?}", s.terminal_size));
    let m = MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    s.reduce(map_mouse_event(
        &hits,
        &mut DoubleClickTracker::new(),
        m,
        Instant::now(),
    ))
}
fn click(s: &mut AppState, n: N) -> Vec<Effect> {
    mouse(
        s,
        MouseTarget::NodeSync(n),
        MouseEventKind::Down(MouseButton::Left),
    )
}

#[tokio::test]
async fn keyboard_mouse_preview_alias_and_explicit_commit_in_both_languages() {
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        for size in [
            (60, 20),
            (80, 24),
            (100, 30),
            (120, 36),
            (140, 42),
            (160, 45),
            (200, 55),
        ] {
            let (mut s, store, id) = fixture().await;
            s.language = lang;
            s.terminal_size = size;
            let effects = mouse(
                &mut s,
                MouseTarget::ProfileNodeSync(0),
                MouseEventKind::Down(MouseButton::Left),
            );
            complete(&mut s, &store, effects).await;
            click(&mut s, N::Click(0));
            let effects = click(&mut s, N::Open);
            complete(&mut s, &store, effects).await;
            assert!(
                store
                    .node_sync_view(&id, None)
                    .await
                    .unwrap()
                    .sync
                    .bindings
                    .is_empty()
            );
            click(&mut s, N::Click(0));
            let effects = key(&mut s, KeyCode::Enter);
            complete(&mut s, &store, effects).await;
            key(&mut s, KeyCode::Char('/'));
            assert!(s.is_text_input_active());
            s.reduce(Action::Paste("1023".into()));
            key(&mut s, KeyCode::Enter);
            click(&mut s, N::Click(0));
            click(&mut s, N::Apply);
            let effects = click(&mut s, N::Confirm);
            complete(&mut s, &store, effects).await;
            let view = store.node_sync_view(&id, None).await.unwrap();
            assert_eq!(view.sync.bindings["Alias"].upstream, "Node 1023");
            assert_eq!(view.sync.bindings["Shared"].upstream, "Shared");
            assert!(view.sync.enabled);
            mouse(
                &mut s,
                MouseTarget::NodeSync(N::Click(0)),
                MouseEventKind::ScrollDown,
            );
            key(&mut s, KeyCode::Char(' '));
            assert_eq!(s.profiles.selected, 0);
            assert!(s.modal.is_some());
            key(&mut s, KeyCode::Esc);
            assert!(s.modal.is_none());
        }
    }
}

#[tokio::test]
async fn passive_refresh_does_not_consume_space_or_overwrite_newer_save() {
    let (mut s, store, id) = fixture().await;
    let first = key(&mut s, KeyCode::Char('n'));
    key(&mut s, KeyCode::Esc);
    let second = key(&mut s, KeyCode::Char('n'));
    complete(&mut s, &store, first).await;
    assert!(key(&mut s, KeyCode::Enter).is_empty());
    complete(&mut s, &store, second).await;
    key(&mut s, KeyCode::Char(' '));
    let effects = key(&mut s, KeyCode::Enter);
    complete(&mut s, &store, effects).await;
    key(&mut s, KeyCode::Char('s'));
    let effects = key(&mut s, KeyCode::Char('y'));
    complete(&mut s, &store, effects).await;
    let old = request(s.apply_backend_event(BackendEvent::ConfigChanged));
    let stale = BackendEvent::NodeSync {
        serial: old.serial,
        result: old.perform(&store).await,
    };
    key(&mut s, KeyCode::Down);
    let effects = key(&mut s, KeyCode::Char(' '));
    let refresh = complete(&mut s, &store, effects).await;
    s.apply_backend_event(stale);
    complete(&mut s, &store, refresh).await;
    let current = store.node_sync_view(&id, None).await.unwrap();
    assert!(!current.sync.bindings["Shared"].enabled);
    let req = request(key(&mut s, KeyCode::Char(' ')));
    assert!(
        matches!(req.op,Operation::Save(edit) if edit.version==current.version && edit.sync.bindings["Shared"].enabled)
    );
}
