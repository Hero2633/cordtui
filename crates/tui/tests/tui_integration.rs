//! `crates/tui` 全套集成测试：基于 `MockBackend` + `MockProfileStore` + `TestBackend`，
//! 验证 FlClash 暖碳黑布局、侧边栏导航、Dashboard 4 行卡片（含出口 IP/国旗与 2×2 服务探针）、
//! Proxies 单击即切节点卡片网格、中英双语热切换、按需订阅 0→1→0、并发测速与弹窗遮罩拦截。

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cordtui_domain::{
    BackendCapabilities, BackendError, ConfigReloadSource, ConnectionItem, ConnectionSnapshot,
    ConnectionSortField, CoreBackend, CoreVersion, DnsQueryResult, GeneralConfig, GeneralPatch,
    LogEntry, LogLevel, MemorySample, MockBackend, MockCall, MockProfileStore, ProfileStore,
    ProviderCatalog, ProxyCatalog, ProxyGroup, ProxyGroupType, ProxyNode, ProxySortOrder, RuleItem,
    StreamSubscription, TrafficSample, TunnelMode, UiLanguage, ValidationWarning,
};
use cordtui_tui::{
    Action, AppState, BackendEvent, CommandId, ConfirmAction, DoubleClickTracker, Effect,
    EffectExecutor, HitMap, ImportField, ModalState, MouseTarget, ProxyPaneFocus, ScrollRegion,
    SettingsSection, Tab, TuiConfig, map_key_event, map_mouse_event, render, run_with_events,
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
            // ratatui 在宽字符（如中文/Emoji）后写入占位的空白格，按显示宽度步进可还原原始字符串。
            let step = cordtui_tui::theme::display_width(sym).max(1) as u16;
            x = x.saturating_add(step);
        }
        out.push('\n');
    }
    out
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

#[tokio::test]
async fn dashboard_four_rows_probes_bilingual_and_shortcut_cards() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 120).await;

    // 推送两次流量采样以驱动 Braille 波形与峰值展示
    state.overview.push_traffic(TrafficSample {
        up_bytes_per_sec: 12_000,
        down_bytes_per_sec: 256_000,
    });
    state.overview.push_traffic(TrafficSample {
        up_bytes_per_sec: 24_000,
        down_bytes_per_sec: 512_000,
    });

    let mut terminal = Terminal::new(TestBackend::new(128, 36)).expect("init TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    // 默认简体中文界面：核实左侧边栏 + Dashboard 出口 IP/国旗 + 内网 IP + 2x2 服务探针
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
    // Dashboard 仅拉取轻量化连接快照，严禁开启常驻 /connections WS 订阅
    assert_eq!(backend.active_connections_subscriptions(), 0);

    // 1) 点击 Row 2 出站模式「全局」分段胶囊，直发 SetMode(Global)
    let (global_x, global_y) = hit_map
        .center_of(&MouseTarget::ModeOption(TunnelMode::Global))
        .expect("ModeOption(Global) must be registered");
    let act = map_mouse_event(&hit_map, &mut dbl, mouse_click(global_x, global_y), t0);
    assert_eq!(act, Action::SetMode(TunnelMode::Global));
    let effects = state.reduce(act);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(backend.snapshot().general.mode, TunnelMode::Global);

    // 2) 点击 Row 2 局域网代理与 TUN 开关胶囊
    let (lan_x, lan_y) = hit_map
        .center_of(&MouseTarget::OverviewAllowLanToggle)
        .expect("OverviewAllowLanToggle registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(lan_x, lan_y),
        t0 + Duration::from_millis(400),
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
        t0 + Duration::from_millis(800),
    ));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.snapshot().general.tun.enable);

    // 3) 点击右上语言切换胶囊，即时热切换至 English
    let (lang_x, lang_y) = hit_map
        .center_of(&MouseTarget::ToggleLanguageButton)
        .expect("ToggleLanguageButton registered");
    let lang_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(lang_x, lang_y),
        t0 + Duration::from_millis(1200),
    );
    assert_eq!(lang_act, Action::ToggleLanguage);
    state.reduce(lang_act);
    assert_eq!(state.language, UiLanguage::EnUs);
    let screen_en = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(screen_en.contains("Dashboard"));
    assert!(screen_en.contains("Outbound Mode"));

    // 4) 点击 Row 4 策略组快捷卡 "AUTO"，直接跳转 Proxies 页并选中该策略组
    let (grp_x, grp_y) = hit_map
        .center_of(&MouseTarget::OverviewProxyGroupCard("AUTO".into()))
        .expect("OverviewProxyGroupCard(AUTO) registered");
    let jump_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(grp_x, grp_y),
        t0 + Duration::from_millis(1600),
    );
    assert_eq!(jump_act, Action::JumpToProxyGroup("AUTO".into()));
    let effects = state.reduce(jump_act);
    executor.dispatch_all(effects);
    assert_eq!(state.active_tab, Tab::Proxies);
    assert_eq!(state.proxies.current_group_name(), Some("AUTO"));

    executor.shutdown();
}

