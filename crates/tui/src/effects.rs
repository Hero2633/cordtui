//! 异步副作用执行器（`EffectExecutor`）与按需流生命周期管理。
//! 所有网络/子进程/订阅/探针调用全部在后台 `tokio` 任务执行，主线程零阻塞。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cordtui_domain::{
    BackendError, CoreBackend, LogLevel, ProfileStore, StreamEvent, StreamSubscription,
    SystemProxyController, TrafficRange,
};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::debug;

use crate::TuiConfig;
use crate::action::{BackendEvent, Effect, Tab, ToolsSubpage};

/// 当配置未提供自定义探测端点时使用的 RFC 2606 占位探测 URL。
pub const FALLBACK_DELAY_TEST_URL: &str = "https://example.com/generate_204";

struct ActiveStream {
    stop: CancellationToken,
    handle: JoinHandle<()>,
}

impl ActiveStream {
    fn stop_now(self) -> JoinHandle<()> {
        self.stop.cancel();
        self.handle.abort();
        self.handle
    }
}

#[derive(Default)]
struct StreamRegistry {
    changes: Option<ActiveStream>,
    traffic: Option<ActiveStream>,
    memory: Option<ActiveStream>,
    connections: Option<ActiveStream>,
    logs: Option<(LogLevel, ActiveStream)>,
    dns: Option<ActiveStream>,
    proxies: Option<ActiveStream>,
    tailnet: Option<ActiveStream>,
    exit_cancel: Option<CancellationToken>,
    group_delay_cancel: Option<CancellationToken>,
}

struct PreferenceWriter {
    send: tokio::sync::watch::Sender<Option<crate::preferences::Preferences>>,
    task: JoinHandle<Result<(), String>>,
}

type ControlOperation = std::pin::Pin<Box<dyn Future<Output = ()> + Send>>;

struct ControlWriter {
    tx: mpsc::Sender<ControlOperation>,
    task: JoinHandle<()>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Read {
    General,
    Proxies,
    Profiles,
    ProfileDocument,
    ProviderPreview,
    ProviderTimer,
    QueueNotice,
    FormNotice,
    OverrideNotice,
    Deletion,
    NodeSync,
    Settings,
    Overrides,
    Runtime,
    SystemProxy,
    Rules,
    Providers,
    Connections,
    Dns,
    Capture,
}

/// 驱动 `CoreBackend`、可选 `ProfileStore` 与可选 `SystemProxyController` 执行副作用并通过有界通道回流 `BackendEvent`。
pub struct EffectExecutor {
    backend: Arc<dyn CoreBackend>,
    profiles: Option<Arc<dyn ProfileStore>>,
    sysproxy: Option<Arc<dyn SystemProxyController>>,
    config: TuiConfig,
    event_tx: mpsc::Sender<BackendEvent>,
    root_cancel: CancellationToken,
    streams: Arc<Mutex<StreamRegistry>>,
    preference_writer: std::sync::OnceLock<PreferenceWriter>,
    control_writer: std::sync::OnceLock<ControlWriter>,
    downloads: std::sync::OnceLock<ControlWriter>,
    reads: Mutex<std::collections::HashMap<Read, JoinHandle<()>>>,
}

impl EffectExecutor {
    pub fn new(
        backend: Arc<dyn CoreBackend>,
        profiles: Option<Arc<dyn ProfileStore>>,
        config: TuiConfig,
        event_tx: mpsc::Sender<BackendEvent>,
    ) -> Self {
        Self {
            backend,
            profiles,
            sysproxy: None,
            config,
            event_tx,
            root_cancel: CancellationToken::new(),
            preference_writer: Default::default(),
            control_writer: Default::default(),
            downloads: Default::default(),
            reads: Default::default(),
            streams: Arc::new(Mutex::new(StreamRegistry::default())),
        }
    }

    /// 注入可选的操作系统代理控制器（未挂载时系统代理开关会给出友好拒绝提示）。
    pub fn with_sysproxy(mut self, sysproxy: Option<Arc<dyn SystemProxyController>>) -> Self {
        self.sysproxy = sysproxy;
        self
    }

    /// 常驻配置通知与流量流，切页期间仍保留趋势和累计值。
    pub fn start_core_streams(&self) {
        let mut guard = self.streams.lock().unwrap_or_else(|e| e.into_inner());
        if guard.changes.is_none() {
            guard.changes = Some(self.spawn_changes_stream());
        }
        if guard.traffic.is_none() {
            guard.traffic = Some(self.spawn_traffic_stream());
        }
    }

    /// 停止全部后台流与测速任务（退出 TUI 时调用）。
    pub fn shutdown(&self) {
        self.root_cancel.cancel();
        for (_, task) in self.reads.lock().unwrap_or_else(|e| e.into_inner()).drain() {
            task.abort();
        }
        let mut guard = self.streams.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = guard.changes.take() {
            s.stop_now();
        }
        if let Some(s) = guard.traffic.take() {
            s.stop_now();
        }
        if let Some(s) = guard.memory.take() {
            s.stop_now();
        }
        if let Some(s) = guard.connections.take() {
            s.stop_now();
        }
        if let Some((_, s)) = guard.logs.take() {
            s.stop_now();
        }
        if let Some(s) = guard.dns.take() {
            s.stop_now();
        }
        if let Some(s) = guard.proxies.take() {
            s.stop_now();
        }
        if let Some(s) = guard.tailnet.take() {
            s.stop_now();
        }
        if let Some(cancel) = guard.group_delay_cancel.take() {
            cancel.cancel();
        }
    }

