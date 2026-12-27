//! `crates/tui` Phase 2.6 FL-2 + FL-3 全套集成测试：
//! 基于 `MockBackend` + `MockProfileStore` + `TestBackend`，全面验证：
//! 1. 零违禁模糊宽/乱码字符守卫（扫描全部 6 大页面、Tools 全部 9 个二级子页与全部弹窗）；
//! 2. Dashboard 4 行卡片 + 3 胶囊（实时连接/最近请求/DNS查询）切换 + 策略组跳转 + 140x42 零截断；
//! 3. Proxies 4/3/2/1 列高密度节点卡 + 嵌套组展示 + 单击即切 + `[ 定位 ]`；
//! 4. Profiles 3 列紧凑配置卡片 + 导入/校验/激活/删除/脱敏；
//! 5. Requests 双栏（连接/DNS + 真实 `dns_query` + 抓包概览 + 分流比例 + 热点主机）+ 按需 `/connections` 0→1→0；
//! 6. Traffic 日/周/月 + 周期翻页 + 堆叠柱图 + 应用/域名/节点三榜；
//! 7. Tools 分组菜单 + 二级子页 + `Esc`/`‹ 返回` + `Tools -> 日志` 按需 `/logs` 0→1→0 + 内核未启用能力中性提示；
//! 8. 并发测速 `Semaphore` 与非 TTY 快速退出。

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cordtui_domain::{
    BackendCapabilities, BackendError, ConfigReloadSource, ConnectionItem, ConnectionSnapshot,
    ConnectionSortField, CoreBackend, CoreVersion, DnsQueryRecord, DnsQueryResult, GeneralConfig,
    GeneralPatch, LogEntry, LogLevel, MemorySample, MockBackend, MockCall, MockProfileStore,
    MockSystemProxyController, ProfileStore, ProviderCatalog, ProxyCatalog, ProxyGroup,
    ProxyGroupType, ProxyNode, ProxySortOrder, RuleItem, StreamSubscription, SystemProxyCall,
    SystemProxyController, SystemProxyStatus, TrafficRange, TrafficSample, TunnelMode, UiLanguage,
    ValidationWarning,
};
use cordtui_tui::{
    Action, AppState, BackendEvent, CommandId, ConfirmAction, DashboardActivityTab,
    DoubleClickTracker, Effect, EffectExecutor, HitMap, ImportField, ModalState, MouseTarget,
    ProxyPaneFocus, RequestsLeftTab, ResourcesTab, ScrollRegion, Tab, ToolsSubpage,
    TrafficRankDimension, TuiConfig, map_key_event, map_mouse_event, render, run_with_events,
    theme,
};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::sync::mpsc;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn key_ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn mouse_click(col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn mouse_scroll(col: u16, row: u16, down: bool) -> MouseEvent {
    MouseEvent {
        kind: if down {
            MouseEventKind::ScrollDown
        } else {
            MouseEventKind::ScrollUp
        },
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn render_test_frame(
    terminal: &mut Terminal<TestBackend>,
    state: &mut AppState,
    hit_map: &mut HitMap,
) -> String {
    terminal
        .draw(|frame| {
            render(frame, state, hit_map);
        })
        .expect("TestBackend draw must succeed");
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            out.push_str(sym);
            let step = theme::display_width(sym).max(1) as u16;
            x = x.saturating_add(step);
        }
        out.push('\n');
    }
    out
}

/// 逐单元格扫描 TestBackend 缓冲区，断言 0 个违禁模糊宽/乱码/硬框线字符。
fn assert_buffer_has_zero_forbidden_chars(terminal: &Terminal<TestBackend>, context: &str) {
    // 铁律 1 明确的 26 个违禁符号 + 常见 CJK 模糊宽/硬框线回归字符
    const EXTRA_BANNED: &[char] = &[
        '╭', '╮', '╰', '╯', '│', '─', '━', '▌', '▎', '↑', '↓', '←', '→', '★', '⏸', '…',
    ];
    let buf = terminal.backend().buffer();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let sym = buf[(x, y)].symbol();
            for ch in sym.chars() {
                assert!(
                    !theme::FORBIDDEN_UI_CHARS.contains(&ch),
                    "[{context}] found forbidden UI char '{ch}' (U+{:04X}) at ({x},{y}) in cell {sym:?}",
                    ch as u32
                );
                assert!(
                    !EXTRA_BANNED.contains(&ch),
                    "[{context}] found banned ambiguous/box char '{ch}' (U+{:04X}) at ({x},{y}) in cell {sym:?}",
                    ch as u32
                );
            }
        }
    }
}

async fn drain_events(
    state: &mut AppState,
    executor: &EffectExecutor,
    rx: &mut mpsc::Receiver<BackendEvent>,
    wait_ms: u64,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        match tokio::time::timeout(deadline - now, rx.recv()).await {
            Ok(Some(ev)) => {
                let follow = state.apply_backend_event(ev);
                executor.dispatch_all(follow);
            }
            _ => break,
        }
    }
}

async fn wait_until(timeout_ms: u64, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    while tokio::time::Instant::now() < deadline {
        if cond() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    cond()
}

/// 铁律 1 自动化守卫测试：遍历全部 6 大主页面、Tools 全部 9 个二级子页与全部弹窗（中/英双语），
/// 逐单元格扫描渲染缓冲区，锁死 0 个违禁模糊宽/乱码/硬框线字符！
#[tokio::test]
async fn zero_forbidden_chars_across_all_six_pages_tools_subpages_and_modals() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let profiles = Arc::new(MockProfileStore::new());
    let _ = profiles
        .import_url("MainSub", "https://sub.example.com/v1?token=secret999")
        .await;
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, true, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), Some(profiles), config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 100).await;

    // 注入丰富数据以覆盖每一类组件分支
    state.overview.push_traffic(TrafficSample {
        up_bytes_per_sec: 16_000,
        down_bytes_per_sec: 320_000,
    });
    state.overview.push_traffic(TrafficSample {
        up_bytes_per_sec: 48_000,
        down_bytes_per_sec: 720_000,
    });
    state.dns_records.push_front(DnsQueryRecord {
        id: 1,
        domain: "example.com".into(),
        record_type: "A".into(),
        answers: vec!["192.0.2.1".into()],
        delay_ms: 14,
        cached: false,
        route_tag: "CORE".into(),
        timestamp_rfc3339: "2026-12-25T08:00:00Z".into(),
    });
    state.logs.push(LogEntry {
        timestamp_rfc3339: Some("2026-12-25T08:00:00Z".into()),
        level: LogLevel::Info,
        message: "engine started cleanly".into(),
    });

    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("TestBackend");
    let mut hit_map = HitMap::new();

    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        state.language = lang;

        // 1) Dashboard（3 个活动胶囊全部渲染）
        state.active_tab = Tab::Dashboard;
        for act_tab in [
            DashboardActivityTab::LiveConnections,
            DashboardActivityTab::RecentRequests,
            DashboardActivityTab::DnsQueries,
        ] {
            state.overview.activity_tab = act_tab;
            render_test_frame(&mut terminal, &mut state, &mut hit_map);
            assert_buffer_has_zero_forbidden_chars(
                &terminal,
                &format!("Dashboard/{act_tab:?}/{lang}"),
            );
        }

        // 2) Proxies
        state.active_tab = Tab::Proxies;
        render_test_frame(&mut terminal, &mut state, &mut hit_map);
        assert_buffer_has_zero_forbidden_chars(&terminal, &format!("Proxies/{lang}"));

        // 3) Profiles
        state.active_tab = Tab::Profiles;
        render_test_frame(&mut terminal, &mut state, &mut hit_map);
        assert_buffer_has_zero_forbidden_chars(&terminal, &format!("Profiles/{lang}"));

        // 4) Requests（Connections + DNS 左栏）
        state.active_tab = Tab::Requests;
        for left_tab in [RequestsLeftTab::Connections, RequestsLeftTab::Dns] {
            state.requests.left_tab = left_tab;
            render_test_frame(&mut terminal, &mut state, &mut hit_map);
            assert_buffer_has_zero_forbidden_chars(
                &terminal,
                &format!("Requests/{left_tab:?}/{lang}"),
            );
        }

        // 5) Traffic（日/周/月）
        state.active_tab = Tab::Traffic;
        for range in [TrafficRange::Day, TrafficRange::Week, TrafficRange::Month] {
            state.traffic_view.range = range;
            render_test_frame(&mut terminal, &mut state, &mut hit_map);
            assert_buffer_has_zero_forbidden_chars(&terminal, &format!("Traffic/{range:?}/{lang}"));
        }

        // 6) Tools 主菜单 + 全部 9 个二级子页
        state.active_tab = Tab::Tools;
        for subpage in [
            ToolsSubpage::Menu,
            ToolsSubpage::Resources,
            ToolsSubpage::Network,
            ToolsSubpage::Dns,
            ToolsSubpage::Logs,
            ToolsSubpage::Tailscale,
            ToolsSubpage::MitmCapture,
            ToolsSubpage::MitmCertificate,
            ToolsSubpage::MitmModules,
            ToolsSubpage::MitmHostnames,
            ToolsSubpage::MitmOptions,
            ToolsSubpage::Theme,
            ToolsSubpage::Keybindings,
            ToolsSubpage::Backup,
        ] {
            state.tools.subpage = subpage;
            if subpage == ToolsSubpage::Resources {
                for rtab in [ResourcesTab::Rules, ResourcesTab::Providers] {
                    state.tools.resources_tab = rtab;
                    render_test_frame(&mut terminal, &mut state, &mut hit_map);
                    assert_buffer_has_zero_forbidden_chars(
                        &terminal,
                        &format!("Tools/Resources/{rtab:?}/{lang}"),
                    );
                }
            } else {
                render_test_frame(&mut terminal, &mut state, &mut hit_map);
                assert_buffer_has_zero_forbidden_chars(
                    &terminal,
                    &format!("Tools/{subpage:?}/{lang}"),
                );
            }
        }

        // 7) 全部悬浮弹窗
        let modals = vec![
            ModalState::CommandPalette {
                query: String::new(),
                selected: 0,
            },
            ModalState::Help { scroll: 0 },
            ModalState::Confirm {
                title: "Confirm".into(),
                message: "Proceed?".into(),
                action: ConfirmAction::CloseAllConnections,
                focus_confirm: false,
                scroll: 0,
            },
            ModalState::ImportProfile {
                name: "Demo".into(),
                source: "https://example.com/sub.yaml".into(),
                focus: ImportField::Name,
                prefer_local_file: false,
                error: None,
            },
            ModalState::EditPort {
                value: "7890".into(),
                error: None,
            },
            ModalState::DnsQuery {
                domain: "example.com".into(),
                record_type: "A".into(),
                focus: cordtui_tui::DnsQueryField::Domain,
                error: None,
            },
            ModalState::TrafficRankDetail {
                dimension: TrafficRankDimension::Apps,
                query: String::new(),
                selected: 0,
                scroll: 0,
            },
            ModalState::ValidationWarnings {
                profile_name: "Demo".into(),
                warnings: vec![ValidationWarning {
                    level: "warning".into(),
                    code: "W001".into(),
                    path: "dns".into(),
                    message: "sample warning".into(),
                }],
                scroll: 0,
                reloaded: true,
                ephemeral_payload: false,
            },
            ModalState::ProxyGroupPicker {
                selected: 0,
                scroll: 0,
            },
            ModalState::MemoryDetail { scroll: 0 },
            ModalState::ProfileDetail { scroll: 0 },
            ModalState::ServiceStatusDetail { scroll: 0 },
        ];
        state.active_tab = Tab::Dashboard;
        for modal in modals {
            state.modal = Some(modal);
            render_test_frame(&mut terminal, &mut state, &mut hit_map);
            assert_buffer_has_zero_forbidden_chars(&terminal, &format!("Modal/{lang}"));
        }
        state.modal = None;
    }

    executor.shutdown();
}

#[tokio::test]
async fn dashboard_four_rows_three_activity_pills_and_group_jump() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 120).await;

    state.overview.push_traffic(TrafficSample {
        up_bytes_per_sec: 12_000,
        down_bytes_per_sec: 256_000,
    });
    state.overview.push_traffic(TrafficSample {
        up_bytes_per_sec: 24_000,
        down_bytes_per_sec: 512_000,
    });

    let mut terminal = Terminal::new(TestBackend::new(136, 38)).expect("init TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let screen_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(screen_zh.contains("cordtui"));
    assert!(screen_zh.contains("仪表盘"));
    assert!(screen_zh.contains("203.0.113.42"));
    assert!(screen_zh.contains("🇰🇷"));
    assert!(screen_zh.contains("192.0.2.10"));
    assert!(screen_zh.contains("Google"));
    assert!(screen_zh.contains("GitHub"));
    assert!(screen_zh.contains("YouTube"));
    assert!(screen_zh.contains("OpenAI"));
    assert!(screen_zh.contains("实时连接"));
    assert!(screen_zh.contains("最近请求"));
    assert!(screen_zh.contains("DNS查询"));
    assert_eq!(backend.active_connections_subscriptions(), 0);

    // 切换 Row 4 左卡 3 胶囊：点击「最近请求」与「DNS查询」
    let (rec_x, rec_y) = hit_map
        .center_of(&MouseTarget::DashboardActivityTab(
            DashboardActivityTab::RecentRequests,
        ))
        .expect("RecentRequests pill must be registered");
    let act = map_mouse_event(&hit_map, &mut dbl, mouse_click(rec_x, rec_y), t0);
    assert_eq!(
        act,
        Action::SetDashboardActivityTab(DashboardActivityTab::RecentRequests)
    );
    state.reduce(act);
    assert_eq!(
        state.overview.activity_tab,
        DashboardActivityTab::RecentRequests
    );

    let (dns_x, dns_y) = hit_map
        .center_of(&MouseTarget::DashboardActivityTab(
            DashboardActivityTab::DnsQueries,
        ))
        .expect("DnsQueries pill must be registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(dns_x, dns_y),
        t0 + Duration::from_millis(400),
    ));
    assert_eq!(
        state.overview.activity_tab,
        DashboardActivityTab::DnsQueries
    );

    // 点击 Row 2 出站模式「全局」分段胶囊
    let (global_x, global_y) = hit_map
        .center_of(&MouseTarget::ModeOption(TunnelMode::Global))
        .expect("ModeOption(Global) registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(global_x, global_y),
        t0 + Duration::from_millis(800),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(backend.snapshot().general.mode, TunnelMode::Global);

    // 点击 Row 3 内网 IP 卡中的局域网代理与 Row 2 TUN 开关
    let (lan_x, lan_y) = hit_map
        .center_of(&MouseTarget::OverviewAllowLanToggle)
        .expect("OverviewAllowLanToggle registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(lan_x, lan_y),
        t0 + Duration::from_millis(1200),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.snapshot().general.allow_lan);

    let (tun_x, tun_y) = hit_map
        .center_of(&MouseTarget::OverviewTunToggle)
        .expect("OverviewTunToggle registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(tun_x, tun_y),
        t0 + Duration::from_millis(1600),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.snapshot().general.tun.enable);

    // 点击右上语言胶囊热切换 English
    let (lang_x, lang_y) = hit_map
        .center_of(&MouseTarget::ToggleLanguageButton)
        .expect("ToggleLanguageButton registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(lang_x, lang_y),
        t0 + Duration::from_millis(2000),
    ));
    assert_eq!(state.language, UiLanguage::EnUs);
    let screen_en = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(screen_en.contains("Dashboard"));
    assert!(screen_en.contains("Outbound"));

    // 点击 Row 4 策略组快捷卡 "AUTO" 跳转 Proxies
    let (grp_x, grp_y) = hit_map
        .center_of(&MouseTarget::OverviewProxyGroupCard("AUTO".into()))
        .expect("OverviewProxyGroupCard(AUTO) registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(grp_x, grp_y),
        t0 + Duration::from_millis(2400),
    ));
    executor.dispatch_all(effects);
    assert_eq!(state.active_tab, Tab::Proxies);
    assert_eq!(state.proxies.current_group_name(), Some("AUTO"));

    executor.shutdown();
}

