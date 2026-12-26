//! FC-3 `Tailscale` 配置、登出、登录链接、在线/离线分组与 Peer 详情/Ping 集成测试。

use std::sync::Arc;
use std::time::{Duration, Instant};

use cordtui_domain::{
    AuthKeyUpdate, BackendCapabilities, MockBackend, MockCall, TailnetConfig, TailnetLoginState,
    TailnetPeer, TailnetPingPath, TailnetPingResult, TailnetState, TailnetStatus, UiLanguage,
};
use cordtui_tui::TuiConfig;
use cordtui_tui::action::{
    Action, BackendEvent, ModalState, Tab, TailnetSettingField, TailnetTab, ToolsSubpage,
};
use cordtui_tui::effects::EffectExecutor;
use cordtui_tui::hit_map::{DoubleClickTracker, HitMap, MouseTarget};
use cordtui_tui::input::map_mouse_event;
use cordtui_tui::state::AppState;
use cordtui_tui::theme::FORBIDDEN_UI_CHARS;
use cordtui_tui::views;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::sync::mpsc;

fn make_terminal(width: u16, height: u16) -> Terminal<TestBackend> {
    Terminal::new(TestBackend::new(width, height)).expect("create TestBackend terminal")
}

fn render_frame(
    terminal: &mut Terminal<TestBackend>,
    state: &mut AppState,
    hit_map: &mut HitMap,
) -> String {
    terminal
        .draw(|frame| views::render(frame, state, hit_map))
        .expect("render frame");
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut x = 0;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            out.push_str(sym);
            let w = sym.chars().fold(0u16, |acc, c| {
                acc.saturating_add(if c.is_ascii() {
                    1
                } else {
                    cordtui_tui::theme::display_width(&c.to_string()) as u16
                })
            });
            x = x.saturating_add(w.max(1));
        }
        out.push('\n');
    }
    out
}

fn assert_no_forbidden_chars(terminal: &Terminal<TestBackend>, ctx: &str) {
    let buf = terminal.backend().buffer();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            for ch in buf[(x, y)].symbol().chars() {
                assert!(
                    !FORBIDDEN_UI_CHARS.contains(&ch),
                    "[{ctx}] forbidden char U+{:04X} ({ch}) at ({x},{y})",
                    ch as u32
                );
            }
        }
    }
}

fn click(col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

async fn drain(
    state: &mut AppState,
    executor: &EffectExecutor,
    rx: &mut mpsc::Receiver<BackendEvent>,
) {
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        while let Ok(ev) = rx.try_recv() {
            let fx = state.apply_backend_event(ev);
            executor.dispatch_all(fx);
        }
    }
}

