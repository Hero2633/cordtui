use cordtui_domain::{
    BackendCapabilities, GeoAssetKind, LogEntry, LogLevel, TrafficBucket, TrafficRankItem,
    TrafficStatsReport,
};
use cordtui_tui::{
    Action, AppState, Effect, HitMap, ModalState, MouseTarget, ResourcesTab, Tab, ToolsSubpage,
    TuiConfig, map_key_event, render,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};

fn app() -> AppState {
    AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    )
}
fn draw(state: &mut AppState) -> HitMap {
    let mut hits = HitMap::new();
    Terminal::new(TestBackend::new(120, 40))
        .unwrap()
        .draw(|f| render(f, state, &mut hits))
        .unwrap();
    hits
}
fn press(state: &mut AppState, key: KeyCode) -> Vec<Effect> {
    state.reduce(map_key_event(state, KeyEvent::new(key, KeyModifiers::NONE)))
}

#[test]
fn geo_and_subscription_schedules_coexist() {
    let mut state = app();
    state.daemon_settings.subscription_update_interval_secs = 3600;
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Resources));
    press(&mut state, KeyCode::Left);
    assert_eq!(state.tools.resources_tab, ResourcesTab::Geo);
    assert!(
        draw(&mut state)
            .center_of(&MouseTarget::ToolsGeoEditUrl(GeoAssetKind::Mmdb))
            .is_some()
    );
    let effects = press(&mut state, KeyCode::Char('a'));
    assert!(matches!(
        &effects[..],
        [Effect::ChangeDaemonSetting(
            cordtui_domain::DaemonSetting::GeoAutoUpdate(true)
        )]
    ));
    state.reduce(Action::OpenUpdateIntervalModal);
    state.reduce(Action::InputClear);
    state.reduce(Action::InputChar('2'));
    let effects = state.reduce(Action::ModalConfirm);
    assert!(matches!(
        &effects[..],
        [Effect::ChangeDaemonSetting(
            cordtui_domain::DaemonSetting::SubscriptionInterval(7200)
        )]
    ));
}

#[test]
fn import_editor_only_submits_provider_fragment() {
    let mut state = app();
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Resources));
    press(&mut state, KeyCode::Right);
    assert!(
        draw(&mut state)
            .center_of(&MouseTarget::ToolsProviderEditor(false))
            .is_some()
    );
    press(&mut state, KeyCode::Char('i'));
    let yaml = "rule-providers:\n  demo: {type: inline, behavior: domain, payload: [example.com]}";
    state.reduce(Action::Paste(yaml.into()));
    assert!(
        matches!(&state.reduce(Action::ModalConfirm)[..],[Effect::ImportProviderYaml(s)] if s==yaml)
    );
}

#[test]
fn filtered_logs_open_detail_and_export_without_overwriting() {
    let mut state = app();
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Logs));
    for level in [LogLevel::Info, LogLevel::Warning, LogLevel::Error] {
        state.logs.push(LogEntry {
            timestamp_rfc3339: None,
            level,
            message: format!("{level:?} match demo using DIRECT"),
        });
    }
    state.reduce(Action::SetLogExactLevel(Some(LogLevel::Warning)));
    assert_eq!(state.logs.filtered_entries().len(), 1);
    assert!(
        draw(&mut state)
            .center_of(&MouseTarget::LogEntryRow(0))
            .is_some()
    );
    press(&mut state, KeyCode::Enter);
    assert!(matches!(state.modal, Some(ModalState::LogDetail { .. })));
    state.reduce(Action::ModalCancel);
    press(&mut state, KeyCode::Char('e'));
    let effects = state.reduce(Action::ModalConfirm);
    let [Effect::ExportLogs { entries, .. }] = &effects[..] else {
        panic!("missing export")
    };
    let file = std::env::temp_dir().join(format!(
        "cord-logs-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    use cordtui_tui::effects::export_logs_to_file_safe;
    export_logs_to_file_safe(&file, entries).unwrap();
    assert!(export_logs_to_file_safe(&file, &[]).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(file).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(text.contains("Warning"));
}

#[test]
fn bucket_and_full_ranking_search_drive_detail_request() {
    let mut state = app();
    state.active_tab = Tab::Traffic;
    state.persisted_traffic_report = Some(TrafficStatsReport {
        range: state.traffic_view.range,
        buckets: vec![TrafficBucket {
            label: "00".into(),
            proxy_bytes: 1,
            direct_bytes: 0,
        }],
        all_apps: vec![TrafficRankItem {
            name: "sample".into(),
            total_bytes: 1,
        }],
        total_app_count: 1,
        ..Default::default()
    });
    assert!(
        draw(&mut state)
            .center_of(&MouseTarget::TrafficBucketBar(0))
            .is_some()
    );
    let effects = press(&mut state, KeyCode::Right);
    assert!(matches!(
        &effects[..],
        [Effect::LoadTrafficReport {
            bucket_index: Some(0),
            ..
        }]
    ));
    press(&mut state, KeyCode::Char('a'));
    press(&mut state, KeyCode::Char('s'));
    assert!(
        draw(&mut state)
            .center_of(&MouseTarget::TrafficRankModalRow(0))
            .is_some()
    );
    let effects = press(&mut state, KeyCode::Enter);
    assert!(
        matches!(&effects[..],[Effect::LoadTrafficItemDetail{name,bucket_index:Some(0),..}] if name=="sample")
    );
}

#[test]
fn general_theme_shortcuts_and_copy_env_are_reachable() {
    use cordtui_tui::preferences::Palette;
    let mut state = app();
    press(&mut state, KeyCode::Char('6'));
    assert_eq!(state.tools.menu_selected, 14);
    assert!(
        draw(&mut state)
            .center_of(&MouseTarget::ToolsMenuRow(14))
            .is_some()
    );
    press(&mut state, KeyCode::Enter);
    assert_eq!(state.tools.subpage, ToolsSubpage::General);
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Theme));
    assert!(
        draw(&mut state)
            .center_of(&MouseTarget::Palette(Palette::Oled))
            .is_some()
    );
    press(&mut state, KeyCode::Enter);
    assert_eq!(state.preferences.palette, Palette::Aurora);
    state.reduce(Action::SetPalette(Palette::Amber));
    press(&mut state, KeyCode::Enter);
    assert_eq!(state.preferences.palette, Palette::Ocean);
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Keybindings));
    press(&mut state, KeyCode::Enter);
    press(&mut state, KeyCode::F(3));
    press(&mut state, KeyCode::F(3));
    assert_eq!(state.active_tab, Tab::Dashboard);
    state.general.mixed_port = 17890;
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::About));
    assert!(draw(&mut state).center_of(&MouseTarget::CopyEnv).is_some());
    press(&mut state, KeyCode::Char('e'));
    assert!(
        matches!(state.modal,Some(ModalState::RuleSetPreview{preview,..}) if preview.text.contains("socks5h://127.0.0.1:17890"))
    );
}

#[test]
fn a_delayed_provider_refresh_only_reads_the_visible_catalog() {
    use cordtui_tui::action::BackendEvent;
    let mut state = app();
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Resources));
    press(&mut state, KeyCode::Right);
    assert_eq!(
        state.apply_backend_event(BackendEvent::ProviderRecheckDue),
        vec![Effect::RefreshProviders]
    );
    state.reduce(Action::DismissOverlay);
    assert!(
        state
            .apply_backend_event(BackendEvent::ProviderRecheckDue)
            .is_empty()
    );
}
