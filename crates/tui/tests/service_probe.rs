use cordtui_domain::{BackendCapabilities, MockBackend, UiLanguage};
use cordtui_tui::{
    Action, AppState, BackendEvent, DoubleClickTracker, Effect, HitMap, MouseTarget, TuiConfig,
    input::map_mouse_event, render,
};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use std::time::Instant;

fn state() -> AppState {
    let mut state = AppState::new(
        &TuiConfig {
            language: UiLanguage::EnUs,
            probe_exit_ip: false,
            ..Default::default()
        },
        false,
        BackendCapabilities::daemon_native(),
    );
    state.overview.service_probe_runs = 0;
    state.overview.service_probing = false;
    state
}

#[test]
fn each_test_click_dispatches_a_fresh_probe_and_spinner_waits_for_all_runs() {
    let mut state = state();
    for expected in 1..=3 {
        let effects = state.reduce(Action::RefreshServiceProbes);
        assert_eq!(effects, [Effect::ProbeServiceDelays]);
        assert_eq!(state.overview.service_probe_runs, expected);
        assert!(state.overview.service_probing);
    }

    for remaining in [2, 1, 0] {
        state.apply_backend_event(BackendEvent::ServiceProbesFinished);
        assert_eq!(state.overview.service_probe_runs, remaining);
        assert_eq!(state.overview.service_probing, remaining != 0);
    }
}

#[test]
fn each_service_retest_starts_a_new_run() {
    let mut state = state();
    let result = MockBackend::with_daemon_sample_data().snapshot();
    for proxy in result.proxies.nodes.into_iter().take(1) {
        state
            .overview
            .service_probes
            .push(cordtui_domain::ServiceProbeResult {
                name: proxy.name,
                url: "https://example.com/".into(),
                delay_ms: Some(80),
                ok: true,
            });
    }
    let target = cordtui_domain::ServiceProbeTarget {
        name: state.overview.service_probes[0].name.clone(),
        url: state.overview.service_probes[0].url.clone(),
    };
    assert_eq!(
        state.reduce(Action::RetestServiceProbe(0)),
        [Effect::ProbeSingleService(target)]
    );
    assert!(state.overview.service_probing);
    assert_eq!(state.overview.service_probe_runs, 1);
    assert_eq!(state.overview.service_probes[0].delay_ms, None);
}

#[test]
fn each_pointer_click_on_dashboard_test_button_dispatches_a_probe() {
    let mut state = state();
    state.terminal_size = (120, 36);
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
    let mut hits = HitMap::new();
    terminal
        .draw(|frame| render(frame, &mut state, &mut hits))
        .unwrap();
    let (column, row) = hits.center_of(&MouseTarget::OverviewRefreshProbes).unwrap();
    for expected in 1..=2 {
        let action = map_mouse_event(
            &hits,
            &mut DoubleClickTracker::new(),
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: crossterm::event::KeyModifiers::NONE,
            },
            Instant::now(),
        );
        assert_eq!(action, Action::RefreshServiceProbes);
        assert_eq!(state.reduce(action), [Effect::ProbeServiceDelays]);
        assert_eq!(state.overview.service_probe_runs, expected);
    }
}

#[test]
fn active_probe_renders_a_changing_ring_in_the_test_control() {
    let mut state = state();
    state.overview.service_probing = true;
    state.overview.service_probe_runs = 1;
    state.terminal_size = (120, 36);
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
    let mut hits = HitMap::new();
    let mut frames = Vec::new();
    for frame in 0..4 {
        state.overview.service_spinner_frame = frame;
        terminal
            .draw(|surface| render(surface, &mut state, &mut hits))
            .unwrap();
        let area = hits
            .entries()
            .iter()
            .find(|(_, target)| *target == MouseTarget::OverviewRefreshProbes)
            .unwrap()
            .0;
        let symbols = (area.x..area.right())
            .map(|x| terminal.backend().buffer()[(x, area.y)].symbol())
            .collect::<String>();
        frames.push(symbols);
    }
    assert!(
        frames
            .iter()
            .all(|value| value.contains(['◴', '◷', '◶', '◵']))
    );
    assert_ne!(frames[0], frames[1]);
    assert_ne!(frames[1], frames[2]);
    assert_ne!(frames[2], frames[3]);
}
