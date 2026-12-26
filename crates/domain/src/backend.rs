use std::collections::HashMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::backup::{
    BackupExportReport, BackupExportRequest, BackupInspectReport, BackupRestoreReport,
    BackupRestoreRequest,
};
use crate::config_override::{ConfigOverrideSaveResult, ConfigOverrides};
use crate::error::BackendError;
use crate::model::*;
use crate::stats::{
    DnsQueryRecord, TrafficDetailReport, TrafficDimension, TrafficRange, TrafficStatsReport,
};

/// 标识当前后端实现所支持的能力边界，供 UI 动态启用/隐藏功能。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendCapabilities {
    pub supports_tun_toggle: bool,
    pub supports_config_reload: bool,
    pub supports_incremental_streams: bool,
    pub supports_dns_watch: bool,
    pub supports_mitm: bool,
    pub supports_tailnet: bool,
    #[serde(default)]
    pub supports_persistent_traffic: bool,
    #[serde(default)]
    pub supports_core_uptime: bool,
    #[serde(default)]
    pub supports_engine_control: bool,
    #[serde(default)]
    pub supports_node_sync: bool,
}

impl BackendCapabilities {
    /// 守护进程原生能力基线（实际运行时由 `cordd` 按 Concord 内核真实支持情况动态裁剪）。
    pub fn daemon_native() -> Self {
        Self {
            supports_tun_toggle: true,
            supports_config_reload: true,
            supports_incremental_streams: true,
            supports_dns_watch: true,
            supports_mitm: true,
            supports_tailnet: true,
            supports_persistent_traffic: true,
            supports_core_uptime: true,
            supports_engine_control: true,
            supports_node_sync: true,
        }
    }
}

/// 流式订阅统一事件封装，覆盖数据帧、重连提示、重建快照信号与终止原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent<T> {
    Data(T),
    Reconnecting { attempt: u32, reason: String },
    ResyncRequired,
    Closed { error: Option<String> },
}

impl<T> From<T> for StreamEvent<T> {
    fn from(value: T) -> Self {
        Self::Data(value)
    }
}

/// 带生命周期取消保护的流订阅句柄：Drop 时自动取消后台流任务，防止切页后泄漏连接。
pub struct StreamSubscription<T> {
    rx: mpsc::Receiver<StreamEvent<T>>,
    cancel: CancellationToken,
}

impl<T> StreamSubscription<T> {
    pub fn new(rx: mpsc::Receiver<StreamEvent<T>>, cancel: CancellationToken) -> Self {
        Self { rx, cancel }
    }

