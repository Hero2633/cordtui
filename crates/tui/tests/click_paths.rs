//! 在实际渲染区域中寻找可见坐标。只检查事件与状态机，不向真实服务发送副作用。
#[allow(dead_code)]
#[path = "../examples/support/mod.rs"]
mod support;

use cordtui_domain::{LogEntry, LogLevel, MockBackend, UiLanguage};
use cordtui_tui::{
    action::{DnsTab, TailnetTab},
    *,
};
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use std::{collections::BTreeSet, time::Instant};

#[derive(Default)]
struct Audit {
    covered: BTreeSet<String>,
    clicks: usize,
}

impl Audit {
    fn screen(&mut self, mut s: AppState, size: (u16, u16)) {
        s.terminal_size = size;
        let mut term = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        let mut hits = HitMap::new();
        term.draw(|frame| render(frame, &mut s, &mut hits)).unwrap();
        let entries = hits.entries();
        let first = entries
            .iter()
            .rposition(|(_, t)| *t == MouseTarget::ModalBackdrop)
            .unwrap_or_default();
        if s.modal.is_some() {
            assert_eq!(entries[first].1, MouseTarget::ModalBackdrop);
            assert!(hits.scroll_target(0, 0).is_none());
        }
        for (rect, t) in &entries[first..] {
            assert!(
                rect.right() <= size.0 && rect.bottom() <= size.1,
                "{size:?} {:?} {rect:?} {t:?}",
                s.tools.subpage
            );
            if matches!(
                t,
                MouseTarget::ScrollArea(_)
                    | MouseTarget::ModalBody
                    | MouseTarget::ModalScrollable
                    | MouseTarget::ModalBackdrop
            ) {
                continue;
            }
            let point = (rect.y..rect.bottom())
                .flat_map(|y| (rect.x..rect.right()).map(move |x| (x, y)))
                .find(|&(x, y)| hits.hit_test(x, y) == Some(t));
            let Some((column, row)) = point else {
                panic!(
                    "shadowed {size:?} {:?} {:?} {t:?} {rect:?}",
                    s.active_tab, s.tools.subpage
                )
            };
            let event = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            let action =
                map_mouse_event(&hits, &mut DoubleClickTracker::new(), event, Instant::now());
            assert_ne!(action, Action::Noop, "{t:?}");
            let mut next = s.clone();
            next.reduce(action);
            self.covered.insert(
                format!("{t:?}")
                    .split(['(', ' ', '{'])
                    .next()
                    .unwrap()
                    .to_string(),
            );
            self.clicks += 1;
            match t {
                MouseTarget::FormInput => assert!(next.is_text_input_active()),
                MouseTarget::Palette(p) => assert_eq!(next.preferences.palette, *p),
                MouseTarget::RefreshMode(mode) => assert_eq!(next.preferences.refresh_mode, *mode),
                MouseTarget::Density(density) => assert_eq!(next.preferences.density, *density),
                MouseTarget::Tab(tab) => assert_eq!(next.active_tab, *tab),
                MouseTarget::ToolsBackButton => assert_eq!(next.tools.subpage, ToolsSubpage::Menu),
                MouseTarget::ToolsMenuRow(index) if *index != 10 => {
                    assert_ne!(next.tools.subpage, ToolsSubpage::Menu)
                }
                MouseTarget::ToolsResourcesTab(tab) => assert_eq!(next.tools.resources_tab, *tab),
                MouseTarget::ToolsDnsTab(tab) => assert_eq!(next.tools.dns_tab, *tab),
                MouseTarget::ToolsTailnetTab(tab) => assert_eq!(next.tools.tailnet_tab, *tab),
                MouseTarget::ConnectionHistoryButton => assert_ne!(
                    s.connections.history_pinned,
                    next.connections.history_pinned
                ),
                MouseTarget::RequestsLeftTab(tab) => assert_eq!(next.requests.left_tab, *tab),
                MouseTarget::ToolsOverrideRow(i) => {
                    assert_eq!(next.tools.config_overrides_selected, *i)
                }
                MouseTarget::ToolsLanguageOption(lang) => assert_eq!(next.language, *lang),
                MouseTarget::ToggleExitFlag => {
                    assert_ne!(next.overview.show_region_code, s.overview.show_region_code)
                }
                _ => {}
            }
        }
    }
    fn pages(&mut self, lang: UiLanguage, size: (u16, u16)) {
        let data = MockBackend::with_daemon_sample_data().snapshot();
        let mut base = support::sample(lang);
        let mut port = base.clone();
        port.modal = Some(ModalState::EditPort {
            value: String::new(),
            error: None,
        });
        port.form_focus = cordtui_tui::action::FormFocus::Submit;
        self.screen(port, size);
        base.tools.geo_status = data.geo_status.unwrap_or_default();
        base.mitm_modules = data.mitm_modules;
        base.mitm_config = data.mitm_config;
        base.tailnet_config = data.tailnet_config;
        base.sysproxy_available = true;
        base.profiles.entries[0].has_age_key = true;
        base.tailnet_config.has_auth_key = true;
        base.mitm_config.hostname.push("example.com".into());
        base.mitm_modules.push(cordtui_domain::MitmModuleStatus {
            name: "example".into(),
            ..Default::default()
        });
        if let Some(st) = base.tailnet_status.as_mut() {
            st.exit_node = Some("example".into());
        }
        base.persisted_traffic_report = Some(cordtui_domain::TrafficStatsReport {
            buckets: (0..24)
                .map(|i| cordtui_domain::TrafficBucket {
                    label: i.to_string(),
                    proxy_bytes: 100,
                    direct_bytes: 10,
                })
                .collect(),
            top_apps: vec![cordtui_domain::TrafficRankItem {
                name: "sample".into(),
                total_bytes: 110,
            }],
            ..Default::default()
        });
        base.profiles.entries[0].source_url = Some("https://example.com/feed".into());
        let mut extra = base.profiles.entries[0].clone();
        extra.id = "second".into();
        extra.active = false;
        extra.source_url = None;
        base.profiles.entries.push(extra);
        base.logs.push(LogEntry {
            level: LogLevel::Warning,
            timestamp_rfc3339: None,
            message: "example".into(),
        });
        let group = base.proxies.catalog.groups[0].clone();
        for i in 1..12 {
            let mut g = group.clone();
            g.name = format!("Group {i}");
            base.proxies.catalog.groups.push(g);
        }
        for tab in Tab::ALL {
            let mut s = base.clone();
            s.reduce(Action::SwitchTab(tab));
            self.screen(s.clone(), size);
            match tab {
                Tab::Dashboard => {
                    s.overview.activity_tab = DashboardActivityTab::DnsQueries;
                    self.screen(s.clone(), size);
                    s.profiles.entries.clear();
                    self.screen(s, size);
                }
                Tab::Proxies => {
                    s.proxies.view_mode = ProxiesViewMode::List;
                    self.screen(s, size);
                }
                Tab::Profiles => {
                    use cordtui_domain::{NodeBinding, NodeSource, NodeSyncView};
                    use cordtui_tui::node_sync::{NodeAction, Response};
                    let mut local = s.clone();
                    s.reduce(Action::OpenEditProfileModal);
                    self.screen(s, size);
                    let serial = local
                        .reduce(Action::OpenNodeSync(Some(1)))
                        .into_iter()
                        .find_map(|effect| {
                            if let Effect::NodeSync(r) = effect {
                                Some(r.serial)
                            } else {
                                None
                            }
                        })
                        .unwrap();
                    let mut view = NodeSyncView {
                        id: "second".into(),
                        local_nodes: vec!["Alias".into(), "Local".into()],
                        ..Default::default()
                    };
                    let source = NodeSource {
                        id: local.profiles.entries[0].id.clone(),
                        name: "Source".into(),
                    };
                    view.sync.sources.push(source.id.clone());
                    view.edit_binding(
                        "Alias",
                        Some(NodeBinding::new(source.id.clone(), "Remote".into())),
                    );
                    local.apply_backend_event(BackendEvent::NodeSync {
                        serial,
                        result: Ok(Response::Load(view, vec![source])),
                    });
                    self.screen(local.clone(), size);
                    local.reduce(Action::NodeSync(NodeAction::Unlink));
                    self.screen(local.clone(), size);
                    local.reduce(Action::NodeSync(NodeAction::Back));
                    local.reduce(Action::NodeSync(NodeAction::Sources));
                    self.screen(local, size);
                }
                Tab::Requests => {
                    s.connections
                        .closed
                        .connections
                        .push(cordtui_domain::ConnectionItem {
                            id: "ended".into(),
                            host: "ended.example.com".into(),
                            ..Default::default()
                        });
                    s.connections.history_pinned = true;
                    self.screen(s.clone(), size);
                    s.connections.history_pinned = false;
                    for tab in [
                        RequestsLeftTab::Connections,
                        RequestsLeftTab::Dns,
                        RequestsLeftTab::Http,
                    ] {
                        s.requests.left_tab = tab;
                        s.connections.search_query = "example".into();
                        for detail in [false, true] {
                            s.requests.detail_open = detail;
                            self.screen(s.clone(), size);
                        }
                    }
                }
                Tab::Traffic => {
                    s.traffic_view.selected_bucket = Some(0);
                    self.screen(s, size);
                }
                Tab::Tools => {
                    s.reduce(Action::JumpBottom);
                    self.screen(s, size);
                }
            }
        }
        for id in 0..state::TOOLS_MENU_COUNT {
            if id == 10 {
                continue;
            }
            let mut s = base.clone();
            s.reduce(Action::SwitchTab(Tab::Tools));
            s.reduce(Action::SelectToolsMenuRow {
                index: id,
                activate: true,
            });
            assert_ne!(s.tools.subpage, ToolsSubpage::Menu);
            self.screen(s.clone(), size);
            match s.tools.subpage {
                ToolsSubpage::Tun => {
                    s.tools.config_overrides_dirty = true;
                    self.screen(s.clone(), size);
                    s.reduce(Action::ReloadOverrides);
                    self.screen(s.clone(), size);
                    s.reduce(Action::ModalCancel);
                }
                ToolsSubpage::Resources => {
                    for tab in [ResourcesTab::Providers, ResourcesTab::Geo] {
                        s.tools.resources_tab = tab;
                        self.screen(s.clone(), size);
                    }
                }
                ToolsSubpage::Dns => {
                    for tab in DnsTab::ALL {
                        s.tools.dns_tab = tab;
                        self.screen(s.clone(), size);
                        s.reduce(Action::JumpBottom);
                        self.screen(s.clone(), size);
                    }
                }
                ToolsSubpage::Tailscale => {
                    if let Some(st) = s.tailnet_status.as_mut() {
                        st.state = cordtui_domain::TailnetState::NeedsLogin;
                        st.login_url = Some("https://example.com".into());
                    }
                    self.screen(s.clone(), size);
                    s.tools.tailnet_tab = TailnetTab::Settings;
                    self.screen(s.clone(), size);
                }
                _ => {}
            }
            s.reduce(Action::JumpBottom);
            self.screen(s, size);
        }
        for action in [
            Action::OpenCommandPalette,
            Action::OpenProviderEditor(true),
            Action::ToggleHelpModal,
            Action::OpenImportProfileModal {
                prefer_local_file: false,
            },
            Action::OpenProxyGroupPicker,
            Action::OpenMemoryDetailModal,
            Action::OpenServiceStatusModal,
            Action::OpenDnsQueryModal,
            Action::OpenBackupExportModal,
            Action::OpenBackupRestoreModal,
            Action::OpenTrafficRankDetail(TrafficRankDimension::Apps),
            Action::OpenTailnetPeerDetail(0),
        ] {
            let mut s = base.clone();
            s.reduce(action);
            self.screen(s, size);
        }
    }
}

