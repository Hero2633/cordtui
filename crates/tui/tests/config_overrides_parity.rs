//! FC-9 端到端集成测试：`Tools -> General`、`Network` 增强、`TUN`、`DNS`（4 组 31 项）、
//! `Sniffer`、`NTP` 覆写子页、单键重置、端口冲突拦截、密码脱敏与 YAML 快速编辑。

use std::sync::Arc;

use cordtui_domain::{
    BackendCapabilities, ConfigOverrideSaveResult, ConfigOverrides, MockBackend, MockCall,
    UiLanguage,
};
use cordtui_tui::action::{Action, BackendEvent, DnsTab, ModalState, Tab, ToolsSubpage};
use cordtui_tui::hit_map::{HitMap, MouseTarget};
use cordtui_tui::state::{AppState, NETWORK_RUNTIME_SETTING_COUNT, NETWORK_SETTING_COUNT};
use cordtui_tui::views::config_overrides;
use cordtui_tui::{TuiConfig, render};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn render_to_string(state: &mut AppState, width: u16, height: u16) -> (String, HitMap) {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("create test terminal");
    let mut hit_map = HitMap::new();
    terminal
        .draw(|frame| {
            render(frame, state, &mut hit_map);
        })
        .expect("draw frame");
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        for x in 0..width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    (out, hit_map)
}

#[test]
fn all_override_subpages_render_and_register_hitmaps() {
    let mut state = AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    );
    state.language = UiLanguage::ZhCn;
    state.active_tab = Tab::Tools;

    // 1. 验证 Tools 菜单新增 4 个覆写入口（索引 14..=17）且不破坏既有 0..=13 索引
    state.tools.subpage = ToolsSubpage::Menu;
    let (_menu_txt, _menu_hit) = render_to_string(&mut state, 120, 40);
    let _ = state.reduce(Action::SelectToolsMenuRow {
        index: 14,
        activate: true,
    });
    assert_eq!(state.tools.subpage, ToolsSubpage::General);

    // 2. General / TUN / Sniffer / NTP 全部无 panic 渲染并注册操作按钮与列表行
    for sub in [
        ToolsSubpage::General,
        ToolsSubpage::Tun,
        ToolsSubpage::Sniffer,
        ToolsSubpage::Ntp,
    ] {
        let effects = state.reduce(Action::OpenToolsSubpage(sub));
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, cordtui_tui::action::Effect::LoadConfigOverrides)),
            "entering {sub:?} must trigger LoadConfigOverrides"
        );
        let (_txt, hit) = render_to_string(&mut state, 120, 32);
        assert!(
            hit.entries()
                .iter()
                .any(|(_, t)| matches!(t, MouseTarget::ToolsOverrideSaveButton))
        );
        assert!(
            hit.entries()
                .iter()
                .any(|(_, t)| matches!(t, MouseTarget::ToolsOverrideResetButton))
        );
        assert!(
            hit.entries()
                .iter()
                .any(|(_, t)| matches!(t, MouseTarget::ToolsOverrideYamlButton))
        );
        assert!(
            hit.entries()
                .iter()
                .any(|(_, t)| matches!(t, MouseTarget::ToolsOverrideRow(0)))
        );
    }

    // 3. DNS 5 段页签切换覆盖全部 31 项覆写（12 + 5 + 9 + 5 = 31）
    assert_eq!(
        config_overrides::DNS_CORE_FIELDS.len()
            + config_overrides::DNS_FAKEIP_FIELDS.len()
            + config_overrides::DNS_NAMESERVER_FIELDS.len()
            + config_overrides::DNS_FALLBACK_FILTER_FIELDS.len(),
        31
    );
    assert_eq!(config_overrides::TUN_FIELDS.len(), 19); // 5 基础 + 14 关键覆写
    assert_eq!(config_overrides::SNIFFER_FIELDS.len(), 11);
    assert_eq!(config_overrides::NTP_FIELDS.len(), 6);
    assert_eq!(
        NETWORK_SETTING_COUNT,
        NETWORK_RUNTIME_SETTING_COUNT + config_overrides::NETWORK_OVERRIDE_FIELDS.len()
    );

    let _ = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Dns));
    for tab in DnsTab::ALL {
        let _ = state.reduce(Action::SwitchDnsTab(tab));
        let (_txt, hit) = render_to_string(&mut state, 120, 32);
        assert!(
            hit.entries()
                .iter()
                .any(|(_, t)| *t == MouseTarget::ToolsDnsTab(tab)),
            "DNS tab {tab:?} pill must be registered in HitMap"
        );
        if tab != DnsTab::Live {
            assert!(
                hit.entries()
                    .iter()
                    .any(|(_, t)| matches!(t, MouseTarget::ToolsOverrideRow(0)))
            );
        }
    }

    // 4. Network 子页包含下方 6 项网络覆写与顶部工具条
    let _ = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Network));
    let (_net_txt, net_hit) = render_to_string(&mut state, 120, 30);
    assert!(
        net_hit
            .entries()
            .iter()
            .any(|(_, t)| matches!(t, MouseTarget::ToolsOverrideSaveButton))
    );
    assert!(
        net_hit
            .entries()
            .iter()
            .any(|(_, t)| *t == MouseTarget::ToolsNetworkRow(NETWORK_RUNTIME_SETTING_COUNT))
    );
}

