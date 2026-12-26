use cordtui_domain::*;
use serde_json::json;

#[test]
fn mode_and_filter_cycles() {
    let rule = TunnelMode::default();
    assert_eq!(rule, TunnelMode::Rule);
    assert_eq!(rule.next(), TunnelMode::Global);
    assert_eq!(rule.next().next(), TunnelMode::Direct);
    assert_eq!(rule.next().next().next(), rule);
    assert_eq!("RuLe".parse::<TunnelMode>(), Ok(rule));
    assert_eq!(rule.to_string(), "rule");
    assert!("auto".parse::<TunnelMode>().is_err());

    let debug = LogLevel::Debug;
    let info = LogLevel::default();
    assert_eq!(debug.next_filter(), info);
    assert_eq!(info.next_filter(), LogLevel::Warning);
    assert_eq!(LogLevel::Warning.next_filter(), LogLevel::Error);
    assert_eq!(LogLevel::Error.next_filter(), debug);
    assert_eq!("WaRn".parse::<LogLevel>(), Ok(LogLevel::Warning));
    assert_eq!("warning".parse::<LogLevel>(), Ok(LogLevel::Warning));
    assert_eq!(LogLevel::Warning.to_string(), "warning");
    assert!("verbose".parse::<LogLevel>().is_err());
    assert!(!LogLevel::Silent.matches_min_level(debug));
    assert!(!LogLevel::Error.matches_min_level(LogLevel::Silent));
}

#[test]
fn patch_preserves_omitted_fields() -> serde_json::Result<()> {
    let mut config = GeneralConfig::default();
    let empty: GeneralPatch = serde_json::from_value(json!({"tun": {}}))?;
    assert!(empty.is_empty());
    let patch: GeneralPatch = serde_json::from_value(json!({
        "mode": "direct", "mixed_port": 7890, "allow_lan": true,
        "log_level": "debug", "find_process_mode": "always",
        "ipv6": true, "tcp_concurrent": true, "bind_address": "*",
        "lan_allowed_ips": ["192.0.2.0/24"], "lan_disallowed_ips": ["192.0.2.1/32"],
        "tun": {"enable": true, "device": "mock", "auto_route": true}
    }))?;
    assert!(!patch.is_empty());
    config.apply_patch(&patch);
    config.apply_patch(&GeneralPatch {
        tun: Some(TunPatch {
            enable: Some(false),
            ..TunPatch::default()
        }),
        lan_allowed_ips: Some(Vec::new()),
        ..GeneralPatch::default()
    });
    assert!(!config.tun.enable);
    assert_eq!(config.tun.device.as_deref(), Some("mock"));
    assert_eq!(config.tun.auto_route, Some(true));
    assert!(config.lan_allowed_ips.is_empty());
    assert_eq!(config.lan_disallowed_ips, ["192.0.2.1/32"]);
    assert_eq!(config.bind_address.as_deref(), Some("*"));
    assert_eq!(config.mode, TunnelMode::Direct);
    assert_eq!(config.log_level, LogLevel::Debug);
    assert!(config.ipv6 && config.allow_lan && config.tcp_concurrent);
    assert_eq!(config.find_process_mode, "always");
    assert_eq!(config.mixed_port, 7890);
    let encoded = serde_json::to_value(&config)?;
    assert_eq!(encoded["mode"], "direct");
    assert_eq!(serde_json::from_value::<GeneralConfig>(encoded)?, config);
    Ok(())
}

#[test]
fn legacy_entries_and_quota() -> serde_json::Result<()> {
    let entry: LogEntry = serde_json::from_value(json!({"level":"warn","message":"Example"}))?;
    assert_eq!(entry.timestamp_rfc3339, None);
    assert!(entry.matches(LogLevel::Info, "EXAM"));
    assert!(!entry.matches(LogLevel::Error, ""));
    assert!(!entry.matches(LogLevel::Debug, "absent"));
    assert_eq!(serde_json::to_value(&entry)?["level"], "warning");
    let profile: ProfileEntry = serde_json::from_value(json!({
        "name": "local", "id": "1", "active": false
    }))?;
    assert_eq!(profile.subscription_info, None);
    let provider: ProviderItem = serde_json::from_value(json!({
        "name": "sample", "vehicle_type": "HTTP", "count": 2
    }))?;
    assert_eq!(provider.subscription_info, None);
    assert_eq!(provider.behavior, None);
    let mut quota = SubscriptionUserInfo {
        upload_bytes: 3,
        download_bytes: 4,
        total_bytes: 10,
        expire_unix: None,
    };
    assert_eq!(quota.used_bytes(), 7);
    assert_eq!(quota.remaining_bytes(), 3);
    quota.download_bytes = u64::MAX;
    assert_eq!(quota.used_bytes(), u64::MAX);
    assert_eq!(quota.remaining_bytes(), 0);
    Ok(())
}

