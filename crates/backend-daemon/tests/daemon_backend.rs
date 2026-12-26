use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cordtui_backend_daemon::frame::{CTL_WRITE_TIMEOUT, read_ctl_frame, write_ctl_frame};
use cordtui_backend_daemon::{DaemonBackend, DaemonBackendConfig, DaemonProfileStore};
use cordtui_domain::*;
use tokio::net::UnixListener;
use tokio::sync::Notify;
use tokio::time::timeout;

static TEST_SOCK_SEQ: AtomicU64 = AtomicU64::new(0);

struct ScopedSocketDir {
    dir: PathBuf,
    sock: PathBuf,
}

impl ScopedSocketDir {
    fn new(label: &str) -> Self {
        let seq = TEST_SOCK_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "cordtui-daemon-it-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp socket dir");
        let sock = dir.join("ctl.sock");
        Self { dir, sock }
    }
}

impl Drop for ScopedSocketDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct MockServerStats {
    unsubscribed_streams: Mutex<Vec<u64>>,
    traffic_subscribe_count: AtomicUsize,
    unsub_notify: Notify,
}

impl Default for MockServerStats {
    fn default() -> Self {
        Self {
            unsubscribed_streams: Mutex::new(Vec::new()),
            traffic_subscribe_count: AtomicUsize::new(0),
            unsub_notify: Notify::new(),
        }
    }
}

struct MockCtlServer {
    _dir: ScopedSocketDir,
    sock_path: PathBuf,
    stats: Arc<MockServerStats>,
    handle: tokio::task::JoinHandle<()>,
}