#[tokio::test]
async fn tailnet_groups_peers_shows_detail_and_runs_ping_with_relay() {
    let backend = MockBackend::with_daemon_sample_data();
    let mut snap = backend.snapshot();
    snap.tailnet = Some(TailnetStatus {
        network: "tailscale".into(),
        state: TailnetState::Running,
        login_state: TailnetLoginState::Idle,
        login_url: None,
        login_error: None,
        error: None,
        name: Some("srv-main".into()),
        own_ips: vec!["100.64.0.1".into()],
        exit_node: None,
        peers: vec![
            TailnetPeer {
                id: "p-off".into(),
                name: "archive-box".into(),
                dns_name: "archive.example.ts.net.".into(),
                ips: vec!["100.64.0.50".into()],
                os: "debian".into(),
                online: false,
                last_seen: 1_700_000_000_000,
                ..TailnetPeer::default()
            },
            TailnetPeer {
                id: "p-on".into(),
                name: "alpha-gw".into(),
                dns_name: "alpha-gw.example.ts.net.".into(),
                ips: vec!["100.64.0.10".into()],
                os: "linux".into(),
                online: true,
                exit_node_option: true,
                key_expiry: 1_800_000_000_000,
                routes: vec!["10.10.0.0/16".into()],
                rx_bytes: 2048,
                tx_bytes: 1024,
                ..TailnetPeer::default()
            },
        ],
    });
    snap.tailnet_ping_result = Some(TailnetPingResult {
        addr: "100.64.0.10".into(),
        latency_us: 38_400,
        path: TailnetPingPath::Relay,
        via: "hkg".into(),
    });
    let backend = Arc::new(
        MockBackend::from_snapshot(snap).with_capabilities(BackendCapabilities::daemon_native()),
    );

    let cfg = TuiConfig {
        language: UiLanguage::ZhCn,
        probe_exit_ip: false,
        ..TuiConfig::default()
    };
    let (tx, mut rx) = mpsc::channel(64);
    let executor = EffectExecutor::new(backend.clone(), None, cfg.clone(), tx);
    let mut state = AppState::new(&cfg, false, BackendCapabilities::daemon_native());
    let mut terminal = make_terminal(120, 34);
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    executor.dispatch_all(state.reduce(Action::SwitchTab(Tab::Tools)));
    executor.dispatch_all(state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Tailscale)));
    drain(&mut state, &executor, &mut rx).await;

    let screen = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        screen.contains("在线设备 (1)"),
        "missing online group:\n{screen}"
    );
    assert!(
        screen.contains("离线设备 (1)"),
        "missing offline group:\n{screen}"
    );
    assert!(screen.find("alpha-gw").unwrap() < screen.find("archive-box").unwrap());
    assert_no_forbidden_chars(&terminal, "TailnetPeersGroupedZh");

    // 点击在线节点打开详情弹窗
    let (px, py) = hit_map
        .center_of(&MouseTarget::ToolsTailnetPeerRow(0))
        .expect("online peer row registered");
    executor.dispatch_all(state.reduce(map_mouse_event(&hit_map, &mut dbl, click(px, py), t0)));
    let detail = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(detail.contains("10.10.0.0/16"), "routes missing:\n{detail}");
    assert!(detail.contains("linux"), "os missing:\n{detail}");
    assert_no_forbidden_chars(&terminal, "TailnetPeerDetailZh");

    // 点击 Ping 按钮
    let (ping_x, ping_y) = hit_map
        .center_of(&MouseTarget::ToolsTailnetPeerPingButton("p-on".into()))
        .expect("ping button registered");
    executor.dispatch_all(state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        click(ping_x, ping_y),
        t0 + Duration::from_millis(200),
    )));
    drain(&mut state, &executor, &mut rx).await;

    let detail_after = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        detail_after.contains("Relay:hkg 38 ms"),
        "relay ping result missing:\n{detail_after}"
    );
    assert!(
        backend
            .recorded_calls()
            .iter()
            .any(|c| matches!(c, MockCall::TailnetPing(addr, 5000) if addr == "100.64.0.10"))
    );

    // 切换英文再次检查零违禁字符
    state.language = UiLanguage::EnUs;
    let _ = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert_no_forbidden_chars(&terminal, "TailnetPeerDetailEn");
}