#[test]
fn all_click_paths() {
    let mut audit = Audit::default();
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
            audit.pages(lang, size);
        }
    }
    let names = include_str!("../src/hit_map.rs")
        .split_once("pub enum MouseTarget {")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(char::is_uppercase))
        .map(|l| l.split(['(', ',', ' ']).next().unwrap().to_string())
        .collect::<BTreeSet<_>>();
    let missing = names.difference(&audit.covered).collect::<Vec<_>>();
    assert_eq!(
        missing.iter().map(|n| n.as_str()).collect::<Vec<_>>(),
        [
            "ModalBackdrop",
            "ModalBody",
            "ModalScrollable",
            "ScrollArea"
        ],
        "every interactive variant needs a visible click path"
    );
    println!(
        "{} clicks, {} targets, other variants {missing:?}",
        audit.clicks,
        audit.covered.len()
    );
}

#[test]
fn dashboard_import_selects_only_the_new_profile_without_activating_it() {
    let mut s = support::sample(UiLanguage::ZhCn);
    let mut item = s.profiles.entries[0].clone();
    item.active = false;
    item.id = "new".into();
    s.profiles.search_query = "previous".into();
    let effects = s.apply_backend_event(BackendEvent::ProfileImported(Ok(item)));
    assert_eq!(s.active_tab, Tab::Profiles);
    assert_eq!(s.profiles.selected_entry().unwrap().id, "new");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::ActivateProfile { .. }))
    );
    assert!(
        s.reduce(Action::Confirm)
            .iter()
            .any(|effect| matches!(effect,Effect::ActivateProfile{id,..} if id=="new"))
    );
}