#[tokio::test]
async fn proxies_adaptive_columns_nested_group_single_click_locate_and_modal_intercept() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    state.reduce(Action::SwitchTab(Tab::Proxies));
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    // 1) 验证 4 / 3 / 2 / 1 列自适应断点（侧栏占 20+2=22 列，因此 160->138>=132 为 4 列）
    let mut term4 = Terminal::new(TestBackend::new(160, 36)).expect("4-col");
    let screen4 = render_test_frame(&mut term4, &mut state, &mut hit_map);
    assert_eq!(state.proxies.grid_columns, 4);
    // 嵌套策略组 AUTO 应显示 `Fallback(HK-01)`
    assert!(
        screen4.contains("Fallback(HK-01)"),
        "nested group should display GroupType(now):\n{screen4}"
    );

    let mut term3 = Terminal::new(TestBackend::new(124, 36)).expect("3-col");
    render_test_frame(&mut term3, &mut state, &mut hit_map);
    assert_eq!(state.proxies.grid_columns, 3);

    let mut term2 = Terminal::new(TestBackend::new(92, 32)).expect("2-col");
    render_test_frame(&mut term2, &mut state, &mut hit_map);
    assert_eq!(state.proxies.grid_columns, 2);

    let mut term1 = Terminal::new(TestBackend::new(60, 24)).expect("1-col");
    render_test_frame(&mut term1, &mut state, &mut hit_map);
    assert_eq!(state.proxies.grid_columns, 1);

    // 2) 单击节点卡片 JP-01（index 1）即刻切换
    render_test_frame(&mut term3, &mut state, &mut hit_map);
    let (node1_x, node1_y) = hit_map
        .center_of(&MouseTarget::ProxyNodeRow(1))
        .expect("ProxyNodeRow(1) must be registered");
    let click_act = map_mouse_event(&hit_map, &mut dbl, mouse_click(node1_x, node1_y), t0);
    assert_eq!(
        click_act,
        Action::SelectProxyNode {
            index: 1,
            activate: true
        }
    );
    let effects = state.reduce(click_act);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(
        backend.snapshot().proxies.groups[0].now.as_deref(),
        Some("JP-01")
    );

    // 3) 移动光标到其他节点，点击 [ 定位 ] 按钮一键聚焦回当前生效节点 JP-01 (index 1)
    state.proxies.selected_node = 3;
    let (loc_x, loc_y) = hit_map
        .center_of(&MouseTarget::ProxiesLocateButton)
        .expect("ProxiesLocateButton must be registered");
    let loc_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(loc_x, loc_y),
        t0 + Duration::from_millis(500),
    );
    assert_eq!(loc_act, Action::LocateActiveProxy);
    state.reduce(loc_act);
    assert_eq!(state.proxies.selected_node, 1);

    // 4) 弹窗遮罩反向优先拦截底层点击与滚轮
    let (tab4_x, tab4_y) = hit_map
        .center_of(&MouseTarget::Tab(Tab::Requests))
        .expect("Sidebar Tab(Requests) registered");
    state.reduce(map_key_event(&state, key(KeyCode::Char('?'))));
    assert!(matches!(state.modal, Some(ModalState::Help { .. })));
    render_test_frame(&mut term3, &mut state, &mut hit_map);
    let click_behind = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(tab4_x, tab4_y),
        t0 + Duration::from_millis(1000),
    );
    assert_eq!(click_behind, Action::DismissOverlay);
    assert_eq!(hit_map.scroll_target(tab4_x, tab4_y), None);

    executor.shutdown();
}

#[tokio::test]
async fn dashboard_fc7_detail_modals_release_memory_intranet_port_and_group_scroll() {
    use cordtui_domain::{
        ProfileEntry, ProxyGroup, ProxyGroupType, ProxyNode, SubscriptionUserInfo,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    let backend = Arc::new(MockBackend::with_sample_data());
    let mut config = TuiConfig::default();
    // 配置 5 个服务探测目标，验证弹窗展示全量服务而非仅首页 2x2 前 4 项。
    config
        .service_probes
        .push(cordtui_domain::ServiceProbeTarget {
            name: "ExtraSvc".into(),
            url: "https://extra.example.com".into(),
        });
    let mut state = AppState::new(&config, true, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    // 注入高用量（>=90%）且即将到期（<=7 天）的激活订阅，以及一个超时策略组和额外多组触发滚动。
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);
    state.profiles.entries = vec![ProfileEntry {
        id: "p-warn".into(),
        name: "WarnSub".into(),
        source_url: Some("https://example.com/sub?token=secret-value".into()),
        updated_at_rfc3339: Some("2025-01-01T00:00:00Z".into()),
        active: true,
        subscription_info: Some(SubscriptionUserInfo {
            upload_bytes: 5 * 1024 * 1024 * 1024,
            download_bytes: 90 * 1024 * 1024 * 1024,
            total_bytes: 100 * 1024 * 1024 * 1024,
            expire_unix: Some(now_secs + 3 * 86_400),
        }),
        auto_update: None,
        auto_update_interval_minutes: None,
        has_age_key: false,
    }];
    state.general.mixed_port = 7890;
    state.proxies.catalog.nodes.push(ProxyNode {
        name: "DEAD-NODE".into(),
        node_type: "Trojan".into(),
        alive: false,
        delay_ms: None,
        udp: false,
    });
    state.proxies.catalog.groups.push(ProxyGroup {
        name: "TIMEOUT-GRP".into(),
        group_type: ProxyGroupType::Selector,
        now: Some("DEAD-NODE".into()),
        fixed: None,
        members: vec!["DEAD-NODE".into()],
    });
    for i in 1..=8 {
        state.proxies.catalog.groups.push(ProxyGroup {
            name: format!("G-MORE-{i}"),
            group_type: ProxyGroupType::Selector,
            now: Some("DIRECT".into()),
            fixed: None,
            members: vec!["DIRECT".into()],
        });
    }

    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();
    let mut term = Terminal::new(TestBackend::new(140, 40)).expect("term");

    // 1) IntranetIpCard 显示混合端口；mixed_port=0 时显示已禁用
    let screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(
        screen.contains("7890"),
        "intranet card should show mixed port:\n{screen}"
    );
    assert!(
        screen.contains("超时") || screen.contains("TO"),
        "dashboard group card should warn on timeout:\n{screen}"
    );
    state.general.mixed_port = 0;
    let disabled_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(
        disabled_screen.contains("混合端口已禁用")
            || disabled_screen.contains("Mixed port disabled")
    );
    state.general.mixed_port = 7890;

    // 2) Dashboard 策略组卡片翻页滚动
    render_test_frame(&mut term, &mut state, &mut hit_map);
    let (next_x, next_y) = hit_map
        .center_of(&MouseTarget::OverviewGroupsScrollNext)
        .expect("OverviewGroupsScrollNext must be registered when groups overflow");
    let scroll_act = map_mouse_event(&hit_map, &mut dbl, mouse_click(next_x, next_y), t0);
    assert_eq!(scroll_act, Action::ScrollDashboardGroups(1));
    state.reduce(scroll_act);
    assert!(state.overview.groups_scroll >= 1);

    // 3) 点击内存卡打开 MemoryDetailSheet 并点击 [ 释放内存 ]
    let (mem_x, mem_y) = hit_map
        .center_of(&MouseTarget::OverviewMemoryCard)
        .expect("OverviewMemoryCard registered");
    let mem_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(mem_x, mem_y),
        t0 + Duration::from_millis(400),
    );
    assert_eq!(mem_act, Action::OpenMemoryDetailModal);
    executor.dispatch_all(state.reduce(mem_act));
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(matches!(state.modal, Some(ModalState::MemoryDetail { .. })));
    let mem_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(mem_screen.contains("RSS"));
    assert_buffer_has_zero_forbidden_chars(&term, "MemoryDetailModal");

    let (rel_x, rel_y) = hit_map
        .center_of(&MouseTarget::OverviewReleaseMemoryButton)
        .expect("OverviewReleaseMemoryButton registered");
    let rel_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(rel_x, rel_y),
        t0 + Duration::from_millis(800),
    );
    assert_eq!(rel_act, Action::ReleaseCoreMemory);
    executor.dispatch_all(state.reduce(rel_act));
    drain_events(&mut state, &executor, &mut rx, 100).await;
    assert!(
        backend
            .recorded_calls()
            .iter()
            .any(|c| matches!(c, MockCall::ReleaseCoreMemory))
    );
    state.reduce(Action::DismissOverlay);

    // 4) 点击配置卡打开 ProfileDetailSheet（脱敏 URL + >=90% 高用量提示）
    render_test_frame(&mut term, &mut state, &mut hit_map);
    let (prof_x, prof_y) = hit_map
        .center_of(&MouseTarget::OverviewProfileCard)
        .expect("OverviewProfileCard registered");
    let prof_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(prof_x, prof_y),
        t0 + Duration::from_millis(1200),
    );
    assert_eq!(prof_act, Action::OpenProfileDetailModal);
    state.reduce(prof_act);
    let prof_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(prof_screen.contains("WarnSub"));
    assert!(!prof_screen.contains("secret-value"));
    assert!(prof_screen.contains("95%") || prof_screen.contains("90%"));
    assert_buffer_has_zero_forbidden_chars(&term, "ProfileDetailModal");
    state.reduce(Action::DismissOverlay);

    // 5) 点击服务状态卡打开 ServiceStatusSheet 并单条复测第 5 项服务
    render_test_frame(&mut term, &mut state, &mut hit_map);
    let (svc_x, svc_y) = hit_map
        .center_of(&MouseTarget::OverviewServicesCard)
        .expect("OverviewServicesCard registered");
    let svc_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(svc_x, svc_y),
        t0 + Duration::from_millis(1600),
    );
    assert_eq!(svc_act, Action::OpenServiceStatusModal);
    state.reduce(svc_act);
    let svc_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(svc_screen.contains("ExtraSvc"));
    assert!(svc_screen.contains("未提供") || svc_screen.contains("N/A"));
    assert_buffer_has_zero_forbidden_chars(&term, "ServiceStatusModal");

    let (retest_x, retest_y) = hit_map
        .center_of(&MouseTarget::OverviewRetestService(4))
        .expect("OverviewRetestService(4) registered");
    let retest_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(retest_x, retest_y),
        t0 + Duration::from_millis(2000),
    );
    assert_eq!(retest_act, Action::RetestServiceProbe(4));
    executor.dispatch_all(state.reduce(retest_act));
    drain_events(&mut state, &executor, &mut rx, 80).await;

    executor.shutdown();
}

#[tokio::test]
async fn proxies_fc8_list_collapse_density_hide_timeout_picker_delay_click_and_queued() {
    use cordtui_domain::{ProxyGroup, ProxyGroupType, ProxyNode};
    use cordtui_tui::{ProxiesLayout, ProxiesViewMode, ProxyCardSize};

    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    // 额外追加多个策略组和一个超时节点，覆盖溢出下拉选择器与隐藏超时过滤。
    state.proxies.catalog.nodes.push(ProxyNode {
        name: "DEAD-01".into(),
        node_type: "Shadowsocks".into(),
        alive: false,
        delay_ms: None,
        udp: false,
    });
    if let Some(g0) = state.proxies.catalog.groups.first_mut() {
        g0.members.push("DEAD-01".into());
    }
    for i in 1..=8 {
        state.proxies.catalog.groups.push(ProxyGroup {
            name: format!("EXTRA-GROUP-{i}"),
            group_type: ProxyGroupType::Selector,
            now: Some("DIRECT".into()),
            fixed: None,
            members: vec!["DIRECT".into()],
        });
    }

    state.reduce(Action::SwitchTab(Tab::Proxies));
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();
    let mut term = Terminal::new(TestBackend::new(124, 36)).expect("term");

    // 1) 布局密度与卡片尺寸切换（Tight 比 Standard 列数更密）
    render_test_frame(&mut term, &mut state, &mut hit_map);
    assert_eq!(state.proxies.layout, ProxiesLayout::Standard);
    assert_eq!(state.proxies.card_size, ProxyCardSize::Standard);
    let std_cols = state.proxies.grid_columns;

    let (layout_x, layout_y) = hit_map
        .center_of(&MouseTarget::ProxiesLayoutButton)
        .expect("ProxiesLayoutButton registered");
    let act = map_mouse_event(&hit_map, &mut dbl, mouse_click(layout_x, layout_y), t0);
    assert_eq!(act, Action::CycleProxiesLayout);
    let effects = state.reduce(act);
    assert!(
        matches!(effects.as_slice(), [Effect::Persist(p)] if p.proxies.layout == ProxiesLayout::Loose)
    );
    assert_eq!(state.proxies.layout, ProxiesLayout::Loose);
    render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(state.proxies.grid_columns < std_cols);

    state.reduce(Action::CycleProxiesLayout);
    assert_eq!(state.proxies.layout, ProxiesLayout::Tight);
    render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(state.proxies.grid_columns >= std_cols);

    let (card_x, card_y) = hit_map
        .center_of(&MouseTarget::ProxiesCardSizeButton)
        .expect("ProxiesCardSizeButton registered");
    let card_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(card_x, card_y),
        t0 + Duration::from_millis(400),
    );
    assert_eq!(card_act, Action::CycleProxiesCardSize);
    state.reduce(card_act);
    assert_eq!(state.proxies.card_size, ProxyCardSize::Loose);
    state.reduce(Action::CycleProxiesCardSize);
    assert_eq!(state.proxies.card_size, ProxyCardSize::Compact);
    // 切回 Standard 便于后续断言
    state.reduce(Action::CycleProxiesCardSize);
    state.reduce(Action::CycleProxiesLayout);

    // 2) 隐藏超时节点过滤 DEAD-01
    let screen_before = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(screen_before.contains("DEAD-01"));
    let (hide_x, hide_y) = hit_map
        .center_of(&MouseTarget::ProxiesHideTimeoutButton)
        .expect("ProxiesHideTimeoutButton registered");
    let hide_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(hide_x, hide_y),
        t0 + Duration::from_millis(800),
    );
    assert_eq!(hide_act, Action::ToggleHideTimeoutProxies);
    state.reduce(hide_act);
    let screen_hidden = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(!screen_hidden.contains("DEAD-01"));
    state.reduce(Action::ToggleHideTimeoutProxies);

    // 3) 策略组溢出下拉选择器弹窗跳转
    render_test_frame(&mut term, &mut state, &mut hit_map);
    let (picker_x, picker_y) = hit_map
        .center_of(&MouseTarget::ProxiesGroupPickerButton)
        .expect("ProxiesGroupPickerButton must appear on overflow");
    let picker_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(picker_x, picker_y),
        t0 + Duration::from_millis(1200),
    );
    assert_eq!(picker_act, Action::OpenProxyGroupPicker);
    state.reduce(picker_act);
    assert!(matches!(
        state.modal,
        Some(ModalState::ProxyGroupPicker { .. })
    ));
    let picker_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(picker_screen.contains("EXTRA-GROUP-1"));
    assert_buffer_has_zero_forbidden_chars(&term, "ProxyGroupPicker");
    let (row_x, row_y) = hit_map
        .center_of(&MouseTarget::ProxyGroupPickerRow(2))
        .expect("ProxyGroupPickerRow(2) registered");
    let pick_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(row_x, row_y),
        t0 + Duration::from_millis(1600),
    );
    assert_eq!(pick_act, Action::PickProxyGroup(2));
    state.reduce(pick_act);
    assert_eq!(state.modal, None);
    assert_eq!(state.proxies.selected_group, 2);
    state.reduce(Action::SelectProxyGroup { index: 0 });

    // 4) 单击延迟数字区域只单测该节点，不切换当前节点
    let active_before = state.proxies.catalog.groups[0].now.clone();
    render_test_frame(&mut term, &mut state, &mut hit_map);
    let (delay_x, delay_y) = hit_map
        .center_of(&MouseTarget::ProxyNodeDelayButton {
            group_index: 0,
            node_index: 2,
        })
        .expect("ProxyNodeDelayButton(0,2) registered");
    let delay_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(delay_x, delay_y),
        t0 + Duration::from_millis(2000),
    );
    assert_eq!(
        delay_act,
        Action::TestProxyNodeDelay {
            group_index: 0,
            node_index: 2,
        }
    );
    let delay_effects = state.reduce(delay_act);
    assert!(
        delay_effects
            .iter()
            .any(|e| matches!(e, Effect::TestProxyDelay { .. }))
    );
    assert_eq!(state.proxies.catalog.groups[0].now, active_before);

    // 5) queued 与 testing 测速状态区分展示
    state.proxies.testing_proxies.clear();
    state.proxies.queued_proxies.clear();
    let first_name = state.proxies.catalog.groups[0].members[0].clone();
    let second_name = state.proxies.catalog.groups[0].members[1].clone();
    state.proxies.testing_proxies.insert(first_name.clone());
    state.proxies.queued_proxies.insert(second_name.clone());
    let qt_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(
        qt_screen.contains("..."),
        "testing node should render '...':\n{qt_screen}"
    );
    assert!(
        qt_screen.contains("排队") || qt_screen.contains("queued"),
        "queued node should render queued label:\n{qt_screen}"
    );
    state.apply_backend_event(BackendEvent::ProxyDelayStarted {
        proxy: second_name.clone(),
    });
    assert!(!state.proxies.queued_proxies.contains(&second_name));
    assert!(state.proxies.testing_proxies.contains(&second_name));
    state.proxies.testing_proxies.clear();

    // 6) List 多组折叠/展开视图交互
    let (mode_x, mode_y) = hit_map
        .center_of(&MouseTarget::ProxiesViewModeButton)
        .expect("ProxiesViewModeButton registered");
    let mode_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(mode_x, mode_y),
        t0 + Duration::from_millis(2400),
    );
    assert_eq!(mode_act, Action::ToggleProxiesViewMode);
    state.reduce(mode_act);
    assert_eq!(state.proxies.view_mode, ProxiesViewMode::List);
    let list_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(list_screen.contains("AUTO"));
    assert!(list_screen.contains("HK-01"));
    assert_buffer_has_zero_forbidden_chars(&term, "ProxiesListView");

    // 点击第一个策略组头将其折叠，组内节点应不再渲染
    let (hdr_x, hdr_y) = hit_map
        .find_rect(|t| matches!(t, MouseTarget::ProxyGroupHeaderToggle(0)))
        .map(|r| (r.x + 4, r.y))
        .expect("ProxyGroupHeaderToggle(0) registered");
    let fold_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(hdr_x, hdr_y),
        t0 + Duration::from_millis(2800),
    );
    assert_eq!(fold_act, Action::ToggleProxyGroupCollapsed { index: 0 });
    state.reduce(fold_act);
    assert!(
        state
            .proxies
            .collapsed_groups
            .contains(&state.proxies.catalog.groups[0].name)
    );
    let collapsed_screen = render_test_frame(&mut term, &mut state, &mut hit_map);
    assert!(!collapsed_screen.contains("DEAD-01"));

    // 再次点击展开
    state.reduce(Action::ToggleProxyGroupCollapsed { index: 0 });
    assert!(
        !state
            .proxies
            .collapsed_groups
            .contains(&state.proxies.catalog.groups[0].name)
    );

    executor.shutdown();
}

