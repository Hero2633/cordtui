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

#[test]
fn yaml_mouse_and_key_positions_keep_the_draft_until_confirmed() {
    use cordtui_tui::{DoubleClickTracker, map_key_event, map_mouse_event};
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        let mut app = AppState::new(
            &TuiConfig::default(),
            true,
            BackendCapabilities::daemon_native(),
        );
        app.language = lang;
        app.reduce(Action::OpenToolsSubpage(ToolsSubpage::General));
        app.tools.config_overrides.raw_yaml = format!("{}# 测试甲\n# last", "# line\n".repeat(48));
        app.reduce(Action::OpenOverridesYamlModal);
        let key = |app: &mut AppState, code| {
            let action = map_key_event(app, KeyEvent::new(code, KeyModifiers::NONE));
            app.reduce(action);
        };
        for (w, h) in [
            (120, 36),
            (60, 20),
            (80, 24),
            (100, 30),
            (140, 42),
            (160, 45),
            (200, 55),
        ] {
            let (view, hits) = render_to_string(&mut app, w, h);
            assert!(view.contains("# last"));
            let (x, y) = hits
                .entries()
                .iter()
                .find_map(|(r, t)| match t {
                    MouseTarget::YamlLine { line: 48, x, .. } => Some((*x + 4, r.y)),
                    _ => None,
                })
                .unwrap();
            let action = map_mouse_event(
                &hits,
                &mut DoubleClickTracker::new(),
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: x,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
                std::time::Instant::now(),
            );
            app.reduce(action);
            key(&mut app, KeyCode::Char('中'));
            let Some(ModalState::EditOverridesYaml { editor }) = &app.modal else {
                panic!()
            };
            assert!(editor.text().contains("测中试"));
            key(&mut app, KeyCode::Backspace);
            key(&mut app, KeyCode::Down);
        }
        key(&mut app, KeyCode::End);
        app.reduce(Action::Paste(" 测试".repeat(80)));
        let (view, _) = render_to_string(&mut app, 60, 20);
        assert!(view.contains("‹ 50"), "{view}");
        let before = app.modal.clone();
        app.reduce(Action::DismissOverlay);
        assert!(matches!(
            app.modal,
            Some(ModalState::Confirm {
                focus_confirm: false,
                ..
            })
        ));
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.modal, before);
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('y'));
        assert!(app.modal.is_none());
        assert!(!app.tools.config_overrides.raw_yaml.contains(" 测试 测试"));
    }
}

#[test]
fn late_documents_and_failed_writes_cannot_replace_an_editor_or_its_base() {
    use cordtui_tui::Effect;
    use cordtui_tui::editor::Document;
    let mut app = AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    );
    app.active_tab = Tab::Profiles;
    app.modal = Some(ModalState::LoadingProfile { serial: 4 });
    let response = |serial| BackendEvent::ProfileDocument {
        serial,
        result: Ok(Document::Extension {
            id: "local".into(),
            content: String::new(),
        }),
    };
    app.apply_backend_event(response(3));
    assert!(matches!(
        app.modal,
        Some(ModalState::LoadingProfile { serial: 4 })
    ));
    app.apply_backend_event(response(4));
    app.reduce(Action::InputClear);
    app.reduce(Action::Paste("append-rules: []".into()));
    let expected = vec![Effect::SaveProfileExtension {
        id: "local".into(),
        expected: String::new(),
        content: "append-rules: []".into(),
    }];
    assert_eq!(app.reduce(Action::ModalConfirm), expected);
    let before = app.modal.clone();
    app.reduce(Action::InputClear);
    app.reduce(Action::ModalCancel);
    app.apply_backend_event(response(4));
    assert!(app.reduce(Action::ModalConfirm).is_empty());
    assert_eq!(app.modal, before);
    app.apply_backend_event(BackendEvent::ProfileExtensionSaved(Err(
        cordtui_domain::BackendError::Rejected {
            status: Some(409),
            code: Some("stale_extension".into()),
            message: "conflict".into(),
        },
    )));
    let (text, hits) = render_to_string(&mut app, 60, 20);
    assert!(text.contains("append-rules: []"));
    assert!(
        text.replace(' ', "").contains("未保存") || text.contains("Changed elsewhere"),
        "{text}"
    );
    assert!(hits.center_of(&MouseTarget::ModalConfirm).is_some());
    assert_eq!(app.reduce(Action::ModalConfirm), expected);
    app.apply_backend_event(BackendEvent::ProfileExtensionSaved(Ok(())));
    assert!(app.modal.is_none());
    app.tools.config_overrides_dirty = true;
    app.reduce(Action::OpenOverridesYamlModal);
    assert!(app.modal.is_none());
    assert!(app.tools.config_overrides_dirty);
}