#[tokio::test]
async fn proxies_single_click_switches_node_and_modal_backdrop_intercepts() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 80).await;

    let mut terminal = Terminal::new(TestBackend::new(128, 36)).expect("init TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    // 1) 键盘 1~6 / Tab / Shift+Tab 切页
    assert_eq!(
        map_key_event(&state, key(KeyCode::Char('2'))),
        Action::SwitchTab(Tab::Proxies)
    );
    state.reduce(Action::SwitchTab(Tab::Proxies));
    assert_eq!(state.active_tab, Tab::Proxies);
    state.reduce(map_key_event(&state, key(KeyCode::Tab)));
    assert_eq!(state.active_tab, Tab::Profiles);
    state.reduce(map_key_event(&state, key(KeyCode::BackTab)));
    assert_eq!(state.active_tab, Tab::Proxies);

    // 2) 从真实渲染 HitMap 取左侧边栏 Tab 坐标
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (tab4_x, tab4_y) = hit_map
        .center_of(&MouseTarget::Tab(Tab::Connections))
        .expect("Sidebar Tab(Connections) must be registered");
    assert_eq!(
        map_mouse_event(&hit_map, &mut dbl, mouse_click(tab4_x, tab4_y), t0),
        Action::SwitchTab(Tab::Connections)
    );

    // 3) Proxies 节点卡片网格：**单次左键点击**即直接触发 select_proxy（FlClash 桌面手感）
    let (node1_x, node1_y) = hit_map
        .center_of(&MouseTarget::ProxyNodeRow(1))
        .expect("ProxyNodeRow(1) card must be registered");
    let single_click = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(node1_x, node1_y),
        t0 + Duration::from_millis(500),
    );
    assert_eq!(
        single_click,
        Action::SelectProxyNode {
            index: 1,
            activate: true
        }
    );
    let effects = state.reduce(single_click);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(
        backend.snapshot().proxies.groups[0].now.as_deref(),
        Some("JP-01")
    );

    // 4) 滚轮滚动策略组胶囊与节点网格互不干扰
    let (grp_x, grp_y) = hit_map
        .center_of(&MouseTarget::ProxyGroupRow(0))
        .expect("ProxyGroupRow(0) registered");
    let scroll_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_scroll(grp_x, grp_y, true),
        t0 + Duration::from_millis(900),
    );
    assert_eq!(
        scroll_act,
        Action::Scroll {
            region: ScrollRegion::ProxyGroups,
            delta: 3
        }
    );

    // 5) 弹窗遮罩反向优先拦截底层点击与滚轮
    state.reduce(map_key_event(&state, key(KeyCode::Char('?'))));
    assert!(matches!(state.modal, Some(ModalState::Help { .. })));
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let click_behind = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(tab4_x, tab4_y),
        t0 + Duration::from_millis(1400),
    );
    assert_eq!(click_behind, Action::DismissOverlay);
    assert_eq!(hit_map.scroll_target(tab4_x, tab4_y), None);
    state.reduce(click_behind);
    assert!(state.modal.is_none());
    assert_eq!(state.active_tab, Tab::Proxies);

    // 6) 无弹窗时 q 退出
    let quit_action = map_key_event(&state, key(KeyCode::Char('q')));
    assert_eq!(quit_action, Action::Quit);
    state.reduce(quit_action);
    assert!(state.should_quit);

    executor.shutdown();
}

