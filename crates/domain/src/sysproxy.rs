//! 系统代理状态领域模型与跨层控制端口抽象（`SystemProxyController`）。
//! 本模块保持纯领域契约，严禁执行任何文件 I/O、进程调用或环境变量修改。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::BackendError;

/// Linux 系统代理（profile.d / APT / env / 可选 shell hook）的当前状态快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemProxyStatus {
    pub enabled: bool,
    pub port: u16,
    /// 生效范围标识（如 `"system"` / `"user"` / `"none"`）。
    pub scope: String,
    /// 是否检测到 `~/.bashrc` 中已安装 `PROMPT_COMMAND` 动态同步钩子。
    pub has_shell_hook: bool,
    /// 生效的 `no_proxy` / `NO_PROXY` 例外列表。
    pub no_proxy: String,
}

impl Default for SystemProxyStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 0,
            scope: "none".into(),
            has_shell_hook: false,
            no_proxy: String::new(),
        }
    }
}

/// 操作系统代理开关控制端口，由应用层（`cordtui-app`）装配具体实现并注入 TUI。
#[async_trait]
pub trait SystemProxyController: Send + Sync {
    async fn status(&self) -> Result<SystemProxyStatus, BackendError>;
    async fn set_enabled(
        &self,
        enabled: bool,
        port: u16,
    ) -> Result<SystemProxyStatus, BackendError>;
}
