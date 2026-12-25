//! `crates/tui` 全套集成测试：基于 `MockBackend` + `MockProfileStore` + `TestBackend`，
//! 无需真实内核即可验证全部 6 个页面、HitMap 鼠标交互、按需订阅生命周期、并发测速与命令面板。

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
    StreamSubscription, TrafficSample, TunnelMode, ValidationWarning,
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
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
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
async fn keyboard_and_mouse_hitmap_parity_and_modal_backdrop_intercept() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    let mut terminal = Terminal::new(TestBackend::new(120, 36)).expect("init TestBackend");
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    let screen = render_test_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(screen.contains("cordtui"));
    assert!(screen.contains("1 Overview"));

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

    // 2) 从真实渲染 HitMap 取坐标点击顶栏 Tab、Mode 徽章、TUN 徽章，验证与键盘一致
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let (tab4_x, tab4_y) = hit_map
        .center_of(&MouseTarget::Tab(Tab::Connections))
        .expect("Tab 4 must be registered in HitMap");
    assert_eq!(
        map_mouse_event(&hit_map, &mut dbl, mouse_click(tab4_x, tab4_y), t0),
        Action::SwitchTab(Tab::Connections)
    );

    let (mode_x, mode_y) = hit_map
        .center_of(&MouseTarget::ModeBadge)
        .expect("ModeBadge must be registered");
    assert_eq!(
        map_mouse_event(
            &hit_map,
            &mut dbl,
            mouse_click(mode_x, mode_y),
            t0 + Duration::from_millis(500)
        ),
        map_key_event(&state, key(KeyCode::Char('m')))
    );

    // 3) Proxies 双击节点行（300ms 内同坐标）触发 select_proxy
    let (node1_x, node1_y) = hit_map
        .center_of(&MouseTarget::ProxyNodeRow(1))
        .expect("ProxyNodeRow(1) must be registered");
    let first_click = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(node1_x, node1_y),
        t0 + Duration::from_millis(1000),
    );
    assert_eq!(
        first_click,
        Action::SelectProxyNode {
            index: 1,
            activate: false
        }
    );
    let second_click = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(node1_x, node1_y),
        t0 + Duration::from_millis(1150),
    );
    assert_eq!(
        second_click,
        Action::SelectProxyNode {
            index: 1,
            activate: true
        }
    );
    let effects = state.reduce(second_click);
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert_eq!(
        backend.snapshot().proxies.groups[0].now.as_deref(),
        Some("JP-01")
    );

    // 4) 滚轮分栏滚动互不干扰
    let (grp_x, grp_y) = hit_map
        .center_of(&MouseTarget::ProxyGroupRow(0))
        .expect("ProxyGroupRow(0) registered");
    let scroll_act = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_scroll(grp_x, grp_y, true),
        t0 + Duration::from_millis(1500),
    );
    assert_eq!(
        scroll_act,
        Action::Scroll {
            region: ScrollRegion::ProxyGroups,
            delta: 3
        }
    );

    // 5) 弹窗遮罩拦截底层点击（打开 Help 后点 Tab 坐标应关闭弹窗而非切 Tab）
    state.reduce(map_key_event(&state, key(KeyCode::Char('?'))));
    assert!(matches!(state.modal, Some(ModalState::Help { .. })));
    render_test_frame(&mut terminal, &mut state, &mut hit_map);
    let click_behind = map_mouse_event(
        &hit_map,
        &mut dbl,
        mouse_click(tab4_x, tab4_y),
        t0 + Duration::from_millis(2000),
    );
    assert_eq!(click_behind, Action::DismissOverlay);
    state.reduce(click_behind);
    assert!(state.modal.is_none());
    assert_eq!(state.active_tab, Tab::Proxies);

    // 6) 无弹窗时 q 退出
    let quit_action = map_key_event(&state, key(KeyCode::Char('q')));
    assert_eq!(quit_action, Action::Quit);
    state.reduce(quit_action);
    assert!(state.should_quit);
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

    // 测速进行中立即响应 UI 输入（排序、搜索、焦点切换），耗时远低于单次测速
    state.reduce(Action::FocusRight);
    assert_eq!(state.proxies.focus, ProxyPaneFocus::Nodes);
    state.reduce(Action::CycleProxySort);
    assert_eq!(state.proxies.sort, ProxySortOrder::DelayAsc);
    state.reduce(Action::MoveDown);
    assert_eq!(state.proxies.selected_node, 1);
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
async fn profiles_import_validate_warnings_activate_and_command_palette() {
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
        assert!(text.contains("Read-Only"));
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
    for ch in "https://example.com/sub.yaml".chars() {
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

    // 3) 命令面板模糊搜索执行 `mode global` 与 `cache flush-dns`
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
    for ch in "flush-dns".chars() {
        state.reduce(map_key_event(&state, key(KeyCode::Char(ch))));
    }
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Enter)));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 60).await;
    assert!(backend.recorded_calls().contains(&MockCall::FlushDnsCache));
}

#[tokio::test]
async fn settings_general_rules_providers_and_cache_geo_actions() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    state.reduce(Action::SwitchTab(Tab::Settings));
    assert_eq!(state.settings.section, SettingsSection::General);

    // 切换 allow-lan (index 2)
    state.settings.general_selected = 2;
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char(' '))));
    executor.dispatch_all(effects);
    drain_events(&mut state, &executor, &mut rx, 40).await;
    assert!(backend.snapshot().general.allow_lan);

    // 编辑 mixed-port (index 5)
    state.settings.general_selected = 5;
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
async fn proxies_filter_unfix_and_logs_controls_and_all_views_render() {
    let backend = Arc::new(MockBackend::with_sample_data());
    let config = TuiConfig::default();
    let mut state = AppState::new(&config, false, backend.capabilities());
    let (tx, mut rx) = mpsc::channel(128);
    let executor = EffectExecutor::new(backend.clone(), None, config, tx);
    executor.dispatch(Effect::LoadInitialData);
    drain_events(&mut state, &executor, &mut rx, 60).await;

    // Proxies: 选 AUTO (Fallback) 分组 -> 固定 JP-01 -> 按 u 取消固定
    state.reduce(Action::SwitchTab(Tab::Proxies));
    state.reduce(Action::SelectProxyGroup { index: 1 });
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

    // Logs: 切入 -> f 切换级别仍保持活跃订阅 1 -> c 清空
    let effects = state.reduce(Action::SwitchTab(Tab::Logs));
    executor.dispatch_all(effects);
    assert!(wait_until(200, || backend.active_logs_subscriptions() == 1).await);
    let effects = state.reduce(map_key_event(&state, key(KeyCode::Char('f'))));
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

    // 全页面渲染（含极小窗口）无 panic
    let mut normal = Terminal::new(TestBackend::new(120, 36)).expect("normal TestBackend");
    let mut tiny = Terminal::new(TestBackend::new(12, 5)).expect("tiny TestBackend");
    let mut hit_map = HitMap::new();
    for tab in Tab::ALL {
        state.active_tab = tab;
        render_test_frame(&mut normal, &mut state, &mut hit_map);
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

    // 通过子进程显式断开 stdin 并重定向 stdout/stderr 为管道，
    // 保证即便开发者在带 /dev/tty 的交互式终端执行 cargo test，也能稳定验证非 TTY 守卫逻辑。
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