#[tokio::test]
async fn on_demand_subscriptions_strictly_zero_to_one_to_zero() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig {
        log_buffer_capacity: 25,
        ..TuiConfig::default()
    };
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(256);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.start_core_streams();

    assert!(
        wait_until(200, || backend.active_traffic_subscriptions() == 1
            && backend.active_memory_subscriptions() == 1)
        .await
    );
    assert_eq!(backend.active_logs_subscriptions(), 0);
    assert_eq!(backend.active_connections_subscriptions(), 0);

    // 切入 Logs 页 -> 0 -> 1
    let effects = state.reduce(Action::SwitchTab(Tab::Logs));
    executor.dispatch_all(effects);
    assert!(wait_until(200, || backend.active_logs_subscriptions() == 1).await);
    assert_eq!(backend.active_connections_subscriptions(), 0);

    // 推送 100 条日志验证环形缓冲区严格不超过 log_buffer_capacity (25)
    for i in 0..100 {
        backend
            .push_log(LogEntry {
                timestamp_rfc3339: Some("2025-01-01T00:00:00Z".into()),
                level: LogLevel::Info,
                message: format!("log-entry-{i}"),
            })
            .await;
    }
    drain_events(&mut state, &executor, &mut rx, 80).await;
    assert_eq!(state.logs.buffer.len(), 25);
    assert_eq!(state.logs.buffer.front().unwrap().message, "log-entry-75");
    assert_eq!(state.logs.buffer.back().unwrap().message, "log-entry-99");

    // 切离 Logs 页 -> 1 -> 0；同时切入 Connections 页 -> 0 -> 1
    let effects = state.reduce(Action::SwitchTab(Tab::Connections));
    executor.dispatch_all(effects);
    assert!(
        wait_until(200, || backend.active_logs_subscriptions() == 0
            && backend.active_connections_subscriptions() == 1)
        .await
    );

    // 推送两次连接快照，验证速率计算与排序
    let snap1 = ConnectionSnapshot {
        download_total: 1000,
        upload_total: 500,
        connections: vec![
            ConnectionItem {
                id: "c1".into(),
                host: "alpha.example.com".into(),
                destination_port: "443".into(),
                network: "tcp".into(),
                download_bytes: 1000,
                upload_bytes: 200,
                start_rfc3339: "2025-01-01T00:00:00Z".into(),
                ..ConnectionItem::default()
            },
            ConnectionItem {
                id: "c2".into(),
                host: "beta.example.com".into(),
                destination_port: "443".into(),
                network: "tcp".into(),
                download_bytes: 500,
                upload_bytes: 100,
                start_rfc3339: "2025-01-01T00:00:01Z".into(),
                ..ConnectionItem::default()
            },
        ],
    };
    backend.push_connections(snap1).await;
    drain_events(&mut state, &executor, &mut rx, 30).await;

    tokio::time::sleep(Duration::from_millis(20)).await;
    let snap2 = ConnectionSnapshot {
        download_total: 5000,
        upload_total: 1500,
        connections: vec![
            ConnectionItem {
                id: "c1".into(),
                host: "alpha.example.com".into(),
                destination_port: "443".into(),
                network: "tcp".into(),
                download_bytes: 1200,
                upload_bytes: 200,
                start_rfc3339: "2025-01-01T00:00:00Z".into(),
                ..ConnectionItem::default()
            },
            ConnectionItem {
                id: "c2".into(),
                host: "beta.example.com".into(),
                destination_port: "443".into(),
                network: "tcp".into(),
                download_bytes: 4500,
                upload_bytes: 1100,
                start_rfc3339: "2025-01-01T00:00:01Z".into(),
                ..ConnectionItem::default()
            },
        ],
    };
    backend.push_connections(snap2).await;
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert!(state.connections.rates.get("c2").copied().unwrap_or(0) > 0);

    // 切到按速率排序，c2 增量更大应排第一
    state.connections.sort = ConnectionSortField::Rate;
    let visible = state.connections.visible_rows();
    assert_eq!(visible[0].id, "c2");

    // 切离 Connections 页 -> 1 -> 0
    let effects = state.reduce(Action::SwitchTab(Tab::Overview));
    executor.dispatch_all(effects);
    assert!(wait_until(200, || backend.active_connections_subscriptions() == 0).await);
    assert_eq!(backend.active_logs_subscriptions(), 0);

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
    // 触发整组并发测速（T）
    let t_start = Instant::now();
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('T'))));
    executor.dispatch_all(effects);

    // 测速进行中立即响应 UI 输入（排序、搜索、网格四向移动），耗时远低于单次测速
    state.reduce(Action::FocusRight);
    assert_eq!(state.proxies.focus, ProxyPaneFocus::Nodes);
    assert_eq!(state.proxies.selected_node, 1);
    state.reduce(Action::CycleProxySort);
    assert_eq!(state.proxies.sort, ProxySortOrder::DelayAsc);
    state.reduce(Action::MoveDown);
    assert_eq!(state.proxies.selected_node, 2);
    assert!(t_start.elapsed() < Duration::from_millis(30));

    // 等待全部 8 个节点流式回填完成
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
    // 严格遵守 Semaphore(2) 并发上限
    assert!(max_in_flight.load(Ordering::SeqCst) <= 2);
}