#[tokio::test]
async fn requests_dual_pane_dns_query_hot_hosts_and_on_demand_connections_stream() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(256);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.start_core_streams();

    assert_eq!(backend.active_connections_subscriptions(), 0);

    // 切入 Requests 页 -> /connections 0 -> 1
    let effects = state.reduce(Action::SwitchTab(Tab::Requests));
    executor.dispatch_all(effects);
    assert!(wait_until(200, || backend.active_connections_subscriptions() == 1).await);

    // 推送多条连接（含 PROXY / DIRECT / REJECT）验证分流比例与热点主机排序
    backend
        .push_connections(ConnectionSnapshot {
            download_total: 8000,
            recent_closed: vec![],
            upload_total: 2000,
            connections: vec![
                ConnectionItem {
                    id: "c1".into(),
                    host: "api.example.com".into(),
                    destination_port: "443".into(),
                    network: "tcp".into(),
                    rule: "MATCH".into(),
                    chains: vec!["HK-01".into()],
                    download_bytes: 500,
                    upload_bytes: 100,
                    start_rfc3339: "2026-12-25T08:00:00Z".into(),
                    process: Some("curl".into()),
                    ..ConnectionItem::default()
                },
                ConnectionItem {
                    id: "c2".into(),
                    host: "api.example.com".into(),
                    destination_port: "443".into(),
                    network: "tcp".into(),
                    rule: "MATCH".into(),
                    chains: vec!["HK-01".into()],
                    download_bytes: 400,
                    upload_bytes: 100,
                    start_rfc3339: "2026-12-25T08:00:01Z".into(),
                    process: Some("curl".into()),
                    ..ConnectionItem::default()
                },
                ConnectionItem {
                    id: "c3".into(),
                    host: "cdn.example.net".into(),
                    destination_port: "443".into(),
                    network: "tcp".into(),
                    rule: "DIRECT".into(),
                    chains: vec!["DIRECT".into()],
                    download_bytes: 6000,
                    upload_bytes: 1000,
                    start_rfc3339: "2026-12-25T08:00:02Z".into(),
                    process: Some("apt".into()),
                    ..ConnectionItem::default()
                },
            ],
        })
        .await;
    drain_events(&mut state, &executor, &mut rx, 80).await;

    let mut terminal = Terminal::new(TestBackend::new(136, 38)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(screen.contains("抓包概览"));
    assert!(screen.contains("分流与质量"));
    assert!(screen.contains("热点主机"));
    assert!(screen.contains("api.example.com"));
    assert!(screen.contains("cdn.example.net"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Requests/Connections");

    // 点击 [ 按流量 ] 切换热点主机排序
    let (traf_x, traf_y) = hit_map
        .center_of(&MouseTarget::RequestsHotHostSort(true))
        .expect("RequestsHotHostSort(true) registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(traf_x, traf_y),
        t0,
    ));
    assert!(state.requests.hot_hosts_by_traffic);

    // 切换左栏到 [ DNS ]，发起真实 dns_query 并记录 DnsQueryRecord
    let (dns_x, dns_y) = hit_map
        .center_of(&MouseTarget::RequestsLeftTab(RequestsLeftTab::Dns))
        .expect("RequestsLeftTab(Dns) registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(dns_x, dns_y),
        t0 + Duration::from_millis(400),
    ));
    assert_eq!(state.requests.left_tab, RequestsLeftTab::Dns);

    state.reduce(map_key_event(&state, key(KeyCode::Char('n'))));
    assert!(matches!(state.modal, Some(ModalState::DnsQuery { .. })));
    for ch in "docs.example.com".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    assert_eq!(state.dns_records.len(), 1);
    assert_eq!(state.dns_records[0].domain, "docs.example.com");
    assert_eq!(state.dns_records[0].record_type, "A");
    assert_eq!(state.dns_records[0].answers, vec!["192.0.2.1"]);
    assert!(
        backend
            .recorded_calls()
            .contains(&MockCall::DnsQuery("docs.example.com".into(), "A".into()))
    );

    let dns_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(dns_screen.contains("docs.example.com"));
    assert!(dns_screen.contains("192.0.2.1"));

    // 鼠标点击 [ 断开 ] 单条断开按钮（真实 HitMap -> CloseSelectedConnection）
    state.requests.left_tab = RequestsLeftTab::Connections;
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (close_x, close_y) = hit_map
        .center_of(&MouseTarget::ConnectionCloseSelectedButton)
        .expect("ConnectionCloseSelectedButton must be registered");
    let close_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(close_x, close_y),
        t0 + Duration::from_millis(800),
    );
    assert_eq!(close_act, Action::CloseSelectedConnection);
    let effects = state.reduce(close_act);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(
        backend
            .recorded_calls()
            .iter()
            .any(|c| matches!(c, MockCall::CloseConnection(_)))
    );

    state.reduce(map_key_event(&state, key(KeyCode::Char('X'))));
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('y'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(
        backend
            .recorded_calls()
            .contains(&MockCall::CloseAllConnections)
    );

    // 仪表盘复用连接流，切到其他页面后退订。
    let effects = state.reduce(Action::SwitchTab(Tab::Dashboard));
    executor.dispatch_all(effects);
    assert_eq!(backend.active_connections_subscriptions(), 1);
    executor.dispatch_all(state.reduce(Action::SwitchTab(Tab::Proxies)));
    assert!(wait_until(200, || backend.active_connections_subscriptions() == 0).await);

    executor.shutdown();
}

#[tokio::test]
async fn traffic_page_ranges_paging_stacked_chart_and_three_rankings() {
    let mut snapshot = MockBackend::with_sample_data().snapshot();
    let sample_conns = ConnectionSnapshot {
        download_total: 10_000_000,
        recent_closed: vec![],
        upload_total: 2_000_000,
        connections: vec![
            ConnectionItem {
                id: "t1".into(),
                host: "video.example.com".into(),
                destination_port: "443".into(),
                network: "tcp".into(),
                rule: "MATCH".into(),
                chains: vec!["HK-01".into()],
                download_bytes: 8_000_000,
                upload_bytes: 1_000_000,
                start_rfc3339: "2026-12-25T08:00:00Z".into(),
                process: Some("chrome".into()),
                ..ConnectionItem::default()
            },
            ConnectionItem {
                id: "t2".into(),
                host: "mirror.example.org".into(),
                destination_port: "443".into(),
                network: "tcp".into(),
                rule: "DIRECT".into(),
                chains: vec!["DIRECT".into()],
                download_bytes: 2_000_000,
                upload_bytes: 1_000_000,
                start_rfc3339: "2026-12-25T08:01:00Z".into(),
                process: Some("apt".into()),
                ..ConnectionItem::default()
            },
        ],
    };
    let mut ledger = cordtui_domain::TrafficLedger::new();
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1_700_000_000, |d| d.as_secs());
    ledger.record_snapshot(&sample_conns, now_secs);
    snapshot.traffic_report = Some(ledger.report(TrafficRange::Day, 0, now_secs));
    snapshot.connections = sample_conns;
    let backend = Arc::new(MockBackend::from_snapshot(snapshot));

    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);

    // 切入 Traffic 页并加载 cordd 持久化报表，绝不开启常驻连接流！
    executor.dispatch(Effect::LoadTrafficReport {
        bucket_index: None,
        range: TrafficRange::Day,
        period_offset: 0,
    });
    let effects = state.reduce(Action::SwitchTab(Tab::Traffic));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(backend.active_connections_subscriptions(), 0);

    let mut terminal = Terminal::new(TestBackend::new(136, 38)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let day_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(day_screen.contains("流量统计"));
    assert!(day_screen.contains("应用"));
    assert!(day_screen.contains("域名"));
    assert!(day_screen.contains("节点"));
    assert!(day_screen.contains("chrome"));
    assert!(day_screen.contains("video.example.com"));
    assert!(day_screen.contains("HK-01"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Traffic/Day");

    // 点击 [  周  ] 与 [  月  ] 切换周期
    let (wk_x, wk_y) = hit_map
        .center_of(&MouseTarget::TrafficRangeOption(TrafficRange::Week))
        .expect("TrafficRangeOption(Week) registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(wk_x, wk_y),
        t0,
    ));
    assert_eq!(state.traffic_view.range, TrafficRange::Week);
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert_buffer_has_zero_forbidden_chars(&terminal, "Traffic/Week");

    let (mo_x, mo_y) = hit_map
        .center_of(&MouseTarget::TrafficRangeOption(TrafficRange::Month))
        .expect("TrafficRangeOption(Month) registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(mo_x, mo_y),
        t0 + Duration::from_millis(400),
    ));
    assert_eq!(state.traffic_view.range, TrafficRange::Month);

    // 点击 [ ‹ ] 翻到上一月，再点 [ › ] 回到当月
    let (prev_x, prev_y) = hit_map
        .center_of(&MouseTarget::TrafficPeriodPrev)
        .expect("TrafficPeriodPrev registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(prev_x, prev_y),
        t0 + Duration::from_millis(800),
    ));
    assert_eq!(state.traffic_view.period_offset, -1);

    let (next_x, next_y) = hit_map
        .center_of(&MouseTarget::TrafficPeriodNext)
        .expect("TrafficPeriodNext registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(next_x, next_y),
        t0 + Duration::from_millis(1200),
    ));
    assert_eq!(state.traffic_view.period_offset, 0);

    // 切回 Day 以确保渲染包含 mock 持久化 Day 报表中的排行榜明细按钮
    let (day_x, day_y) = hit_map
        .center_of(&MouseTarget::TrafficRangeOption(TrafficRange::Day))
        .expect("TrafficRangeOption(Day) registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(day_x, day_y),
        t0 + Duration::from_millis(1400),
    ));
    render_test_frame(&mut terminal, &mut state, &mut hit_map);

    // 点击底部 [ 全部应用 N › ] 弹出真实排行榜明细弹窗并校验零违禁符号
    let (det_x, det_y) = hit_map
        .center_of(&MouseTarget::TrafficRankDetailButton(
            TrafficRankDimension::Apps,
        ))
        .expect("TrafficRankDetailButton(Apps) must be registered");
    let det_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(det_x, det_y),
        t0 + Duration::from_millis(1600),
    );
    assert_eq!(
        det_act,
        Action::OpenTrafficRankDetail(TrafficRankDimension::Apps)
    );
    state.reduce(det_act);
    assert!(matches!(
        state.modal,
        Some(ModalState::TrafficRankDetail {
            dimension: TrafficRankDimension::Apps,
            ..
        })
    ));
    let det_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(det_screen.contains("chrome"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Traffic/RankDetail");
    state.reduce(Action::ModalCancel);
    assert!(state.modal.is_none());

    executor.shutdown();
}

#[tokio::test]
async fn tools_grouped_menu_subpages_on_demand_logs_zero_one_zero_and_disabled_capability_notices()
{
    let backend = Arc::new(MockBackend::with_sample_data().with_capabilities(
        BackendCapabilities {
            supports_tun_toggle: true,
            supports_config_reload: true,
            ..BackendCapabilities::default()
        },
    ));
    let config = TuiConfig {
        log_buffer_capacity: 25,
        ..TuiConfig::default()
    };
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(256);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    // 进入 Tools 主菜单：此时 /logs 必须仍为 0！
    let effects = state.reduce(Action::SwitchTab(Tab::Tools));
    executor.dispatch_all(effects);
    assert_eq!(state.tools.subpage, ToolsSubpage::Menu);
    assert_eq!(backend.active_logs_subscriptions(), 0);

    let mut terminal = Terminal::new(TestBackend::new(136, 40)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let menu_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(menu_screen.contains("核心"));
    assert!(menu_screen.contains("MITM"));
    assert!(menu_screen.contains("设置"));
    assert!(menu_screen.contains("运行日志"));
    assert!(menu_screen.contains("Tailscale"));
    assert!(menu_screen.contains("HTTPS 解密"));

    // 1) 在工具主菜单直接点击 [ English ] 热切换语言，再切回 [ 简体中文 ]
    let (en_x, en_y) = hit_map
        .center_of(&MouseTarget::ToolsLanguageOption(UiLanguage::EnUs))
        .expect("ToolsLanguageOption(EnUs) registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(en_x, en_y),
        t0,
    ));
    assert_eq!(state.language, UiLanguage::EnUs);
    let (zh_x, zh_y) = hit_map
        .center_of(&MouseTarget::ToolsLanguageOption(UiLanguage::ZhCn))
        .expect("ToolsLanguageOption(ZhCn) registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(zh_x, zh_y),
        t0 + Duration::from_millis(400),
    ));
    assert_eq!(state.language, UiLanguage::ZhCn);

    // 2) 单击「运行日志」(index 3) -> /logs 严格 0 -> 1
    let (logs_x, logs_y) = hit_map
        .center_of(&MouseTarget::ToolsMenuRow(3))
        .expect("ToolsMenuRow(3) Logs must be registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(logs_x, logs_y),
        t0 + Duration::from_millis(800),
    ));
    executor.dispatch_all(effects);
    assert_eq!(state.tools.subpage, ToolsSubpage::Logs);
    assert!(wait_until(200, || backend.active_logs_subscriptions() == 1).await);

    // 推送 80 条日志验证环形缓冲上限 25
    for i in 0..80 {
        backend
            .push_log(LogEntry {
                timestamp_rfc3339: Some("2026-12-25T08:00:00Z".into()),
                level: LogLevel::Info,
                message: format!("log-entry-{i}"),
            })
            .await;
    }
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(state.logs.buffer.len(), 25);
    assert_eq!(state.logs.buffer.front().unwrap().message, "log-entry-55");

    // 点击级别胶囊 [ Warn ] 保持订阅 1 并重新订阅 Warning
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (warn_x, warn_y) = hit_map
        .center_of(&MouseTarget::LogLevelFilter(LogLevel::Warning))
        .expect("LogLevelFilter(Warning) registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(warn_x, warn_y),
        t0 + Duration::from_millis(1200),
    ));
    executor.dispatch_all(effects);
    assert_eq!(state.logs.min_level, LogLevel::Warning);
    assert!(
        wait_until(200, || {
            backend
                .recorded_calls()
                .contains(&MockCall::SubscribeLogs(LogLevel::Warning))
                && backend.active_logs_subscriptions() == 1
        })
        .await
    );

    // 按 Esc 返回工具主菜单 -> /logs 严格 1 -> 0，且不会退出 TUI！
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Esc)));
    executor.dispatch_all(effects);
    assert!(!state.should_quit);
    assert_eq!(state.tools.subpage, ToolsSubpage::Menu);
    assert!(wait_until(200, || backend.active_logs_subscriptions() == 0).await);

    // 3) 进入 Tailscale 与 MITM 子页展示内核未启用中性提示，点击 [ ‹ 返回工具 ] 回到主菜单
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Tailscale));
    executor.dispatch_all(effects);
    let ts_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(ts_screen.contains("当前内核未启用此功能"));
    let (back_x, back_y) = hit_map
        .center_of(&MouseTarget::ToolsBackButton)
        .expect("ToolsBackButton registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(back_x, back_y),
        t0 + Duration::from_millis(1600),
    ));
    executor.dispatch_all(effects);
    assert_eq!(state.tools.subpage, ToolsSubpage::Menu);

    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmCapture));
    executor.dispatch_all(effects);
    let mitm_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(mitm_screen.contains("MITM") && mitm_screen.contains("当前内核未启用此功能"));

    // 4) 进入 Network 子页修改 Allow LAN 与 Mixed Port
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Network));
    executor.dispatch_all(effects);
    state.tools.network_selected = 3; // Allow LAN
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char(' '))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.snapshot().general.allow_lan);

    state.tools.network_selected = 6; // Mixed Port
    state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    assert!(matches!(state.modal, Some(ModalState::EditPort { .. })));
    state.reduce(Action::InputClear);
    for ch in "8899".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(backend.snapshot().general.mixed_port, 8899);

    // 5) 进入 Resources 子页切换规则禁用 + 更新/健康检查提供者 + 更新 Geo
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Resources));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.snapshot().rules[0].disabled);

    // 4) 进入 Providers 子页通过真实鼠标按钮点击 [ 更新 ] 与 [ 检查 ]
    state.reduce(map_key_event(&state, key(KeyCode::Char('l'))));
    assert_eq!(state.tools.resources_tab, ResourcesTab::Providers);
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (upd_x, upd_y) = hit_map
        .center_of(&MouseTarget::ToolsProviderUpdate(0))
        .expect("ToolsProviderUpdate(0) must be registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(upd_x, upd_y),
        t0 + Duration::from_millis(2000),
    ));
    executor.dispatch_all(effects);
    let (chk_x, chk_y) = hit_map
        .center_of(&MouseTarget::ToolsProviderHealthcheck(0))
        .expect("ToolsProviderHealthcheck(0) must be registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(chk_x, chk_y),
        t0 + Duration::from_millis(2400),
    ));
    executor.dispatch_all(effects);
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('g'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let calls = backend.recorded_calls();
    assert!(calls.contains(&MockCall::UpdateProxyProvider("sample-proxies".into())));
    assert!(calls.contains(&MockCall::HealthcheckProxyProvider("sample-proxies".into())));
    assert!(calls.contains(&MockCall::UpdateGeo));

    // 5) 验证 Tools -> DNS 子页真实注册 DnsRecordRow + ScrollArea
    state.dns_records.push_front(DnsQueryRecord {
        id: 42,
        domain: "tools-dns.example.com".into(),
        record_type: "A".into(),
        answers: vec!["192.0.2.42".into()],
        delay_ms: 9,
        cached: false,
        route_tag: "CORE".into(),
        timestamp_rfc3339: "2026-12-25T08:00:00Z".into(),
    });
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Dns));
    executor.dispatch_all(effects);
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        hit_map.center_of(&MouseTarget::DnsRecordRow(0)).is_some(),
        "Tools -> DNS must register DnsRecordRow(0)"
    );

    // 6) 验证 Tools -> Keybindings 注册 ScrollArea(ToolsInfo)
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Keybindings));
    executor.dispatch_all(effects);
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let info_rect = hit_map
        .find_rect(|t| *t == MouseTarget::ScrollArea(ScrollRegion::ToolsInfo))
        .expect("Tools -> Keybindings must register ScrollArea(ToolsInfo)");
    assert_eq!(
        hit_map.scroll_target(info_rect.x + 1, info_rect.y + 1),
        Some(ScrollRegion::ToolsInfo)
    );

    executor.shutdown();
}