#[test]
fn failed_probe_never_reuses_an_old_exit_flag() {
    let mut s = support::sample(UiLanguage::EnUs);
    s.reduce(Action::RefreshExitIp);
    s.apply_backend_event(BackendEvent::ExitIpProbed(Err(
        cordtui_domain::BackendError::Unreachable {
            message: "offline".into(),
        },
    )));
    assert!(s.overview.exit_ip.is_none());
    assert!(s.overview.exit_ip_error.is_some());
}

#[test]
fn narrow_tools_keep_all_sections_and_follow_keyboard_order() {
    let mut s = support::sample(UiLanguage::EnUs);
    let mut term = Terminal::new(TestBackend::new(60, 20)).unwrap();
    let mut hits = HitMap::new();
    s.reduce(Action::SwitchTab(Tab::Tools));
    for id in state::TOOL_ORDER {
        term.draw(|frame| render(frame, &mut s, &mut hits)).unwrap();
        assert_eq!(s.tools.menu_selected, id);
        assert!(hits.center_of(&MouseTarget::ToolsMenuRow(id)).is_some());
        s.reduce(Action::MoveDown);
    }
    s.reduce(Action::OpenToolsSubpage(ToolsSubpage::Dns));
    term.draw(|frame| render(frame, &mut s, &mut hits)).unwrap();
    for tab in DnsTab::ALL {
        assert!(hits.center_of(&MouseTarget::ToolsDnsTab(tab)).is_some());
    }
    s.reduce(Action::OpenToolsSubpage(ToolsSubpage::Theme));
    term.draw(|frame| render(frame, &mut s, &mut hits)).unwrap();
    for p in preferences::Palette::ALL {
        assert!(hits.center_of(&MouseTarget::Palette(p)).is_some());
    }
}