#[tokio::test]
async fn profiles_import_validate_warnings_activate_and_command_palette_language() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let profiles = Arc::new(MockProfileStore::new());
    let config = TuiConfig::default();

    // 1) 无 ProfileStore 时渲染只读友好提示
    {
        let mut ro_state = AppState::new(&config, false, backend.capabilities());
        ro_state.reduce(Action::SwitchTab(Tab::Profiles));
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).expect("TestBackend");
        let mut hit_map = HitMap::new();
        let text = render_test_frame(&mut terminal, &mut ro_state, &mut hit_map);
        assert!(text.contains("只读") || text.contains("Read-Only"));
    }

    // 2) 注入 ProfileStore 验证导入 -> 校验告警弹窗 -> 激活重载 -> 删除确认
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

    // 验证订阅卡片不裸露查询串敏感 token
    let mut terminal = Terminal::new(TestBackend::new(110, 30)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let prof_screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(prof_screen.contains("WorkSub"));
    assert!(!prof_screen.contains("secret123"));

    // 仅校验（v）弹出告警明细弹窗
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
    assert!(state.modal.is_none());

    // 激活配置（Enter）触发 build_active_config + reload_config + 告警弹窗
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

    // 删除二次确认（d -> y）
    state.reduce(map_key_event(&state, key(KeyCode::Char('d'))));
    assert!(matches!(
        state.modal,
        Some(ModalState::Confirm {
            action: ConfirmAction::DeleteProfile { .. },
            ..
        })
    ));
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('y'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.profiles.entries.is_empty());

    // 3) 命令面板模糊搜索执行 `mode global`、`lang en`、`lang zh`、`cache flush-dns`
    state.reduce(map_key_event(&state, key_ctrl('p')));
    assert!(matches!(
        state.modal,
        Some(ModalState::CommandPalette { .. })
    ));
    for ch in "mode gl".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let filtered = AppState::filtered_commands("mode gl");
    assert_eq!(filtered[0].id, CommandId::ModeGlobal);
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(backend.snapshot().general.mode, TunnelMode::Global);

    state.reduce(map_key_event(&state, key(KeyCode::Char(':'))));
    for ch in "lang en".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    assert_eq!(state.language, UiLanguage::EnUs);

    state.reduce(map_key_event(&state, key(KeyCode::Char(':'))));
    for ch in "lang zh".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    assert_eq!(state.language, UiLanguage::ZhCn);

    state.reduce(map_key_event(&state, key(KeyCode::Char(':'))));
    for ch in "flush-dns".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.recorded_calls().contains(&MockCall::FlushDnsCache));
}