    // 关闭最后一个发送端后，watch 仍会交付未处理的最终快照。
    pub(crate) async fn finish_preferences(mut self) -> std::io::Result<()> {
        let writes = [self.control_writer.take(), self.downloads.take()]
            .map(|writer| writer.map(|ControlWriter { task, .. }| task));
        if let Some(PreferenceWriter { send, task }) = self.preference_writer.take() {
            drop(send);
            task.await
                .map_err(std::io::Error::other)?
                .map_err(std::io::Error::other)?;
        }
        for task in writes.into_iter().flatten() {
            tokio::time::timeout(std::time::Duration::from_secs(3), task)
                .await
                .map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "Pending changes are unconfirmed. Check status after reconnecting",
                    )
                })?
                .map_err(std::io::Error::other)?;
        }
        Ok(())
    }

    // 同类快照只消费最近一次请求，避免较慢的旧响应覆盖新状态。
    fn latest(&self, kind: Read, op: impl Future<Output = ()> + Send + 'static) {
        let mut reads = self.reads.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(task) = reads.remove(&kind) {
            task.abort();
        }
        reads.insert(kind, tokio::spawn(op));
    }

    // 按操作顺序提交。多个独立 spawn 的调度顺序不能用来判断用户最后选择了哪个节点。
    fn write(&self, op: impl Future<Output = ()> + Send + 'static) {
        if !Self::enqueue(&self.control_writer, op) {
            self.report_full(false);
        }
    }

    fn full_error() -> BackendError {
        BackendError::Rejected {
            status: None,
            code: Some("queue_full".into()),
            message: "Control queue full".into(),
        }
    }

    fn form_write(&self, failure: BackendEvent, op: impl Future<Output = ()> + Send + 'static) {
        if !Self::enqueue(&self.control_writer, op) {
            self.form_failure(failure);
        }
    }

    fn form_failure(&self, failure: BackendEvent) {
        let tx = self.event_tx.clone();
        self.latest(Read::FormNotice, async move {
            let _ = tx.send(failure).await;
        });
    }

    fn write_overrides(&self, op: impl Future<Output = ()> + Send + 'static) {
        if !Self::enqueue(&self.control_writer, op) {
            self.report_full(true);
        }
    }

    // 写队列和事件队列可能同时已满。每类只保留一个待发送通知，不能误解锁另一项保存。
    fn report_full(&self, overrides: bool) {
        let tx = self.event_tx.clone();
        let (kind, event) = if overrides {
            (Read::OverrideNotice, BackendEvent::OverridesQueueFull)
        } else {
            (Read::QueueNotice, BackendEvent::ControlQueueFull)
        };
        self.latest(kind, async move {
            let _ = tx.send(event).await;
        });
    }

    fn enqueue(
        queue: &std::sync::OnceLock<ControlWriter>,
        op: impl Future<Output = ()> + Send + 'static,
    ) -> bool {
        let writer = queue.get_or_init(|| {
            let (tx, mut rx) = mpsc::channel::<ControlOperation>(32);
            let task = tokio::spawn(async move {
                while let Some(op) = rx.recv().await {
                    op.await;
                }
            });
            ControlWriter { tx, task }
        });
        writer.tx.try_send(Box::pin(op)).is_ok()
    }

    /// 非阻塞派发一批副作用指令。
    pub fn dispatch_all(&self, effects: Vec<Effect>) {
        for effect in effects {
            self.dispatch(effect);
        }
    }

    /// 同步处理流生命周期变更，其余 RPC 与探针请求全部异步 spawn 执行。
    pub fn dispatch(&self, effect: Effect) {
        match effect {
            Effect::CheckRelease(component, port, mut previous) => {
                let handler = self.config.check_release;
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    if let Some(handler) = handler {
                        tokio::select! {
                            _ = tx.closed() => return,
                            result = handler(component, port,previous.clone()) => previous = result,
                        }
                    } else {
                        previous.finish(
                            Err(cordtui_domain::release::CheckError::Network),
                            crate::state::now_unix_secs(),
                        );
                    }
                    let _ = tx
                        .send(BackendEvent::ReleaseChecked(component, previous))
                        .await;
                });
            }
            Effect::Persist(prefs) => {
                if let Some(handler) = self.config.persist {
                    // 连续切换时串行写入最新快照，避免旧任务最后完成并覆盖新设置。
                    let writer = self.preference_writer.get_or_init(|| {
                        let tx = self.event_tx.clone();
                        let (send, mut recv) =
                            tokio::sync::watch::channel(None::<crate::preferences::Preferences>);
                        let mut previous = self.config.preferences.clone();
                        let task = tokio::spawn(async move {
                            let mut last = Ok(());
                            while recv.changed().await.is_ok() {
                                let Some(snapshot) = recv.borrow_and_update().clone() else {
                                    continue;
                                };
                                let before = previous.clone();
                                let next = snapshot.clone();
                                let result =
                                    tokio::task::spawn_blocking(move || handler(&before, &next))
                                        .await
                                        .unwrap_or_else(|_| Err("Cannot save preferences".into()));
                                if result.is_ok() {
                                    previous = snapshot;
                                }
                                last = result;
                                let _ = tx.send(BackendEvent::PreferencesSaved(last.clone())).await;
                            }
                            last
                        });
                        PreferenceWriter { send, task }
                    });
                    writer.send.send_replace(Some(prefs));
                }
            }
            Effect::LoadInitialData => {
                let caps = self.backend.capabilities();
                self.spawn_version_load();
                self.spawn_general_load();
                self.spawn_proxies_load();
                self.spawn_rules_load();
                self.spawn_providers_load();
                self.spawn_profiles_load();
                self.spawn_connections_snapshot();
                self.spawn_dashboard_probes(false);
                self.spawn_sysproxy_load();
                self.spawn_daemon_settings_load();
                if caps.supports_core_uptime || caps.supports_engine_control {
                    self.spawn_runtime_info_load();
                }
                if caps.supports_mitm || caps.supports_incremental_streams {
                    self.spawn_capture_overview_load();
                }
                if caps.supports_dns_watch {
                    self.spawn_recent_dns_load(crate::state::MAX_DNS_RECORDS);
                }
                if caps.supports_persistent_traffic {
                    self.spawn_traffic_report_load(TrafficRange::Day, 0, None);
                }
                if caps.supports_tailnet {
                    self.spawn_tailnet_status_load();
                    self.spawn_tailnet_config_load();
                }
                if caps.supports_mitm {
                    self.spawn_mitm_status_load();
                }
            }
            Effect::RefreshProviders => self.spawn_providers_load(),
            Effect::ScheduleProviderRecheck => {
                // HTTP 集合首次下载晚于热重载完成。合并连续导入，计时不占用写队列。
                let tx = self.event_tx.clone();
                self.latest(Read::ProviderTimer, async move {
                    tokio::time::sleep(std::time::Duration::from_millis(1250)).await;
                    let _ = tx.send(BackendEvent::ProviderRecheckDue).await;
                });
            }
            Effect::RefreshConfig => {
                self.spawn_general_load();
                self.spawn_runtime_info_load();
                self.spawn_profiles_load();
                self.spawn_daemon_settings_load();
                self.spawn_sysproxy_load();
                self.spawn_rules_load();
                self.spawn_proxies_load();
            }
            Effect::RefreshTab(tab) => {
                let caps = self.backend.capabilities();
                match tab {
                    Tab::Dashboard => {
                        self.spawn_rules_load();
                        self.spawn_version_load();
                        self.spawn_general_load();
                        self.spawn_proxies_load();
                        self.spawn_profiles_load();
                        self.spawn_connections_snapshot();
                        self.spawn_dashboard_probes(false);
                        self.spawn_sysproxy_load();
                        if caps.supports_core_uptime {
                            self.spawn_runtime_info_load();
                        }
                        if caps.supports_mitm || caps.supports_incremental_streams {
                            self.spawn_capture_overview_load();
                        }
                        if caps.supports_dns_watch {
                            self.spawn_recent_dns_load(crate::state::MAX_DNS_RECORDS);
                        }
                    }
                    Tab::Proxies => {
                        self.spawn_proxies_load();
                    }
                    Tab::Profiles => {
                        self.spawn_profiles_load();
                    }
                    Tab::Requests => {
                        self.spawn_connections_snapshot();
                        if caps.supports_dns_watch {
                            self.spawn_recent_dns_load(crate::state::MAX_DNS_RECORDS);
                        }
                        if caps.supports_mitm || caps.supports_incremental_streams {
                            self.spawn_capture_overview_load();
                        }
                        if caps.supports_mitm {
                            self.spawn_mitm_status_load();
                        }
                    }
                    Tab::Traffic => {
                        // 进入流量统计页时拉取一次轻量连接快照补充应用/域名/节点三榜，不开常驻 /connections WS。
                        self.spawn_connections_snapshot();
                    }
                    Tab::Tools => {
                        self.spawn_general_load();
                        self.spawn_rules_load();
                        self.spawn_providers_load();
                        self.spawn_sysproxy_load();
                        if caps.supports_tailnet {
                            self.spawn_tailnet_status_load();
                            self.spawn_tailnet_config_load();
                        }
                        if caps.supports_mitm {
                            self.spawn_mitm_status_load();
                        }
                    }
                }
            }
            Effect::SyncStreams {
                tab,
                tools_subpage,
                log_level,
            } => {
                self.sync_on_demand_streams(tab, tools_subpage, log_level);
            }
            Effect::LoadDashboardProbes => {
                self.spawn_dashboard_probes(true);
            }
            Effect::ProbeExitIp => {
                self.spawn_exit_ip_probe(true);
            }
            Effect::ProbeServiceDelays => {
                self.spawn_service_probes();
            }
            Effect::ProbeSingleService(target) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                let timeout_ms = self.config.delay_test_timeout_ms;
                tokio::spawn(async move {
                    let result = backend.probe_service_delay(&target, timeout_ms).await;
                    let _ = tx.send(BackendEvent::ServiceProbeUpdated(result)).await;
                    let _ = tx.send(BackendEvent::ServiceProbesFinished).await;
                });
            }
            Effect::LoadCoreMemoryDetail => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.core_memory_detail().await.map(Box::new);
                    let _ = tx.send(BackendEvent::CoreMemoryDetailLoaded(result)).await;
                });
            }
            Effect::ReleaseCoreMemory => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.release_core_memory().await;
                    let _ = tx.send(BackendEvent::CoreMemoryReleased(result)).await;
                });
            }
            Effect::LoadSystemProxy => {
                self.spawn_sysproxy_load();
            }
            Effect::SetSystemProxy(enabled) => {
                self.spawn_sysproxy_set(enabled);
            }
            Effect::PatchGeneral(patch) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                let port = patch.mixed_port;
                let op = async move {
                    let result = backend.patch_general(patch.clone()).await;
                    let _ = tx
                        .send(BackendEvent::GeneralPatched { patch, result })
                        .await;
                };
                if port.is_some() {
                    self.form_write(
                        BackendEvent::GeneralPatched {
                            patch: cordtui_domain::GeneralPatch {
                                mixed_port: port,
                                ..Default::default()
                            },
                            result: Err(Self::full_error()),
                        },
                        op,
                    );
                } else {
                    self.write(op);
                }
            }
            Effect::SelectProxy { group, proxy } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.write(async move {
                    let result = backend.select_proxy(&group, &proxy).await;
                    let _ = tx
                        .send(BackendEvent::ProxySelected {
                            group,
                            proxy,
                            result,
                        })
                        .await;
                });
            }
            Effect::UnfixProxy { group } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.write(async move {
                    let result = backend.unfix_proxy(&group).await;
                    let _ = tx.send(BackendEvent::ProxyUnfixed { group, result }).await;
                });
            }
            Effect::TestProxyDelay { proxy } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                let url = self.delay_test_url();
                let timeout_ms = self.config.delay_test_timeout_ms;
                tokio::spawn(async move {
                    let result = backend.test_proxy_delay(&proxy, &url, timeout_ms).await;
                    let _ = tx
                        .send(BackendEvent::ProxyDelayUpdated { proxy, result })
                        .await;
                });
            }
            Effect::TestGroupDelays { group, members } => {
                self.spawn_group_delay_test(group, members);
            }
            Effect::ImportProfileUrl { name, url } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    self.form_write(
                        BackendEvent::ProfileImported(Err(Self::full_error())),
                        async move {
                            let result = store.import_url(&name, &url).await;
                            let _ = tx.send(BackendEvent::ProfileImported(result)).await;
                        },
                    );
                } else {
                    self.form_failure(BackendEvent::ProfileImported(Err(
                        BackendError::Unsupported("ProfileStore"),
                    )));
                }
            }
            Effect::ImportProfileFile { name, path } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    self.form_write(
                        BackendEvent::ProfileImported(Err(Self::full_error())),
                        async move {
                            let path_buf = PathBuf::from(path);
                            let result = store.import_local_file(&name, &path_buf).await;
                            let _ = tx.send(BackendEvent::ProfileImported(result)).await;
                        },
                    );
                } else {
                    self.form_failure(BackendEvent::ProfileImported(Err(
                        BackendError::Unsupported("ProfileStore"),
                    )));
                }
            }
            Effect::UpdateProfile { id } => self.update_profiles(vec![id]),
            Effect::UpdateAllRemoteProfiles { ids } => self.update_profiles(ids),
            Effect::NodeSync(request) => {
                use crate::node_sync::Operation;
                let serial = request.serial;
                let write = matches!(&request.op, Operation::Save(_) | Operation::Run(_));
                let store = self.profiles.clone();
                let tx = self.event_tx.clone();
                let op = async move {
                    let result = match store {
                        Some(store) => request.perform(store.as_ref()).await,
                        None => Err(BackendError::Unsupported("ProfileStore")),
                    };
                    let _ = tx.send(BackendEvent::NodeSync { serial, result }).await;
                };
                if !write {
                    self.latest(Read::NodeSync, op);
                } else if !Self::enqueue(&self.control_writer, op) {
                    let tx = self.event_tx.clone();
                    self.latest(Read::NodeSync, async move {
                        let result = Err(BackendError::Rejected {
                            status: None,
                            code: Some("queue_full".into()),
                            message: "Control queue full".into(),
                        });
                        let _ = tx.send(BackendEvent::NodeSync { serial, result }).await;
                    });
                }
            }
            Effect::CheckProfileDeletion { id } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    self.latest(Read::Deletion, async move {
                        let result = store.deletion_impact(&id).await;
                        let _ = tx
                            .send(BackendEvent::ProfileDeletionChecked { id, result })
                            .await;
                    });
                }
            }
            Effect::DeleteProfile { id, version } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    self.write(async move {
                        let result = store.delete_profile_checked(&id, version).await;
                        let _ = tx.send(BackendEvent::ProfileDeleted { id, result }).await;
                    });
                }
            }
            Effect::ValidateProfile { id, name } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        let result = store.validate_profile(&id).await;
                        let _ = tx
                            .send(BackendEvent::ProfileValidated { name, result })
                            .await;
                    });
                }
            }
            Effect::ActivateProfile { id, name } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let backend = Arc::clone(&self.backend);
                    let tx = self.event_tx.clone();
                    self.write(async move {
                        let result = async {
                            let (source, report) =
                                store.activate_profile(&id, backend.as_ref()).await?;
                            let entries = store.list_profiles().await?;
                            Ok((source, report, entries))
                        }
                        .await;
                        let _ = tx
                            .send(BackendEvent::ProfileActivated { name, result })
                            .await;
                    });
                }
            }
            Effect::CloseConnection { id } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.close_connection(&id).await;
                    let _ = tx.send(BackendEvent::ConnectionClosed { id, result }).await;
                });
            }
            Effect::CloseAllConnections => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.close_all_connections().await;
                    let _ = tx.send(BackendEvent::AllConnectionsClosed(result)).await;
                });
            }
            Effect::DnsQuery {
                domain,
                record_type,
            } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let started = Instant::now();
                    let result = backend.dns_query(&domain, &record_type).await;
                    let delay_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                    let _ = tx
                        .send(BackendEvent::DnsQueryCompleted {
                            domain,
                            record_type,
                            delay_ms,
                            result,
                        })
                        .await;
                });
            }
            Effect::SetRulesDisabled(toggles) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.set_rules_disabled(toggles.clone()).await;
                    let _ = tx
                        .send(BackendEvent::RulesDisabledUpdated { toggles, result })
                        .await;
                });
            }
            Effect::UpdateProxyProvider { name } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.update_proxy_provider(&name).await;
                    let _ = tx
                        .send(BackendEvent::ProviderActionFinished {
                            label: format!("Update proxy provider '{name}'"),
                            result,
                        })
                        .await;
                });
            }
            Effect::HealthcheckProxyProvider { name } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.healthcheck_proxy_provider(&name).await;
                    let _ = tx
                        .send(BackendEvent::ProviderActionFinished {
                            label: format!("Healthcheck '{name}'"),
                            result,
                        })
                        .await;
                });
            }
            Effect::UpdateRuleProvider { name } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.update_rule_provider(&name).await;
                    let _ = tx
                        .send(BackendEvent::ProviderActionFinished {
                            label: format!("Update rule provider '{name}'"),
                            result,
                        })
                        .await;
                });
            }
            Effect::FlushDnsCache => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.flush_dns_cache().await;
                    let _ = tx
                        .send(BackendEvent::CacheFlushed {
                            kind: "DNS",
                            result,
                        })
                        .await;
                });
            }
            Effect::FlushFakeipCache => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.flush_fakeip_cache().await;
                    let _ = tx
                        .send(BackendEvent::CacheFlushed {
                            kind: "Fake-IP",
                            result,
                        })
                        .await;
                });
            }
            Effect::FlushAllCaches => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = async {
                        backend.flush_dns_cache().await?;
                        backend.flush_fakeip_cache().await?;
                        Ok(())
                    }
                    .await;
                    let _ = tx
                        .send(BackendEvent::CacheFlushed {
                            kind: "DNS & Fake-IP",
                            result,
                        })
                        .await;
                });
            }
            Effect::PreviewRuleProvider { name, serial } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.latest(Read::ProviderPreview, async move {
                    let result = backend.preview_rule_provider(&name).await;
                    let _ = tx
                        .send(BackendEvent::RuleSetPreviewLoaded { serial, result })
                        .await;
                });
            }
            Effect::UpdateGeo => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.update_geo().await;
                    let _ = tx.send(BackendEvent::GeoUpdated(result)).await;
                    if let Ok(status) = backend.geo_status().await {
                        let _ = tx.send(BackendEvent::GeoStatusLoaded(Ok(status))).await;
                    }
                });
            }
            Effect::LoadGeoStatus => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.geo_status().await;
                    let _ = tx.send(BackendEvent::GeoStatusLoaded(result)).await;
                });
            }
            Effect::UpdateGeoItem(kind) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.update_geo_item(kind).await;
                    let _ = tx.send(BackendEvent::GeoItemUpdated { kind, result }).await;
                    if let Ok(status) = backend.geo_status().await {
                        let _ = tx.send(BackendEvent::GeoStatusLoaded(Ok(status))).await;
                    }
                });
            }
            Effect::SetGeoUrlOverride { kind, url } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.set_geo_url_override(kind, url).await;
                    let _ = tx.send(BackendEvent::GeoUrlUpdated { kind, result }).await;
                });
            }
            Effect::ExportLogs { path, entries } => {
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = tokio::task::spawn_blocking(move || {
                        export_logs_to_file_safe(std::path::Path::new(&path), &entries)
                            .map(|()| path)
                    })
                    .await
                    .unwrap_or_else(|err| Err(format!("export task failed: {err}")));
                    let _ = tx.send(BackendEvent::LogsExported(result)).await;
                });
            }
            Effect::LoadVersions => {
                self.spawn_version_load();
                self.spawn_runtime_info_load();
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    if tokio::task::spawn_blocking(|| {
                        std::fs::read_link("/proc/self/exe").is_ok_and(|path| {
                            path.as_os_str().as_encoded_bytes().ends_with(b" (deleted)")
                        })
                    })
                    .await
                    .unwrap_or(false)
                    {
                        let _ = tx.send(BackendEvent::ClientReplaced).await;
                    }
                });
            }
            Effect::LoadRuntimeInfo => {
                self.spawn_runtime_info_load();
            }
            Effect::SetEngineRunning { enable } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.write(async move {
                    let result = if enable {
                        backend.start_engine().await
                    } else {
                        backend.stop_engine().await
                    };
                    let _ = tx
                        .send(BackendEvent::EngineStateToggled {
                            running: enable,
                            result,
                        })
                        .await;
                });
            }
            Effect::LoadCaptureOverview => {
                self.spawn_capture_overview_load();
            }
            Effect::LoadRecentDns { limit } => {
                self.spawn_recent_dns_load(limit);
            }
            Effect::LoadTrafficReport {
                range,
                period_offset,
                bucket_index,
            } => {
                self.spawn_traffic_report_load(range, period_offset, bucket_index);
            }
            Effect::LoadTrafficItemDetail {
                dimension,
                name,
                range,
                period_offset,
                bucket_index,
            } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend
                        .traffic_item_detail(dimension, &name, range, period_offset, bucket_index)
                        .await;
                    let _ = tx
                        .send(BackendEvent::TrafficItemDetailLoaded {
                            dimension,
                            name,
                            result,
                        })
                        .await;
                });
            }
            Effect::LoadTailnetStatus => {
                self.spawn_tailnet_status_load();
            }
            Effect::SetTailnetExitNode(node) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.set_tailnet_exit_node(node.as_deref()).await;
                    let _ = tx
                        .send(BackendEvent::TailnetExitNodeUpdated { node, result })
                        .await;
                });
            }
            Effect::LoadTailnetConfig => {
                self.spawn_tailnet_config_load();
            }
            Effect::UpdateTailnetConfig(update) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.update_tailnet_config(update).await;
                    let _ = tx.send(BackendEvent::TailnetConfigUpdated(result)).await;
                });
            }
            Effect::TailnetLogin => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.tailnet_login().await;
                    let _ = tx.send(BackendEvent::TailnetLoginRequested(result)).await;
                });
            }
            Effect::TailnetLogout => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.tailnet_logout().await;
                    let _ = tx.send(BackendEvent::TailnetLogoutCompleted(result)).await;
                });
            }
            Effect::TailnetPing {
                peer_id,
                addr,
                timeout_ms,
            } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.tailnet_ping(&addr, timeout_ms).await;
                    let _ = tx
                        .send(BackendEvent::TailnetPingCompleted {
                            peer_id,
                            addr,
                            result,
                        })
                        .await;
                });
            }
            Effect::LoadMitmStatus => {
                self.spawn_mitm_status_load();
            }
            Effect::SetMitmCapture(enabled) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.set_mitm_capture(enabled).await;
                    let _ = tx
                        .send(BackendEvent::MitmCaptureUpdated { enabled, result })
                        .await;
                });
            }
            Effect::GenerateMitmCa => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.mitm_generate_ca().await;
                    let _ = tx.send(BackendEvent::MitmCaGenerated(result)).await;
                });
            }
            Effect::LoadMitmConfig => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let _ = tx
                        .send(BackendEvent::MitmConfigLoaded(backend.mitm_config().await))
                        .await;
                });
            }
            Effect::SaveMitmConfig(config) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.update_mitm_config(config).await;
                    let _ = tx.send(BackendEvent::MitmConfigSaved(result)).await;
                });
            }
            Effect::ValidateMitmHostnames(hostnames) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.mitm_validate_hostnames(hostnames).await;
                    let _ = tx.send(BackendEvent::MitmValidationLoaded(result)).await;
                });
            }
            Effect::CheckMitmTrust => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.mitm_trust_check().await;
                    let _ = tx.send(BackendEvent::MitmTrustLoaded(result)).await;
                });
            }
            Effect::ExportMitmCa { path } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.mitm_export_ca(&path).await;
                    let _ = tx.send(BackendEvent::MitmCaExported(result)).await;
                });
            }
            Effect::LoadMitmModules => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let _ = tx
                        .send(BackendEvent::MitmModulesLoaded(
                            backend.mitm_modules().await,
                        ))
                        .await;
                });
            }
            Effect::FetchMitmModule(name) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.mitm_fetch_module(name.as_deref()).await;
                    let _ = tx
                        .send(BackendEvent::MitmModuleFetched { name, result })
                        .await;
                });
            }
            Effect::RunMitmScript(name) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.mitm_run_script(&name).await;
                    let _ = tx.send(BackendEvent::MitmScriptExecuted(result)).await;
                });
            }
            Effect::LoadMitmExchangeDetail(id) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend
                        .mitm_exchange_detail(id)
                        .await
                        .map(|opt| opt.map(Box::new));
                    let _ = tx
                        .send(BackendEvent::MitmExchangeDetailLoaded { id, result })
                        .await;
                });
            }
            Effect::LoadMitmExchangeBody { id, response } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.mitm_exchange_body(id, response).await;
                    let _ = tx
                        .send(BackendEvent::MitmExchangeBodyLoaded {
                            id,
                            response,
                            result,
                        })
                        .await;
                });
            }
            Effect::LoadDaemonSettings => {
                self.spawn_daemon_settings_load();
            }
            Effect::ChangeDaemonSetting(change) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.write(async move {
                    let result = backend.change_daemon_setting(change).await;
                    let _ = tx.send(BackendEvent::DaemonSettingsSaved(result)).await;
                });
            }
            Effect::ExportBackup(request) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = backend.export_backup(request).await;
                    let _ = tx.send(BackendEvent::BackupExported(result)).await;
                });
            }
            Effect::InspectBackup(path) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                let path_str = path.to_string_lossy().to_string();
                tokio::spawn(async move {
                    let result = backend.inspect_backup(&path).await;
                    let _ = tx
                        .send(BackendEvent::BackupInspected {
                            path: path_str,
                            result,
                        })
                        .await;
                });
            }
            Effect::RestoreBackup(request) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.form_write(
                    BackendEvent::BackupRestored(Err(Self::full_error())),
                    async move {
                        let result = backend.restore_backup(request).await;
                        let _ = tx.send(BackendEvent::BackupRestored(result)).await;
                    },
                );
            }
            Effect::UpdateProfileMeta { id, patch } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    self.form_write(
                        BackendEvent::ProfileMetaUpdated(Err(Self::full_error())),
                        async move {
                            let result = store.update_profile_meta(&id, patch).await;
                            let _ = tx.send(BackendEvent::ProfileMetaUpdated(result)).await;
                        },
                    );
                } else {
                    self.form_failure(BackendEvent::ProfileMetaUpdated(Err(
                        BackendError::Unsupported("ProfileStore"),
                    )));
                }
            }
            Effect::ReorderProfiles { ordered_ids } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    self.write(async move {
                        let result = store.reorder_profiles(&ordered_ids).await;
                        let _ = tx.send(BackendEvent::ProfilesReordered(result)).await;
                    });
                }
            }
            Effect::SaveProfileExtension {
                id,
                expected,
                content,
            } => {
                let store = self.profiles.clone();
                let tx = self.event_tx.clone();
                self.write_overrides(async move {
                    let result = match store {
                        Some(store) => store
                            .save_profile_extension_checked(&id, expected, content)
                            .await
                            .map(drop),
                        None => Err(BackendError::Unsupported("profile extension")),
                    };
                    let _ = tx.send(BackendEvent::ProfileExtensionSaved(result)).await;
                });
            }
            Effect::ReadProfile { id, serial, kind } => {
                use crate::editor::{Document, DocumentKind};
                let store = self.profiles.clone();
                let tx = self.event_tx.clone();
                self.latest(Read::ProfileDocument, async move {
                    let result = match store {
                        None => Err(BackendError::Unsupported("profile documents")),
                        Some(store) => match kind {
                            DocumentKind::Links => {
                                store.profile_links(&id).await.map(Document::Links)
                            }
                            DocumentKind::Preview => {
                                store.preview_profile(&id).await.map(Document::Preview)
                            }
                            DocumentKind::Extension => store
                                .profile_extension(&id, None)
                                .await
                                .map(|content| Document::Extension { id, content }),
                        },
                    };
                    let _ = tx
                        .send(BackendEvent::ProfileDocument { serial, result })
                        .await;
                });
            }
            Effect::ExportProfileYaml { id, path } => {
                if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
                    let tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        let result = store.export_profile_yaml(&id, &path).await;
                        let _ = tx.send(BackendEvent::ProfileExported(result)).await;
                    });
                } else {
                    self.form_failure(BackendEvent::ProfileExported(Err(
                        BackendError::Unsupported("ProfileStore"),
                    )));
                }
            }
            Effect::LoadConfigOverrides => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.latest(Read::Overrides, async move {
                    let result = backend.config_overrides().await.map(Box::new);
                    let _ = tx.send(BackendEvent::ConfigOverridesLoaded(result)).await;
                });
            }
            Effect::SaveConfigOverrides(overrides) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.write_overrides(async move {
                    let result = backend
                        .save_config_overrides(*overrides)
                        .await
                        .map(Box::new);
                    let _ = tx.send(BackendEvent::ConfigOverridesSaved(result)).await;
                });
            }
            Effect::ImportProviderYaml(raw_yaml) => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.write_overrides(async move {
                    let result = backend.import_provider_yaml(raw_yaml).await.map(Box::new);
                    let _ = tx.send(BackendEvent::ConfigOverridesSaved(result)).await;
                });
            }
            Effect::SaveRawOverridesYaml { raw_yaml, expected } => {
                let backend = Arc::clone(&self.backend);
                let tx = self.event_tx.clone();
                self.write_overrides(async move {
                    let result = backend
                        .save_raw_overrides_checked(expected, raw_yaml)
                        .await
                        .map(Box::new);
                    let _ = tx.send(BackendEvent::ConfigOverridesSaved(result)).await;
                });
            }
        }
    }

    fn delay_test_url(&self) -> String {
        self.config
            .delay_test_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .unwrap_or(FALLBACK_DELAY_TEST_URL)
            .to_owned()
    }

    fn spawn_dashboard_probes(&self, refresh: bool) {
        self.spawn_intranet_ip_load();
        if self.config.probe_exit_ip {
            self.spawn_exit_ip_probe(refresh);
            self.spawn_service_probes();
        }
    }

    fn spawn_intranet_ip_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let cancel = self.root_cancel.child_token();
        tokio::spawn(async move {
            let ip = tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                res = backend.local_intranet_ip() => res,
            };
            let _ = tx.send(BackendEvent::IntranetIpLoaded(ip)).await;
        });
    }

    fn spawn_exit_ip_probe(&self, refresh: bool) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let cancel = self.root_cancel.child_token();
        let mut streams = self.streams.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(previous) = streams.exit_cancel.replace(cancel.clone()) {
            previous.cancel();
        }
        tokio::spawn(async move {
            let res = tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                r = async {
                    if refresh {backend.refresh_exit_ip().await} else {backend.probe_exit_ip().await}
                } => r,
            };
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {},
                _ = tx.send(BackendEvent::ExitIpProbed(res)) => {},
            }
        });
    }

    fn spawn_service_probes(&self) {
        let targets = self.config.service_probes.clone();
        if targets.is_empty() {
            return;
        }
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let timeout_ms = self.config.delay_test_timeout_ms;
        let cancel = self.root_cancel.child_token();

        tokio::spawn(async move {
            let mut handles = Vec::with_capacity(targets.len());
            for target in targets {
                let backend = Arc::clone(&backend);
                let tx = tx.clone();
                let cancel = cancel.clone();
                handles.push(tokio::spawn(async move {
                    let result = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return,
                        r = backend.probe_service_delay(&target, timeout_ms) => r,
                    };
                    let _ = tx.send(BackendEvent::ServiceProbeUpdated(result)).await;
                }));
            }
            for handle in handles {
                let _ = handle.await;
            }
            if !cancel.is_cancelled() {
                let _ = tx.send(BackendEvent::ServiceProbesFinished).await;
            }
        });
    }

    /// 严格按需管理全部可选流订阅（全部基于 `BackendCapabilities` 门控，切离页面立即取消）：
    /// - `memory`：仅在仪表盘订阅内核用量与采样本进程 RSS；
    /// - `connections`：在仪表盘与请求页共享同一订阅；
    /// - `dns`：仅在 `Tab::Requests` 且 `supports_dns_watch` 时保持活跃；
    /// - `proxies`：仅在 `Tab::Proxies` 或 `Tab::Dashboard` 且 `supports_incremental_streams` 时保持活跃；
    /// - `logs`：仅在 `Tab::Tools && tools_subpage == ToolsSubpage::Logs` 保持活跃；
    /// - `tailnet`：仅在 `Tab::Tools && tools_subpage == ToolsSubpage::Tailscale` 且 `supports_tailnet` 时保持活跃。
    fn sync_on_demand_streams(&self, tab: Tab, tools_subpage: ToolsSubpage, log_level: LogLevel) {
        let caps = self.backend.capabilities();
        let mut guard = self.streams.lock().unwrap_or_else(|e| e.into_inner());

        if tab == Tab::Dashboard {
            if guard.memory.is_none() {
                guard.memory = Some(self.spawn_memory_stream());
            }
        } else if let Some(stream) = guard.memory.take() {
            stream.stop_now();
        }

        if matches!(tab, Tab::Dashboard | Tab::Requests) {
            if guard.connections.is_none() {
                debug!("activating on-demand connections stream");
                guard.connections = Some(self.spawn_connections_stream());
            }
        } else if let Some(stream) = guard.connections.take() {
            debug!("cancelling on-demand connections stream");
            stream.stop_now();
        }

        let dns_active = tab == Tab::Requests && caps.supports_dns_watch;
        if dns_active {
            if guard.dns.is_none() {
                debug!("activating on-demand dns stream");
                guard.dns = Some(self.spawn_dns_stream());
            }
        } else if let Some(stream) = guard.dns.take() {
            debug!("cancelling on-demand dns stream");
            stream.stop_now();
        }

        let proxies_active =
            matches!(tab, Tab::Proxies | Tab::Dashboard) && caps.supports_incremental_streams;
        if proxies_active {
            if guard.proxies.is_none() {
                debug!("activating on-demand proxies stream");
                guard.proxies = Some(self.spawn_proxies_stream());
            }
        } else if let Some(stream) = guard.proxies.take() {
            debug!("cancelling on-demand proxies stream");
            stream.stop_now();
        }

        let logs_active = tab == Tab::Tools && tools_subpage == ToolsSubpage::Logs;
        if logs_active {
            let need_restart = match &guard.logs {
                Some((current_level, _)) => *current_level != log_level,
                None => true,
            };
            if need_restart {
                let prev_handle = guard.logs.take().map(|(_, old)| old.stop_now());
                debug!(%log_level, "activating on-demand logs stream");
                guard.logs = Some((log_level, self.spawn_logs_stream(log_level, prev_handle)));
            }
        } else if let Some((_, old)) = guard.logs.take() {
            debug!("cancelling on-demand logs stream");
            drop(old.stop_now());
        }

        let tailnet_active =
            tab == Tab::Tools && tools_subpage == ToolsSubpage::Tailscale && caps.supports_tailnet;
        if tailnet_active {
            if guard.tailnet.is_none() {
                debug!("activating on-demand tailnet stream");
                guard.tailnet = Some(self.spawn_tailnet_stream());
            }
        } else if let Some(stream) = guard.tailnet.take() {
            debug!("cancelling on-demand tailnet stream");
            stream.stop_now();
        }
    }

    fn spawn_group_delay_test(&self, group: String, members: Vec<String>) {
        let cancel = {
            let mut guard = self.streams.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = guard.group_delay_cancel.take() {
                prev.cancel();
            }
            let child = self.root_cancel.child_token();
            guard.group_delay_cancel = Some(child.clone());
            child
        };

        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let url = self.delay_test_url();
        let timeout_ms = self.config.delay_test_timeout_ms;
        let concurrency = self.config.delay_test_concurrency.max(1);

        tokio::spawn(async move {
            let semaphore = Arc::new(Semaphore::new(concurrency));
            let total = members.len();
            let mut handles = Vec::with_capacity(total);

            for member in members {
                let sem = Arc::clone(&semaphore);
                let backend = Arc::clone(&backend);
                let tx = tx.clone();
                let url = url.clone();
                let cancel = cancel.clone();

                handles.push(tokio::spawn(async move {
                    let permit = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return false,
                        acquired = sem.acquire_owned() => match acquired {
                            Ok(p) => p,
                            Err(_) => return false,
                        },
                    };
                    // 获得并发信号量许可后才从 queued 切换到 testing，避免用户误判排队节点已发出请求。
                    let _ = tx
                        .send(BackendEvent::ProxyDelayStarted {
                            proxy: member.clone(),
                        })
                        .await;
                    let result = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return false,
                        res = backend.test_proxy_delay(&member, &url, timeout_ms) => res,
                    };
                    drop(permit);
                    let ok = result.is_ok();
                    let _ = tx
                        .send(BackendEvent::ProxyDelayUpdated {
                            proxy: member,
                            result,
                        })
                        .await;
                    ok
                }));
            }

            let mut succeeded = 0usize;
            for handle in handles {
                if let Ok(true) = handle.await {
                    succeeded += 1;
                }
            }
            if !cancel.is_cancelled() {
                let _ = tx
                    .send(BackendEvent::GroupDelayTestFinished {
                        group,
                        tested: total,
                        succeeded,
                    })
                    .await;
            }
        });
    }

    fn spawn_version_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let _ = tx
                .send(BackendEvent::VersionLoaded(backend.version().await))
                .await;
        });
    }

    fn spawn_general_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::General, async move {
            let res = backend.general().await;
            let _ = tx.send(BackendEvent::GeneralLoaded(res)).await;
        });
    }

    fn spawn_sysproxy_load(&self) {
        let Some(controller) = self.sysproxy.as_ref().map(Arc::clone) else {
            return;
        };
        let tx = self.event_tx.clone();
        self.latest(Read::SystemProxy, async move {
            let event = match controller.status().await {
                Ok(status) => BackendEvent::SystemProxyUpdated(status),
                Err(err) => BackendEvent::SystemProxyFailed(err),
            };
            let _ = tx.send(event).await;
        });
    }

    fn spawn_sysproxy_set(&self, enabled: bool) {
        let tx = self.event_tx.clone();
        let Some(controller) = self.sysproxy.as_ref().map(Arc::clone) else {
            tokio::spawn(async move {
                let _ = tx
                    .send(BackendEvent::SystemProxyFailed(BackendError::Unsupported(
                        "system proxy controller is not mounted",
                    )))
                    .await;
            });
            return;
        };
        let backend = Arc::clone(&self.backend);
        self.write(async move {
            let port = if enabled {
                match backend.general().await {
                    Ok(g) => g.mixed_port,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::SystemProxyFailed(err)).await;
                        return;
                    }
                }
            } else {
                0
            };
            if enabled && port == 0 {
                let _ = tx
                    .send(BackendEvent::SystemProxyFailed(BackendError::Rejected {
                        status: None,
                        code: Some("invalid_port".into()),
                        message: "mixed-port is 0; refusing to enable invalid system proxy".into(),
                    }))
                    .await;
                return;
            }
            let event = match controller.set_enabled(enabled, port).await {
                Ok(status) => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_millis(300),
                        backend.system_proxy_changed(),
                    )
                    .await;
                    BackendEvent::SystemProxyUpdated(status)
                }
                Err(err) => BackendEvent::SystemProxyFailed(err),
            };
            let _ = tx.send(event).await;
        });
    }

    fn spawn_proxies_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Proxies, async move {
            let _ = tx
                .send(BackendEvent::ProxiesLoaded(backend.proxies().await))
                .await;
        });
    }

    fn update_profiles(&self, ids: Vec<String>) {
        if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
            let tx = self.event_tx.clone();
            // 下载期间仍需允许用户在同一客户端暂停同步。守护进程提交时复查关联。
            if !Self::enqueue(&self.downloads, async move {
                let result = store.update_profiles(&ids).await;
                let _ = tx.send(BackendEvent::ProfilesUpdated(result)).await;
            }) {
                self.report_full(false);
            }
        }
    }

    fn spawn_profiles_load(&self) {
        if let Some(store) = self.profiles.as_ref().map(Arc::clone) {
            let tx = self.event_tx.clone();
            self.latest(Read::Profiles, async move {
                let _ = tx
                    .send(BackendEvent::ProfilesLoaded(store.list_profiles().await))
                    .await;
            });
        }
    }

    fn spawn_connections_snapshot(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Connections, async move {
            let _ = tx
                .send(BackendEvent::ConnectionsSnapshotLoaded(
                    backend.connections_snapshot().await,
                ))
                .await;
        });
    }

    fn spawn_rules_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Rules, async move {
            let _ = tx
                .send(BackendEvent::RulesLoaded(backend.rules().await))
                .await;
        });
    }

    fn spawn_providers_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Providers, async move {
            let _ = tx
                .send(BackendEvent::ProvidersLoaded(backend.providers().await))
                .await;
        });
    }

    fn spawn_runtime_info_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Runtime, async move {
            let _ = tx
                .send(BackendEvent::RuntimeInfoLoaded(
                    backend.runtime_info().await,
                ))
                .await;
        });
    }

    fn spawn_capture_overview_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Capture, async move {
            let _ = tx
                .send(BackendEvent::CaptureOverviewLoaded(
                    backend.capture_overview().await,
                ))
                .await;
        });
    }

    fn spawn_recent_dns_load(&self, limit: usize) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Dns, async move {
            let _ = tx
                .send(BackendEvent::RecentDnsLoaded(
                    backend.recent_dns_queries(limit).await,
                ))
                .await;
        });
    }

    fn spawn_daemon_settings_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        self.latest(Read::Settings, async move {
            let result = backend.daemon_settings().await;
            let _ = tx.send(BackendEvent::DaemonSettingsLoaded(result)).await;
        });
    }

    fn spawn_traffic_report_load(
        &self,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let result = if bucket_index.is_some() {
                backend
                    .traffic_report_bucket(range, period_offset, bucket_index)
                    .await
            } else {
                backend.traffic_report(range, period_offset).await
            };
            let _ = tx
                .send(BackendEvent::TrafficReportLoaded {
                    range,
                    period_offset,
                    bucket_index,
                    result,
                })
                .await;
        });
    }

    fn spawn_tailnet_status_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let _ = tx
                .send(BackendEvent::TailnetStatusLoaded(
                    backend.tailnet_status().await,
                ))
                .await;
        });
    }

    fn spawn_tailnet_config_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let _ = tx
                .send(BackendEvent::TailnetConfigLoaded(
                    backend.tailnet_config().await,
                ))
                .await;
        });
    }

    fn spawn_mitm_status_load(&self) {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let _ = tx
                .send(BackendEvent::MitmStatusLoaded(backend.mitm_status().await))
                .await;
        });
    }

    fn spawn_changes_stream(&self) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let cancel = stop.clone();
        let handle = tokio::spawn(async move {
            let Ok(mut sub) = backend.subscribe_changes().await else {
                return;
            };
            while let Some(Some(event)) = cancel.run_until_cancelled(sub.recv()).await {
                match event {
                    StreamEvent::Data(()) | StreamEvent::ResyncRequired => {
                        // 多个文件与状态事件属于同一操作，聚合后只读一次最新快照。
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        while sub.try_recv().is_ok() {}
                        if tx.send(BackendEvent::ConfigChanged).await.is_err() {
                            return;
                        }
                    }
                    StreamEvent::Closed { .. } => return,
                    StreamEvent::Reconnecting { .. } => {}
                }
            }
        });
        ActiveStream { stop, handle }
    }

    fn spawn_traffic_stream(&self) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let stop_clone = stop.clone();
        let handle = tokio::spawn(async move {
            let sub = tokio::select! {
                biased;
                _ = stop_clone.cancelled() => return,
                res = backend.subscribe_traffic() => match res {
                    Ok(sub) => sub,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::TrafficStream(StreamEvent::Closed {
                            error: Some(err.to_string()),
                        })).await;
                        return;
                    }
                }
            };
            forward_stream(sub, stop_clone, tx, BackendEvent::TrafficStream).await;
        });
        ActiveStream { stop, handle }
    }

    fn spawn_memory_stream(&self) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let stop_clone = stop.clone();
        let handle = tokio::spawn(async move {
            let sub = tokio::select! {
                biased;
                _ = stop_clone.cancelled() => return,
                res = backend.subscribe_memory() => match res {
                    Ok(sub) => sub,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::MemoryStream {
                            event: StreamEvent::Closed { error: Some(err.to_string()) },
                            app_bytes: 0,
                        }).await;
                        return;
                    }
                }
            };
            forward_stream(sub, stop_clone, tx, |event| BackendEvent::MemoryStream {
                event,
                app_bytes: read_self_rss_bytes(),
            })
            .await;
        });
        ActiveStream { stop, handle }
    }

    fn spawn_connections_stream(&self) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let stop_clone = stop.clone();
        let handle = tokio::spawn(async move {
            let sub = tokio::select! {
                biased;
                _ = stop_clone.cancelled() => return,
                res = backend.subscribe_connections() => match res {
                    Ok(sub) => sub,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::ConnectionsStream(StreamEvent::Closed {
                            error: Some(err.to_string()),
                        })).await;
                        return;
                    }
                }
            };
            forward_stream(sub, stop_clone, tx, BackendEvent::ConnectionsStream).await;
        });
        ActiveStream { stop, handle }
    }

    fn spawn_logs_stream(
        &self,
        level: LogLevel,
        prev_handle: Option<JoinHandle<()>>,
    ) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let stop_clone = stop.clone();
        let handle = tokio::spawn(async move {
            if let Some(prev) = prev_handle {
                let _ = prev.await;
            }
            let sub = tokio::select! {
                biased;
                _ = stop_clone.cancelled() => return,
                res = backend.subscribe_logs(level) => match res {
                    Ok(sub) => sub,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::LogStream(StreamEvent::Closed {
                            error: Some(err.to_string()),
                        })).await;
                        return;
                    }
                }
            };
            forward_stream(sub, stop_clone, tx, BackendEvent::LogStream).await;
        });
        ActiveStream { stop, handle }
    }

    fn spawn_dns_stream(&self) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let stop_clone = stop.clone();
        let handle = tokio::spawn(async move {
            let sub = tokio::select! {
                biased;
                _ = stop_clone.cancelled() => return,
                res = backend.subscribe_dns() => match res {
                    Ok(sub) => sub,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::DnsStream(StreamEvent::Closed {
                            error: Some(err.to_string()),
                        })).await;
                        return;
                    }
                }
            };
            forward_stream(sub, stop_clone, tx, BackendEvent::DnsStream).await;
        });
        ActiveStream { stop, handle }
    }

    fn spawn_proxies_stream(&self) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let stop_clone = stop.clone();
        let handle = tokio::spawn(async move {
            let sub = tokio::select! {
                biased;
                _ = stop_clone.cancelled() => return,
                res = backend.subscribe_proxies() => match res {
                    Ok(sub) => sub,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::ProxiesStream(StreamEvent::Closed {
                            error: Some(err.to_string()),
                        })).await;
                        return;
                    }
                }
            };
            forward_stream(sub, stop_clone, tx, BackendEvent::ProxiesStream).await;
        });
        ActiveStream { stop, handle }
    }

    fn spawn_tailnet_stream(&self) -> ActiveStream {
        let backend = Arc::clone(&self.backend);
        let tx = self.event_tx.clone();
        let stop = self.root_cancel.child_token();
        let stop_clone = stop.clone();
        let handle = tokio::spawn(async move {
            let sub = tokio::select! {
                biased;
                _ = stop_clone.cancelled() => return,
                res = backend.subscribe_tailnet() => match res {
                    Ok(sub) => sub,
                    Err(err) => {
                        let _ = tx.send(BackendEvent::TailnetStream(StreamEvent::Closed {
                            error: Some(err.to_string()),
                        })).await;
                        return;
                    }
                }
            };
            forward_stream(sub, stop_clone, tx, BackendEvent::TailnetStream).await;
        });
        ActiveStream { stop, handle }
    }
}