#[tokio::test]
async fn profiles_list_import_validate_warnings_activate_and_command_palette() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let profiles = Arc::new(MockProfileStore::new());
    let config = TuiConfig::default();

    // 1) 无 ProfileStore 渲染只读提示
    {
        let mut ro_state = AppState::new(&config, false, backend.capabilities());
        ro_state.reduce(Action::SwitchTab(Tab::Profiles));
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).expect("TestBackend");
        let mut hit_map = HitMap::new();
        let text = render_test_frame(&mut terminal, &mut ro_state, &mut hit_map);
        assert!(text.contains("只读") || text.contains("Read-Only"));
    }

    // 2) 注入 ProfileStore 验证 3 列卡片 + 导入 -> 校验告警弹窗 -> 激活 -> 删除确认
    let mut state = AppState::new(&config, true, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), Some(profiles.clone()), config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 40).await;

    state.reduce(Action::SwitchTab(Tab::Profiles));
    state.reduce(map_key_event(&state, key(KeyCode::Char('a'))));
    assert!(matches!(
        state.modal,
        Some(ModalState::ImportProfile {
            focus: ImportField::Name,
            ..
        })
    ));

    for ch in "WorkSub".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    state.reduce(map_key_event(&state, key(KeyCode::Tab)));
    for ch in "https://example.com/sub.yaml?token=secret123".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    assert_eq!(state.profiles.entries.len(), 1);
    let id = state.profiles.entries[0].id.clone();
    profiles.set_warnings(
        &id,
        vec![ValidationWarning {
            level: "warning".into(),
            code: "W001".into(),
            path: "dns.nameserver".into(),
            message: "fallback dns recommended".into(),
        }],
    );

    let mut terminal = Terminal::new(TestBackend::new(136, 32)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let prof_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert_eq!(state.profiles.grid_columns, 1);
    assert!(hit_map.center_of(&MouseTarget::ProfileRow(0)).is_some());
    assert!(prof_screen.contains("WorkSub"));
    assert!(!prof_screen.contains("secret123"));
    assert!(
        hit_map
            .center_of(&MouseTarget::ProfileCardUpdate(0))
            .is_some(),
        "remote profile card must show [更新] button"
    );

    // 验证本地 YAML 配置不显示 [更新] 按钮
    let _ = profiles
        .import_local_file("LocalCfg", std::path::Path::new("local.yaml"))
        .await;
    let effects = state.reduce(Action::RefreshCurrentView);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        hit_map
            .center_of(&MouseTarget::ProfileCardUpdate(1))
            .is_none(),
        "local YAML profile card must hide [更新] button"
    );
    state.profiles.selected = 0;

    // 仅校验（v）
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('v'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(matches!(
        state.modal,
        Some(ModalState::ValidationWarnings {
            reloaded: false,
            ..
        })
    ));
    state.reduce(map_key_event(&state, key(KeyCode::Esc)));

    // 激活配置（Enter）
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(matches!(
        state.modal,
        Some(ModalState::ValidationWarnings { reloaded: true, .. })
    ));
    assert!(
        backend
            .recorded_calls()
            .iter()
            .any(|c| matches!(c, MockCall::ReloadConfig(_)))
    );
    state.reduce(Action::DismissOverlay);

    // 远程订阅必须先确认引用范围。检查未返回时不能抢先按 y 删除。
    let check = state.reduce(map_key_event(&state, key(KeyCode::Char('d'))));
    assert!(matches!(
        check.as_slice(),
        [Effect::CheckProfileDeletion { .. }]
    ));
    assert!(
        state
            .reduce(map_key_event(&state, key(KeyCode::Char('y'))))
            .is_empty()
    );
    executor.dispatch_all(check);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(matches!(
        state.modal,
        Some(ModalState::Confirm {
            action: ConfirmAction::DeleteProfile { version: None, .. },
            focus_confirm: false,
            ..
        })
    ));
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('y'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(state.profiles.entries.len(), 1);
    state.reduce(map_key_event(&state, key(KeyCode::Char('d'))));
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('y'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.profiles.entries.is_empty());

    // 3) 命令面板直达新页面：`requests` / `traffic` / `logs` / `lang en` / `lang zh`
    state.reduce(map_key_event(&state, key_ctrl('p')));
    for ch in "requests".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    assert_eq!(
        AppState::filtered_commands("requests")[0].id,
        CommandId::GoRequests
    );
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    assert_eq!(state.active_tab, Tab::Requests);

    state.reduce(map_key_event(&state, key(KeyCode::Char(':'))));
    for ch in "traffic".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    assert_eq!(state.active_tab, Tab::Traffic);

    state.reduce(map_key_event(&state, key(KeyCode::Char(':'))));
    for ch in "logs".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    assert_eq!(state.active_tab, Tab::Tools);
    assert_eq!(state.tools.subpage, ToolsSubpage::Logs);

    executor.shutdown();
}

/// 包装 MockBackend 模拟慢速延迟探测并记录最大并发数。
struct SlowDelayBackend {
    inner: MockBackend,
    delay: Duration,
    in_flight: Arc<AtomicUsize>,
    max_in_flight: Arc<AtomicUsize>,
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

impl CoreBackend for SlowDelayBackend {
    fn capabilities(&self) -> BackendCapabilities {
        self.inner.capabilities()
    }
    fn version<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<CoreVersion, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.version()
    }
    fn general<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<GeneralConfig, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.general()
    }
    fn patch_general<'life0, 'async_trait>(
        &'life0 self,
        patch: GeneralPatch,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.patch_general(patch)
    }
    fn reload_config<'life0, 'async_trait>(
        &'life0 self,
        source: ConfigReloadSource,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.reload_config(source)
    }
    fn proxies<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<ProxyCatalog, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.proxies()
    }
    fn select_proxy<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        group: &'life1 str,
        proxy: &'life2 str,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.select_proxy(group, proxy)
    }
    fn unfix_proxy<'life0, 'life1, 'async_trait>(
        &'life0 self,
        group: &'life1 str,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.unfix_proxy(group)
    }
    fn test_proxy_delay<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        proxy: &'life1 str,
        url: &'life2 str,
        timeout_ms: u32,
    ) -> BoxFuture<'async_trait, Result<u32, BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let proxy = proxy.to_owned();
        let url = url.to_owned();
        Box::pin(async move {
            let current = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(current, Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            self.inner.test_proxy_delay(&proxy, &url, timeout_ms).await
        })
    }
    fn test_group_delay<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        group: &'life1 str,
        url: &'life2 str,
        timeout_ms: u32,
    ) -> BoxFuture<'async_trait, Result<HashMap<String, u32>, BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.test_group_delay(group, url, timeout_ms)
    }
    fn connections_snapshot<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<ConnectionSnapshot, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.connections_snapshot()
    }
    fn close_connection<'life0, 'life1, 'async_trait>(
        &'life0 self,
        id: &'life1 str,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.close_connection(id)
    }
    fn close_all_connections<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.close_all_connections()
    }
    fn rules<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<Vec<RuleItem>, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.rules()
    }
    fn set_rules_disabled<'life0, 'async_trait>(
        &'life0 self,
        toggles: HashMap<usize, bool>,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.set_rules_disabled(toggles)
    }
    fn providers<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<ProviderCatalog, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.providers()
    }
    fn update_proxy_provider<'life0, 'life1, 'async_trait>(
        &'life0 self,
        name: &'life1 str,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.update_proxy_provider(name)
    }
    fn healthcheck_proxy_provider<'life0, 'life1, 'async_trait>(
        &'life0 self,
        name: &'life1 str,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.healthcheck_proxy_provider(name)
    }
    fn update_rule_provider<'life0, 'life1, 'async_trait>(
        &'life0 self,
        name: &'life1 str,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.update_rule_provider(name)
    }
    fn update_geo<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.update_geo()
    }
    fn dns_query<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        name: &'life1 str,
        record_type: &'life2 str,
    ) -> BoxFuture<'async_trait, Result<DnsQueryResult, BackendError>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.dns_query(name, record_type)
    }
    fn flush_dns_cache<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.flush_dns_cache()
    }
    fn flush_fakeip_cache<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<(), BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.flush_fakeip_cache()
    }
    fn subscribe_traffic<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<StreamSubscription<TrafficSample>, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.subscribe_traffic()
    }
    fn subscribe_memory<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<StreamSubscription<MemorySample>, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.subscribe_memory()
    }
    fn subscribe_connections<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFuture<'async_trait, Result<StreamSubscription<ConnectionSnapshot>, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.subscribe_connections()
    }
    fn subscribe_logs<'life0, 'async_trait>(
        &'life0 self,
        level: LogLevel,
    ) -> BoxFuture<'async_trait, Result<StreamSubscription<LogEntry>, BackendError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.inner.subscribe_logs(level)
    }
}

#[tokio::test]
async fn concurrent_group_delay_test_respects_semaphore_and_keeps_ui_responsive() {
    let mut nodes = Vec::new();
    let mut members = Vec::new();
    for i in 0..8 {
        let name = format!("NODE-{i:02}");
        members.push(name.clone());
        nodes.push(ProxyNode {
            name,
            node_type: "Mock".into(),
            udp: true,
            alive: true,
            delay_ms: None,
        });
    }
    let inner = MockBackend::from_snapshot(cordtui_domain::MockSnapshot {
        proxies: ProxyCatalog {
            missing_nodes: Default::default(),
            groups: vec![ProxyGroup {
                name: "PROXY".into(),
                group_type: ProxyGroupType::Selector,
                now: Some("NODE-00".into()),
                fixed: None,
                members,
            }],
            nodes,
        },
        ..Default::default()
    });
    for i in 0..8 {
        inner.set_proxy_delay(&format!("NODE-{i:02}"), 20 + (i as u32) * 10);
    }

    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(SlowDelayBackend {
        inner,
        delay: Duration::from_millis(35),
        in_flight: Arc::new(AtomicUsize::new(0)),
        max_in_flight: Arc::clone(&max_in_flight),
    });

    let config = TuiConfig {
        delay_test_concurrency: 2,
        delay_test_url: Some("https://example.com/generate_204".into()),
        ..TuiConfig::default()
    };
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 40).await;

    state.reduce(Action::SwitchTab(Tab::Proxies));
    let t_start = Instant::now();
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('T'))));
    executor.dispatch_all(effects);

    state.reduce(Action::FocusRight);
    assert_eq!(state.proxies.focus, ProxyPaneFocus::Nodes);
    assert_eq!(state.proxies.selected_node, 1);
    state.reduce(Action::CycleProxySort);
    assert_eq!(state.proxies.sort, ProxySortOrder::DelayAsc);
    state.reduce(Action::MoveDown);
    assert_eq!(state.proxies.selected_node, 2);
    assert!(t_start.elapsed() < Duration::from_millis(30));

    drain_events(&mut state, &executor, &mut rx, 400).await;
    assert!(state.proxies.testing_group.is_none());
    assert!(state.proxies.testing_proxies.is_empty());
    assert_eq!(
        state.proxies.catalog.node("NODE-00").unwrap().delay_ms,
        Some(20)
    );
    assert_eq!(
        state.proxies.catalog.node("NODE-07").unwrap().delay_ms,
        Some(90)
    );
    assert!(max_in_flight.load(Ordering::SeqCst) <= 2);
}

#[tokio::test]
async fn end_to_end_run_with_events_and_clean_shutdown() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let profiles: Option<Arc<dyn ProfileStore>> = Some(Arc::new(MockProfileStore::new()));
    let mut terminal = Terminal::new(TestBackend::new(124, 36)).expect("TestBackend");

    let events = futures_util::stream::iter(vec![
        Ok(Event::Key(key(KeyCode::Char('4')))),
        Ok(Event::Key(key(KeyCode::Char('5')))),
        Ok(Event::Key(key(KeyCode::Char('6')))),
        Ok(Event::Key(key(KeyCode::Char('1')))),
        Ok(Event::Key(key(KeyCode::Char('q')))),
    ]);

    let final_state = run_with_events(
        &mut terminal,
        backend.clone(),
        profiles,
        None,
        TuiConfig::default(),
        events,
    )
    .await
    .expect("run_with_events must finish cleanly");

    assert!(final_state.should_quit);
    assert_eq!(final_state.active_tab, Tab::Dashboard);
    assert!(
        wait_until(200, || backend.active_traffic_subscriptions() == 0
            && backend.active_memory_subscriptions() == 0
            && backend.active_connections_subscriptions() == 0
            && backend.active_logs_subscriptions() == 0)
        .await
    );
}