#[test]
fn member_views_preserve_order_and_sort_unavailable_last() {
    let mut catalog = MockBackend::with_sample_data().snapshot().proxies;
    let default = ProxySortOrder::default();
    assert_eq!(default.next(), ProxySortOrder::DelayAsc);
    assert_eq!(default.next().next(), ProxySortOrder::NameAsc);
    assert_eq!(default.next().next().next(), default);
    let rows = catalog.members_for_group("PROXY", "", default);
    assert!(rows[0].selected);
    assert!(rows[3].is_group);
    assert_eq!(rows[3].node_type, "Fallback");
    let names = |sort| {
        catalog
            .members_for_group("PROXY", "", sort)
            .into_iter()
            .map(|row| row.name)
            .collect::<Vec<_>>()
    };
    let delay = names(ProxySortOrder::DelayAsc);
    assert_eq!(delay, ["JP-01", "HK-01", "AUTO", "DIRECT"]);
    let alpha = names(ProxySortOrder::NameAsc);
    assert_eq!(alpha, ["AUTO", "DIRECT", "HK-01", "JP-01"]);
    assert_eq!(catalog.members_for_group("PROXY", "hk", default).len(), 1);
    assert!(catalog.members_for_group("missing", "", default).is_empty());
    catalog.nodes[1].alive = false;
    catalog.nodes[2].delay_ms = Some(0);
    let rows = catalog.members_for_group("PROXY", "", ProxySortOrder::DelayAsc);
    assert_eq!(rows[0].name, "HK-01");
    assert_eq!(rows[3].name, "JP-01");
}

#[test]
fn group_capabilities_and_unknown_types() {
    assert!(ProxyGroupType::from_raw("select").supports_manual_select());
    assert!(!ProxyGroupType::Selector.supports_unfix());
    assert!(ProxyGroupType::from_raw("url-test").supports_unfix());
    assert!(ProxyGroupType::Smart.supports_unfix());
    assert!(!ProxyGroupType::Relay.supports_manual_select());
    let other = ProxyGroupType::from_raw("Future");
    assert_eq!(other.to_string(), "Future");
    assert!(!other.supports_manual_select());
}

#[test]
fn connection_and_rule_queries() {
    let snapshot = MockBackend::with_sample_data().snapshot();
    let rule = &snapshot.rules[0];
    assert!(rule.matches("dom"));
    assert!(rule.matches("EXAMPLE"));
    assert!(rule.matches("proxy"));
    assert!(!rule.matches("missing"));
    let mut data = snapshot.connections;
    data.connections[0].download_bytes = 8;
    data.connections.push(ConnectionItem {
        id: "second".into(),
        start_rfc3339: "2025-01-02T00:00:00Z".into(),
        upload_bytes: 9,
        source_port: "1234".into(),
        process: Some("Sample".into()),
        rule_payload: "Example".into(),
        ..ConnectionItem::default()
    });
    assert!(data.connections[0].matches("hk-01"));
    assert!(data.connections[1].matches("1234"));
    assert!(data.connections[1].matches("SAMPLE"));
    use ConnectionSortField::*;
    let recent = data.filtered_sorted("example", StartTime, true);
    assert_eq!(recent[0].id, "second");
    assert_eq!(data.filtered_sorted("", Download, true)[0].id, "conn-1");
    assert_eq!(data.filtered_sorted("", Upload, false)[0].id, "conn-1");
    assert_eq!(data.filtered_sorted("", TotalTraffic, true)[0].id, "second");
    assert_eq!(data.filtered_sorted("443", Download, false).len(), 1);
    data.connections[1].download_bytes = u64::MAX;
    assert_eq!(data.connections[1].total_bytes(), u64::MAX);
}