#[tokio::test]
async fn settings_general_language_rules_providers_and_cache_geo_actions() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    state.reduce(Action::SwitchTab(Tab::Settings));
    assert_eq!(state.settings.section, SettingsSection::General);

    // 点击 Tools 顶部「English」分段胶囊实时切换语言
    let mut terminal = Terminal::new(TestBackend::new(120, 32)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (en_x, en_y) = hit_map
        .center_of(&MouseTarget::SettingsLanguageOption(UiLanguage::EnUs))
        .expect("SettingsLanguageOption(EnUs) registered");
    let lang_act = map_mouse_event(&hit_map, &mut dbl, mouse_click(en_x, en_y), Instant::now());
    assert_eq!(lang_act, Action::SetLanguage(UiLanguage::EnUs));
    state.reduce(lang_act);
    assert_eq!(state.language, UiLanguage::EnUs);

    // 切换 allow-lan (index 3)
    state.settings.general_selected = 3;
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char(' '))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert!(backend.snapshot().general.allow_lan);

    // 编辑 mixed-port (index 6)
    state.settings.general_selected = 6;
    state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    assert!(matches!(state.modal, Some(ModalState::EditPort { .. })));
    state.reduce(Action::InputClear);
    for ch in "8899".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert_eq!(backend.snapshot().general.mixed_port, 8899);

    // f 清理缓存，g 更新 Geo
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('f'))));
    executor.dispatch_all(effects);
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('g'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let calls = backend.recorded_calls();
    assert!(calls.contains(&MockCall::FlushDnsCache));
    assert!(calls.contains(&MockCall::FlushFakeipCache));
    assert!(calls.contains(&MockCall::UpdateGeo));

    // 切到 Rules 并切换第一条规则禁用状态
    state.reduce(map_key_event(&state, key(KeyCode::Char('l'))));
    assert_eq!(state.settings.section, SettingsSection::Rules);
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert!(backend.snapshot().rules[0].disabled);

    // 切到 Providers 并执行更新与健康检查
    state.reduce(map_key_event(&state, key(KeyCode::Char('l'))));
    assert_eq!(state.settings.section, SettingsSection::Providers);
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('u'))));
    executor.dispatch_all(effects);
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('t'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    let calls = backend.recorded_calls();
    assert!(calls.contains(&MockCall::UpdateProxyProvider("sample-proxies".into())));
    assert!(calls.contains(&MockCall::HealthcheckProxyProvider("sample-proxies".into())));
}

#[tokio::test]
async fn end_to_end_run_with_events_and_clean_shutdown() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let profiles: Option<Arc<dyn ProfileStore>> = Some(Arc::new(MockProfileStore::new()));
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).expect("TestBackend");

    let events = futures_util::stream::iter(vec![
        Ok(Event::Key(key(KeyCode::Char('5')))),
        Ok(Event::Key(key(KeyCode::Char('4')))),
        Ok(Event::Key(key(KeyCode::Char('1')))),
        Ok(Event::Key(key(KeyCode::Char('q')))),
    ]);

    let final_state = run_with_events(
        &mut terminal,
        backend.clone(),
        profiles,
        TuiConfig::default(),
        events,
    )
    .await
    .expect("run_with_events must finish cleanly");

    assert!(final_state.should_quit);
    assert_eq!(final_state.active_tab, Tab::Overview);
    // 退出后全部后台流与按需订阅必须已释放为 0
    assert!(
        wait_until(200, || backend.active_traffic_subscriptions() == 0
            && backend.active_memory_subscriptions() == 0
            && backend.active_connections_subscriptions() == 0
            && backend.active_logs_subscriptions() == 0)
        .await
    );
}