#[tokio::test]
async fn dashboard_140x42_clears_connecting_status_and_avoids_card_truncation() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig {
        language: UiLanguage::ZhCn,
        probe_exit_ip: false,
        ..TuiConfig::default()
    };
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);

    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.connected);
    assert!(state.status.is_none());

    state.overview.current_traffic = TrafficSample {
        up_bytes_per_sec: 12_800,
        down_bytes_per_sec: 0,
    };
    state.overview.peak_up = 256 * 1024;
    state.overview.peak_down = 2 * 1024 * 1024;
    state.connections.snapshot.upload_total = 1_310_720;
    state.connections.snapshot.download_total = 9_479_127;
    state.overview.current_memory = MemorySample {
        in_use_bytes: 39_216_742,
        os_limit_bytes: 0,
    };
    state.overview.app_memory_bytes = 6_890_000;

    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("140x42 TestBackend");
    let mut hit_map = HitMap::new();

    let zh_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(!zh_frame.contains("正在连接内核"));
    assert!(zh_frame.contains("9.04 MB") || zh_frame.contains("9.0M"));
    assert!(zh_frame.contains("内核 37.4M"));
    assert!(zh_frame.contains("应用 6.6M"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Dashboard/140x42/zh");

    state.language = UiLanguage::EnUs;
    state.status = None;
    let en_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(!en_frame.contains("Connecting to core"));
    assert!(en_frame.contains("9.04 MB") || en_frame.contains("9.0M"));
    assert!(en_frame.contains("Core 37.4M"));
    assert!(en_frame.contains("App 6.6M"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Dashboard/140x42/en");

    // 验证窄屏与极小屏全部 6 大页面零 panic
    let mut compact = Terminal::new(TestBackend::new(88, 24)).expect("compact");
    let mut tiny = Terminal::new(TestBackend::new(12, 5)).expect("tiny");
    for tab in Tab::ALL {
        state.active_tab = tab;
        render_test_frame(&mut compact, &mut state, &mut hit_map);
        render_test_frame(&mut tiny, &mut state, &mut hit_map);
    }

    // 验证滚轮事件映射
    let mut dbl = DoubleClickTracker::new();
    state.active_tab = Tab::Proxies;
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (grp_x, grp_y) = hit_map
        .center_of(&MouseTarget::ProxyGroupRow(0))
        .expect("ProxyGroupRow(0) registered");
    assert_eq!(
        map_mouse_event(
            &hit_map,
            &mut dbl,
            mouse_scroll(grp_x, grp_y, true),
            Instant::now()
        ),
        Action::Scroll {
            region: ScrollRegion::ProxyGroups,
            delta: 3
        }
    );
    // 验证 Connections 排序字段循环
    state.active_tab = Tab::Requests;
    state.reduce(Action::CycleConnectionSort);
    assert_eq!(state.connections.sort, ConnectionSortField::Download);

    executor.shutdown();
}

#[test]
fn terminal_guard_enter_rejects_non_tty_without_polluting_stdout() {
    use std::io::IsTerminal;
    use std::process::{Command, Stdio};

    const CHILD_ENV: &str = "CORDTUI_TEST_NON_TTY_GUARD_CHILD";
    if std::env::var_os(CHILD_ENV).is_some() {
        assert!(
            !std::io::stdin().is_terminal() && !std::io::stdout().is_terminal(),
            "child test process must run with non-TTY stdin and stdout"
        );

        for mouse_enabled in [true, false] {
            let err = match cordtui_tui::TerminalGuard::enter(mouse_enabled) {
                Ok(_) => panic!("TerminalGuard::enter({mouse_enabled}) must fail without TTY"),
                Err(err) => err,
            };
            match err {
                cordtui_tui::TuiError::Io(io_err) => {
                    assert_eq!(io_err.kind(), std::io::ErrorKind::Unsupported);
                    assert!(
                        io_err.to_string().contains("TTY"),
                        "unexpected non-TTY error message: {io_err}"
                    );
                }
            }
        }
        return;
    }

    let exe = std::env::current_exe().expect("locate current test binary");
    let output = Command::new(exe)
        .env(CHILD_ENV, "1")
        .stdin(Stdio::null())
        .args([
            "--exact",
            "terminal_guard_enter_rejects_non_tty_without_polluting_stdout",
            "--test-threads=1",
            "--color=never",
        ])
        .output()
        .expect("spawn non-TTY guard child test");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "non-TTY guard child test failed:\nstdout={stdout}\nstderr={stderr}"
    );
    assert!(
        !stdout.contains('\x1b'),
        "TerminalGuard::enter must not emit escape sequences in non-TTY mode: {stdout:?}"
    );
}

#[tokio::test]
async fn dashboard_and_tools_system_proxy_flow_and_unmounted_guard() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let sysproxy = Arc::new(MockSystemProxyController::new(SystemProxyStatus {
        enabled: false,
        port: 0,
        scope: "user".into(),
        has_shell_hook: true,
        no_proxy: "127.0.0.1,localhost".into(),
    }));
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    state.sysproxy_available = true;
    let (tx, mut rx) = mpsc::channel(256);
    let executor = EffectExecutor::new(backend.clone(), None, config.clone(), tx)
        .with_sysproxy(Some(sysproxy.clone() as Arc<dyn SystemProxyController>));
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(sysproxy.recorded_calls().contains(&SystemProxyCall::Status));
    assert!(!state.sysproxy.enabled);

    let mut terminal = Terminal::new(TestBackend::new(136, 40)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    // 1) Dashboard Row 2 中卡为「系统代理」，Row 3 左一内网 IP 卡含「局域网代理」
    let dash_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(dash_zh.contains("系统代理"));
    assert!(dash_zh.contains("虚拟网卡"));
    assert!(dash_zh.contains("内网 IP"));
    assert!(dash_zh.contains("局域网"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Dashboard/SysProxyZh");

    let sys_rect = hit_map
        .find_rect(|t| matches!(t, MouseTarget::SystemProxyToggle))
        .expect("SystemProxyToggle must be registered in Row 2");
    let lan_rect = hit_map
        .find_rect(|t| matches!(t, MouseTarget::OverviewAllowLanToggle))
        .expect("OverviewAllowLanToggle must be registered inside Row 3 Intranet card");
    assert!(
        lan_rect.y > sys_rect.y,
        "Allow LAN must sit below Row 2 inside Row 3 Intranet card: sys={sys_rect:?}, lan={lan_rect:?}"
    );

    // 点击 Row 2 系统代理 -> 开启 (7890)
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(
            sys_rect.x + sys_rect.width / 2,
            sys_rect.y + sys_rect.height / 2,
        ),
        t0,
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.sysproxy.enabled);
    assert_eq!(state.sysproxy.port, 7890);
    assert!(sysproxy.status_snapshot().enabled);

    // 点击 Row 2 系统代理 -> 关闭
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(
            sys_rect.x + sys_rect.width / 2,
            sys_rect.y + sys_rect.height / 2,
        ),
        t0 + Duration::from_millis(400),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(!state.sysproxy.enabled);

    // 2) Tools -> 网络中点击「系统代理」行（idx 2）并验证诚实副标题
    state.reduce(Action::SwitchTab(Tab::Tools));
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Network));
    let net_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(net_screen.contains("系统代理"));
    assert!(net_screen.contains("TUN"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Tools/Network/SysProxy");

    let (net_sys_x, net_sys_y) = hit_map
        .center_of(&MouseTarget::ToolsNetworkRow(2))
        .expect("ToolsNetworkRow(2) must be registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(net_sys_x, net_sys_y),
        t0 + Duration::from_millis(800),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.sysproxy.enabled);

    // 3) 命令面板 sysproxy off / on / toggle
    let effects = state.reduce(Action::OpenCommandPalette);
    assert!(effects.is_empty());
    for ch in "sysproxy off".chars() {
        state.reduce(Action::InputChar(ch));
    }
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(!state.sysproxy.enabled);

    state.reduce(Action::OpenCommandPalette);
    for ch in "sysproxy on".chars() {
        state.reduce(Action::InputChar(ch));
    }
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.sysproxy.enabled);

    state.reduce(Action::OpenCommandPalette);
    for ch in "sysproxy toggle".chars() {
        state.reduce(Action::InputChar(ch));
    }
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(!state.sysproxy.enabled);

    // 4) mixed_port == 0 时拒绝写入无效系统代理
    sysproxy.clear_recorded_calls();
    state.general.mixed_port = 0;
    let effects = state.reduce(Action::SetSystemProxy(true));
    assert!(effects.is_empty());
    assert!(sysproxy.recorded_calls().is_empty());
    let err_text = state.status.as_ref().map(|s| s.text.as_str()).unwrap_or("");
    assert!(err_text.contains('0'));

    // 5) 未挂载系统代理控制器时提示友好拒绝且不假装开启
    state.general.mixed_port = 7890;
    state.sysproxy_available = false;
    state.sysproxy.enabled = false;
    let effects = state.reduce(Action::ToggleSystemProxy);
    assert!(effects.is_empty());
    assert!(!state.sysproxy.enabled);
    let warn_text = state.status.as_ref().map(|s| s.text.as_str()).unwrap_or("");
    assert!(warn_text.contains("未挂载"));

    // 英文界面断言
    state.sysproxy_available = true;
    state.reduce(Action::SwitchTab(Tab::Dashboard));
    state.reduce(Action::SetLanguage(UiLanguage::EnUs));
    let dash_en = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(dash_en.contains("System Proxy"));
    assert!(dash_en.contains("Allow LAN"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Dashboard/SysProxyEn");

    executor.shutdown();
}

#[tokio::test]
async fn route2_daemon_capabilities_unlock_all_six_views_and_on_demand_streams() {
    let backend = Arc::new(MockBackend::with_daemon_sample_data());
    // 注入一条引擎告警，验证 Dashboard 精确内核时长与 faults 展示。
    let mut rt = backend
        .runtime_info()
        .await
        .expect("daemon runtime_info must be available");
    rt.faults = vec!["tun init degraded".into()];
    backend.set_runtime_info(Some(rt));

    let config = TuiConfig {
        language: UiLanguage::ZhCn,
        ..TuiConfig::default()
    };
    let mut state = AppState::new(&config, true, backend.capabilities());
    assert!(state.capabilities.supports_core_uptime);
    assert!(state.capabilities.supports_dns_watch);
    assert!(state.capabilities.supports_persistent_traffic);
    assert!(state.capabilities.supports_tailnet);
    assert!(state.capabilities.supports_mitm);

    let (tx, mut rx) = mpsc::channel(256);
    let executor = EffectExecutor::new(backend.clone(), None, config.clone(), tx);
    executor.start_core_streams();
    executor.dispatch(Effect::SyncStreams {
        tab: state.active_tab,
        tools_subpage: state.tools.subpage,
        log_level: state.logs.min_level,
    });
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 120).await;

    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("test terminal");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    // 1) Dashboard：精确内核运行时长 + faults 提示 + 3 胶囊真实计数 + proxies 按需流已激活
    assert_eq!(backend.active_connections_subscriptions(), 1);
    assert_eq!(backend.active_proxies_subscriptions(), 1);
    assert_eq!(backend.active_dns_subscriptions(), 0);
    assert_eq!(backend.active_tailnet_subscriptions(), 0);

    let dash_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        dash_zh.contains("内核"),
        "Dashboard should show core uptime label:\n{dash_zh}"
    );
    assert!(
        dash_zh.contains("1 异常"),
        "Dashboard should surface engine fault badge:\n{dash_zh}"
    );
    assert!(
        dash_zh.contains("1 最近请求"),
        "Dashboard recent pill should count visible records:\n{dash_zh}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/DashboardZh");

    // 英文 Dashboard 断言
    state.reduce(Action::SetLanguage(UiLanguage::EnUs));
    let dash_en = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        dash_en.contains("Core"),
        "English dashboard should show Core uptime:\n{dash_en}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/DashboardEn");
    state.reduce(Action::SetLanguage(UiLanguage::ZhCn));

    assert_eq!(backend.active_memory_subscriptions(), 1);
    backend
        .push_memory(MemorySample {
            in_use_bytes: 4096,
            os_limit_bytes: 8192,
        })
        .await;
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(state.overview.current_memory.in_use_bytes, 4096);
    #[cfg(target_os = "linux")]
    assert!(state.overview.app_memory_bytes > 0);

    // 2) Proxies：实时 proxy.watch 推流更新策略组
    let effects = state.reduce(Action::SwitchTab(Tab::Proxies));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(backend.active_proxies_subscriptions(), 1);

    assert_eq!(backend.active_memory_subscriptions(), 0);
    assert_eq!(backend.active_traffic_subscriptions(), 1);
    let mut updated_catalog = backend.snapshot().proxies;
    updated_catalog.groups[0].now = Some("JP-01".into());
    backend.push_proxies(updated_catalog).await;
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(
        state.proxies.catalog.groups[0].now.as_deref(),
        Some("JP-01")
    );

    // 3) Requests：按需激活 dns.watch + connections，展示真实抓包计数与实时 DNS 流；切离即取消
    let effects = state.reduce(Action::SwitchTab(Tab::Requests));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert_eq!(backend.active_proxies_subscriptions(), 0);
    assert_eq!(backend.active_connections_subscriptions(), 1);
    assert_eq!(backend.active_dns_subscriptions(), 1);

    backend
        .push_dns(cordtui_domain::DnsQueryRecord {
            id: 202,
            domain: "stream.example.com".into(),
            record_type: "AAAA".into(),
            answers: vec!["2001:db8::9".into()],
            delay_ms: 9,
            cached: false,
            route_tag: "PROXY".into(),
            timestamp_rfc3339: "2025-01-01T00:00:05Z".into(),
        })
        .await;
    drain_events(&mut state, &executor, &mut rx, 80).await;

    state.reduce(Action::SetRequestsLeftTab(RequestsLeftTab::Dns));
    let req_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        req_zh.contains("实时流"),
        "Requests DNS tab should show Live Stream badge:\n{req_zh}"
    );
    assert!(
        req_zh.contains("stream.example.com"),
        "Requests DNS tab should render live record:\n{req_zh}"
    );
    assert!(
        req_zh.contains("失败 1"),
        "Capture overview should show real failed count:\n{req_zh}"
    );
    assert!(
        !req_zh.contains("路线 2 MITM"),
        "Capture overview should no longer show Route 2 placeholder:\n{req_zh}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/RequestsDnsZh");

    // 4) Traffic：切离 Requests 立刻取消 dns/connections 流；显示 24h 持久化徽章并按周期请求持久化报表
    let effects = state.reduce(Action::SwitchTab(Tab::Traffic));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert_eq!(backend.active_dns_subscriptions(), 0);
    assert_eq!(backend.active_connections_subscriptions(), 0);

    let traffic_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        traffic_zh.contains("24h 持久化"),
        "Traffic header should show Persistent badge:\n{traffic_zh}"
    );
    assert!(
        traffic_zh.contains("3.00 KB") || traffic_zh.contains("3.0 KB"),
        "Traffic should display persisted total:\n{traffic_zh}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/TrafficZh");

    let effects = state.reduce(Action::SetTrafficRange(cordtui_domain::TrafficRange::Week));
    executor.dispatch_all(effects);
    let effects = state.reduce(Action::TrafficPeriodPrev);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    let calls = backend.recorded_calls();
    assert!(calls.contains(&MockCall::TrafficReport(
        cordtui_domain::TrafficRange::Week,
        0
    )));
    assert!(calls.contains(&MockCall::TrafficReport(
        cordtui_domain::TrafficRange::Week,
        -1
    )));

    // 5) Tools -> Core -> Tailscale：按需订阅 mesh.watch，鼠标单击切换/清除 Exit Node，返回菜单立即取消订阅
    let effects = state.reduce(Action::SwitchTab(Tab::Tools));
    executor.dispatch_all(effects);
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Tailscale));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert_eq!(backend.active_tailnet_subscriptions(), 1);

    let ts_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        ts_zh.contains("cordtui-node"),
        "Tailscale view should show own node:\n{ts_zh}"
    );
    assert!(
        ts_zh.contains("exit-sg"),
        "Tailscale view should list peers:\n{ts_zh}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/TailscaleZh");

    // 鼠标单击 Peer 行打开详情弹窗，再点击 [ 设为出口 ] 切换为 Exit Node
    let (peer_x, peer_y) = hit_map
        .center_of(&MouseTarget::ToolsTailnetPeerRow(0))
        .expect("ToolsTailnetPeerRow(0) must be registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(peer_x, peer_y),
        t0,
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;

    let detail_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        detail_zh.contains("exit-sg.example.ts.net"),
        "Peer detail modal should show DNS name:\n{detail_zh}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/TailscalePeerDetailZh");

    let (ping_x, ping_y) = hit_map
        .center_of(&MouseTarget::ToolsTailnetPeerPingButton("peer-1".into()))
        .expect("Ping button must be registered in peer detail modal");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(ping_x, ping_y),
        t0 + Duration::from_millis(100),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;

    let detail_ping = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        detail_ping.contains("12 ms"),
        "Peer detail modal should display ping latency:\n{detail_ping}"
    );

    let (exit_x, exit_y) = hit_map
        .center_of(&MouseTarget::ToolsTailnetPeerToggleExitButton(
            "peer-1".into(),
        ))
        .expect("Exit toggle button must be registered in peer detail modal");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(exit_x, exit_y),
        t0 + Duration::from_millis(200),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert_eq!(
        state
            .tailnet_status
            .as_ref()
            .and_then(|s| s.exit_node.as_deref()),
        Some("peer-1")
    );

    // 关闭弹窗后点击 [ 清除出口 ] 清除 Exit Node
    let _ = state.reduce(Action::ModalCancel);

    // 重新渲染后点击 [ 清除出口 ] 清除 Exit Node
    let ts_active = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        ts_active.contains("[EXIT]"),
        "Selected peer should show [EXIT] badge:\n{ts_active}"
    );
    let (clear_x, clear_y) = hit_map
        .center_of(&MouseTarget::ToolsTailnetClearExitButton)
        .expect("ToolsTailnetClearExitButton must be registered when exit_node is set");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(clear_x, clear_y),
        t0 + Duration::from_millis(400),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert_eq!(
        state
            .tailnet_status
            .as_ref()
            .and_then(|s| s.exit_node.as_deref()),
        None
    );

    // 6) 切换至 Tools -> MITM：验证 Tailnet 流立即取消（0），MITM 视图渲染并支持开关抓包与生成 CA
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmCapture));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert_eq!(backend.active_tailnet_subscriptions(), 0);

    let mitm_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        mitm_zh.contains("MITM 抓包"),
        "MITM view should show header:\n{mitm_zh}"
    );
    assert!(
        mitm_zh.contains("example.com/health"),
        "MITM view should show recent exchanges:\n{mitm_zh}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/MitmZh");

    let (cap_x, cap_y) = hit_map
        .center_of(&MouseTarget::ToolsMitmToggleCaptureButton)
        .expect("ToolsMitmToggleCaptureButton must be registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(cap_x, cap_y),
        t0 + Duration::from_millis(800),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert!(
        state
            .mitm_status
            .as_ref()
            .is_some_and(|m| m.capture_enabled)
    );

    // 英文模式下再次校验 MITM Capture 无违禁字符
    state.reduce(Action::SetLanguage(UiLanguage::EnUs));
    let mitm_en = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(mitm_en.contains("MITM Capture"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/MitmEn");

    // 切换至证书子页点击 [ Regenerate ] 并确认重生成 CA
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmCertificate));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    let cert_en = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(cert_en.contains("MITM Certificate"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/MitmCertEn");
    let (ca_x, ca_y) = hit_map
        .center_of(&MouseTarget::ToolsMitmGenerateCaButton)
        .expect("ToolsMitmGenerateCaButton must be registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(ca_x, ca_y),
        t0 + Duration::from_millis(1200),
    ));
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;
    assert!(backend.recorded_calls().contains(&MockCall::MitmGenerateCa));

    executor.shutdown();
}

#[tokio::test]
async fn dashboard_engine_toggle_supported_and_disabled_guard() {
    // 1) 路线 2：点击状态卡右侧 ON/OFF 按钮热停与热启核心引擎
    let backend = Arc::new(MockBackend::with_daemon_sample_data());
    let config = TuiConfig {
        language: UiLanguage::ZhCn,
        probe_exit_ip: false,
        ..TuiConfig::default()
    };
    let mut state = AppState::new(&config, true, backend.capabilities());
    assert!(state.capabilities.supports_engine_control);

    let (tx, mut rx) = mpsc::channel(256);
    let executor = EffectExecutor::new(backend.clone(), None, config.clone(), tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    assert!(state.connected);
    assert!(state.is_engine_running());
    assert!(state.core_uptime_secs().is_some());

    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("test terminal");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let running_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(running_frame.contains("运行中"));
    assert!(running_frame.contains("ON"));

    let (toggle_x, toggle_y) = hit_map
        .center_of(&MouseTarget::OverviewToggleEngine)
        .expect("OverviewToggleEngine must be registered on status card badge");

    // 第一次点击：ON -> OFF（触发 StopEngine）
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(toggle_x, toggle_y),
        t0,
    ));
    assert!(effects.is_empty());
    assert!(matches!(
        state.modal,
        Some(ModalState::Confirm {
            focus_confirm: false,
            ..
        })
    ));
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('y'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    assert!(backend.recorded_calls().contains(&MockCall::StopEngine));
    assert!(state.connected);
    assert!(!state.is_engine_running());
    assert!(state.core_uptime_secs().is_none());

    let stopped_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(stopped_frame.contains("已停止"));
    assert!(!stopped_frame.contains("运行中"));
    assert!(stopped_frame.contains("OFF"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "Route2/EngineStoppedZh");

    // 英文停止态文案验证
    state.language = UiLanguage::EnUs;
    let stopped_en = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(stopped_en.contains("Stopped"));
    assert!(!stopped_en.contains("Running"));
    assert!(stopped_en.contains("OFF"));
    state.language = UiLanguage::ZhCn;

    // 第二次点击：OFF -> ON（触发 StartEngine）
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(toggle_x, toggle_y),
        t0 + Duration::from_millis(500),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    assert!(backend.recorded_calls().contains(&MockCall::StartEngine));
    assert!(state.connected);
    assert!(state.is_engine_running());
    assert!(state.core_uptime_secs().is_some());

    let restarted_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(restarted_frame.contains("运行中"));
    assert!(restarted_frame.contains("ON"));
    executor.shutdown();

    // 2) 当内核未启用引擎启停能力时：点击右侧 ON 按钮仅给出中性提示，不触发启停 RPC 且不崩溃
    let limited_backend = Arc::new(MockBackend::with_sample_data().with_capabilities(
        BackendCapabilities {
            supports_tun_toggle: true,
            supports_config_reload: true,
            ..BackendCapabilities::default()
        },
    ));
    let mut rest_state = AppState::new(&config, false, limited_backend.capabilities());
    assert!(!rest_state.capabilities.supports_engine_control);
    let (tx1, mut rx1) = mpsc::channel(128);
    let exec1 = EffectExecutor::new(limited_backend.clone(), None, config.clone(), tx1);
    exec1.dispatch(Effect::LoadInitialData);
    drain_events(&mut rest_state, &exec1, &mut rx1, 60).await;

    render_test_frame(&mut terminal, &mut rest_state, &mut hit_map);
    let (rx_btn, ry_btn) = hit_map
        .center_of(&MouseTarget::OverviewToggleEngine)
        .expect("OverviewToggleEngine registered");
    let effects = rest_state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(rx_btn, ry_btn),
        t0 + Duration::from_millis(1000),
    ));
    assert!(effects.is_empty());
    assert!(
        rest_state
            .status
            .as_ref()
            .is_some_and(|s| s.text.contains("当前内核不支持热停或启动核心引擎"))
    );
    assert!(
        !limited_backend
            .recorded_calls()
            .contains(&MockCall::StopEngine)
    );

    rest_state.language = UiLanguage::EnUs;
    let effects = rest_state.reduce(Action::ToggleEngine);
    assert!(effects.is_empty());
    assert!(
        rest_state
            .status
            .as_ref()
            .is_some_and(|s| s.text.contains("does not support engine start/stop"))
    );
    exec1.shutdown();
}