    pub async fn recv(&mut self) -> Option<StreamEvent<T>> {
        self.cancel
            .run_until_cancelled(self.rx.recv())
            .await
            .flatten()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn try_recv(&mut self) -> Result<StreamEvent<T>, mpsc::error::TryRecvError> {
        if self.cancel.is_cancelled() {
            return Err(mpsc::error::TryRecvError::Disconnected);
        }
        self.rx.try_recv()
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl<T> Drop for StreamSubscription<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// 对接 `cordd` 守护进程控制面的统一后端契约。
#[async_trait]
pub trait CoreBackend: Send + Sync {
    fn capabilities(&self) -> BackendCapabilities;

    async fn version(&self) -> Result<CoreVersion, BackendError>;
    async fn general(&self) -> Result<GeneralConfig, BackendError>;
    async fn patch_general(&self, patch: GeneralPatch) -> Result<(), BackendError>;
    async fn reload_config(&self, source: ConfigReloadSource) -> Result<(), BackendError>;

    async fn proxies(&self) -> Result<ProxyCatalog, BackendError>;
    async fn select_proxy(&self, group: &str, proxy: &str) -> Result<(), BackendError>;
    async fn unfix_proxy(&self, group: &str) -> Result<(), BackendError>;
    async fn test_proxy_delay(
        &self,
        proxy: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<u32, BackendError>;
    async fn test_group_delay(
        &self,
        group: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<HashMap<String, u32>, BackendError>;

    async fn connections_snapshot(&self) -> Result<ConnectionSnapshot, BackendError>;
    async fn close_connection(&self, id: &str) -> Result<(), BackendError>;
    async fn close_all_connections(&self) -> Result<(), BackendError>;

    async fn rules(&self) -> Result<Vec<RuleItem>, BackendError>;
    async fn set_rules_disabled(&self, toggles: HashMap<usize, bool>) -> Result<(), BackendError>;
    async fn providers(&self) -> Result<ProviderCatalog, BackendError>;
    async fn update_proxy_provider(&self, name: &str) -> Result<(), BackendError>;
    async fn healthcheck_proxy_provider(&self, name: &str) -> Result<(), BackendError>;
    async fn update_rule_provider(&self, name: &str) -> Result<(), BackendError>;
    async fn update_geo(&self) -> Result<(), BackendError>;
    async fn dns_query(
        &self,
        name: &str,
        record_type: &str,
    ) -> Result<DnsQueryResult, BackendError>;
    async fn flush_dns_cache(&self) -> Result<(), BackendError>;
    async fn flush_fakeip_cache(&self) -> Result<(), BackendError>;

    async fn subscribe_traffic(&self) -> Result<StreamSubscription<TrafficSample>, BackendError>;
    async fn subscribe_memory(&self) -> Result<StreamSubscription<MemorySample>, BackendError>;
    async fn subscribe_connections(
        &self,
    ) -> Result<StreamSubscription<ConnectionSnapshot>, BackendError>;
    async fn subscribe_logs(
        &self,
        level: LogLevel,
    ) -> Result<StreamSubscription<LogEntry>, BackendError>;

    async fn probe_exit_ip(&self) -> Result<ExitIpInfo, BackendError> {
        Err(BackendError::Unsupported("exit ip probe"))
    }

    async fn refresh_exit_ip(&self) -> Result<ExitIpInfo, BackendError> {
        self.probe_exit_ip().await
    }

    async fn probe_service_delay(
        &self,
        target: &ServiceProbeTarget,
        _timeout_ms: u32,
    ) -> ServiceProbeResult {
        ServiceProbeResult {
            name: target.name.clone(),
            url: target.url.clone(),
            delay_ms: None,
            ok: false,
        }
    }

    async fn local_intranet_ip(&self) -> Option<String> {
        None
    }

    async fn runtime_info(&self) -> Result<CoreRuntimeInfo, BackendError> {
        Err(BackendError::Unsupported("core runtime info"))
    }

    async fn capture_overview(&self) -> Result<CaptureOverview, BackendError> {
        Err(BackendError::Unsupported("capture overview"))
    }

    async fn subscribe_dns(&self) -> Result<StreamSubscription<DnsQueryRecord>, BackendError> {
        Err(BackendError::Unsupported("dns watch"))
    }

    async fn recent_dns_queries(&self, _limit: usize) -> Result<Vec<DnsQueryRecord>, BackendError> {
        Err(BackendError::Unsupported("recent dns queries"))
    }

    /// 系统/用户作用域文件由客户端写入，仅通知其他客户端重新读取各自作用域。
    async fn system_proxy_changed(&self) -> Result<(), BackendError> {
        Ok(())
    }

    async fn subscribe_changes(&self) -> Result<StreamSubscription<()>, BackendError> {
        Err(BackendError::Unsupported("configuration changes"))
    }

    async fn subscribe_proxies(&self) -> Result<StreamSubscription<ProxyCatalog>, BackendError> {
        Err(BackendError::Unsupported("proxy watch"))
    }

    async fn traffic_report(
        &self,
        _range: TrafficRange,
        _period_offset: i32,
    ) -> Result<TrafficStatsReport, BackendError> {
        Err(BackendError::Unsupported("persistent traffic report"))
    }

    async fn traffic_report_bucket(
        &self,
        range: TrafficRange,
        period_offset: i32,
        bucket_index: Option<usize>,
    ) -> Result<TrafficStatsReport, BackendError> {
        if bucket_index.is_none() {
            return self.traffic_report(range, period_offset).await;
        }
        Err(BackendError::Unsupported("persistent traffic report"))
    }

    async fn traffic_item_detail(
        &self,
        _dimension: TrafficDimension,
        _name: &str,
        _range: TrafficRange,
        _period_offset: i32,
        _bucket_index: Option<usize>,
    ) -> Result<TrafficDetailReport, BackendError> {
        Err(BackendError::Unsupported("traffic detail report"))
    }

    async fn geo_status(&self) -> Result<GeoStatus, BackendError> {
        Err(BackendError::Unsupported("geo status"))
    }

    async fn update_geo_item(&self, _kind: GeoAssetKind) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("geo update item"))
    }

    async fn set_geo_url_override(
        &self,
        _kind: GeoAssetKind,
        _url: Option<String>,
    ) -> Result<GeoStatus, BackendError> {
        Err(BackendError::Unsupported("geo url override"))
    }

    async fn preview_rule_provider(&self, _name: &str) -> Result<RuleSetPreview, BackendError> {
        Err(BackendError::Unsupported("rule provider preview"))
    }

    async fn tailnet_status(&self) -> Result<TailnetStatus, BackendError> {
        Err(BackendError::Unsupported("tailnet"))
    }

    async fn subscribe_tailnet(&self) -> Result<StreamSubscription<TailnetStatus>, BackendError> {
        Err(BackendError::Unsupported("tailnet watch"))
    }

    async fn set_tailnet_exit_node(&self, _node: Option<&str>) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("tailnet exit node"))
    }

    async fn tailnet_config(&self) -> Result<TailnetConfig, BackendError> {
        Err(BackendError::Unsupported("tailnet config"))
    }

    async fn update_tailnet_config(
        &self,
        _update: TailnetConfigUpdate,
    ) -> Result<TailnetConfig, BackendError> {
        Err(BackendError::Unsupported("tailnet config"))
    }

    async fn tailnet_login(&self) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("tailnet login"))
    }

    async fn tailnet_logout(&self) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("tailnet logout"))
    }

    async fn tailnet_ping(
        &self,
        _addr: &str,
        _timeout_ms: u32,
    ) -> Result<TailnetPingResult, BackendError> {
        Err(BackendError::Unsupported("tailnet ping"))
    }

    async fn mitm_status(&self) -> Result<MitmStatus, BackendError> {
        Err(BackendError::Unsupported("mitm"))
    }

    async fn set_mitm_capture(&self, _enabled: bool) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("mitm capture"))
    }

    async fn mitm_generate_ca(&self) -> Result<MitmCaInfo, BackendError> {
        Err(BackendError::Unsupported("mitm ca generation"))
    }

    async fn mitm_config(&self) -> Result<MitmConfig, BackendError> {
        Err(BackendError::Unsupported("mitm config"))
    }

    async fn update_mitm_config(&self, _config: MitmConfig) -> Result<MitmConfig, BackendError> {
        Err(BackendError::Unsupported("mitm config"))
    }

    async fn mitm_validate_hostnames(
        &self,
        _hostnames: Vec<String>,
    ) -> Result<Vec<MitmValidationIssue>, BackendError> {
        Err(BackendError::Unsupported("mitm validate"))
    }

    async fn mitm_trust_check(&self) -> Result<MitmTrustCheck, BackendError> {
        Err(BackendError::Unsupported("mitm trust check"))
    }

    async fn mitm_export_ca(&self, _path: &str) -> Result<String, BackendError> {
        Err(BackendError::Unsupported("mitm export ca"))
    }

    async fn mitm_modules(&self) -> Result<Vec<MitmModuleStatus>, BackendError> {
        Err(BackendError::Unsupported("mitm modules"))
    }

    async fn mitm_fetch_module(&self, _name: Option<&str>) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("mitm fetch module"))
    }

    async fn mitm_run_script(&self, _name: &str) -> Result<MitmScriptRunResult, BackendError> {
        Err(BackendError::Unsupported("mitm run script"))
    }

    async fn mitm_exchange_detail(
        &self,
        _id: i64,
    ) -> Result<Option<MitmExchangeDetail>, BackendError> {
        Err(BackendError::Unsupported("mitm exchange detail"))
    }

    async fn mitm_exchange_body(
        &self,
        _id: i64,
        _response: bool,
    ) -> Result<Option<MitmBodyPreview>, BackendError> {
        Err(BackendError::Unsupported("mitm exchange body"))
    }

    async fn start_engine(&self) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("engine control"))
    }

    async fn stop_engine(&self) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("engine control"))
    }

    async fn daemon_settings(&self) -> Result<DaemonSettings, BackendError> {
        Err(BackendError::Unsupported("daemon settings"))
    }

    async fn change_daemon_setting(
        &self,
        change: crate::DaemonSetting,
    ) -> Result<DaemonSettings, BackendError> {
        let settings = self.daemon_settings().await?.with_change(change);
        self.set_daemon_settings(settings).await?;
        Ok(settings)
    }

    async fn set_daemon_settings(&self, _settings: DaemonSettings) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("daemon settings"))
    }

    async fn core_memory_detail(&self) -> Result<CoreMemoryDetail, BackendError> {
        Err(BackendError::Unsupported("core memory detail"))
    }

    async fn release_core_memory(&self) -> Result<(), BackendError> {
        Err(BackendError::Unsupported("core release memory"))
    }

    async fn export_backup(
        &self,
        _request: BackupExportRequest,
    ) -> Result<BackupExportReport, BackendError> {
        Err(BackendError::Unsupported("backup & restore"))
    }

    async fn inspect_backup(
        &self,
        _path: &std::path::Path,
    ) -> Result<BackupInspectReport, BackendError> {
        Err(BackendError::Unsupported("backup & restore"))
    }

    async fn restore_backup(
        &self,
        _request: BackupRestoreRequest,
    ) -> Result<BackupRestoreReport, BackendError> {
        Err(BackendError::Unsupported("backup & restore"))
    }

    async fn config_overrides(&self) -> Result<ConfigOverrides, BackendError> {
        Err(BackendError::Unsupported("config overrides"))
    }

    async fn save_config_overrides(
        &self,
        _overrides: ConfigOverrides,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        Err(BackendError::Unsupported("config overrides"))
    }

    async fn import_provider_yaml(
        &self,
        _raw_yaml: String,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        Err(BackendError::Unsupported("config overrides"))
    }
    async fn save_raw_overrides_checked(
        &self,
        expected: String,
        raw_yaml: String,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        if self.config_overrides().await?.raw_yaml != expected {
            return Err(BackendError::Rejected {
                status: Some(409),
                code: Some("stale_overrides".into()),
                message: "Overrides changed in another client. Refresh and retry".into(),
            });
        }
        self.save_raw_overrides_yaml(raw_yaml).await
    }

    async fn save_raw_overrides_yaml(
        &self,
        _raw_yaml: String,
    ) -> Result<ConfigOverrideSaveResult, BackendError> {
        Err(BackendError::Unsupported("config overrides"))
    }
}