#[test]
fn auth_password_is_masked_port_conflicts_block_save_and_single_key_resets() {
    let mut state = AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    );
    state.active_tab = Tab::Tools;
    let _ = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::General));

    let mut initial = ConfigOverrides::default();
    initial.general.mixed_port = Some(7890);
    initial.general.socks_port = Some(7890);
    initial.general.authentication = Some(vec!["admin:TopSecretPass99".into()]);
    let _ = state.apply_backend_event(BackendEvent::ConfigOverridesLoaded(Ok(Box::new(initial))));

    // 渲染 General 子页：必须看到端口冲突横幅，且绝不能在屏幕上露出明文密码
    let (rendered, _hit) = render_to_string(&mut state, 120, 36);
    assert!(rendered.contains("7890"));
    assert!(
        !rendered.contains("TopSecretPass99"),
        "inbound auth password must never appear in cleartext on screen"
    );
    assert!(rendered.contains("admin:****"));

    // 存在端口冲突时保存必须被本地拦截，不下发 SaveConfigOverrides 副作用
    let save_effects = state.reduce(Action::SaveConfigOverrides);
    assert!(save_effects.is_empty());

    // 将 socks-port（索引 2）重置为跟随订阅原值，再保存应成功下发副作用
    state.tools.config_overrides_selected = 2;
    let _ = state.reduce(Action::ResetSelectedOverride);
    assert_eq!(state.tools.config_overrides.general.socks_port, None);
    assert!(state.tools.config_overrides_dirty);

    let save_effects = state.reduce(Action::SaveConfigOverrides);
    assert!(
        save_effects
            .iter()
            .any(|e| matches!(e, cordtui_tui::action::Effect::SaveConfigOverrides(_)))
    );

    // 模拟热重载失败告警：应保留已持久化数据并展示警告文案
    let saved_resp = ConfigOverrideSaveResult {
        overrides: state.tools.config_overrides.clone(),
        reload_applied: false,
        reload_warning: Some("live reload failed: timeout".into()),
    };
    let _ = state.apply_backend_event(BackendEvent::ConfigOverridesSaved(Ok(Box::new(saved_resp))));
    assert!(!state.tools.config_overrides_dirty);
    assert!(!state.tools.config_overrides_saving);
    let status = state.status.as_ref().expect("status set");
    assert!(status.text.contains("timeout"));
}

#[test]
fn yaml_quick_editor_modal_edits_and_submits_raw_yaml() {
    let mut state = AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    );
    state.active_tab = Tab::Tools;
    let _ = state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Ntp));
    state.tools.config_overrides.raw_yaml = "ntp:\n  enable: true\n".into();

    let _ = state.reduce(Action::OpenOverridesYamlModal);
    assert!(matches!(
        state.modal,
        Some(ModalState::EditOverridesYaml { .. })
    ));

    let (rendered, hit) = render_to_string(&mut state, 100, 28);
    assert!(rendered.contains("overrides.yaml"));
    assert!(
        hit.entries()
            .iter()
            .any(|(_, t)| *t == MouseTarget::ModalConfirm)
    );
    assert!(
        hit.entries()
            .iter()
            .any(|(_, t)| *t == MouseTarget::ModalCancel)
    );

    let _ = state.reduce(Action::InputChar('#'));
    let effects = state.reduce(Action::ModalConfirm);
    assert!(effects.iter().any(|e| matches!(
        e,
        cordtui_tui::action::Effect::SaveRawOverridesYaml { raw_yaml, expected }
            if raw_yaml.ends_with('#') && expected == "ntp:\n  enable: true\n"
    )));
}

#[tokio::test]
async fn mock_backend_records_config_override_calls() {
    let backend = Arc::new(MockBackend::with_daemon_sample_data());
    let mut cfg = cordtui_domain::CoreBackend::config_overrides(backend.as_ref())
        .await
        .expect("load overrides");
    cfg.ntp.enable = Some(true);
    let res = cordtui_domain::CoreBackend::save_config_overrides(backend.as_ref(), cfg)
        .await
        .expect("save overrides");
    assert!(res.reload_applied);
    assert!(
        backend
            .recorded_calls()
            .iter()
            .any(|c| matches!(c, MockCall::SaveConfigOverrides(_)))
    );
}