#[test]
fn http_status_and_retry_policy() {
    let error = |status| BackendError::from_http_status(status, Some("code".into()), "details");
    for status in [401, 403] {
        assert!(matches!(error(status), BackendError::Unauthorized { .. }));
        assert!(!error(status).is_retryable());
    }
    for status in [408, 429, 504] {
        let rejected = error(status);
        let expected = BackendError::Rejected {
            status: Some(status),
            code: Some("code".into()),
            message: "details".into(),
        };
        assert_eq!(rejected, expected);
        assert!(rejected.is_retryable());
        assert!(rejected.to_string().contains("details"));
    }
    assert!(BackendError::Timeout { timeout_ms: 50 }.is_retryable());
    for status in [502, 503] {
        assert!(matches!(error(status), BackendError::Unreachable { .. }));
        assert!(error(status).is_retryable());
    }
    let rejected = BackendError::Rejected {
        status: Some(422),
        code: Some("code".into()),
        message: "details".into(),
    };
    assert_eq!(error(422), rejected);
    assert!(!rejected.is_retryable());
}

fn by_start_time(entries: &[(&str, &str)], descending: bool) -> Vec<String> {
    let connections = entries
        .iter()
        .map(|&(id, start)| ConnectionItem {
            id: id.into(),
            start_rfc3339: start.into(),
            ..ConnectionItem::default()
        })
        .collect();
    let snapshot = ConnectionSnapshot {
        connections,
        ..ConnectionSnapshot::default()
    };
    snapshot
        .filtered_sorted("", ConnectionSortField::StartTime, descending)
        .into_iter()
        .map(|row| row.id.clone())
        .collect()
}

#[test]
fn start_time_uses_utc_nanos_and_ascending_id_for_ties() {
    let entries = [
        ("later", "2025-01-01T00:00:00.500Z"),
        ("b", "2025-01-01T00:00:00Z"),
        ("a", "2025-01-01T08:00:00+08:00"),
        ("nano", "2024-12-31t19:00:00.000000001-05:00"),
        ("early", "2024-12-31T23:59:59.999999999z"),
    ];
    let ascending = by_start_time(&entries, false);
    assert_eq!(ascending, ["early", "a", "b", "nano", "later"]);
    let descending = by_start_time(&entries, true);
    assert_eq!(descending, ["later", "nano", "a", "b", "early"]);
}

#[test]
fn malformed_start_times_fall_back_to_raw_text() {
    let entries = [
        ("zone", "2025-01-01T00:00:00+24:00"),
        ("invalid", "2023-02-29T00:00:00Z"),
        ("valid", "2024-02-29T00:00:00Z"),
        ("empty", ""),
        ("fraction", "2025-01-01T00:00:00.Z"),
    ];
    let ids = by_start_time(&entries, false);
    assert_eq!(ids, ["valid", "empty", "invalid", "zone", "fraction"]);
}

#[test]
fn proxy_names_fold_ascii_case_before_raw_ties() {
    let mut catalog = MockBackend::with_sample_data().snapshot().proxies;
    let names = ["Zulu", "alpha", "Alpha"];
    for (node, name) in catalog.nodes.iter_mut().zip(names) {
        node.name = name.into();
        node.delay_ms = Some(10);
    }
    catalog.groups[0].members = names.into_iter().map(String::from).collect();
    for order in [ProxySortOrder::NameAsc, ProxySortOrder::DelayAsc] {
        let rows = catalog.members_for_group("PROXY", "", order);
        let sorted: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(sorted, ["Alpha", "alpha", "Zulu"]);
    }
}

#[test]
fn connection_sort_cycle_includes_rate() {
    use ConnectionSortField::*;
    assert_eq!(StartTime.next(), Download);
    assert_eq!(Download.next(), Upload);
    assert_eq!(Upload.next(), Rate);
    assert_eq!(Rate.next(), StartTime);
    assert_eq!(TotalTraffic.next(), StartTime);
}