#[test]
fn dialog_fields_and_preview_endpoints_stay_visible_on_resize() {
    use cordtui_domain::ProfilePreview;
    use cordtui_tui::action::{ImportField, OverrideField};
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        let mut state = AppState::new(
            &TuiConfig::default(),
            true,
            BackendCapabilities::daemon_native(),
        );
        state.language = lang;
        for (w, h) in [
            (60, 20),
            (80, 24),
            (100, 30),
            (120, 36),
            (140, 42),
            (160, 45),
            (200, 55),
        ] {
            state.modal = Some(ModalState::EditConfigOverride {
                field: OverrideField::GenGlobalUa,
                value: "文abc".repeat(100) + "Tail",
                error: Some("Try again".into()),
            });
            let (frame, hits) = render_to_string(&mut state, w, h);
            assert!(frame.contains("Tail_") && frame.contains("Try again"));
            let cancel = hits.center_of(&MouseTarget::ModalCancel).unwrap();
            let confirm = hits.center_of(&MouseTarget::ModalConfirm).unwrap();
            assert!(cancel.0 < confirm.0 && cancel.1 == confirm.1);

            state.modal = Some(ModalState::ImportProfile {
                name: "example".into(),
                source: "https://example.com/private/demo".into(),
                focus: ImportField::Name,
                prefer_local_file: false,
                error: None,
            });
            let (frame, _) = render_to_string(&mut state, w, h);
            assert!(!frame.contains("private/demo"));
            state.reduce(Action::ModalSwitchField);
            let (frame, _) = render_to_string(&mut state, w, h);
            assert!(frame.contains("private/demo_"));

            state.modal = Some(ModalState::ProfilePreview {
                preview: ProfilePreview {
                    id: "a".into(),
                    name: "example".into(),
                    merged_yaml: (0..300).map(|i| format!("# row-{i}\n")).collect(),
                    line_count: 300,
                    byte_len: 4000,
                    truncated: false,
                },
                scroll: 0,
            });
            state.reduce(Action::JumpBottom);
            let (frame, hits) = render_to_string(&mut state, w, h);
            assert!(frame.contains("# row-299"));
            assert!(hits.center_of(&MouseTarget::ModalCancel).is_some());
            state.reduce(Action::MoveUp);
            let (frame, _) = render_to_string(&mut state, w, h);
            assert!(frame.contains("# row-298") && !frame.contains("# row-299"));
            state.reduce(Action::ModalCancel);
            state.general.mixed_port = 7890;
            state.reduce(Action::CopyEnv);
            let (frame, hits) = render_to_string(&mut state, w, h);
            assert!(frame.contains("export all_proxy="));
            let (_, close) = hits.center_of(&MouseTarget::ModalCancel).unwrap();
            assert!(close <= (h / 2) + 3);
        }
    }
}

#[test]
fn late_success_and_unrelated_queue_errors_leave_drafts_alone() {
    let mut state = AppState::new(
        &TuiConfig::default(),
        true,
        BackendCapabilities::daemon_native(),
    );
    state.tools.config_overrides_saving = true;
    state.apply_backend_event(BackendEvent::ControlQueueFull);
    assert!(state.tools.config_overrides_saving);
    state.apply_backend_event(BackendEvent::OverridesQueueFull);
    assert!(!state.tools.config_overrides_saving);
    state.reduce(Action::OpenCommandPalette);
    state.apply_backend_event(BackendEvent::ProfileExported(Ok(
        cordtui_domain::ProfileExportResult {
            id: "old".into(),
            name: "old".into(),
            path: "old.yaml".into(),
            byte_len: 0,
            sha256: String::new(),
        },
    )));
    assert!(matches!(
        state.modal,
        Some(ModalState::CommandPalette { .. })
    ));
}