#[tokio::test]
async fn tailnet_settings_masks_auth_key_validates_inputs_and_handles_logout_and_login_url() {
    let secret = "tskey-auth-very-private-token";
    let backend = MockBackend::with_daemon_sample_data();
    let mut snap = backend.snapshot();
    snap.tailnet_config = TailnetConfig {
        enable: true,
        hostname: "edge-1".into(),
        configured: true,
        ..TailnetConfig::default()
    };
    let backend = Arc::new(
        MockBackend::from_snapshot(snap).with_capabilities(BackendCapabilities::daemon_native()),
    );

    let cfg = TuiConfig {
        language: UiLanguage::ZhCn,
        probe_exit_ip: false,
        ..TuiConfig::default()
    };
    let (tx, mut rx) = mpsc::channel(64);
    let executor = EffectExecutor::new(backend.clone(), None, cfg.clone(), tx);
    let mut state = AppState::new(&cfg, false, BackendCapabilities::daemon_native());
    let mut terminal = make_terminal(120, 34);
    let mut hit_map = HitMap::new();
    let mut dbl = DoubleClickTracker::new();
    let t0 = Instant::now();

    executor.dispatch_all(state.reduce(Action::SwitchTab(Tab::Tools)));
    executor.dispatch_all(state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Tailscale)));
    drain(&mut state, &executor, &mut rx).await;

    // 切换至 Settings 页签
    executor.dispatch_all(state.reduce(Action::SwitchTailnetTab(TailnetTab::Settings)));
    let settings_screen = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        settings_screen.contains("edge-1"),
        "hostname missing:\n{settings_screen}"
    );
    assert!(
        settings_screen.contains("inbound.tcp"),
        "inbound tcp missing:\n{settings_screen}"
    );
    assert_no_forbidden_chars(&terminal, "TailnetSettingsZh");

    // 1) 编辑 AuthKey：渲染全程掩码，绝不泄露明文
    let (ak_x, ak_y) = hit_map
        .center_of(&MouseTarget::ToolsTailnetSettingRow(6))
        .expect("authKey setting row registered");
    executor.dispatch_all(state.reduce(map_mouse_event(&hit_map, &mut dbl, click(ak_x, ak_y), t0)));
    for ch in secret.chars() {
        let _ = state.reduce(Action::InputChar(ch));
    }
    let modal_screen = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        !modal_screen.contains(secret),
        "authKey MUST NEVER appear in plaintext in rendered buffer"
    );
    assert!(modal_screen.contains("********"));
    assert_no_forbidden_chars(&terminal, "TailnetAuthKeyModalZh");

    executor.dispatch_all(state.reduce(Action::ModalConfirm));
    drain(&mut state, &executor, &mut rx).await;
    assert!(state.tailnet_config.has_auth_key);
    assert!(backend.recorded_calls().iter().any(|c| matches!(
        c,
        MockCall::UpdateTailnetConfig(u) if matches!(&u.auth_key, AuthKeyUpdate::Set(k) if k == secret)
    )));

    // 确认保存后的界面与状态栏不包含明文密钥
    let after_save = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(!after_save.contains(secret));
    assert!(
        hit_map
            .center_of(&MouseTarget::ToolsTailnetAuthKeyClearButton)
            .is_some()
    );

    // 2) 非法 control-url 与保留 TCP 端口 1 被前端校验拦截
    state.modal = Some(ModalState::TailnetEditField {
        field: TailnetSettingField::ControlUrl,
        value: "no-scheme.example.com".into(),
        error: None,
    });
    let _ = state.reduce(Action::ModalConfirm);
    assert!(matches!(
        &state.modal,
        Some(ModalState::TailnetEditField { error: Some(_), .. })
    ));

    state.modal = Some(ModalState::TailnetEditField {
        field: TailnetSettingField::InboundTcp,
        value: "1, 22".into(),
        error: None,
    });
    let _ = state.reduce(Action::ModalConfirm);
    assert!(matches!(
        &state.modal,
        Some(ModalState::TailnetEditField { error: Some(_), .. })
    ));
    let _ = state.reduce(Action::ModalCancel);

    // 3) 登出二次确认 -> 触发 mesh.logout -> 展示登录链接重试入口
    let (out_x, out_y) = hit_map
        .center_of(&MouseTarget::ToolsTailnetLogoutButton)
        .expect("logout button visible when running");
    executor.dispatch_all(state.reduce(map_mouse_event(
        &hit_map,
        &mut dbl,
        click(out_x, out_y),
        t0 + Duration::from_millis(400),
    )));
    let confirm_screen = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        confirm_screen.contains("auth-key"),
        "logout confirm should warn about non-ephemeral auth-key:\n{confirm_screen}"
    );
    executor.dispatch_all(state.reduce(Action::ModalConfirm));
    drain(&mut state, &executor, &mut rx).await;
    assert!(
        backend
            .recorded_calls()
            .iter()
            .any(|c| matches!(c, MockCall::TailnetLogout))
    );

    // 请求登录链接并打开完整链接弹窗
    executor.dispatch_all(state.reduce(Action::RequestTailnetLogin));
    drain(&mut state, &executor, &mut rx).await;
    assert!(
        backend
            .recorded_calls()
            .iter()
            .any(|c| matches!(c, MockCall::TailnetLogin))
    );

    executor.dispatch_all(state.reduce(Action::OpenTailnetLoginUrlModal));
    let url_modal = render_frame(&mut terminal, &mut state, &mut hit_map);
    assert!(
        url_modal.contains("https://login.example.com/auth/mock"),
        "login url modal must show copyable full URL:\n{url_modal}"
    );
    assert_no_forbidden_chars(&terminal, "TailnetLoginUrlModalZh");
    let _ = state.reduce(Action::ModalCancel);

    // 4) 切离页面后 mesh.watch 订阅立即取消
    executor.dispatch_all(state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Menu)));
    drain(&mut state, &executor, &mut rx).await;
    assert_eq!(backend.active_tailnet_subscriptions(), 0);
}