fn traffic_snapshot(samples: &[(&str, u64, u64)]) -> ConnectionSnapshot {
    let connections = samples
        .iter()
        .map(|&(id, upload_bytes, download_bytes)| ConnectionItem {
            id: id.into(),
            upload_bytes,
            download_bytes,
            ..ConnectionItem::default()
        })
        .collect();
    ConnectionSnapshot {
        connections,
        ..ConnectionSnapshot::default()
    }
}

#[test]
fn rates_handle_counter_resets_and_missing_samples() {
    let previous = traffic_snapshot(&[("gone", 5, 1), ("up", 10, 20), ("reset", 20, 40)]);
    let current = traffic_snapshot(&[("reset", 3, 5), ("new", 100, 250), ("up", 20, 40)]);
    assert!(current.compute_rates(&previous, 0).is_empty());
    let rates = current.compute_rates(&previous, 250);
    assert_eq!(rates.len(), 2);
    assert_eq!(rates["up"], 120);
    assert_eq!(rates["reset"], 0);
    assert!(!rates.contains_key("new"));
    assert!(!rates.contains_key("gone"));
}

#[test]
fn rates_saturate_only_after_scaling() {
    let previous = traffic_snapshot(&[("large", 0, 0)]);
    let current = traffic_snapshot(&[("large", u64::MAX, 0)]);
    let fast = current.compute_rates(&previous, 1);
    let slow = current.compute_rates(&previous, 2000);
    assert_eq!(fast["large"], u64::MAX);
    assert_eq!(slow["large"], u64::MAX / 2);
}

#[test]
fn rate_sort_defaults_to_zero_and_preserves_id_ties() {
    let previous = traffic_snapshot(&[("slow", 10, 0), ("fast", 0, 0)]);
    let current = traffic_snapshot(&[("slow", 11, 0), ("fast", 5, 0), ("new", 50, 0)]);
    let rates = current.compute_rates(&previous, 1000);
    let sort = ConnectionSortField::Rate;
    let rows = current.filtered_sorted_with_rates("", sort, true, &rates);
    let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["fast", "slow", "new"]);
    let filtered = current.filtered_sorted_with_rates("S", sort, false, &rates);
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].id, "slow");
    let fallback = current.filtered_sorted("", sort, true);
    assert_eq!(fallback[0].id, "fast");
    assert_eq!(fallback[1].id, "new");
}

#[test]
fn ui_language_parse_display_toggle_and_serde() -> serde_json::Result<()> {
    let default = UiLanguage::default();
    assert_eq!(default, UiLanguage::ZhCn);
    assert_eq!(default.as_str(), "zh-CN");
    assert_eq!(default.to_string(), "zh-CN");
    assert_eq!(default.toggle(), UiLanguage::EnUs);
    assert_eq!(default.toggle().as_str(), "en-US");
    assert_eq!(default.toggle().to_string(), "en-US");
    assert_eq!(default.toggle().toggle(), UiLanguage::ZhCn);

    for raw in ["zh", "zh-cn", "zh_cn", "ZH-CN", " zh_CN "] {
        assert_eq!(raw.parse::<UiLanguage>(), Ok(UiLanguage::ZhCn));
    }
    for raw in ["en", "en-us", "en_us", "EN-US", " en_US "] {
        assert_eq!(raw.parse::<UiLanguage>(), Ok(UiLanguage::EnUs));
    }
    assert!("fr-FR".parse::<UiLanguage>().is_err());
    assert!("".parse::<UiLanguage>().is_err());

    assert_eq!(serde_json::to_value(UiLanguage::ZhCn)?, json!("zh-CN"));
    assert_eq!(serde_json::to_value(UiLanguage::EnUs)?, json!("en-US"));
    assert_eq!(
        serde_json::from_value::<UiLanguage>(json!("zh_cn"))?,
        UiLanguage::ZhCn
    );
    assert_eq!(
        serde_json::from_value::<UiLanguage>(json!("en"))?,
        UiLanguage::EnUs
    );
    Ok(())
}