#[test]
#[ignore = "run in release mode for a local frame-time comparison"]
fn repeated_rendering() {
    let mut s = support::sample(UiLanguage::ZhCn);
    let node = s.proxies.catalog.nodes[0].clone();
    let connection = s.connections.snapshot.connections[0].clone();
    s.proxies.catalog.nodes = (0..1000)
        .map(|i| cordtui_domain::ProxyNode {
            name: format!("sample-{i}"),
            ..node.clone()
        })
        .collect();
    s.proxies.catalog.groups[0].members = s
        .proxies
        .catalog
        .nodes
        .iter()
        .map(|n| n.name.clone())
        .collect();
    s.connections.snapshot.connections = (0..1000)
        .map(|i| cordtui_domain::ConnectionItem {
            id: i.to_string(),
            host: format!("{i}.example.com"),
            ..connection.clone()
        })
        .collect();
    let mut term = Terminal::new(TestBackend::new(120, 36)).unwrap();
    let mut hits = HitMap::new();
    let mut samples = [const { Vec::new() }; 4];
    for i in 0..1000 {
        let tab = Tab::ALL[(i + 1) % 6];
        for (stage, action) in [
            Action::SwitchTab(tab),
            Action::OpenCommandPalette,
            Action::DismissOverlay,
            Action::CyclePalette,
        ]
        .into_iter()
        .take(3 + usize::from(i % 2 == 0))
        .enumerate()
        {
            let start = Instant::now();
            s.reduce(action);
            term.draw(|frame| render(frame, &mut s, &mut hits)).unwrap();
            samples[stage].push(start.elapsed().as_micros());
            assert!(hits.entries().len() < 300);
        }
        assert_eq!(s.active_tab, tab);
        assert!(s.modal.is_none());
    }
    let mut all = Vec::new();
    for (label, times) in ["page", "open", "dismiss", "palette"]
        .into_iter()
        .zip(&mut samples)
    {
        report_frames(label, times);
        all.extend_from_slice(times);
    }
    assert_eq!(all.len(), 3500);
    report_frames("all", &mut all);
}

