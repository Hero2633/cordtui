//! 路线 1 后端实现：对接 Concord 独立模式下的 REST 与 WebSocket 控制器。
//! 具体实现计划见 `docs/roadmap.md`（Phase 1 T2）与 `docs/concord-protocol.md`。

/// REST 后端连接配置。
#[derive(Debug, Clone)]
pub struct RestBackendConfig {
    pub base_url: String,
    pub secret: Option<String>,
}
