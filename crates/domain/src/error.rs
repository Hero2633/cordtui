use thiserror::Error;

/// 与 Concord 内核或守护进程通信时统一的领域错误类型。
#[derive(Debug, Error)]
pub enum BackendError {
    #[error("authentication failed: {message}")]
    Unauthorized { message: String },

    #[error("core is unreachable: {message}")]
    Unreachable { message: String },

    #[error("protocol or response parse error: {message}")]
    Protocol { message: String },

    #[error("core rejected request (status={status:?}, code={code:?}): {message}")]
    Rejected {
        status: Option<u16>,
        code: Option<String>,
        message: String,
    },

    #[error("request timed out after {timeout_ms}ms")]
    Timeout { timeout_ms: u64 },

    #[error("capability unsupported by active backend: {0}")]
    Unsupported(&'static str),

    #[error("stream closed unexpectedly: {message}")]
    StreamClosed { message: String },

    #[error("internal backend error: {message}")]
    Internal { message: String },
}

impl BackendError {
    /// 标识该错误是否适合由上层进行指数退避重试。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Unreachable { .. } | Self::Timeout { .. } | Self::StreamClosed { .. }
        )
    }
}