fn report_frames(label: &str, samples: &mut [u128]) {
    samples.sort_unstable();
    println!(
        "{label} {} frames p50={}us p95={}us",
        samples.len(),
        samples[(samples.len() - 1) / 2],
        samples[(samples.len() * 95 - 1) / 100]
    );
}

#[test]
fn proxy_latency_keeps_its_color_next_to_protocol_text() {
    use ratatui::style::Modifier;

    let mut app = support::sample(UiLanguage::ZhCn);
    app.proxies.catalog.groups[0].members.truncate(2);
    app.reduce(Action::SwitchTab(Tab::Proxies));
    let colors = theme::colors();
    for (mode, size) in [
        (ProxiesViewMode::List, ProxyCardSize::Compact),
        (ProxiesViewMode::Tab, ProxyCardSize::Standard),
        (ProxiesViewMode::List, ProxyCardSize::Loose),
    ] {
        app.proxies.view_mode = mode;
        app.proxies.card_size = size;
        let mut term = Terminal::new(TestBackend::new(120, 36)).unwrap();
        let mut hits = HitMap::new();
        for (ms, alive, color) in [
            (Some(63), true, colors.success),
            (Some(99), true, colors.success),
            (Some(100), true, colors.info),
            (Some(149), true, colors.info),
            (Some(150), true, colors.warning),
            (Some(400), true, colors.warning),
            (Some(401), true, colors.danger),
            (None, false, colors.danger),
            (None, true, colors.text_muted),
        ] {
            for node in &mut app.proxies.catalog.nodes {
                node.delay_ms = ms;
                node.alive = alive;
            }
            term.draw(|frame| render(frame, &mut app, &mut hits))
                .unwrap();
            let buf = term.backend().buffer();
            let mut count = 0;
            for (area, target) in hits.entries() {
                if !matches!(
                    target,
                    MouseTarget::ProxyNodeDelayButton { group_index: 0, .. }
                ) {
                    continue;
                }
                count += 1;
                for x in area.x..area.right() {
                    let cell = &buf[(x, area.y)];
                    assert_eq!(
                        cell.fg, color,
                        "{mode:?} {size:?} {ms:?} {target:?} {cell:?}"
                    );
                    assert_eq!(
                        cell.modifier.contains(Modifier::BOLD),
                        ms.is_some() || !alive
                    );
                    assert_eq!(hits.hit_test(x, area.y), Some(target));
                }
            }
            assert_eq!(count, 2);
        }
    }
}