impl MockCtlServer {
    async fn start(label: &str, caps: BackendCapabilities, drop_first_traffic: bool) -> Self {
        let dir = ScopedSocketDir::new(label);
        let sock_path = dir.sock.clone();
        let listener = UnixListener::bind(&sock_path).expect("bind mock ctl.sock");

        let backend = MockBackend::with_daemon_sample_data().with_capabilities(caps);
        let profiles = MockProfileStore::new();
        let stats = Arc::new(MockServerStats::default());
        let stats_clone = Arc::clone(&stats);
        let next_stream_id = Arc::new(AtomicU64::new(100));

        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let backend = backend.clone();
                let profiles = profiles.clone();
                let stats = Arc::clone(&stats_clone);
                let next_sid = Arc::clone(&next_stream_id);

                tokio::spawn(async move {
                    let Ok(env) = read_ctl_frame(&mut stream).await else {
                        return;
                    };
                    let req_id = env.id;
                    let CtlMessage::Request(req) = env.message else {
                        return;
                    };

                    if let CtlRequest::Subscribe { kind } = req {
                        let sid = next_sid.fetch_add(1, Ordering::Relaxed);
                        let ack = CtlEnvelope::response(
                            req_id,
                            CtlResponse::Subscribed {
                                stream_id: sid,
                                kind,
                            },
                        );
                        if write_ctl_frame(&mut stream, &ack, CTL_WRITE_TIMEOUT)
                            .await
                            .is_err()
                        {
                            return;
                        }

                        match kind {
                            CtlStreamKind::Traffic => {
                                let idx =
                                    stats.traffic_subscribe_count.fetch_add(1, Ordering::SeqCst);
                                if drop_first_traffic && idx == 0 {
                                    // 首次连接发一帧后立即断开，触发客户端退避重连。
                                    let frame = CtlStreamFrame::Traffic(CtlStreamEvent::Data {
                                        payload: TrafficSample {
                                            up_bytes_per_sec: 111,
                                            down_bytes_per_sec: 222,
                                        },
                                    });
                                    let _ = write_ctl_frame(
                                        &mut stream,
                                        &CtlEnvelope::response(
                                            0,
                                            CtlResponse::StreamFrame {
                                                stream_id: sid,
                                                frame,
                                            },
                                        ),
                                        CTL_WRITE_TIMEOUT,
                                    )
                                    .await;
                                    return;
                                }
                                let frame = CtlStreamFrame::Traffic(CtlStreamEvent::Data {
                                    payload: TrafficSample {
                                        up_bytes_per_sec: 333,
                                        down_bytes_per_sec: 444,
                                    },
                                });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                            CtlStreamKind::Memory => {
                                let frame = CtlStreamFrame::Memory(CtlStreamEvent::Data {
                                    payload: MemorySample {
                                        in_use_bytes: 8192,
                                        os_limit_bytes: 65536,
                                    },
                                });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                            CtlStreamKind::Connections => {
                                let resync =
                                    CtlStreamFrame::Connections(CtlStreamEvent::ResyncRequired);
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame: resync,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                                let snap = backend.connections_snapshot().await.unwrap_or_default();
                                let data = CtlStreamFrame::Connections(CtlStreamEvent::Data {
                                    payload: snap,
                                });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame: data,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                            CtlStreamKind::Logs { level } => {
                                let frame = CtlStreamFrame::Logs(CtlStreamEvent::Data {
                                    payload: LogEntry {
                                        timestamp_rfc3339: Some("2025-01-01T00:00:00Z".into()),
                                        level,
                                        message: "stream log line".into(),
                                    },
                                });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                            CtlStreamKind::Dns => {
                                let frame = CtlStreamFrame::Dns(CtlStreamEvent::Data {
                                    payload: DnsQueryRecord {
                                        id: 7,
                                        domain: "dns.example.com".into(),
                                        record_type: "A".into(),
                                        answers: vec!["192.0.2.7".into()],
                                        delay_ms: 9,
                                        cached: false,
                                        route_tag: "PROXY".into(),
                                        timestamp_rfc3339: "2025-01-01T00:00:00Z".into(),
                                    },
                                });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                            CtlStreamKind::Changes => {
                                let frame =
                                    CtlStreamFrame::Changes(CtlStreamEvent::Data { payload: () });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                            CtlStreamKind::Proxies => {
                                let catalog = backend.proxies().await.unwrap_or_default();
                                let frame = CtlStreamFrame::Proxies(CtlStreamEvent::Data {
                                    payload: catalog,
                                });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                            CtlStreamKind::Tailnet => {
                                let status = backend.tailnet_status().await.unwrap_or_default();
                                let frame = CtlStreamFrame::Tailnet(CtlStreamEvent::Data {
                                    payload: status,
                                });
                                let _ = write_ctl_frame(
                                    &mut stream,
                                    &CtlEnvelope::response(
                                        0,
                                        CtlResponse::StreamFrame {
                                            stream_id: sid,
                                            frame,
                                        },
                                    ),
                                    CTL_WRITE_TIMEOUT,
                                )
                                .await;
                            }
                        }

                        // 等待客户端发送 Unsubscribe 或关闭连接。
                        if let Ok(next_env) = read_ctl_frame(&mut stream).await {
                            if let CtlMessage::Request(CtlRequest::Unsubscribe { stream_id }) =
                                next_env.message
                            {
                                stats
                                    .unsubscribed_streams
                                    .lock()
                                    .expect("lock unsub")
                                    .push(stream_id);
                                stats.unsub_notify.notify_waiters();
                            }
                        }
                        return;
                    }

                    let resp = handle_unary(&backend, &profiles, req).await;
                    let _ = write_ctl_frame(
                        &mut stream,
                        &CtlEnvelope::response(req_id, resp),
                        CTL_WRITE_TIMEOUT,
                    )
                    .await;
                });
            }
        });

        Self {
            _dir: dir,
            sock_path,
            stats,
            handle,
        }
    }
}

impl Drop for MockCtlServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn handle_unary(
    backend: &MockBackend,
    profiles: &MockProfileStore,
    req: CtlRequest,
) -> CtlResponse {
    match req {
        CtlRequest::SystemProxyChanged => CtlResponse::Ack,
        CtlRequest::GetCapabilities => CtlResponse::Capabilities(backend.capabilities()),
        CtlRequest::Version => to_resp(backend.version().await, CtlResponse::Version),
        CtlRequest::RuntimeInfo => to_resp(backend.runtime_info().await, CtlResponse::RuntimeInfo),
        CtlRequest::General => to_resp(backend.general().await, CtlResponse::General),
        CtlRequest::PatchGeneral { patch } => to_ack(backend.patch_general(patch).await),
        CtlRequest::ReloadConfig { source } => to_ack(backend.reload_config(source).await),
        CtlRequest::StartEngine => to_ack(backend.start_engine().await),
        CtlRequest::StopEngine => to_ack(backend.stop_engine().await),
        CtlRequest::Proxies => to_resp(backend.proxies().await, CtlResponse::Proxies),
        CtlRequest::SelectProxy { group, proxy } => {
            to_ack(backend.select_proxy(&group, &proxy).await)
        }
        CtlRequest::UnfixProxy { group } => to_ack(backend.unfix_proxy(&group).await),
        CtlRequest::TestProxyDelay {
            proxy,
            url,
            timeout_ms,
        } => to_resp(
            backend.test_proxy_delay(&proxy, &url, timeout_ms).await,
            |delay_ms| CtlResponse::ProxyDelay { delay_ms },
        ),
        CtlRequest::TestGroupDelay {
            group,
            url,
            timeout_ms,
        } => to_resp(
            backend.test_group_delay(&group, &url, timeout_ms).await,
            |delays| CtlResponse::GroupDelays { delays },
        ),
        CtlRequest::ConnectionsSnapshot => to_resp(
            backend.connections_snapshot().await,
            CtlResponse::Connections,
        ),
        CtlRequest::CloseConnection { id } => to_ack(backend.close_connection(&id).await),
        CtlRequest::CloseAllConnections => to_ack(backend.close_all_connections().await),
        CtlRequest::Rules => to_resp(backend.rules().await, CtlResponse::Rules),
        CtlRequest::SetRulesDisabled { toggles } => {
            to_ack(backend.set_rules_disabled(toggles).await)
        }
        CtlRequest::Providers => to_resp(backend.providers().await, CtlResponse::Providers),
        CtlRequest::UpdateProxyProvider { name } => {
            to_ack(backend.update_proxy_provider(&name).await)
        }
        CtlRequest::HealthcheckProxyProvider { name } => {
            to_ack(backend.healthcheck_proxy_provider(&name).await)
        }
        CtlRequest::UpdateRuleProvider { name } => {
            to_ack(backend.update_rule_provider(&name).await)
        }
        CtlRequest::UpdateGeo => to_ack(backend.update_geo().await),
        CtlRequest::DnsQuery { name, record_type } => to_resp(
            backend.dns_query(&name, &record_type).await,
            CtlResponse::DnsQuery,
        ),
        CtlRequest::FlushDnsCache => to_ack(backend.flush_dns_cache().await),
        CtlRequest::FlushFakeipCache => to_ack(backend.flush_fakeip_cache().await),
        CtlRequest::ProbeExitIp | CtlRequest::RefreshExitIp => {
            to_resp(backend.probe_exit_ip().await, CtlResponse::ExitIp)
        }
        CtlRequest::ProbeServiceDelay { target, timeout_ms } => {
            CtlResponse::ServiceProbe(backend.probe_service_delay(&target, timeout_ms).await)
        }
        CtlRequest::LocalIntranetIp => CtlResponse::IntranetIp {
            ip: backend.local_intranet_ip().await,
        },
        CtlRequest::CaptureOverview => to_resp(
            backend.capture_overview().await,
            CtlResponse::CaptureOverview,
        ),
        CtlRequest::RecentDnsQueries { limit } => to_resp(
            backend.recent_dns_queries(limit).await,
            CtlResponse::RecentDnsQueries,
        ),
        CtlRequest::TrafficReport {
            range,
            period_offset,
            bucket_index,
        } => to_resp(
            backend
                .traffic_report_bucket(range, period_offset, bucket_index)
                .await,
            CtlResponse::TrafficReport,
        ),
        CtlRequest::TrafficItemDetail {
            dimension,
            name,
            range,
            period_offset,
            bucket_index,
        } => to_resp(
            backend
                .traffic_item_detail(dimension, &name, range, period_offset, bucket_index)
                .await,
            CtlResponse::TrafficItemDetail,
        ),
        CtlRequest::GeoStatus => to_resp(backend.geo_status().await, CtlResponse::GeoStatus),
        CtlRequest::UpdateGeoItem { kind } => to_ack(backend.update_geo_item(kind).await),
        CtlRequest::SetGeoUrlOverride { kind, url } => to_resp(
            backend.set_geo_url_override(kind, url).await,
            CtlResponse::GeoStatus,
        ),
        CtlRequest::PreviewRuleProvider { name } => to_resp(
            backend.preview_rule_provider(&name).await,
            CtlResponse::RuleSetPreview,
        ),
        CtlRequest::TailnetStatus => {
            to_resp(backend.tailnet_status().await, CtlResponse::TailnetStatus)
        }
        CtlRequest::SetTailnetExitNode { node } => {
            to_ack(backend.set_tailnet_exit_node(node.as_deref()).await)
        }
        CtlRequest::TailnetConfig => {
            to_resp(backend.tailnet_config().await, CtlResponse::TailnetConfig)
        }
        CtlRequest::UpdateTailnetConfig { update } => to_resp(
            backend.update_tailnet_config(update).await,
            CtlResponse::TailnetConfig,
        ),
        CtlRequest::TailnetLogin => to_ack(backend.tailnet_login().await),
        CtlRequest::TailnetLogout => to_ack(backend.tailnet_logout().await),
        CtlRequest::TailnetPing { addr, timeout_ms } => to_resp(
            backend.tailnet_ping(&addr, timeout_ms).await,
            CtlResponse::TailnetPing,
        ),
        CtlRequest::MitmStatus => to_resp(backend.mitm_status().await, CtlResponse::MitmStatus),
        CtlRequest::MitmConfig => to_resp(backend.mitm_config().await, CtlResponse::MitmConfig),
        CtlRequest::UpdateMitmConfig { config } => to_resp(
            backend.update_mitm_config(config).await,
            CtlResponse::MitmConfig,
        ),
        CtlRequest::MitmValidateHostnames { hostnames } => to_resp(
            backend.mitm_validate_hostnames(hostnames).await,
            CtlResponse::MitmValidationIssues,
        ),
        CtlRequest::MitmTrustCheck => to_resp(
            backend.mitm_trust_check().await,
            CtlResponse::MitmTrustCheck,
        ),
        CtlRequest::MitmExportCa { path } => to_resp(backend.mitm_export_ca(&path).await, |path| {
            CtlResponse::MitmExportedCa { path }
        }),
        CtlRequest::MitmModules => to_resp(backend.mitm_modules().await, CtlResponse::MitmModules),
        CtlRequest::MitmFetchModule { name } => {
            match backend.mitm_fetch_module(name.as_deref()).await {
                Ok(()) => CtlResponse::Ack,
                Err(err) => CtlResponse::Error(err.into()),
            }
        }
        CtlRequest::MitmRunScript { name } => to_resp(
            backend.mitm_run_script(&name).await,
            CtlResponse::MitmScriptOutput,
        ),
        CtlRequest::MitmExchangeDetail { id } => {
            to_resp(backend.mitm_exchange_detail(id).await, |d| {
                CtlResponse::MitmExchangeDetail(d.map(Box::new))
            })
        }
        CtlRequest::MitmExchangeBody { id, response } => to_resp(
            backend.mitm_exchange_body(id, response).await,
            CtlResponse::MitmExchangeBody,
        ),
        CtlRequest::SetMitmCapture { enabled } => to_ack(backend.set_mitm_capture(enabled).await),
        CtlRequest::MitmGenerateCa => {
            to_resp(backend.mitm_generate_ca().await, CtlResponse::MitmCa)
        }
        CtlRequest::GetDaemonSettings => {
            to_resp(backend.daemon_settings().await, CtlResponse::DaemonSettings)
        }
        CtlRequest::ChangeDaemonSetting { change } => to_resp(
            backend.change_daemon_setting(change).await,
            CtlResponse::DaemonSettings,
        ),
        CtlRequest::SetDaemonSettings { settings } => {
            to_ack(backend.set_daemon_settings(settings).await)
        }
        CtlRequest::CoreMemoryDetail => to_resp(backend.core_memory_detail().await, |detail| {
            CtlResponse::CoreMemoryDetail(Box::new(detail))
        }),
        CtlRequest::ReleaseCoreMemory => to_ack(backend.release_core_memory().await),
        CtlRequest::BackupExport { request } => to_resp(
            backend.export_backup(request).await,
            CtlResponse::BackupExported,
        ),
        CtlRequest::BackupInspect { path } => to_resp(
            backend.inspect_backup(&path).await,
            CtlResponse::BackupInspected,
        ),
        CtlRequest::BackupRestore { request } => to_resp(
            backend.restore_backup(request).await,
            CtlResponse::BackupRestored,
        ),
        CtlRequest::ProfileUpdateBatch { ids } => to_resp(
            profiles.update_profiles(&ids).await,
            CtlResponse::ProfileUpdateBatch,
        ),
        CtlRequest::ProfileNodeSyncGet { id } => to_resp(
            profiles.node_sync_view(&id, None).await,
            CtlResponse::ProfileNodeSyncView,
        ),
        CtlRequest::ProfileNodeSyncPreview { id, sources } => to_resp(
            profiles.node_sync_view(&id, Some(sources)).await,
            CtlResponse::ProfileNodeSyncView,
        ),
        CtlRequest::ProfileNodeSyncSources {
            source,
            offset,
            limit,
        } => to_resp(
            profiles.node_sync_sources(source, offset, limit).await,
            CtlResponse::ProfileNodeSyncSources,
        ),
        CtlRequest::ProfileNodeSyncSave { id, edit } => to_resp(
            profiles.save_node_sync(&id, edit).await,
            CtlResponse::ProfileNodeSyncResult,
        ),
        CtlRequest::ProfileNodeSyncRun { id, local } => to_resp(
            profiles.run_node_sync(&id, local).await,
            CtlResponse::ProfileNodeSyncResult,
        ),
        CtlRequest::ProfileList => to_resp(profiles.list_profiles().await, CtlResponse::Profiles),
        CtlRequest::ProfileImportUrl { name, url } => {
            to_resp(profiles.import_url(&name, &url).await, CtlResponse::Profile)
        }
        CtlRequest::ProfileImportLocalFile { name, path } => to_resp(
            profiles.import_local_file(&name, &path).await,
            CtlResponse::Profile,
        ),
        CtlRequest::ProfileUpdate { id } => {
            to_resp(profiles.update_profile(&id).await, CtlResponse::Profile)
        }
        CtlRequest::ProfileDeletePreview { id } => to_resp(
            profiles.deletion_impact(&id).await,
            CtlResponse::ProfileDeleteImpact,
        ),
        CtlRequest::ProfileDeleteConfirmed { id, version } => {
            to_ack(profiles.delete_profile_checked(&id, Some(version)).await)
        }
        CtlRequest::ProfileDelete { id } => to_ack(profiles.delete_profile(&id).await),
        CtlRequest::ProfileValidate { id } => to_resp(
            profiles.validate_profile(&id).await,
            CtlResponse::ProfileValidation,
        ),
        CtlRequest::ProfileActivate { id } => match profiles.activate_profile(&id, backend).await {
            Ok((source, report)) => CtlResponse::ActiveConfig { source, report },
            Err(err) => CtlResponse::Error(err.into()),
        },
        CtlRequest::ProfileBuildActiveConfig { id } => {
            match profiles.build_active_config(&id).await {
                Ok((source, report)) => CtlResponse::ActiveConfig { source, report },
                Err(err) => CtlResponse::Error(err.into()),
            }
        }
        CtlRequest::ProfileUpdateMeta { id, patch } => to_resp(
            profiles.update_profile_meta(&id, patch).await,
            CtlResponse::Profile,
        ),
        CtlRequest::ProfileReorder { ordered_ids } => to_resp(
            profiles.reorder_profiles(&ordered_ids).await,
            CtlResponse::Profiles,
        ),
        CtlRequest::ProfileExtension { id, content } => to_resp(
            profiles.profile_extension(&id, content).await,
            CtlResponse::ProfileText,
        ),
        CtlRequest::ProfileSaveExtension {
            id,
            expected,
            content,
        } => to_resp(
            profiles
                .save_profile_extension_checked(&id, expected, content)
                .await,
            CtlResponse::ProfileText,
        ),
        CtlRequest::ProfileLinks { id } => {
            to_resp(profiles.profile_links(&id).await, CtlResponse::ProfileText)
        }
        CtlRequest::ProfilePreview { id } => to_resp(
            profiles.preview_profile(&id).await,
            CtlResponse::ProfilePreview,
        ),
        CtlRequest::ProfileExportYaml { id, path } => to_resp(
            profiles.export_profile_yaml(&id, &path).await,
            CtlResponse::ProfileExported,
        ),
        CtlRequest::GetConfigOverrides => to_resp(backend.config_overrides().await, |v| {
            CtlResponse::ConfigOverrides(Box::new(v))
        }),
        CtlRequest::SaveConfigOverrides { overrides } => {
            to_resp(backend.save_config_overrides(*overrides).await, |v| {
                CtlResponse::ConfigOverrideSaved(Box::new(v))
            })
        }
        CtlRequest::ImportProviderYaml { raw_yaml } => {
            to_resp(backend.import_provider_yaml(raw_yaml).await, |v| {
                CtlResponse::ConfigOverrideSaved(Box::new(v))
            })
        }
        CtlRequest::SaveRawOverridesYaml { raw_yaml, expected } => {
            let saved = match expected {
                Some(prev) => backend.save_raw_overrides_checked(prev, raw_yaml).await,
                None => backend.save_raw_overrides_yaml(raw_yaml).await,
            };
            to_resp(saved, |v| CtlResponse::ConfigOverrideSaved(Box::new(v)))
        }
        CtlRequest::Subscribe { .. } | CtlRequest::Unsubscribe { .. } => {
            CtlResponse::Error(BackendError::Unsupported("unexpected stream control").into())
        }
    }
}

fn to_resp<T, F>(res: Result<T, BackendError>, wrap: F) -> CtlResponse
where
    F: FnOnce(T) -> CtlResponse,
{
    match res {
        Ok(v) => wrap(v),
        Err(err) => CtlResponse::Error(err.into()),
    }
}

fn to_ack(res: Result<(), BackendError>) -> CtlResponse {
    match res {
        Ok(()) => CtlResponse::Ack,
        Err(err) => CtlResponse::Error(err.into()),
    }
}

#[tokio::test]
async fn unary_rpc_capabilities_errors_and_profile_store_proxy() -> Result<(), BackendError> {
    let mut custom_caps = BackendCapabilities::daemon_native();
    custom_caps.supports_mitm = false;
    let server = MockCtlServer::start("unary", custom_caps, false).await;

    let backend = DaemonBackend::connect(DaemonBackendConfig {
        socket_path: server.sock_path.clone(),
        request_timeout_ms: 3000,
        fallback_capabilities: BackendCapabilities::default(),
    })
    .await?;

    // 协商后必须以服务端下发的真实能力集为准。
    assert_eq!(backend.capabilities(), custom_caps);

    // 基础控制面与路线 2 新增 RPC
    assert_eq!(backend.version().await?.version, "mock");
    let runtime = backend.runtime_info().await?;
    assert_eq!(runtime.engine_state, "running");
    assert_eq!(runtime.started_at_unix, Some(1_700_000_000));

    backend.stop_engine().await?;
    let stopped_runtime = backend.runtime_info().await?;
    assert_eq!(stopped_runtime.engine_state, "stopped");
    assert_eq!(stopped_runtime.started_at_unix, None);

    backend.start_engine().await?;
    let restarted_runtime = backend.runtime_info().await?;
    assert_eq!(restarted_runtime.engine_state, "running");

    // 守护进程运行设置（订阅自动更新间隔）读写 RPC
    let initial_settings = backend.daemon_settings().await?;
    assert_eq!(initial_settings.subscription_update_interval_secs, 0);
    let updated_settings = DaemonSettings {
        subscription_update_interval_secs: 21_600,
        ..DaemonSettings::default()
    };
    backend.set_daemon_settings(updated_settings).await?;
    assert_eq!(backend.daemon_settings().await?, updated_settings);
    let mem_detail_before = backend.core_memory_detail().await?;
    assert!(mem_detail_before.rss_bytes > 0);
    backend.release_core_memory().await?;
    let mem_detail_after = backend.core_memory_detail().await?;
    assert!(mem_detail_after.rss_bytes <= mem_detail_before.rss_bytes);
    assert_eq!(restarted_runtime.engine_state, "running");
    assert!(restarted_runtime.started_at_unix.is_some());

    backend
        .patch_general(GeneralPatch {
            mode: Some(TunnelMode::Global),
            ..GeneralPatch::default()
        })
        .await?;
    assert_eq!(backend.general().await?.mode, TunnelMode::Global);

    backend.select_proxy("PROXY", "JP-01").await?;
    assert_eq!(
        backend
            .proxies()
            .await?
            .group("PROXY")
            .unwrap()
            .now
            .as_deref(),
        Some("JP-01")
    );
    backend.unfix_proxy("AUTO").await?;
    assert_eq!(
        backend
            .test_proxy_delay("HK-01", "https://example.com", 5000)
            .await?,
        32
    );
    let group_delays = backend
        .test_group_delay("AUTO", "https://example.com", 5000)
        .await?;
    assert_eq!(group_delays.get("JP-01"), Some(&18));

    assert_eq!(backend.connections_snapshot().await?.connections.len(), 1);
    backend.close_connection("conn-1").await?;
    assert!(backend.connections_snapshot().await?.connections.is_empty());
    backend.close_all_connections().await?;

    assert_eq!(backend.rules().await?.len(), 1);
    backend
        .set_rules_disabled(HashMap::from([(0, true)]))
        .await?;
    assert!(backend.rules().await?[0].disabled);

    let providers = backend.providers().await?;
    backend
        .update_proxy_provider(&providers.proxies[0].name)
        .await?;
    backend
        .healthcheck_proxy_provider(&providers.proxies[0].name)
        .await?;
    backend
        .update_rule_provider(&providers.rules[0].name)
        .await?;
    backend.update_geo().await?;
    let dns = backend.dns_query("example.com", "A").await?;
    assert_eq!(dns.answers[0].data, "192.0.2.1");
    backend.flush_dns_cache().await?;
    backend.flush_fakeip_cache().await?;

    // 探针与路线 2 扩展方法
    assert_eq!(backend.probe_exit_ip().await?.ip, "203.0.113.42");
    assert_eq!(backend.refresh_exit_ip().await?.ip, "203.0.113.42");
    assert_eq!(
        backend.local_intranet_ip().await.as_deref(),
        Some("192.0.2.10")
    );
    let svc = backend
        .probe_service_delay(
            &ServiceProbeTarget {
                name: "Google".into(),
                url: "https://www.google.com/generate_204".into(),
            },
            5000,
        )
        .await;
    assert!(svc.ok && svc.delay_ms == Some(42));

    assert_eq!(backend.capture_overview().await?.http_requests, 12);
    assert_eq!(backend.recent_dns_queries(5).await?.len(), 1);
    assert_eq!(
        backend.traffic_report(TrafficRange::Week, -1).await?.range,
        TrafficRange::Week
    );
    backend.set_tailnet_exit_node(Some("peer-1")).await?;
    assert_eq!(
        backend.tailnet_status().await?.exit_node.as_deref(),
        Some("peer-1")
    );

    // 服务端关闭 supports_mitm 时，相关错误应无损透传。
    assert!(matches!(
        backend.set_mitm_capture(true).await,
        Err(BackendError::Unsupported("mitm capture"))
    ));
    assert!(matches!(
        backend.mitm_generate_ca().await,
        Err(BackendError::Unsupported("mitm ca generation"))
    ));

    // ProfileStore 远程代理全部 7 个方法
    let store = backend.profile_store();
    assert!(store.list_profiles().await?.is_empty());
    let remote = store
        .import_url("Main", "https://example.com/sub.yaml")
        .await?;
    let local = store
        .import_local_file("Local", Path::new("sample.yaml"))
        .await?;
    assert_eq!(store.list_profiles().await?.len(), 2);
    let updated = store.update_profile(&remote.id).await?;
    assert!(updated.updated_at_rfc3339.is_some());
    let report = store.validate_profile(&remote.id).await?;
    assert!(!report.has_warnings());
    let (source, active_report) = store.build_active_config(&remote.id).await?;
    assert_eq!(
        source,
        ConfigReloadSource::Path("runtime/active.yaml".into())
    );
    assert!(!active_report.has_warnings());
    backend.reload_config(source).await?;
    let (_, report) = store.activate_profile(&remote.id, &backend).await?;
    assert!(!report.has_warnings());
    let mut changes = backend.subscribe_changes().await?;
    assert!(matches!(changes.recv().await, Some(StreamEvent::Data(()))));
    store.delete_profile(&local.id).await?;
    assert_eq!(store.list_profiles().await?.len(), 1);

    Ok(())
}

#[tokio::test]
async fn all_seven_streams_resync_reconnect_and_unsubscribe_on_drop() -> Result<(), BackendError> {
    let server = MockCtlServer::start("streams", BackendCapabilities::daemon_native(), true).await;
    let backend = DaemonBackend::connect(DaemonBackendConfig {
        socket_path: server.sock_path.clone(),
        request_timeout_ms: 3000,
        ..DaemonBackendConfig::default()
    })
    .await?;

    // 1. Traffic 流：首次收帧后服务端断开 -> 客户端自动上报 Reconnecting 并重连恢复收帧。
    let mut traffic = backend.subscribe_traffic().await?;
    let first = timeout(Duration::from_secs(2), traffic.recv())
        .await
        .expect("first traffic frame timeout");
    assert_eq!(
        first,
        Some(StreamEvent::Data(TrafficSample {
            up_bytes_per_sec: 111,
            down_bytes_per_sec: 222,
        }))
    );

    let reconnecting = timeout(Duration::from_secs(2), traffic.recv())
        .await
        .expect("reconnecting event timeout");
    assert!(matches!(
        reconnecting,
        Some(StreamEvent::Reconnecting { attempt: 1, .. })
    ));

    assert_eq!(
        timeout(Duration::from_secs(3), traffic.recv())
            .await
            .expect("resync timeout"),
        Some(StreamEvent::ResyncRequired)
    );
    let recovered = timeout(Duration::from_secs(3), traffic.recv())
        .await
        .expect("recovered traffic frame timeout");
    assert_eq!(
        recovered,
        Some(StreamEvent::Data(TrafficSample {
            up_bytes_per_sec: 333,
            down_bytes_per_sec: 444,
        }))
    );

    // Drop 后应立即向服务端发送 Unsubscribe。
    drop(traffic);
    timeout(Duration::from_secs(2), server.stats.unsub_notify.notified())
        .await
        .expect("expected unsubscribe after dropping traffic subscription");
    assert!(
        !server
            .stats
            .unsubscribed_streams
            .lock()
            .expect("lock unsub")
            .is_empty()
    );

    // 2. 其余 6 条流（Memory / Connections含ResyncRequired / Logs / Dns / Proxies / Tailnet）
    let mut mem = backend.subscribe_memory().await?;
    assert_eq!(
        timeout(Duration::from_secs(2), mem.recv()).await.unwrap(),
        Some(StreamEvent::Data(MemorySample {
            in_use_bytes: 8192,
            os_limit_bytes: 65536,
        }))
    );
    drop(mem);

    let mut conns = backend.subscribe_connections().await?;
    assert_eq!(
        timeout(Duration::from_secs(2), conns.recv()).await.unwrap(),
        Some(StreamEvent::ResyncRequired)
    );
    assert!(matches!(
        timeout(Duration::from_secs(2), conns.recv()).await.unwrap(),
        Some(StreamEvent::Data(snap)) if snap.connections.len() == 1
    ));
    drop(conns);

    let mut logs = backend.subscribe_logs(LogLevel::Warning).await?;
    assert!(matches!(
        timeout(Duration::from_secs(2), logs.recv()).await.unwrap(),
        Some(StreamEvent::Data(entry)) if entry.level == LogLevel::Warning && entry.message == "stream log line"
    ));
    drop(logs);

    let mut dns = backend.subscribe_dns().await?;
    assert!(matches!(
        timeout(Duration::from_secs(2), dns.recv()).await.unwrap(),
        Some(StreamEvent::Data(rec)) if rec.domain == "dns.example.com"
    ));
    drop(dns);

    let mut proxies = backend.subscribe_proxies().await?;
    assert!(matches!(
        timeout(Duration::from_secs(2), proxies.recv()).await.unwrap(),
        Some(StreamEvent::Data(cat)) if !cat.groups.is_empty()
    ));
    drop(proxies);

    let mut tailnet = backend.subscribe_tailnet().await?;
    assert!(matches!(
        timeout(Duration::from_secs(2), tailnet.recv()).await.unwrap(),
        Some(StreamEvent::Data(st)) if st.state == TailnetState::Running
    ));
    drop(tailnet);

    Ok(())
}

#[tokio::test]
async fn connect_reports_unreachable_and_fallback_uses_default_caps() {
    let missing = ScopedSocketDir::new("missing");
    let cfg = DaemonBackendConfig {
        socket_path: missing.sock.clone(),
        request_timeout_ms: 500,
        fallback_capabilities: BackendCapabilities::daemon_native(),
    };
    let err = DaemonBackend::connect(cfg.clone())
        .await
        .err()
        .expect("missing socket must fail connect");
    assert!(matches!(err, BackendError::Unreachable { .. }));

    let fallback = DaemonBackend::connect_or_fallback(cfg).await;
    assert_eq!(
        fallback.capabilities(),
        BackendCapabilities::daemon_native()
    );
}

#[tokio::test]
async fn slow_operations_use_dedicated_timeout_separate_from_fast_unary_rpcs()
-> Result<(), BackendError> {
    let dir = ScopedSocketDir::new("slow-timeout");
    let sock_path = dir.sock.clone();
    let listener = UnixListener::bind(&sock_path).expect("bind delayed mock ctl.sock");
    let server_delay = Arc::new(AtomicU64::new(200));
    let delay_for_task = Arc::clone(&server_delay);

    let handle = tokio::spawn(async move {
        let backend = MockBackend::with_daemon_sample_data();
        let profiles = MockProfileStore::new();
        while let Ok((mut stream, _)) = listener.accept().await {
            let backend = backend.clone();
            let profiles = profiles.clone();
            let delay = Arc::clone(&delay_for_task);
            tokio::spawn(async move {
                let Ok(env) = read_ctl_frame(&mut stream).await else {
                    return;
                };
                let req_id = env.id;
                let CtlMessage::Request(req) = env.message else {
                    return;
                };
                let ms = delay.load(Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(ms)).await;

                let sample_profile = ProfileEntry {
                    id: "p-slow".into(),
                    name: "Slow Profile".into(),
                    source_url: Some("https://example.com/sub.yaml".into()),
                    updated_at_rfc3339: Some("2025-01-01T00:00:00Z".into()),
                    active: true,
                    subscription_info: None,
                    auto_update: None,
                    auto_update_interval_minutes: None,
                    has_age_key: false,
                };
                let resp = match req {
                    CtlRequest::GetCapabilities => {
                        CtlResponse::Capabilities(backend.capabilities())
                    }
                    CtlRequest::Version => CtlResponse::Version(CoreVersion {
                        version: "mock".into(),
                        meta: true,
                    }),
                    CtlRequest::General => {
                        CtlResponse::General(backend.general().await.unwrap_or_default())
                    }
                    CtlRequest::Proxies => {
                        CtlResponse::Proxies(backend.proxies().await.unwrap_or_default())
                    }
                    CtlRequest::ProfileList => {
                        CtlResponse::Profiles(profiles.list_profiles().await.unwrap_or_default())
                    }
                    CtlRequest::ProfileImportUrl { .. }
                    | CtlRequest::ProfileImportLocalFile { .. }
                    | CtlRequest::ProfileUpdate { .. } => CtlResponse::Profile(sample_profile),
                    CtlRequest::ProfileValidate { .. } => {
                        CtlResponse::ProfileValidation(ProfileValidationReport::default())
                    }
                    CtlRequest::ProfileBuildActiveConfig { .. } => CtlResponse::ActiveConfig {
                        source: ConfigReloadSource::Path("runtime/active.yaml".into()),
                        report: ProfileValidationReport::default(),
                    },
                    CtlRequest::ReloadConfig { .. }
                    | CtlRequest::UpdateProxyProvider { .. }
                    | CtlRequest::HealthcheckProxyProvider { .. }
                    | CtlRequest::UpdateRuleProvider { .. }
                    | CtlRequest::UpdateGeo
                    | CtlRequest::ProfileDelete { .. } => CtlResponse::Ack,
                    other => CtlResponse::Error(
                        BackendError::Protocol {
                            message: format!("unexpected request: {other:?}"),
                        }
                        .into(),
                    ),
                };
                let _ = write_ctl_frame(
                    &mut stream,
                    &CtlEnvelope::response(req_id, resp),
                    CTL_WRITE_TIMEOUT,
                )
                .await;
            });
        }
    });

    // 1. 服务端耗时 200ms：快超时 80ms 必然超时，慢超时 600ms 应全部成功。
    let backend = DaemonBackend::new(DaemonBackendConfig {
        socket_path: sock_path.clone(),
        request_timeout_ms: 80,
        ..DaemonBackendConfig::default()
    })
    .with_slow_request_timeout_ms(600);
    let store = backend.profile_store();

    assert_eq!(
        backend.version().await.unwrap_err(),
        BackendError::Timeout { timeout_ms: 80 }
    );
    assert_eq!(
        backend.general().await.unwrap_err(),
        BackendError::Timeout { timeout_ms: 80 }
    );
    assert_eq!(
        backend.proxies().await.unwrap_err(),
        BackendError::Timeout { timeout_ms: 80 }
    );
    assert_eq!(
        store.list_profiles().await.unwrap_err(),
        BackendError::Timeout { timeout_ms: 80 }
    );
    assert_eq!(
        store.delete_profile("p-slow").await.unwrap_err(),
        BackendError::Timeout { timeout_ms: 80 }
    );

    backend
        .reload_config(ConfigReloadSource::Path("runtime/active.yaml".into()))
        .await?;
    backend.update_proxy_provider("nodes").await?;
    backend.healthcheck_proxy_provider("nodes").await?;
    backend.update_rule_provider("rules").await?;
    backend.update_geo().await?;
    let _ = store
        .import_url("slow", "https://example.com/sub.yaml")
        .await?;
    let _ = store
        .import_local_file("slow", Path::new("sample.yaml"))
        .await?;
    let _ = store.update_profile("p-slow").await?;
    let _ = store.validate_profile("p-slow").await?;
    let _ = store.build_active_config("p-slow").await?;

    // 2. 服务端耗时超过慢超时（320ms > 120ms）：应返回慢超时数值而非快超时数值。
    server_delay.store(320, Ordering::Relaxed);
    let tight_slow = DaemonBackend::new(DaemonBackendConfig {
        socket_path: sock_path,
        request_timeout_ms: 80,
        ..DaemonBackendConfig::default()
    })
    .with_slow_request_timeout_ms(120);
    let tight_store = tight_slow.profile_store();

    assert_eq!(
        tight_slow
            .reload_config(ConfigReloadSource::Path("runtime/active.yaml".into()))
            .await
            .unwrap_err(),
        BackendError::Timeout { timeout_ms: 120 }
    );
    assert_eq!(
        tight_store.update_profile("p-slow").await.unwrap_err(),
        BackendError::Timeout { timeout_ms: 120 }
    );

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn config_overrides_rpc_roundtrip_and_port_conflict_rejection() -> Result<(), BackendError> {
    let server =
        MockCtlServer::start("overrides", BackendCapabilities::daemon_native(), false).await;
    let backend = DaemonBackend::connect(DaemonBackendConfig {
        socket_path: server.sock_path.clone(),
        request_timeout_ms: 3000,
        fallback_capabilities: BackendCapabilities::default(),
    })
    .await?;

    let mut cfg = backend.config_overrides().await?;
    cfg.general.mixed_port = Some(7890);
    cfg.general.unified_delay = Some(true);
    cfg.network.routing_mark = Some(6666);
    cfg.tun.mtu = Some(1500);
    cfg.dns.enable = Some(true);
    cfg.sniffer.enable = Some(true);
    cfg.ntp.enable = Some(true);

    let saved = backend.save_config_overrides(cfg.clone()).await?;
    assert!(saved.reload_applied);
    assert_eq!(saved.overrides.general.mixed_port, Some(7890));
    assert_eq!(saved.overrides.network.routing_mark, Some(6666));

    // 端口冲突应被明确拒绝
    let mut bad = saved.overrides.clone();
    bad.general.socks_port = Some(7890);
    let err = backend
        .save_config_overrides(bad)
        .await
        .expect_err("port conflict must be rejected");
    assert!(matches!(err, BackendError::Rejected { .. }));

    let raw_saved = backend
        .save_raw_overrides_yaml("mixed-port: 7895\n".into())
        .await?;
    assert!(raw_saved.overrides.raw_yaml.contains("7895"));
    Ok(())
}

#[tokio::test]
async fn node_sync_rpc_roundtrip_and_legacy_update_fallback() -> Result<(), BackendError> {
    for supported in [true, false] {
        let caps = BackendCapabilities {
            supports_node_sync: supported,
            ..BackendCapabilities::daemon_native()
        };
        let server = MockCtlServer::start("sync", caps, false).await;
        let client = DaemonProfileStore::new(server.sock_path.clone(), Duration::from_secs(3));
        let a = client.import_url("A", "https://example.com/feed").await?;
        let l = client
            .import_local_file("L", std::path::Path::new("local.yaml"))
            .await?;
        let batch = client
            .update_profiles(&[a.id.clone(), a.id.clone()])
            .await?;
        assert_eq!(batch.sources.len(), 1);
        assert!(batch.sources[0].error.is_none());
        if !supported {
            assert!(matches!(
                client.node_sync_view(&l.id, None).await,
                Err(BackendError::Unsupported(_))
            ));
            assert_eq!(client.list_profiles().await?.len(), 2);
            continue;
        }
        let sources = client.node_sync_sources(None, 0, 20).await?;
        assert_eq!(sources.sources[0].id, a.id);
        assert_eq!(client.node_sync_view(&l.id, None).await?.id, l.id);
        let preview = client
            .node_sync_view(&l.id, Some(vec![a.id.clone()]))
            .await?;
        let edit = cordtui_domain::NodeSyncEdit {
            version: preview.version,
            sync: preview.sync,
            confirm_unlink: false,
        };
        let result = client.save_node_sync(&l.id, edit.clone()).await?;
        assert_eq!(result.view.sync.sources, [a.id]);
        assert!(matches!(
            client.save_node_sync(&l.id, edit).await,
            Err(BackendError::Rejected {
                status: Some(409),
                ..
            })
        ));
        assert_eq!(client.run_node_sync(&l.id, None).await?.view, result.view);
    }
    Ok(())
}