#[tokio::test]
async fn sysproxy_startup_and_toggle_keeps_footer_clean_while_preserving_errors() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let sysproxy = Arc::new(MockSystemProxyController::new(SystemProxyStatus {
        enabled: true,
        port: 7890,
        scope: "system".into(),
        has_shell_hook: true,
        no_proxy: "127.0.0.1,localhost".into(),
    }));
    let config = TuiConfig {
        language: UiLanguage::ZhCn,
        probe_exit_ip: false,
        ..TuiConfig::default()
    };
    let mut state = AppState::new(&config, false, backend.capabilities());
    state.sysproxy_available = true;

    let (tx, mut rx) = mpsc::channel(256);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx)
        .with_sysproxy(Some(sysproxy.clone() as Arc<dyn SystemProxyController>));

    // 1) 启动拉取已开启的系统代理状态时，底栏状态保持 None，绝不误弹长提示
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(state.sysproxy.enabled);
    assert_eq!(state.sysproxy.port, 7890);
    assert!(
        state.status.is_none(),
        "startup sysproxy sync must not set footer status, got: {:?}",
        state.status
    );

    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("test terminal");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let startup_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(!startup_frame.contains("系统代理已开启"));
    assert!(!startup_frame.contains("System proxy on"));

    // 2) 手动点击切换系统代理（关 -> 开），pending 提示完成后自动清空为 None
    let (sys_x, sys_y) = hit_map
        .center_of(&MouseTarget::SystemProxyToggle)
        .expect("SystemProxyToggle registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(sys_x, sys_y),
        t0,
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(!state.sysproxy.enabled);
    assert!(
        state.status.is_none(),
        "manual sysproxy disable should clear pending status, got: {:?}",
        state.status
    );

    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(sys_x, sys_y),
        t0 + Duration::from_millis(500),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(state.sysproxy.enabled);
    assert!(
        state.status.is_none(),
        "manual sysproxy enable should clear pending status, got: {:?}",
        state.status
    );
    let after_toggle_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(!after_toggle_frame.contains("系统代理已开启"));

    // 3) 真实错误仍正常展示在底栏
    sysproxy.queue_error(BackendError::Internal {
        message: "permission denied".into(),
    });
    let effects = state.reduce(Action::ToggleSystemProxy);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(
        state
            .status
            .as_ref()
            .is_some_and(|s| s.text.contains("permission denied"))
    );

    executor.shutdown();
}

#[tokio::test]
async fn empty_profiles_dashboard_hint_without_modal_and_update_interval_persistence() {
    let backend = Arc::new(MockBackend::with_daemon_sample_data());
    let profiles = Arc::new(MockProfileStore::new());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, true, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), Some(profiles), config, tx);

    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    // 1) 没有任何订阅时不弹窗，仅在仪表盘展示中英双语提示
    assert!(state.modal.is_none(), "must not show onboarding modal");
    assert!(state.has_no_profiles());

    let mut terminal = Terminal::new(TestBackend::new(136, 40)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let zh_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(zh_frame.contains("尚未导入配置"), "zh_frame=\n{zh_frame}");
    assert!(zh_frame.contains("配置"));

    state.language = UiLanguage::EnUs;
    let en_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        en_frame.contains("No Profile Imported"),
        "en_frame=\n{en_frame}"
    );
    state.language = UiLanguage::ZhCn;

    // 2) 工具 -> 设置 -> 备份与恢复：点击 6h 预设与自定义弹窗均持久化到 cordd
    let effects = state.reduce(Action::SwitchTab(Tab::Tools));
    executor.dispatch_all(effects);
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Backup));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    let backup_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        backup_frame.contains("订阅自动更新间隔"),
        "backup_frame=\n{backup_frame}"
    );

    let (px, py) = hit_map
        .center_of(&MouseTarget::ToolsUpdateIntervalPreset(21_600))
        .expect("6h preset button registered");
    let effects = state.reduce(map_mouse_event(&hit_map, &mut dbl, mouse_click(px, py), t0));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(
        backend
            .snapshot()
            .daemon_settings
            .subscription_update_interval_secs,
        21_600
    );
    assert_eq!(
        state.daemon_settings.subscription_update_interval_secs,
        21_600
    );

    let (cx, cy) = hit_map
        .center_of(&MouseTarget::ToolsUpdateIntervalCustom)
        .expect("custom button registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(cx, cy),
        t0 + Duration::from_millis(500),
    ));
    assert!(matches!(
        state.modal,
        Some(ModalState::EditUpdateInterval { .. })
    ));
    state.reduce(Action::InputClear);
    state.reduce(Action::InputChar('1'));
    state.reduce(Action::InputChar('2'));
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(
        backend
            .snapshot()
            .daemon_settings
            .subscription_update_interval_secs,
        43_200
    );
    assert!(state.modal.is_none());

    executor.shutdown();
}

#[tokio::test]
async fn backup_and_restore_modals_export_inspect_and_restore_via_mouse_and_keyboard() {
    use cordtui_domain::{BackupScope, RestoreStrategy};
    use cordtui_tui::action::BackupScopeTarget;

    let backend = Arc::new(MockBackend::with_daemon_sample_data());
    let profiles = Arc::new(MockProfileStore::new());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, true, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), Some(profiles), config, tx);
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).expect("terminal");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    state.reduce(Action::SwitchTab(Tab::Tools));
    state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Backup));
    let frame_zh = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(frame_zh.contains("本地备份与恢复"), "frame_zh=\n{frame_zh}");
    assert!(
        frame_zh.contains("订阅自动更新间隔"),
        "frame_zh=\n{frame_zh}"
    );

    // 1) 点击导出按钮 -> 取消 overrides 范围 -> 点击确认导出
    let (ex, ey) = hit_map
        .center_of(&MouseTarget::ToolsBackupExportButton)
        .expect("export button registered");
    state.reduce(map_mouse_event(&hit_map, &mut dbl, mouse_click(ex, ey), t0));
    assert!(matches!(state.modal, Some(ModalState::BackupExport { .. })));

    let export_modal_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        export_modal_frame.contains("导出本地备份归档"),
        "export_modal_frame=\n{export_modal_frame}"
    );

    let (ox, oy) = hit_map
        .center_of(&MouseTarget::BackupScopeToggle(
            BackupScopeTarget::Overrides,
        ))
        .expect("overrides scope checkbox");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(ox, oy),
        t0 + Duration::from_millis(500),
    ));
    let (cx, cy) = hit_map
        .center_of(&MouseTarget::ModalConfirm)
        .expect("export confirm button");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(cx, cy),
        t0 + Duration::from_millis(1000),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    assert!(state.modal.is_none());
    let export_calls = backend.recorded_calls();
    assert!(export_calls.iter().any(|c| matches!(
        c,
        MockCall::BackupExport(req)
            if req.scope == BackupScope {
                profiles: true,
                overrides: false,
                daemon_settings: true,
            }
    )));
    let after_export = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        after_export.contains("备份已导出"),
        "after_export=\n{after_export}"
    );

    // 2) 点击恢复按钮 -> 先校验预览 -> 切到 Merge 策略 -> 执行恢复
    let (rx_btn, ry_btn) = hit_map
        .center_of(&MouseTarget::ToolsBackupRestoreButton)
        .expect("restore button registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(rx_btn, ry_btn),
        t0 + Duration::from_millis(1500),
    ));
    assert!(matches!(
        state.modal,
        Some(ModalState::BackupRestore { .. })
    ));

    let restore_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        restore_frame.contains("从本地备份恢复"),
        "restore_frame=\n{restore_frame}"
    );
    let (ix, iy) = hit_map
        .center_of(&MouseTarget::BackupInspectButton)
        .expect("inspect button registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(ix, iy),
        t0 + Duration::from_millis(2000),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    let inspected_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        inspected_frame.contains("校验通过"),
        "inspected_frame=\n{inspected_frame}"
    );

    let (mx, my) = hit_map
        .center_of(&MouseTarget::BackupStrategyOption(RestoreStrategy::Merge))
        .expect("merge strategy button");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(mx, my),
        t0 + Duration::from_millis(2500),
    ));
    let (rcx, rcy) = hit_map
        .center_of(&MouseTarget::ModalConfirm)
        .expect("restore confirm button");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(rcx, rcy),
        t0 + Duration::from_millis(3000),
    ));
    assert!(effects.is_empty());
    assert!(matches!(
        state.modal,
        Some(ModalState::Confirm {
            focus_confirm: false,
            ..
        })
    ));
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('y'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    assert!(state.modal.is_none());
    let calls = backend.recorded_calls();
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, MockCall::BackupInspect(_)))
    );
    assert!(calls.iter().any(|c| matches!(
        c,
        MockCall::BackupRestore(req) if req.strategy == RestoreStrategy::Merge
    )));
    let after_restore = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        after_restore.contains("备份已恢复"),
        "after_restore=\n{after_restore}"
    );

    // 3) 英文界面渲染核对
    state.language = UiLanguage::EnUs;
    let en_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        en_frame.contains("Local Backup & Restore"),
        "en_frame=\n{en_frame}"
    );

    executor.shutdown();
}

