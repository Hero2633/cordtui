//! 终端交互界面层（ratatui + crossterm）。
//! 严禁直接依赖具体后端实现或网络传输库，仅通过 `cordtui_domain` 定义的 Trait 交互。
//! 具体实现计划见 `docs/roadmap.md`（Phase 1 T3~T5）与 `docs/keybindings.md`。

use std::sync::Arc;

use cordtui_domain::{CoreBackend, ProfileStore};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TuiError {
    #[error("terminal I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// TUI 启动配置。
#[derive(Debug, Clone)]
pub struct TuiConfig {
    pub mouse_enabled: bool,
    /// 可配置的延迟探测 URL（可在 app.toml 中替换为自建探测端点或留空禁用默认外网探测）。
    pub delay_test_url: Option<String>,
    pub delay_test_timeout_ms: u32,
    pub delay_test_concurrency: usize,
    pub log_buffer_capacity: usize,
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            mouse_enabled: true,
            delay_test_url: None,
            delay_test_timeout_ms: 5000,
            delay_test_concurrency: 16,
            log_buffer_capacity: 2000,
        }
    }
}

/// 占位入口，将在 Phase 1 T3 接入完整事件循环与终端 RAII 守护。
pub async fn run(
    _backend: Arc<dyn CoreBackend>,
    _profiles: Option<Arc<dyn ProfileStore>>,
    _config: TuiConfig,
) -> Result<(), TuiError> {
    Ok(())
}