#[test]
fn country_code_to_flag_and_exit_ip_emoji() {
    assert_eq!(country_code_to_flag("KR").as_deref(), Some("🇰🇷"));
    assert_eq!(country_code_to_flag("hk").as_deref(), Some("🇭🇰"));
    assert_eq!(country_code_to_flag("Us").as_deref(), Some("🇺🇸"));
    assert_eq!(country_code_to_flag("jp").as_deref(), Some("🇯🇵"));

    for invalid in ["", "K", "USA", "1A", "K ", " KR", "中国", "A-"] {
        assert_eq!(
            country_code_to_flag(invalid),
            None,
            "expected None for {invalid:?}"
        );
    }

    let info = ExitIpInfo {
        ip: "203.0.113.42".into(),
        country_code: Some("kr".into()),
        country: Some("South Korea".into()),
        city: Some("Seoul".into()),
        org: Some("Example Networks".into()),
        asn: Some("AS64512".into()),
    };
    assert_eq!(info.flag_emoji().as_deref(), Some("🇰🇷"));
    assert_eq!(ExitIpInfo::default().flag_emoji(), None);
}

#[test]
fn default_service_probes_contains_expected_four_services() {
    let probes = default_service_probes();
    assert_eq!(probes.len(), 4);
    assert_eq!(probes[0].name, "Google");
    assert_eq!(probes[0].url, "https://www.google.com/generate_204");
    assert_eq!(probes[1].name, "GitHub");
    assert_eq!(probes[1].url, "https://github.com");
    assert_eq!(probes[2].name, "YouTube");
    assert_eq!(probes[2].url, "https://www.youtube.com/generate_204");
    assert_eq!(probes[3].name, "OpenAI");
    assert_eq!(probes[3].url, "https://api.openai.com");
}

#[test]
fn route2_models_tailnet_state_and_tolerant_serde() -> serde_json::Result<()> {
    assert_eq!(TailnetState::from_raw("running"), TailnetState::Running);
    assert_eq!(
        TailnetState::from_raw("needs_login"),
        TailnetState::NeedsLogin
    );
    assert_eq!(
        TailnetState::from_raw("needsApproval"),
        TailnetState::NeedsApproval
    );
    assert_eq!(
        TailnetState::from_raw("custom-state"),
        TailnetState::Unknown("custom-state".into())
    );
    assert_eq!(TailnetState::NeedsLogin.to_string(), "needsLogin");

    let caps: BackendCapabilities = serde_json::from_value(json!({
        "supports_tun_toggle": true,
        "supports_config_reload": true,
        "supports_incremental_streams": false,
        "supports_dns_watch": false,
        "supports_mitm": false,
        "supports_tailnet": false
    }))?;
    assert!(!caps.supports_persistent_traffic);
    assert!(!caps.supports_core_uptime);

    let runtime: CoreRuntimeInfo = serde_json::from_value(json!({
        "engine_state": "running",
        "started_at_unix": 1700000000,
        "config_seq": 5
    }))?;
    assert_eq!(runtime.started_at_unix, Some(1_700_000_000));
    assert!(runtime.faults.is_empty());

    let mitm: MitmStatus = serde_json::from_value(json!({
        "capture_enabled": true,
        "total_exchanges": 42,
        "failed_exchanges": 2
    }))?;
    assert!(mitm.capture_enabled);
    assert_eq!(mitm.total_exchanges, 42);
    assert!(mitm.ca.is_none());
    Ok(())
}

#[test]
fn missing_indicator_is_optional_and_distinct_from_real_delays() {
    let mut catalog = MockBackend::with_sample_data().snapshot().proxies;
    let legacy = serde_json::to_value(&catalog).expect("encode catalog");
    assert!(legacy.get("missing_nodes").is_none());
    assert_eq!(
        serde_json::from_value::<ProxyCatalog>(legacy).expect("legacy"),
        catalog
    );
    let group = catalog.groups[0].name.clone();
    let node = catalog.nodes[0].clone();
    let name = node.name.clone();
    catalog.missing_nodes.insert(name.clone());
    catalog.missing_nodes.insert("AUTO".into());
    catalog.groups[0].members = vec![name.clone(), "AUTO".into()];
    let rows = catalog.members_for_group(&group, "", ProxySortOrder::Default);
    assert!(rows[0].timed_out() && rows[0].alive);
    assert_eq!(rows[0].delay_ms, node.delay_ms);
    assert!(!rows[1].timed_out() && rows[1].is_group);
    assert_eq!(catalog.nodes[0], node);
    catalog.missing_nodes.clear();
    assert!(!catalog.members_for_group(&group, "", ProxySortOrder::Default)[0].timed_out());
}