#[tokio::test]
async fn fc1_mitm_five_subpages_route_independently_and_persist_ops() {
    use cordtui_domain::{MitmModuleResourceStatus, MitmModuleStatus};

    let mut snap = MockBackend::with_daemon_sample_data().snapshot();
    snap.mitm_modules = vec![MitmModuleStatus {
        name: "demo-rewrite".into(),
        enabled: true,
        in_force: true,
        problem: None,
        off_reason: None,
        resources: vec![MitmModuleResourceStatus {
            url: "https://example.com/rewrite.js".into(),
            kind: "script".into(),
            state: "ok".into(),
            file: Some("rewrite.js".into()),
            error: None,
            lines: vec![5],
        }],
        refused_rules: vec!["L9: unknown policy".into()],
    }];
    let backend = MockBackend::from_snapshot(snap);

    let profile_store = MockProfileStore::new();
    let config = TuiConfig::default();
    let (tx, mut rx) = mpsc::channel(128);
    let mut state = AppState::new(&config, true, backend.capabilities());
    state.active_tab = Tab::Tools;
    let executor = EffectExecutor::new(
        Arc::new(backend.clone()),
        Some(Arc::new(profile_store)),
        config,
        tx,
    );

    let mut terminal = Terminal::new(TestBackend::new(110, 36)).expect("test terminal");
    let mut hit_map = HitMap::default();
    let mut dbl = DoubleClickTracker::default();
    let t0 = Instant::now();

    // 1) 核实菜单第 5..=9 项分别路由至 5 个独立 MITM 子页
    let expected = [
        (5, ToolsSubpage::MitmCapture),
        (6, ToolsSubpage::MitmCertificate),
        (7, ToolsSubpage::MitmModules),
        (8, ToolsSubpage::MitmHostnames),
        (9, ToolsSubpage::MitmOptions),
    ];
    for (idx, expected_subpage) in expected {
        state.tools.subpage = ToolsSubpage::Menu;
        state.tools.menu_selected = idx;
        let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
        executor.dispatch_all(effects);
        drain_events(&mut state, &executor, &mut rx, 60).await;
        assert_eq!(state.tools.subpage, expected_subpage);
        let screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
        assert_buffer_has_zero_forbidden_chars(&terminal, "FC1/MitmSubpage");
        assert!(!screen.trim().is_empty());
    }

    // 2) Capture：点击启用解密 -> 弹风险确认 -> 确认后持久化
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmCapture));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (ex, ey) = hit_map
        .center_of(&MouseTarget::ToolsMitmToggleEnableButton)
        .expect("ToolsMitmToggleEnableButton registered");
    state.reduce(map_mouse_event(&hit_map, &mut dbl, mouse_click(ex, ey), t0));
    assert!(matches!(
        state.modal,
        Some(ModalState::Confirm {
            action: ConfirmAction::EnableMitm,
            ..
        })
    ));
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.snapshot().mitm_config.enable);

    // 3) Certificate：展示信任状态，导出 PEM 校验拒绝 `..` 后接受合法路径
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmCertificate));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let cert_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(cert_screen.contains("CN=cordtui-mitm"));
    assert!(cert_screen.contains("未安装到系统信任库") || cert_screen.contains("系统已信任"));
    let (px, py) = hit_map
        .center_of(&MouseTarget::ToolsMitmExportCaButton)
        .expect("ToolsMitmExportCaButton registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(px, py),
        t0 + Duration::from_millis(200),
    ));
    assert!(matches!(state.modal, Some(ModalState::MitmExportCa { .. })));
    state.reduce(Action::InputClear);
    for ch in "../bad.pem".chars() {
        state.reduce(Action::InputChar(ch));
    }
    state.reduce(Action::ModalConfirm);
    assert!(matches!(
        state.modal,
        Some(ModalState::MitmExportCa { error: Some(_), .. })
    ));
    state.reduce(Action::InputClear);
    for ch in "./exported-ca.pem".chars() {
        state.reduce(Action::InputChar(ch));
    }
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.modal.is_none());

    // 4) Modules：展示模块状态、拉取与运行脚本
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmModules));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let mod_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(mod_screen.contains("demo-rewrite"));
    assert!(mod_screen.contains("unknown policy"));
    let (sx, sy) = hit_map
        .center_of(&MouseTarget::ToolsMitmRunScriptButton)
        .expect("ToolsMitmRunScriptButton registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(sx, sy),
        t0 + Duration::from_millis(400),
    ));
    for ch in "demo-hook".chars() {
        state.reduce(Action::InputChar(ch));
    }
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let mod_screen_after = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(mod_screen_after.contains("mock executed demo-hook"));

    // 5) Hostnames：添加、校验并应用重载
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmHostnames));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (ax, ay) = hit_map
        .center_of(&MouseTarget::ToolsMitmAddHostnameButton)
        .expect("ToolsMitmAddHostnameButton registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(ax, ay),
        t0 + Duration::from_millis(600),
    ));
    for ch in "api.example.com".chars() {
        state.reduce(Action::InputChar(ch));
    }
    state.reduce(Action::ModalConfirm);
    let effects = state.reduce(Action::ValidateMitmHostnames);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let host_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(host_screen.contains("api.example.com"));
    let effects = state.reduce(Action::ApplyMitmConfig);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(
        backend.snapshot().mitm_config.hostname,
        vec!["api.example.com".to_owned()]
    );

    // 6) Options：切换 4 项高级开关并应用重载
    let effects = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::MitmOptions));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    for idx in 0..4 {
        state.reduce(Action::ToggleMitmOption(idx));
    }
    let effects = state.reduce(Action::ApplyMitmConfig);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let saved = backend.snapshot().mitm_config;
    assert!(saved.skip_server_cert_verify);
    assert!(!saved.auto_quic_block);
    assert!(saved.h2);
    assert!(saved.decrypt_untrusted);

    executor.shutdown();
}

#[tokio::test]
async fn profiles_edit_reorder_preview_export_and_active_delete_warning() {
    use cordtui_domain::ProfileStore;
    use cordtui_tui::action::EditProfileField;

    let backend = Arc::new(MockBackend::with_daemon_sample_data());
    let profiles = Arc::new(MockProfileStore::new());
    let p1 = profiles
        .import_url("Alpha", "https://example.com/a.yaml")
        .await
        .expect("import a");
    let p2 = profiles
        .import_url("Beta", "https://example.com/b.yaml")
        .await
        .expect("import b");
    let _ = profiles
        .build_active_config(&p1.id)
        .await
        .expect("activate");

    let config = TuiConfig::default();
    let mut state = AppState::new(&config, true, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), Some(profiles.clone()), config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    let mut terminal = Terminal::new(TestBackend::new(124, 36)).expect("terminal");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::default();
    let t0 = Instant::now();

    state.reduce(Action::SwitchTab(Tab::Profiles));
    let frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(frame.contains("编辑"), "frame=\n{frame}");
    assert!(frame.contains("预览"), "frame=\n{frame}");
    assert!(frame.contains("导出"), "frame=\n{frame}");

    // 1) 编辑 Alpha 名称、开启按订阅自动更新并输入分钟级间隔与脱敏 Age 私钥
    let (ex, ey) = hit_map
        .center_of(&MouseTarget::ProfileEditButton)
        .expect("edit button");
    state.reduce(map_mouse_event(&hit_map, &mut dbl, mouse_click(ex, ey), t0));
    assert!(matches!(state.modal, Some(ModalState::EditProfile { .. })));

    let edit_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        edit_frame.contains("编辑配置") && edit_frame.contains("更新间隔（分钟）"),
        "edit_frame=\n{edit_frame}"
    );
    state.reduce(Action::InputClear);
    for ch in "Alpha-Pro".chars() {
        state.reduce(Action::InputChar(ch));
    }
    state.reduce(Action::SelectEditProfileField(EditProfileField::AutoUpdate));
    state.reduce(Action::CycleProfileAutoUpdate); // None -> Some(true)
    state.reduce(Action::SelectEditProfileField(
        EditProfileField::IntervalMinutes,
    ));
    for ch in "30".chars() {
        state.reduce(Action::InputChar(ch));
    }
    state.reduce(Action::SelectEditProfileField(EditProfileField::AgeKey));
    for ch in "AGE-TEST-KEY".chars() {
        state.reduce(Action::InputChar(ch));
    }
    let masked_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(!masked_frame.contains("AGE-TEST-KEY"), "key must be masked");
    assert!(masked_frame.contains("************"));

    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.modal.is_none());
    let updated = profiles.list_profiles().await.expect("list");
    assert_eq!(updated[0].name, "Alpha-Pro");
    assert_eq!(updated[0].auto_update, Some(true));
    assert_eq!(updated[0].auto_update_interval_minutes, Some(30));
    assert!(updated[0].has_age_key);

    // 2) 下移排序：Alpha-Pro 与 Beta 交换位置
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (dx, dy) = hit_map
        .center_of(&MouseTarget::ProfileMoveDownButton)
        .expect("move down button");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(dx, dy),
        t0 + Duration::from_millis(500),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let reordered = profiles.list_profiles().await.expect("list after reorder");
    assert_eq!(reordered[0].id, p2.id);
    assert_eq!(reordered[1].id, p1.id);

    // 3) 预览当前选中配置（Alpha-Pro）的合并 YAML
    let effects = state.reduce(Action::RequestPreviewSelectedProfile);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let preview_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        preview_frame.contains("YAML 预览: Alpha-Pro"),
        "preview_frame=\n{preview_frame}"
    );
    assert!(preview_frame.contains("mixed-port: 7890"));
    state.reduce(Action::ModalCancel);

    // 4) 导出单条 YAML
    let effects = state.reduce(Action::OpenExportProfileModal);
    executor.dispatch_all(effects);
    assert!(matches!(
        state.modal,
        Some(ModalState::ExportProfile { .. })
    ));
    let effects = state.reduce(Action::ModalConfirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.modal.is_none());
    assert!(
        state
            .status
            .as_ref()
            .is_some_and(|s| s.text.contains("已导出"))
    );

    // 5) 删除当前激活配置时弹出引用/激活态告警
    state.reduce(Action::RequestDeleteSelectedProfile);
    let del_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(del_frame.contains("激活状态"), "del_frame=\n{del_frame}");
    assert!(del_frame.contains("代理集"), "del_frame=\n{del_frame}");

    executor.shutdown();
}

#[tokio::test]
async fn fc5_requests_http_tab_detail_pane_body_preview_and_hot_host_filter() {
    use cordtui_domain::DnsQueryRecord;

    let mut snap = MockBackend::with_daemon_sample_data().snapshot();
    snap.recent_dns = vec![
        DnsQueryRecord {
            id: 1,
            domain: "example.com".into(),
            record_type: "A".into(),
            answers: vec!["93.184.216.34".into()],
            delay_ms: 12,
            cached: true,
            route_tag: "DIRECT".into(),
            timestamp_rfc3339: "2026-01-01T00:00:00Z".into(),
        },
        DnsQueryRecord {
            id: 2,
            domain: "api.github.com".into(),
            record_type: "A".into(),
            answers: vec!["140.82.114.6".into()],
            delay_ms: 28,
            cached: false,
            route_tag: "Proxy".into(),
            timestamp_rfc3339: "2026-01-01T00:00:01Z".into(),
        },
    ];
    let backend = MockBackend::from_snapshot(snap);
    let profile_store = MockProfileStore::new();
    let config = TuiConfig::default();
    let (tx, mut rx) = mpsc::channel(128);
    let mut state = AppState::new(&config, true, backend.capabilities());
    let executor = EffectExecutor::new(
        Arc::new(backend.clone()),
        Some(Arc::new(profile_store)),
        config,
        tx,
    );

    let mut terminal = Terminal::new(TestBackend::new(120, 36)).expect("test terminal");
    let mut hit_map = HitMap::default();
    let mut dbl = DoubleClickTracker::default();
    let t0 = Instant::now();

    // 1) 切入 Requests 页，确认三段页签（连接 / HTTP / DNS）、DNS 缓存命中率、HTTP 成功率与热点主机 MITM 标记
    let effects = state.reduce(Action::SwitchTab(Tab::Requests));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 120).await;

    let overview_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        overview_screen.contains("HTTP 1"),
        "overview:\n{overview_screen}"
    );
    assert!(
        overview_screen.contains("缓存 50%"),
        "overview:\n{overview_screen}"
    );
    assert!(
        overview_screen.contains("HTTP 成功 100% | 均 18ms"),
        "overview:\n{overview_screen}"
    );
    assert!(
        overview_screen.contains("MITM"),
        "overview:\n{overview_screen}"
    );
    assert_buffer_has_zero_forbidden_chars(&terminal, "FC5/RequestsOverview");

    // 2) 点击热点主机行联动筛选左侧连接列表
    let target_host = state
        .connections
        .snapshot
        .hot_hosts(false)
        .first()
        .expect("demo hot host")
        .host
        .clone();
    let (hx, hy) = hit_map
        .center_of(&MouseTarget::RequestsHotHostRow(target_host.clone()))
        .expect("RequestsHotHostRow registered");
    state.reduce(map_mouse_event(&hit_map, &mut dbl, mouse_click(hx, hy), t0));
    assert_eq!(state.connections.search_query, target_host);

    // 再次点击热点主机取消过滤
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(hx, hy),
        t0 + Duration::from_millis(400),
    ));
    assert!(state.connections.search_query.is_empty());

    // 3) 点击 [ HTTP ] 页签，查看交换列表并按 Enter 打开右侧详情面板，按需加载头部与响应体
    let (tab_x, tab_y) = hit_map
        .center_of(&MouseTarget::RequestsLeftTab(RequestsLeftTab::Http))
        .expect("RequestsLeftTab(Http) registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(tab_x, tab_y),
        t0 + Duration::from_millis(800),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(state.requests.left_tab, RequestsLeftTab::Http);

    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert!(state.requests.detail_open);
    let detail_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(detail_screen.contains("HTTP 交换详情"));
    assert!(detail_screen.contains("HTTP/2.0"));
    assert!(detail_screen.contains("application/json"));
    assert_buffer_has_zero_forbidden_chars(&terminal, "FC5/HttpDetail");

    let (bx, by) = hit_map
        .center_of(&MouseTarget::RequestsLoadHttpBody {
            id: 1,
            response: true,
        })
        .expect("RequestsLoadHttpBody registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(bx, by),
        t0 + Duration::from_millis(1200),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    let body_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(body_screen.contains("响应体预览"));
    assert!(body_screen.contains("\"ok\":true"));

    // 4) 点击 [ 关联连接 ] 跳转至 Connections 页签；按 Esc 退回概览模式
    let (lx, ly) = hit_map
        .center_of(&MouseTarget::RequestsJumpRelatedConnection {
            connection_id: Some(1),
            host: "example.com".into(),
        })
        .expect("RequestsJumpRelatedConnection registered");
    state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(lx, ly),
        t0 + Duration::from_millis(1600),
    ));
    assert_eq!(state.requests.left_tab, RequestsLeftTab::Connections);

    state.reduce(Action::DismissOverlay);
    assert!(!state.requests.detail_open);

    executor.shutdown();
}

#[tokio::test]
async fn proxy_view_survives_a_burst_of_keys_and_immediate_quit() {
    use cordtui_tui::{ProxiesLayout, ProxiesViewMode, ProxyCardSize, preferences::Preferences};
    static SAVED: std::sync::Mutex<Option<Preferences>> = std::sync::Mutex::new(None);
    let config = TuiConfig {
        persist: Some(|_, prefs| {
            SAVED.lock().unwrap().replace(prefs.clone());
            Ok(())
        }),
        ..Default::default()
    };
    let mut term = Terminal::new(TestBackend::new(120, 36)).unwrap();
    let events = futures_util::stream::iter(
        "2svdccHq"
            .chars()
            .map(|c| Ok(Event::Key(key(KeyCode::Char(c))))),
    );
    let backend = Arc::new(MockBackend::with_sample_data());
    let state = run_with_events(&mut term, backend.clone(), None, None, config, events)
        .await
        .unwrap();
    let prefs = SAVED.lock().unwrap().take().unwrap();
    assert_eq!(prefs, state.preferences);
    let restored = AppState::new(
        &TuiConfig {
            preferences: prefs,
            ..Default::default()
        },
        false,
        backend.capabilities(),
    );
    assert_eq!(restored.proxies.sort, ProxySortOrder::DelayAsc);
    assert_eq!(restored.proxies.layout, ProxiesLayout::Loose);
    assert_eq!(restored.proxies.view_mode, ProxiesViewMode::List);
    assert_eq!(restored.proxies.card_size, ProxyCardSize::Compact);
    assert!(restored.proxies.hide_timeout_proxies);
}