impl Drop for EffectExecutor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// 内核已经按 KiB 报告常驻内存。不能假定 ARM64 与 x86_64 的页大小都是 4 KiB。
fn read_self_rss_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| parse_rss_bytes(&s))
        .unwrap_or_default()
}

fn parse_rss_bytes(status: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        line.strip_prefix("VmRSS:")?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    })
}

async fn forward_stream<T, F>(
    mut sub: StreamSubscription<T>,
    stop: CancellationToken,
    tx: mpsc::Sender<BackendEvent>,
    wrap: F,
) where
    F: Fn(StreamEvent<T>) -> BackendEvent,
{
    loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => {
                sub.cancel();
                break;
            }
            maybe_item = sub.recv() => {
                match maybe_item {
                    Some(item) => {
                        if tx.send(wrap(item)).await.is_err() {
                            sub.cancel();
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    }
}

/// 将筛选后的运行日志安全导出到本地文件：
/// - 严禁 `..` 目录穿越组件；
/// - 拒绝父目录或目标路径为符号链接 / 目录；
/// - Unix 平台以 `0600` 权限落盘，保护日志中的主机与连接上下文隐私。
pub fn export_logs_to_file_safe(
    path: &std::path::Path,
    entries: &[cordtui_domain::LogEntry],
) -> Result<(), String> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    if path.as_os_str().is_empty() {
        return Err("export path must not be empty".to_owned());
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("export path must not contain '..' parent directory components".to_owned());
    }

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        match std::fs::symlink_metadata(parent) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err("refusing symlink or non-directory export parent".to_owned());
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create export directory: {e}"))?;
            }
            Err(err) => return Err(format!("failed to stat export directory: {err}")),
        }
    }

    if path.try_exists().map_err(|err| err.to_string())? {
        return Err("export target exists".into());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid export file name".to_owned())?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp_path = parent.join(format!(".{file_name}.{}.{nonce}.tmp", std::process::id()));

    let mut content = String::new();
    for entry in entries {
        if let Some(ts) = &entry.timestamp_rfc3339 {
            content.push_str(ts);
            content.push(' ');
        }
        content.push('[');
        content.push_str(entry.level.as_str().to_ascii_uppercase().as_str());
        content.push_str("] ");
        content.push_str(&entry.message);
        content.push('\n');
    }

    let write_res = (|| -> Result<(), String> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp_path)
            .map_err(|err| format!("failed to create temp export file: {err}"))?;
        #[cfg(unix)]
        {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|err| format!("failed to set 0600 permissions: {err}"))?;
        }
        file.write_all(content.as_bytes())
            .map_err(|err| format!("failed to write exported logs: {err}"))?;
        file.sync_all()
            .map_err(|err| format!("failed to sync exported logs: {err}"))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    // 创建目标时不能覆盖并发创建的文件或用户已有的日志。
    let result =
        std::fs::hard_link(&tmp_path, path).map_err(|err| format!("failed to publish logs: {err}"));
    let _ = std::fs::remove_file(&tmp_path);
    result
}

#[cfg(test)]
mod memory_tests {
    #[test]
    fn proc_status_reports_rss_in_kibibytes() {
        assert_eq!(
            super::parse_rss_bytes("VmSize: 24000 kB\nVmRSS:\t 8372 kB\n"),
            Some(8372 * 1024)
        );
        assert_eq!(super::parse_rss_bytes("VmSize: 1 kB"), None);
        assert_eq!(super::parse_rss_bytes("VmRSS: invalid"), None);
    }
}