#[tokio::test]
async fn connections_close_single_and_confirm_close_all_via_modal_button() {
    let backend = Arc::new(MockBackend::with_sample_data());
    backend
        .push_connections(ConnectionSnapshot {
            download_total: 2048,
            upload_total: 1024,
            connections: vec![
                ConnectionItem {
                    id: "conn-a".into(),
                    host: "a.example.com".into(),
                    destination_port: "443".into(),
                    network: "tcp".into(),
                    start_rfc3339: "2025-01-01T00:00:00Z".into(),
                    ..ConnectionItem::default()
                },
                ConnectionItem {
                    id: "conn-b".into(),
                    host: "b.example.com".into(),
                    destination_port: "443".into(),
                    network: "tcp".into(),
                    start_rfc3339: "2025-01-01T00:00:01Z".into(),
                    ..ConnectionItem::default()
                },
            ],
        })
        .await;

    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);

    let effects = state.reduce(Action::SwitchTab(Tab::Connections));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(state.connections.snapshot.connections.len(), 2);

    // Space 暂停后新快照不覆盖当前显示
    state.reduce(map_key_event(&state, key(KeyCode::Char(' '))));
    assert!(state.connections.paused);
    backend
        .push_connections(ConnectionSnapshot::default())
        .await;
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert_eq!(state.connections.snapshot.connections.len(), 2);

    // x 断开选中连接（按 StartTime 降序，第一条是 conn-b）
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('x'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert!(
        backend
            .recorded_calls()
            .contains(&MockCall::CloseConnection("conn-b".into()))
    );

    // X 打开二次确认弹窗，从 HitMap 点击真实渲染的 Confirm 按钮
    state.reduce(map_key_event(&state, key(KeyCode::Char('X'))));
    assert!(matches!(
        state.modal,
        Some(ModalState::Confirm {
            action: ConfirmAction::CloseAllConnections,
            ..
        })
    ));
    let mut terminal = Terminal::new(TestBackend::new(100, 28)).expect("TestBackend");
    let mut hit_map = HitMap::new();
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (cx, cy) = hit_map
        .center_of(&MouseTarget::ModalConfirm)
        .expect("ModalConfirm button must be registered");
    let mut dbl = DoubleClickTracker::new();
    let click_confirm = map_mouse_event(&hit_map, &mut dbl, mouse_click(cx, cy), Instant::now());
    assert_eq!(click_confirm, Action::ModalConfirm);
    let effects = state.reduce(click_confirm);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert!(
        backend
            .recorded_calls()
            .contains(&MockCall::CloseAllConnections)
    );
    executor.shutdown();
}