#[test]
fn proxy_view_restores_group_by_name_without_selecting_a_node() {
    let backend = MockBackend::with_sample_data();
    let mut catalog = backend.snapshot().proxies;
    let mut app = AppState::new(&TuiConfig::default(), false, backend.capabilities());
    app.apply_backend_event(BackendEvent::ProxiesLoaded(Ok(catalog.clone())));
    app.reduce(Action::SwitchTab(Tab::Proxies));
    app.reduce(Action::ToggleProxiesViewMode);
    app.reduce(Action::ToggleProxyGroupCollapsed { index: 0 });
    let effects = app.reduce(Action::PickProxyGroup(1));
    let [Effect::Persist(prefs)] = effects.as_slice() else {
        panic!("expected a single preference write")
    };
    let mut restored = AppState::new(
        &TuiConfig {
            preferences: prefs.clone(),
            ..Default::default()
        },
        false,
        backend.capabilities(),
    );
    assert!(restored.proxies.collapsed_groups.contains("PROXY"));
    assert!(
        restored
            .apply_backend_event(BackendEvent::ProxiesLoaded(Ok(ProxyCatalog::default())))
            .is_empty()
    );
    assert!(
        restored
            .apply_backend_event(BackendEvent::ProxiesLoaded(Ok(catalog.clone())))
            .is_empty()
    );
    assert_eq!(restored.proxies.current_group_name(), Some("AUTO"));
    catalog.groups.swap(0, 1);
    assert!(
        restored
            .apply_backend_event(BackendEvent::ProxiesStream(
                cordtui_domain::StreamEvent::Data(catalog.clone())
            ))
            .is_empty()
    );
    assert_eq!(restored.proxies.selected_group, 0);
    assert_eq!(restored.proxies.current_group_name(), Some("AUTO"));
    catalog.groups.remove(0);
    restored.apply_backend_event(BackendEvent::ProxiesLoaded(Ok(catalog)));
    assert_eq!(restored.proxies.current_group_name(), Some("PROXY"));
}

#[test]
fn restored_list_reveals_the_group_once_and_respects_scrolling_after_refresh() {
    let backend = MockBackend::with_sample_data();
    let mut catalog = backend.snapshot().proxies;
    for n in 0..10 {
        let mut group = catalog.groups[0].clone();
        group.name = format!("Sample {n}");
        catalog.groups.push(group);
    }
    let mut config = TuiConfig::default();
    config.preferences.proxies.view_mode = cordtui_tui::ProxiesViewMode::List;
    config.preferences.proxies.selected_group = Some("Sample 6".into());
    let mut state = AppState::new(&config, false, backend.capabilities());
    state.reduce(Action::SwitchTab(Tab::Proxies));
    state.apply_backend_event(BackendEvent::ProxiesLoaded(Ok(catalog.clone())));
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut hits = HitMap::new();
    render_test_frame(&mut term, &mut state, &mut hits);
    assert!(
        hits.center_of(&MouseTarget::ProxyGroupHeaderToggle(8))
            .is_some()
    );
    let offset = state.proxies.list_scroll;
    assert!(offset > 0);
    assert!(
        state
            .reduce(Action::Scroll {
                region: ScrollRegion::ProxyNodes,
                delta: -1
            })
            .is_empty()
    );
    state.apply_backend_event(BackendEvent::ProxiesLoaded(Ok(catalog)));
    render_test_frame(&mut term, &mut state, &mut hits);
    assert_eq!(state.proxies.list_scroll, offset - 1);
}

#[test]
fn short_connections_are_visible_and_history_actions_are_read_only() {
    let mut state = AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    );
    state.language = UiLanguage::ZhCn;
    let mut hits = HitMap::new();
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
    let closed = ConnectionItem {
        id: "1".into(),
        host: "short.example.com".into(),
        network: "tcp".into(),
        chains: vec!["DIRECT".into()],
        ..Default::default()
    };
    let snapshot = ConnectionSnapshot {
        recent_closed: vec![closed],
        ..Default::default()
    };
    for _ in 0..2 {
        state
            .connections
            .apply_snapshot(snapshot.clone(), Instant::now());
    }
    let live = render_test_frame(&mut terminal, &mut state, &mut hits);
    assert!(
        live.contains("0 实时连接")
            && live.contains("最近已关闭")
            && live.contains("short.example.com")
    );
    state.reduce(Action::SetDashboardActivityTab(
        DashboardActivityTab::RecentRequests,
    ));
    let recent = render_test_frame(&mut terminal, &mut state, &mut hits);
    assert!(recent.contains("1 最近请求") && recent.contains("short.example.com"));
    state.reduce(Action::JumpToRequests { dns_tab: false });
    state.connections.apply_snapshot(
        ConnectionSnapshot {
            connections: vec![ConnectionItem {
                id: "2".into(),
                host: "live.example.com".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        Instant::now(),
    );
    let requests = render_test_frame(&mut terminal, &mut state, &mut hits);
    assert!(
        requests.contains("已关闭 1")
            && requests.contains("近期主机")
            && requests.contains("近期分流")
    );
    assert!(
        hits.center_of(&MouseTarget::ConnectionCloseSelectedButton)
            .is_none()
    );
    assert!(
        hits.center_of(&MouseTarget::ConnectionsCloseAllButton)
            .is_none()
    );
    for ch in ['x', 'X'] {
        let effects = state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
        assert!(effects.is_empty() && state.modal.is_none());
    }
    state.reduce(Action::ToggleRequestsDetail);
    assert!(render_test_frame(&mut terminal, &mut state, &mut hits).contains("已关闭连接详情"));
    state.reduce(Action::ToggleRequestsDetail);
    state.reduce(map_key_event(&state, key(KeyCode::Char('b'))));
    assert!(render_test_frame(&mut terminal, &mut state, &mut hits).contains("live.example.com"));
    let (x, y) = hits
        .center_of(&MouseTarget::ConnectionHistoryButton)
        .unwrap();
    state.reduce(map_mouse_event(
        &hits,
        &mut DoubleClickTracker::new(),
        mouse_click(x, y),
        Instant::now(),
    ));
    assert!(state.connections.showing_closed());
    state.language = UiLanguage::EnUs;
    let mut small = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let en = render_test_frame(&mut small, &mut state, &mut hits);
    assert!(
        en.contains("Closed 1") && en.contains("short.example.com"),
        "{en}"
    );
}

#[test]
fn dashboard_route_follows_mode_and_enabled_rules_instead_of_browsing_focus() {
    let data = MockBackend::with_sample_data().snapshot();
    let mut state = AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    );
    state.proxies.catalog = data.proxies.into();
    state.proxies.selected_group = 1;
    state.language = UiLanguage::EnUs;
    state.general.mode = TunnelMode::Rule;
    state.tools.rules = vec![
        RuleItem {
            index: 0,
            rule_type: "MATCH".into(),
            payload: String::new(),
            proxy: "DIRECT".into(),
            disabled: true,
        },
        RuleItem {
            index: 1,
            rule_type: "Match".into(),
            payload: String::new(),
            proxy: "PROXY".into(),
            disabled: false,
        },
    ];
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
    let mut hits = HitMap::new();
    assert!(render_test_frame(&mut terminal, &mut state, &mut hits).contains("Default PROXY"));
    assert_eq!(
        TunnelMode::Global.default_target(&state.tools.rules),
        Some("GLOBAL")
    );
    state.overview.exit_ip = data.exit_ip;
    let effects = state.apply_backend_event(BackendEvent::GeneralPatched {
        patch: GeneralPatch {
            mode: Some(TunnelMode::Direct),
            ..Default::default()
        },
        result: Ok(()),
    });
    assert!(state.overview.exit_ip.is_none() && state.overview.exit_ip_probing);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadDashboardProbes))
    );
    assert_eq!(
        state.general.mode.default_target(&state.tools.rules),
        Some("DIRECT")
    );
}

#[test]
fn command_palette_keyboard_mouse_scroll_and_nested_targets() {
    use cordtui_tui::action::{DnsTab, SearchScope};
    use cordtui_tui::views::config_overrides::{field_meta, fields_for_subpage};

    let backend = MockBackend::with_sample_data();
    for language in [UiLanguage::EnUs, UiLanguage::ZhCn] {
        for size in [
            (60, 20),
            (80, 24),
            (100, 30),
            (120, 36),
            (140, 42),
            (160, 45),
            (200, 55),
        ] {
            let mut app = AppState::new(
                &TuiConfig {
                    language,
                    ..Default::default()
                },
                true,
                backend.capabilities(),
            );
            let mut catalog = backend.snapshot().proxies;
            catalog.groups[1]
                .members
                .extend((0..1000).map(|n| format!("Node-{n:04}")));
            app.apply_backend_event(BackendEvent::ProxiesLoaded(Ok(catalog)));
            app.reduce(Action::SwitchTab(Tab::Proxies));
            app.reduce(Action::ToggleProxiesViewMode);
            app.reduce(Action::ToggleProxyGroupCollapsed { index: 1 });
            app.proxies.searching = true;
            app.proxies.search_query = "missing".into();
            let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
            let mut hits = HitMap::new();
            let mut tracker = DoubleClickTracker::new();
            app.reduce(map_key_event(&app, key_ctrl('p')));
            render_test_frame(&mut terminal, &mut app, &mut hits);
            for scope in SearchScope::ALL {
                assert!(hits.center_of(&MouseTarget::CommandScope(scope)).is_some());
            }
            let (x, y) = hits
                .center_of(&MouseTarget::CommandScope(SearchScope::Nodes))
                .unwrap();
            app.reduce(map_mouse_event(
                &hits,
                &mut tracker,
                mouse_click(x, y),
                Instant::now(),
            ));
            render_test_frame(&mut terminal, &mut app, &mut hits);
            let (x, y) = hits.center_of(&MouseTarget::CommandPaletteRow(0)).unwrap();
            app.reduce(map_mouse_event(
                &hits,
                &mut tracker,
                mouse_scroll(x, y, true),
                Instant::now(),
            ));
            assert!(matches!(
                &app.modal,
                Some(ModalState::CommandPalette { selected: 3, .. })
            ));
            for ch in "Node-0999".chars() {
                app.reduce(map_key_event(&app, key(KeyCode::Char(ch))));
            }
            let text = render_test_frame(&mut terminal, &mut app, &mut hits);
            assert!(text.contains("Node-0999"));
            let (x, y) = hits.center_of(&MouseTarget::CommandPaletteRow(0)).unwrap();
            let effects = app.reduce(map_mouse_event(
                &hits,
                &mut tracker,
                mouse_click(x, y),
                Instant::now(),
            ));
            assert!(
                !effects
                    .iter()
                    .any(|e| matches!(e, Effect::SelectProxy { .. }))
            );
            assert_eq!(app.proxies.selected_group, 1);
            assert_eq!(app.proxies.selected_node, 1002);
            let text = render_test_frame(&mut terminal, &mut app, &mut hits);
            assert!(text.contains("Node-0999"), "{size:?}");
            assert!(
                hits.center_of(&MouseTarget::ProxyGroupNodeRow {
                    group_index: 1,
                    node_index: 1002
                })
                .is_some()
            );

            app.reduce(map_key_event(&app, key_ctrl('p')));
            app.reduce(map_key_event(&app, key(KeyCode::BackTab)));
            for ch in "dns.nameserver-policy".chars() {
                app.reduce(map_key_event(&app, key(KeyCode::Char(ch))));
            }
            let effects = app.reduce(map_key_event(&app, key(KeyCode::Enter)));
            assert!(effects.contains(&Effect::LoadConfigOverrides));
            assert_eq!(app.tools.subpage, ToolsSubpage::Dns);
            assert_eq!(app.tools.dns_tab, DnsTab::Nameserver);
            let fields = fields_for_subpage(app.tools.subpage, app.tools.dns_tab);
            assert_eq!(
                field_meta(fields[app.tools.config_overrides_selected]).yaml_key,
                "dns.nameserver-policy"
            );
            app.reduce(map_key_event(&app, key_ctrl('p')));
            app.reduce(map_key_event(&app, key(KeyCode::Tab)));
            for ch in "connections close-all".chars() {
                app.reduce(Action::InputChar(ch));
            }
            assert!(app.reduce(Action::ModalConfirm).is_empty());
            assert!(matches!(
                app.modal,
                Some(ModalState::Confirm {
                    focus_confirm: false,
                    ..
                })
            ));
        }
    }
}

#[tokio::test]
async fn deleting_a_feed_waits_for_impact_and_scroll_does_not_arm_confirmation() {
    let store = MockProfileStore::new();
    let source = store
        .import_url("Source", "https://example.com/feed")
        .await
        .unwrap();
    for language in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        let mut state = AppState::new(
            &TuiConfig::default(),
            true,
            BackendCapabilities::daemon_native(),
        );
        state.language = language;
        state.profiles.store_available = true;
        state.profiles.entries = vec![source.clone()];
        let effects = state.reduce(Action::RequestDeleteSelectedProfile);
        assert!(matches!(
            effects.first(),
            Some(Effect::CheckProfileDeletion { .. })
        ));
        assert!(state.reduce(Action::ModalConfirm).is_empty());
        let impact = cordtui_domain::NodeSyncImpact {
            version: "checked".into(),
            targets: (0..25)
                .map(|i| cordtui_domain::BindingImpact {
                    id: i.to_string(),
                    name: format!("Local-{i}"),
                    bindings: i + 1,
                })
                .collect(),
        };
        let event = BackendEvent::ProfileDeletionChecked {
            id: source.id.clone(),
            result: Ok(Some(impact)),
        };
        state.apply_backend_event(event);
        let mut terminal = Terminal::new(TestBackend::new(60, 20)).unwrap();
        let mut hits = HitMap::default();
        let frame = render_test_frame(&mut terminal, &mut state, &mut hits);
        assert!(frame.contains("Local-0"), "{frame}");
        state.reduce(Action::Scroll {
            region: ScrollRegion::ModalList,
            delta: 50,
        });
        let frame = render_test_frame(&mut terminal, &mut state, &mut hits);
        assert!(frame.contains("Local-24"), "{frame}");
        assert!(matches!(
            state.modal,
            Some(ModalState::Confirm {
                focus_confirm: false,
                ..
            })
        ));
        let result = state.reduce(Action::ModalConfirm);
        assert!(matches!(&result[0],Effect::DeleteProfile{version:Some(v),..} if v=="checked"));
    }
}

#[tokio::test]
async fn traffic_burst_retains_samples_and_dispatches_input_while_channel_is_full() {
    let backend = Arc::new(MockBackend::with_daemon_sample_data());
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).expect("test terminal");
    let (tx, mut rx) = mpsc::channel(2);
    let input = futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx));
    let send = async {
        assert!(wait_until(1000, || backend.active_traffic_subscriptions() == 1).await);
        for i in 0..2048 {
            if i == 512 {
                tx.send(Ok(Event::Key(key(KeyCode::Char('6')))))
                    .await
                    .unwrap();
            }
            backend
                .push_traffic(TrafficSample {
                    up_bytes_per_sec: 1,
                    down_bytes_per_sec: 2,
                })
                .await;
        }
        assert!(wait_until(1000, || backend.active_memory_subscriptions() == 0).await);
        // 追加超过两级通道总容量的零值，确保全部非零样本已被消费。
        for _ in 0..512 {
            backend.push_traffic(TrafficSample::default()).await;
        }
        tx.send(Ok(Event::Key(key(KeyCode::Char('q')))))
            .await
            .unwrap();
    };
    let run = run_with_events(
        &mut terminal,
        backend.clone(),
        None,
        None,
        TuiConfig {
            probe_exit_ip: false,
            ..TuiConfig::default()
        },
        input,
    );
    let (state, ()) = tokio::join!(run, send);
    let state = state.expect("event loop");
    assert_eq!(state.active_tab, Tab::Tools);
    assert_eq!(state.overview.session_upload_total, 2048);
    assert_eq!(state.overview.session_download_total, 4096);
    assert!(wait_until(500, || backend.active_traffic_subscriptions() == 0).await);
}
