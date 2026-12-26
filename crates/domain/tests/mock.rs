use std::collections::HashMap;
use std::path::Path;

use cordtui_domain::*;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;
use tokio_util::sync::CancellationToken;

#[test]
fn capability_sets() {
    let daemon = BackendCapabilities::daemon_native();
    assert!(daemon.supports_tun_toggle && daemon.supports_config_reload);
    assert!(daemon.supports_incremental_streams && daemon.supports_dns_watch);
    assert!(daemon.supports_mitm && daemon.supports_tailnet);
    assert!(daemon.supports_persistent_traffic && daemon.supports_core_uptime);
    assert!(daemon.supports_engine_control);
}

#[test]
fn dropping_handle_cancels_producer() {
    let token = CancellationToken::new();
    let (_tx, rx) = mpsc::channel(1);
    let handle = StreamSubscription::<TrafficSample>::new(rx, token.clone());
    assert!(!handle.is_cancelled());
    drop(handle);
    assert!(token.is_cancelled());
}

#[tokio::test]
async fn failed_calls_are_audited_without_mutating_state() -> Result<(), BackendError> {
    let backend = MockBackend::new();
    let client: &dyn CoreBackend = &backend;
    let before = backend.snapshot();
    let patch = GeneralPatch {
        mode: Some(TunnelMode::Global),
        ..GeneralPatch::default()
    };
    let first = BackendError::Timeout { timeout_ms: 10 };
    let second = BackendError::Unsupported("reload");
    backend.queue_error(first.clone());
    backend.queue_error(second.clone());
    assert_eq!(client.patch_general(patch.clone()).await, Err(first));
    let source = ConfigReloadSource::Payload("mode: rule".into());
    assert_eq!(client.reload_config(source.clone()).await, Err(second));
    assert_eq!(backend.snapshot(), before);
    let calls = [
        MockCall::PatchGeneral(patch.clone()),
        MockCall::ReloadConfig(source.clone()),
    ];
    assert_eq!(backend.recorded_calls(), calls);
    backend.clear_recorded_calls();
    assert!(backend.recorded_calls().is_empty());
    client.reload_config(source.clone()).await?;
    client.patch_general(patch).await?;
    assert_eq!(backend.snapshot().last_reload, Some(source));
    assert_eq!(client.general().await?.mode, TunnelMode::Global);
    Ok(())
}

#[tokio::test]
async fn manual_selection_and_fixed_member() -> Result<(), BackendError> {
    let backend = MockBackend::with_sample_data();
    assert!(backend.select_proxy("missing", "HK-01").await.is_err());
    assert!(backend.select_proxy("AUTO", "PROXY").await.is_err());
    assert!(backend.select_proxy("AUTO", "missing").await.is_err());
    backend.select_proxy("PROXY", "AUTO").await?;
    backend.select_proxy("AUTO", "JP-01").await?;
    let catalog = backend.proxies().await?;
    let selected = catalog.members_for_group("PROXY", "auto", ProxySortOrder::Default);
    assert!(selected[0].selected && !selected[0].fixed);
    let fixed = catalog.members_for_group("AUTO", "jp", ProxySortOrder::Default);
    assert!(fixed[0].selected && fixed[0].fixed);
    backend.unfix_proxy("AUTO").await?;
    assert_eq!(backend.snapshot().proxies.groups[1].fixed, None);
    assert!(backend.unfix_proxy("PROXY").await.is_err());
    Ok(())
}

#[tokio::test]
async fn delay_timeout_and_provider_queries() -> Result<(), BackendError> {
    let backend = MockBackend::with_sample_data();
    let url = "https://example.com/probe";
    backend.set_proxy_delay("HK-01", 9);
    assert_eq!(backend.test_proxy_delay("HK-01", url, 10).await?, 9);
    let timeout = backend.test_proxy_delay("HK-01", url, 8).await;
    assert_eq!(timeout, Err(BackendError::Timeout { timeout_ms: 8 }));
    let delays = backend.test_group_delay("AUTO", url, 10).await?;
    assert_eq!(delays, HashMap::from([("HK-01".into(), 9)]));
    let providers = backend.providers().await?;
    let name = &providers.proxies[0].name;
    backend.healthcheck_proxy_provider(name).await?;
    assert!(backend.update_rule_provider(name).await.is_err());
    let answer = backend.dns_query("example.com", "aaaa").await?;
    assert_eq!(answer.answers[0].record_type, 28);
    Ok(())
}

