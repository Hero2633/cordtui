use std::collections::HashMap;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::error::BackendError;
use crate::model::*;

/// 标识当前后端实现所支持的能力边界，供 UI 动态启用/隐藏功能。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackendCapabilities {
    pub supports_tun_toggle: bool,
    pub supports_config_reload: bool,
    pub supports_incremental_streams: bool,
    pub supports_dns_watch: bool,
    pub supports_mitm: bool,
    pub supports_tailnet: bool,
}

impl BackendCapabilities {
    pub fn rest_standalone() -> Self {
        Self {
            supports_tun_toggle: true,
            supports_config_reload: true,
            ..Self::default()
        }
    }

    pub fn daemon_native() -> Self {
        Self {
            supports_incremental_streams: true,
            supports_dns_watch: true,
            supports_mitm: true,
            supports_tailnet: true,
            ..Self::rest_standalone()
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

/// 路线 1（REST/WS）与路线 2（Daemon/JSON-RPC）共享的统一后端契约。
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
}