#[test]
fn appearance_controls_survive_resizes_and_preserve_the_proxy_grid() {
    use crossterm::event::{KeyCode, KeyEvent};
    use preferences::{Density, Palette, RefreshMode};
    let mut audit = Audit::default();
    let mut hits = HitMap::new();
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        let mut app = support::sample(lang);
        app.reduce(Action::CycleProxiesLayout);
        let grid = app.proxies.layout;
        app.reduce(Action::OpenToolsSubpage(ToolsSubpage::Theme));
        for size in [
            (120, 36),
            (60, 20),
            (200, 55),
            (80, 24),
            (160, 45),
            (100, 30),
            (140, 42),
        ] {
            let mut term = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
            for density in Density::ALL {
                app.reduce(Action::SetDensity(density));
                term.draw(|frame| render(frame, &mut app, &mut hits))
                    .unwrap();
                for target in Density::ALL
                    .into_iter()
                    .map(MouseTarget::Density)
                    .chain(RefreshMode::ALL.into_iter().map(MouseTarget::RefreshMode))
                    .chain(Palette::ALL.into_iter().map(MouseTarget::Palette))
                    .chain([MouseTarget::ShowToday(false), MouseTarget::ShowToday(true)])
                {
                    let (x, y) = hits.center_of(&target).unwrap();
                    assert_eq!(hits.hit_test(x, y), Some(&target));
                }
                let (x, y) = hits
                    .center_of(&MouseTarget::Palette(Palette::Aurora))
                    .unwrap();
                assert_eq!(hits.scroll_target(x, y), Some(ScrollRegion::ThemeColors));
                let previous = app.preferences.palette;
                app.reduce(Action::Scroll {
                    region: ScrollRegion::ThemeColors,
                    delta: 3,
                });
                assert_eq!(app.preferences.palette, previous);
                assert!(app.tools.theme_cursor.is_some());
                let action =
                    map_key_event(&app, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
                let effects = app.reduce(action);
                assert!(
                    matches!(effects.as_slice(),[Effect::Persist(p)] if p.density==density.next())
                );
                let old = app.preferences.refresh_mode;
                let action =
                    map_key_event(&app, KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
                let effects = app.reduce(action);
                assert!(
                    matches!(effects.as_slice(),[Effect::Persist(p)] if p.refresh_mode==old.next())
                );
                assert_eq!(app.preferences.density, density.next());
                assert_eq!(app.proxies.layout, grid);
                audit.screen(app.clone(), size);
                for tab in Tab::ALL {
                    let mut page = app.clone();
                    page.reduce(Action::SwitchTab(tab));
                    audit.screen(page, size);
                }
            }
        }
    }
    eprintln!("{} responsive clicks", audit.clicks);
}

#[test]
fn folded_lists_follow_the_keyboard_and_keep_only_visible_click_targets() {
    for (w, h) in [
        (60, 20),
        (80, 24),
        (100, 30),
        (120, 36),
        (140, 42),
        (160, 45),
        (200, 55),
    ] {
        for language in [UiLanguage::ZhCn, UiLanguage::EnUs] {
            let mut s = support::sample(language);
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut hits = HitMap::new();
            let node = s.proxies.catalog.nodes[0].clone();
            s.proxies.catalog.nodes = (0..1000)
                .map(|i| cordtui_domain::ProxyNode {
                    name: format!("sample-{i:04}"),
                    delay_ms: Some(1000 - i),
                    alive: true,
                    ..node.clone()
                })
                .collect();
            s.proxies.catalog.groups[0].members = s
                .proxies
                .catalog
                .nodes
                .iter()
                .map(|n| n.name.clone())
                .collect();
            s.proxies.selected_group = 0;
            s.proxies.view_mode = ProxiesViewMode::List;
            s.reduce(Action::SwitchTab(Tab::Proxies));
            s.reduce(Action::JumpBottom);
            term.draw(|f| render(f, &mut s, &mut hits)).unwrap();
            assert!(hits.entries().len() < 250);
            assert!(
                hits.center_of(&MouseTarget::ProxyGroupNodeRow {
                    group_index: 0,
                    node_index: 999
                })
                .is_some()
            );
            assert!(
                hits.center_of(&MouseTarget::ProxyGroupNodeRow {
                    group_index: 0,
                    node_index: 0
                })
                .is_none()
            );
            s.reduce(Action::CycleProxySort);
            s.reduce(Action::JumpTop);
            term.draw(|f| render(f, &mut s, &mut hits)).unwrap();
            let (column, row) = hits
                .center_of(&MouseTarget::ProxyGroupNodeRow {
                    group_index: 0,
                    node_index: 0,
                })
                .unwrap();
            let click = map_mouse_event(
                &hits,
                &mut DoubleClickTracker::new(),
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column,
                    row,
                    modifiers: KeyModifiers::NONE,
                },
                Instant::now(),
            );
            let effects = s.reduce(click);
            assert!(
                effects
                    .iter()
                    .any(|e| matches!(e,Effect::SelectProxy {proxy,..} if proxy=="sample-0999"))
            );
            s.proxies.search_query = "099".into();
            s.proxies.hide_timeout_proxies = true;
            s.proxies.catalog.missing_nodes.insert("sample-0999".into());
            s.reduce(Action::JumpTop);
            term.draw(|f| render(f, &mut s, &mut hits)).unwrap();
            let effects = s.reduce(Action::Confirm);
            assert!(
                effects
                    .iter()
                    .any(|e| matches!(e,Effect::SelectProxy {proxy,..} if proxy=="sample-0998"))
            );
            s.reduce(Action::ToggleProxyGroupCollapsed { index: 0 });
            term.draw(|f| render(f, &mut s, &mut hits)).unwrap();
            assert!(
                !hits.entries().iter().any(|(_, t)| matches!(
                    t,
                    MouseTarget::ProxyGroupNodeRow { group_index: 0, .. }
                ))
            );
            assert!(
                !s.reduce(Action::Confirm)
                    .iter()
                    .any(|e| matches!(e, Effect::SelectProxy { .. }))
            );
        }
    }
}