#[tokio::test]
async fn rule_batches_are_atomic() -> Result<(), BackendError> {
    let backend = MockBackend::with_sample_data();
    let batch = HashMap::from([(0, true), (99, true)]);
    assert!(backend.set_rules_disabled(batch).await.is_err());
    assert!(!backend.rules().await?[0].disabled);
    for disabled in [true, false] {
        let toggle = HashMap::from([(0, disabled)]);
        backend.set_rules_disabled(toggle).await?;
        assert_eq!(backend.rules().await?[0].disabled, disabled);
    }
    Ok(())
}

#[tokio::test]
async fn traffic_and_memory_cleanup() -> Result<(), BackendError> {
    let backend = MockBackend::new();
    let mut traffic = backend.subscribe_traffic().await?;
    let mut memory = backend.subscribe_memory().await?;
    assert_eq!(backend.active_traffic_subscriptions(), 1);
    assert_eq!(backend.active_memory_subscriptions(), 1);
    let sample = TrafficSample::default();
    backend.push_traffic(sample).await;
    assert_eq!(traffic.recv().await, Some(StreamEvent::Data(sample)));
    let event = StreamEvent::<MemorySample>::ResyncRequired;
    backend.push_memory(event).await;
    assert_eq!(memory.try_recv(), Ok(StreamEvent::ResyncRequired));
    drop(memory);
    traffic.cancel();
    assert!(traffic.is_cancelled());
    backend.push_traffic(sample).await;
    assert_eq!(traffic.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(backend.active_traffic_subscriptions(), 0);
    assert_eq!(backend.active_memory_subscriptions(), 0);
    Ok(())
}

#[tokio::test]
async fn connection_frames_replace_snapshot() -> Result<(), BackendError> {
    let backend = MockBackend::with_sample_data();
    let mut stream = backend.subscribe_connections().await?;
    assert_eq!(backend.active_connections_subscriptions(), 1);
    let original = backend.connections_snapshot().await?;
    backend.close_connection("conn-1").await?;
    assert!(backend.close_connection("conn-1").await.is_err());
    assert!(backend.snapshot().connections.connections.is_empty());
    backend.push_connections(original.clone()).await;
    assert_eq!(backend.connections_snapshot().await?, original);
    assert_eq!(stream.try_recv(), Ok(StreamEvent::Data(original)));
    backend.close_all_connections().await?;
    assert!(backend.snapshot().connections.connections.is_empty());
    drop(stream);
    assert_eq!(backend.active_connections_subscriptions(), 0);
    Ok(())
}

#[tokio::test]
async fn log_filters_are_per_subscriber() -> Result<(), BackendError> {
    let backend = MockBackend::new();
    let mut info = backend.subscribe_logs(LogLevel::Info).await?;
    let mut errors = backend.subscribe_logs(LogLevel::Error).await?;
    assert_eq!(backend.active_logs_subscriptions(), 2);
    let mut log = LogEntry {
        level: LogLevel::Warning,
        message: "example".into(),
        timestamp_rfc3339: None,
    };
    backend.push_log(log.clone()).await;
    assert_eq!(info.try_recv(), Ok(StreamEvent::Data(log.clone())));
    assert_eq!(errors.try_recv(), Err(TryRecvError::Empty));
    info.cancel();
    log.level = LogLevel::Error;
    backend.push_log(log.clone()).await;
    assert_eq!(errors.try_recv(), Ok(StreamEvent::Data(log)));
    assert_eq!(info.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(backend.active_logs_subscriptions(), 1);
    drop(errors);
    assert_eq!(backend.active_logs_subscriptions(), 0);
    Ok(())
}

#[tokio::test]
async fn profile_lifecycle() -> Result<(), BackendError> {
    let store = MockProfileStore::new();
    let url = "https://example.com/profile";
    let remote = store.import_url("remote", url).await?;
    let path = Path::new("sample.yaml");
    let local = store.import_local_file("local", path).await?;
    assert_eq!(remote.source_url.as_deref(), Some(url));
    assert_eq!(local.source_url, None);
    let updated = store.update_profile(&remote.id).await?;
    assert!(updated.updated_at_rfc3339.is_some());
    let warning = ValidationWarning {
        level: "warning".into(),
        code: "sample".into(),
        path: "tun".into(),
        message: "example".into(),
    };
    store.set_warnings(&remote.id, vec![warning]);
    let report = store.validate_profile(&remote.id).await?;
    assert!(report.has_warnings());
    assert_eq!(report.warning_count(), 1);
    let (source, active) = store.build_active_config(&remote.id).await?;
    let expected = ConfigReloadSource::Path("runtime/active.yaml".into());
    assert_eq!(source, expected);
    assert_eq!(active, report);
    assert!(store.list_profiles().await?[0].active);
    let (_, clean) = store.build_active_config(&local.id).await?;
    assert!(!clean.has_warnings());
    assert!(store.build_active_config("missing").await.is_err());
    let entries = store.list_profiles().await?;
    assert!(!entries[0].active && entries[1].active);
    store.delete_profile(&remote.id).await?;
    assert!(store.validate_profile(&remote.id).await.is_err());
    assert_eq!(store.list_profiles().await?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn cancellation_ends_reads_without_producer_activity() -> Result<(), BackendError> {
    let backend = MockBackend::new();
    let mut subscription = backend.subscribe_traffic().await?;
    subscription.cancel();
    assert_eq!(subscription.recv().await, None);
    assert_eq!(subscription.try_recv(), Err(TryRecvError::Disconnected));
    Ok(())
}

fn eof<T>() -> StreamEvent<T> {
    StreamEvent::Closed {
        error: Some("eof".into()),
    }
}

#[tokio::test]
async fn closed_detaches_old_subscribers_only() -> Result<(), BackendError> {
    let backend = MockBackend::new();
    let mut old = backend.subscribe_traffic().await?;
    backend.push_traffic(eof::<TrafficSample>()).await;
    assert_eq!(old.recv().await, Some(eof()));
    assert_eq!(backend.active_traffic_subscriptions(), 0);
    assert_eq!(old.recv().await, None);

    let mut new = backend.subscribe_traffic().await?;
    let sample = TrafficSample::default();
    backend.push_traffic(sample).await;
    assert_eq!(old.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(new.try_recv(), Ok(StreamEvent::Data(sample)));
    Ok(())
}

#[tokio::test]
async fn closed_reaches_all_log_levels_and_ends_other_streams() -> Result<(), BackendError> {
    let backend = MockBackend::new();
    let mut silent = backend.subscribe_logs(LogLevel::Silent).await?;
    let mut debug = backend.subscribe_logs(LogLevel::Debug).await?;
    let mut memory = backend.subscribe_memory().await?;
    let mut connections = backend.subscribe_connections().await?;

    backend.push_log(eof::<LogEntry>()).await;
    assert_eq!(silent.recv().await, Some(eof()));
    assert_eq!(debug.recv().await, Some(eof()));
    assert_eq!(backend.active_logs_subscriptions(), 0);
    assert_eq!(silent.recv().await, None);
    assert_eq!(debug.recv().await, None);
    assert_eq!(backend.active_memory_subscriptions(), 1);
    assert_eq!(backend.active_connections_subscriptions(), 1);

    backend.push_memory(eof::<MemorySample>()).await;
    backend.push_connections(eof::<ConnectionSnapshot>()).await;
    assert_eq!(memory.recv().await, Some(eof()));
    assert_eq!(connections.recv().await, Some(eof()));
    assert_eq!(backend.active_memory_subscriptions(), 0);
    assert_eq!(backend.active_connections_subscriptions(), 0);
    assert_eq!(memory.recv().await, None);
    assert_eq!(connections.recv().await, None);
    Ok(())
}

#[tokio::test]
async fn closed_waits_for_in_flight_data_under_backpressure() -> Result<(), BackendError> {
    let backend = MockBackend::new();
    let closer = backend.clone();
    let mut traffic = backend.subscribe_traffic().await?;
    let mut memory = backend.subscribe_memory().await?;
    // 填满通道，确保并发发送的最后一个数据帧需要等待消费者。
    let filler = TrafficSample::default();
    for _ in 0..64 {
        backend.push_traffic(filler).await;
    }
    let last = TrafficSample {
        up_bytes_per_sec: 1,
        down_bytes_per_sec: 2,
    };
    let read = async {
        // 终止帧尚未取得发布锁，此时其他流应能独立发布。
        assert_eq!(backend.active_traffic_subscriptions(), 1);
        let sample = MemorySample::default();
        backend.push_memory(sample).await;
        assert_eq!(memory.try_recv(), Ok(StreamEvent::Data(sample)));
        for _ in 0..64 {
            assert_eq!(traffic.recv().await, Some(StreamEvent::Data(filler)));
        }
        assert_eq!(traffic.recv().await, Some(StreamEvent::Data(last)));
        assert_eq!(traffic.recv().await, Some(eof()));
        assert_eq!(traffic.recv().await, None);
    };
    tokio::join!(
        biased;
        backend.push_traffic(last),
        closer.push_traffic(eof::<TrafficSample>()),
        read,
    );
    assert_eq!(backend.active_traffic_subscriptions(), 0);
    Ok(())
}

#[tokio::test]
async fn probe_methods_use_sample_data_and_audit_calls() -> Result<(), BackendError> {
    let backend = MockBackend::with_sample_data();
    let exit_ip = backend.probe_exit_ip().await?;
    assert_eq!(exit_ip.ip, "203.0.113.42");
    assert_eq!(exit_ip.country_code.as_deref(), Some("KR"));
    assert_eq!(exit_ip.flag_emoji().as_deref(), Some("🇰🇷"));
    assert_eq!(exit_ip.org.as_deref(), Some("Example Networks"));

    let intranet = backend.local_intranet_ip().await;
    assert_eq!(intranet.as_deref(), Some("192.0.2.10"));

    let targets = default_service_probes();
    for target in &targets {
        let res = backend.probe_service_delay(target, 5000).await;
        assert!(res.ok, "expected sample service {} to succeed", target.name);
        assert!(res.delay_ms.is_some());
    }

    // 超时或未知目标返回 ok = false。
    let timed_out = backend.probe_service_delay(&targets[0], 10).await;
    assert!(!timed_out.ok);
    assert_eq!(timed_out.delay_ms, None);

    let unknown = ServiceProbeTarget {
        name: "Unknown".into(),
        url: "https://example.com".into(),
    };
    let miss = backend.probe_service_delay(&unknown, 5000).await;
    assert!(!miss.ok);
    assert_eq!(miss.delay_ms, None);

    let calls = backend.recorded_calls();
    assert!(calls.contains(&MockCall::ProbeExitIp));
    assert!(calls.contains(&MockCall::LocalIntranetIp));
    assert!(calls.contains(&MockCall::ProbeServiceDelay(
        targets[0].name.clone(),
        targets[0].url.clone(),
        5000,
    )));

    // 空白 MockBackend 默认无出口 IP，返回 Unsupported；通过 setter 可动态注入。
    let empty = MockBackend::new();
    assert!(matches!(
        empty.probe_exit_ip().await,
        Err(BackendError::Unsupported(_))
    ));
    assert_eq!(empty.local_intranet_ip().await, None);
    empty.set_intranet_ip(Some("198.51.100.5".into()));
    empty.set_service_probe_delay("Custom", 27);
    assert_eq!(
        empty.local_intranet_ip().await.as_deref(),
        Some("198.51.100.5")
    );
    let custom_res = empty
        .probe_service_delay(
            &ServiceProbeTarget {
                name: "Custom".into(),
                url: "https://example.com/health".into(),
            },
            1000,
        )
        .await;
    assert!(custom_res.ok);
    assert_eq!(custom_res.delay_ms, Some(27));
    Ok(())
}

#[tokio::test]
async fn daemon_mock_methods_and_streams() -> Result<(), BackendError> {
    // 显式关闭扩展能力时，对应方法返回 Unsupported。
    let restricted = MockBackend::new().with_capabilities(BackendCapabilities {
        supports_tun_toggle: true,
        supports_config_reload: true,
        ..BackendCapabilities::default()
    });
    assert!(matches!(
        restricted.runtime_info().await,
        Err(BackendError::Unsupported(_))
    ));
    assert!(matches!(
        restricted.subscribe_dns().await,
        Err(BackendError::Unsupported(_))
    ));
    assert!(matches!(
        restricted.traffic_report(TrafficRange::Day, 0).await,
        Err(BackendError::Unsupported(_))
    ));
    assert!(matches!(
        restricted.tailnet_status().await,
        Err(BackendError::Unsupported(_))
    ));
    assert!(matches!(
        restricted.mitm_status().await,
        Err(BackendError::Unsupported(_))
    ));

    // 默认 MockBackend 使用 daemon_native() 能力集。
    assert_eq!(
        MockBackend::new().capabilities(),
        BackendCapabilities::daemon_native()
    );

    // Daemon 能力下全部 RPC 与按需流可用。
    let daemon = MockBackend::with_daemon_sample_data();
    assert_eq!(daemon.capabilities(), BackendCapabilities::daemon_native());

    let settings = DaemonSettings {
        subscription_update_interval_secs: 21_600,
        ..DaemonSettings::default()
    };
    daemon.set_daemon_settings(settings).await?;
    assert_eq!(daemon.daemon_settings().await?, settings);

    let runtime = daemon.runtime_info().await?;
    assert_eq!(runtime.engine_state, "running");
    assert_eq!(runtime.started_at_unix, Some(1_700_000_000));
    assert_eq!(runtime.backend_mode, "daemon");
    assert!(runtime.has_active_profile);

    let overview = daemon.capture_overview().await?;
    assert_eq!(overview.http_requests, 12);
    assert!(!overview.mitm_enabled);

    let report = daemon.traffic_report(TrafficRange::Week, -1).await?;
    assert_eq!(report.range, TrafficRange::Week);
    assert_eq!(report.total_bytes, 3072);

    // Tailnet 与 exit node 变更
    let tailnet = daemon.tailnet_status().await?;
    assert_eq!(tailnet.state, TailnetState::Running);
    daemon.set_tailnet_exit_node(Some("peer-1")).await?;
    let updated_tailnet = daemon.tailnet_status().await?;
    assert_eq!(updated_tailnet.exit_node.as_deref(), Some("peer-1"));
    assert!(updated_tailnet.peers[0].exit_node);

    // MITM 捕获开关与 CA 生成
    daemon.set_mitm_capture(true).await?;
    assert!(daemon.mitm_status().await?.capture_enabled);
    assert!(daemon.capture_overview().await?.mitm_enabled);
    let ca = daemon.mitm_generate_ca().await?;
    assert!(ca.installed);
    assert_eq!(
        daemon.mitm_status().await?.ca.as_ref().map(|c| c.installed),
        Some(true)
    );

    // DNS / Proxies / Tailnet 实时流推送与取消回收
    let mut dns_sub = daemon.subscribe_dns().await?;
    let mut proxy_sub = daemon.subscribe_proxies().await?;
    let mut tailnet_sub = daemon.subscribe_tailnet().await?;
    assert_eq!(daemon.active_dns_subscriptions(), 1);
    assert_eq!(daemon.active_proxies_subscriptions(), 1);
    assert_eq!(daemon.active_tailnet_subscriptions(), 1);

    let dns_rec = DnsQueryRecord {
        id: 99,
        domain: "api.example.com".into(),
        record_type: "AAAA".into(),
        answers: vec!["2001:db8::1".into()],
        delay_ms: 8,
        cached: true,
        route_tag: "PROXY".into(),
        timestamp_rfc3339: "2025-01-01T00:00:01Z".into(),
    };
    daemon.push_dns(dns_rec.clone()).await;
    assert_eq!(
        dns_sub.recv().await,
        Some(StreamEvent::Data(dns_rec.clone()))
    );
    let recent = daemon.recent_dns_queries(1).await?;
    assert_eq!(recent, vec![dns_rec]);

    let catalog = daemon.proxies().await?;
    daemon.push_proxies(catalog.clone()).await;
    assert_eq!(proxy_sub.recv().await, Some(StreamEvent::Data(catalog)));

    daemon.push_tailnet(updated_tailnet.clone()).await;
    assert_eq!(
        tailnet_sub.recv().await,
        Some(StreamEvent::Data(updated_tailnet))
    );

    drop(dns_sub);
    drop(proxy_sub);
    drop(tailnet_sub);
    assert_eq!(daemon.active_dns_subscriptions(), 0);
    assert_eq!(daemon.active_proxies_subscriptions(), 0);
    assert_eq!(daemon.active_tailnet_subscriptions(), 0);

    let calls = daemon.recorded_calls();
    assert!(calls.contains(&MockCall::RuntimeInfo));
    assert!(calls.contains(&MockCall::CaptureOverview));
    assert!(calls.contains(&MockCall::SubscribeDns));
    assert!(calls.contains(&MockCall::RecentDnsQueries(1)));
    assert!(calls.contains(&MockCall::SubscribeProxies));
    assert!(calls.contains(&MockCall::TrafficReport(TrafficRange::Week, -1)));
    assert!(calls.contains(&MockCall::SetTailnetExitNode(Some("peer-1".into()))));
    assert!(calls.contains(&MockCall::SetMitmCapture(true)));
    assert!(calls.contains(&MockCall::MitmGenerateCa));
    Ok(())
}