#[tokio::test]
async fn proxies_filter_unfix_logs_level_pills_and_responsive_rendering() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    // Proxies: 按 `]` 切到 AUTO (Fallback) 分组 -> 固定 JP-01 -> 按 u 取消固定
    state.reduce(Action::SwitchTab(Tab::Proxies));
    state.reduce(map_key_event(&state, key(KeyCode::Char(']'))));
    assert_eq!(state.proxies.current_group_name(), Some("AUTO"));
    let effects = state.reduce(Action::SelectProxyNode {
        index: 1,
        activate: true,
    });
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert_eq!(
        backend.snapshot().proxies.groups[1].fixed.as_deref(),
        Some("JP-01")
    );

    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('u'))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert!(backend.snapshot().proxies.groups[1].fixed.is_none());

    // Proxies: / 实时过滤
    state.reduce(map_key_event(&state, key(KeyCode::Char('/'))));
    for ch in "jp".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    assert_eq!(state.proxies.current_members().len(), 1);
    assert_eq!(state.proxies.current_members()[0].name, "JP-01");
    state.reduce(map_key_event(&state, key(KeyCode::Esc)));
    assert!(!state.proxies.searching);

    // Logs: 切入 -> 点击顶部 Warn 级别过滤胶囊 -> 保持活跃订阅 1 -> c 清空
    let effects = state.reduce(Action::SwitchTab(Tab::Logs));
    executor.dispatch_all(effects);
    assert!(wait_until(200, || backend.active_logs_subscriptions() == 1).await);

    let mut normal = Terminal::new(TestBackend::new(124, 36)).expect("normal TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    render_test_frame(&mut normal, &mut state, &mut hit_map);
    let (warn_x, warn_y) = hit_map
        .center_of(&MouseTarget::LogLevelFilter(LogLevel::Warning))
        .expect("LogLevelFilter(Warning) pill must be registered");
    let effects = state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(warn_x, warn_y),
        Instant::now(),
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

    backend
        .push_log(LogEntry {
            timestamp_rfc3339: None,
            level: LogLevel::Error,
            message: "critical failure".into(),
        })
        .await;
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert_eq!(state.logs.buffer.len(), 1);
    state.reduce(map_key_event(&state, key(KeyCode::Char('c'))));
    assert!(state.logs.buffer.is_empty());

    // 全页面渲染（宽屏、紧凑侧边栏 88x24、极小屏 12x5）无 panic
    let mut compact = Terminal::new(TestBackend::new(88, 24)).expect("compact TestBackend");
    let mut tiny = Terminal::new(TestBackend::new(12, 5)).expect("tiny TestBackend");
    for tab in Tab::ALL {
        state.active_tab = tab;
        render_test_frame(&mut normal, &mut state, &mut hit_map);
        render_test_frame(&mut compact, &mut state, &mut hit_map);
        render_test_frame(&mut tiny, &mut state, &mut hit_map);
    }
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

    // 初始加载连接成功后，底栏应自动清除“正在连接内核...”初始提示
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(state.connected);
    assert!(
        state.status.is_none(),
        "initial connecting status should be cleared after connected, got: {:?}",
        state.status
    );

    // 注入接近远端 140x42 实测的流量与内存数值：
    // 下载累计 9.04 MB、上传累计 1.25 MB、内核内存 37.4 MB、应用内存 6.57 MB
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

    // 1) 中文界面检查
    let zh_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        !zh_frame.contains("正在连接内核"),
        "bottom bar must not keep connecting status:\n{zh_frame}"
    );
    assert!(zh_frame.contains("9.04 MB") || zh_frame.contains("9.0M"));
    assert!(zh_frame.contains("内核 37.4M"));
    assert!(zh_frame.contains("应用 6.6M"));

    // 提取 Row 1 上传/下载卡（右侧两列）与 Row 3 内存卡所在行检查无省略号截断
    let zh_lines: Vec<&str> = zh_frame.lines().collect();
    let row1_traffic_lines: String = zh_lines[2..8].join("\n");
    assert!(
        !row1_traffic_lines.contains('…'),
        "Row 1 upload/download cards must not contain truncation ellipsis:\n{row1_traffic_lines}"
    );
    let row3_memory_lines: String = zh_lines[13..20].join("\n");
    assert!(
        !row3_memory_lines.contains('…'),
        "Row 3 memory card must not contain truncation ellipsis:\n{row3_memory_lines}"
    );

    // 2) 切换英文界面再次验证 140x42 渲染无截断且无 Connecting 残留
    state.language = UiLanguage::EnUs;
    state.status = None;
    let en_frame = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        !en_frame.contains("Connecting to core"),
        "English bottom bar must not keep connecting status:\n{en_frame}"
    );
    assert!(en_frame.contains("9.04 MB") || en_frame.contains("9.0M"));
    assert!(en_frame.contains("Core 37.4M"));
    assert!(en_frame.contains("App 6.6M"));

    let en_lines: Vec<&str> = en_frame.lines().collect();
    let en_row1_lines: String = en_lines[2..8].join("\n");
    assert!(
        !en_row1_lines.contains('…'),
        "English Row 1 cards must not contain truncation ellipsis:\n{en_row1_lines}"
    );
    let en_row3_lines: String = en_lines[13..20].join("\n");
    assert!(
        !en_row3_lines.contains('…'),
        "English Row 3 memory card must not contain truncation ellipsis:\n{en_row3_lines}"
    );

    executor.shutdown();
}