#[test]
fn confirm_focus_survives_palette_density_and_width_changes() {
    use preferences::{Density, Palette};
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        let mut state = support::sample(lang);
        state.reduce(Action::ToggleEngine);
        let mut hits = HitMap::new();
        for palette in Palette::ALL {
            state.preferences.palette = palette;
            for density in [Density::Comfortable, Density::Balanced, Density::Compact] {
                state.preferences.density = density;
                for (w, h) in [
                    (60, 20),
                    (80, 24),
                    (100, 30),
                    (120, 36),
                    (140, 42),
                    (160, 45),
                    (200, 55),
                ] {
                    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
                    state.terminal_size = (w, h);
                    terminal
                        .draw(|frame| render(frame, &mut state, &mut hits))
                        .unwrap();
                    assert!(matches!(
                        state.modal,
                        Some(ModalState::Confirm {
                            focus_confirm: false,
                            ..
                        })
                    ));
                    for button in [MouseTarget::ModalConfirm, MouseTarget::ModalCancel] {
                        assert!(hits.center_of(&button).is_some());
                    }
                    assert!(hits.scroll_target(0, 0).is_none());
                }
            }
        }
        assert!(state.reduce(Action::ModalCancel).is_empty());
        assert!(state.modal.is_none());
    }
}

#[test]
fn resource_toolbar_fits_with_large_counts_in_both_languages() {
    for (lang, label) in [
        (UiLanguage::ZhCn, "U 更新全部"),
        (UiLanguage::EnUs, "U Update all"),
    ] {
        let mut s = support::sample(lang);
        s.reduce(Action::OpenToolsSubpage(ToolsSubpage::Resources));
        let mut term = Terminal::new(TestBackend::new(60, 20)).unwrap();
        let mut hits = HitMap::new();
        for count in [1, 1000] {
            s.tools.rules.resize(count, s.tools.rules[0].clone());
            term.draw(|frame| render(frame, &mut s, &mut hits)).unwrap();
            let (rect, _) = hits
                .entries()
                .iter()
                .find(|(_, target)| *target == MouseTarget::ToolsUpdateAllResourcesButton)
                .unwrap();
            assert_eq!(usize::from(rect.width), theme::display_width(label));
            // 双宽字符的延续格不代表另一个可见字符。
            let mut x = rect.x;
            for ch in label.chars() {
                assert_eq!(
                    term.backend().buffer()[(x, rect.y)].symbol(),
                    ch.to_string()
                );
                x += theme::char_display_width(ch) as u16;
            }
            for tab in [
                ResourcesTab::Rules,
                ResourcesTab::Providers,
                ResourcesTab::Geo,
            ] {
                assert!(
                    hits.center_of(&MouseTarget::ToolsResourcesTab(tab))
                        .is_some()
                );
            }
        }
    }
}

#[test]
fn hover_preserves_proxy_focus_and_the_delay_click_only_tests_latency() {
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        let mut app = support::sample(lang);
        app.reduce(Action::SwitchTab(Tab::Proxies));
        app.proxies.selected_node = 1;
        for (w, h) in [(80, 24), (120, 36), (160, 45)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut hits = HitMap::new();
            term.draw(|f| render(f, &mut app, &mut hits)).unwrap();
            let before = term.backend().buffer().clone();
            let selected = app.proxies.selected_node;
            let (rect, _) = hits
                .entries()
                .iter()
                .find(|(_, t)| {
                    matches!(t, MouseTarget::ProxyNodeDelayButton { group_index: 0, .. })
                })
                .cloned()
                .unwrap();
            assert!(hits.move_pointer(rect.x, rect.y));
            term.draw(|f| render(f, &mut app, &mut hits)).unwrap();
            let after = term.backend().buffer();
            assert_eq!(selected, app.proxies.selected_node);
            assert_ne!(before, *after);
            for p in before.area.positions() {
                if !rect.contains(p) {
                    assert_eq!(before[p], after[p]);
                }
            }
            let action = map_mouse_event(
                &hits,
                &mut DoubleClickTracker::new(),
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: rect.x,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                },
                Instant::now(),
            );
            assert!(matches!(action, Action::TestProxyNodeDelay { .. }));
        }
    }
}
