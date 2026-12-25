use thiserror::Error;

/// 与 Concord 内核或守护进程通信时统一的领域错误类型。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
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
    /// 区分鉴权失败与可重试的网关故障，其他拒绝保留原始状态和业务码。
    pub fn from_http_status(status: u16, code: Option<String>, message: impl Into<String>) -> Self {
        let message = message.into();
        match status {
            401 | 403 => Self::Unauthorized { message },
            502 | 503 => Self::Unreachable { message },
            _ => Self::Rejected {
                status: Some(status),
                code,
                message,
            },
        }
    }

    /// 标识该错误是否适合由上层进行指数退避重试。
    pub fn is_retryable(&self) -> bool {
        // 服务端超时和限流可退避重试，保留诊断信息供调用方区分客户端超时。
        matches!(
            self,
            Self::Unreachable { .. }
                | Self::Timeout { .. }
                | Self::StreamClosed { .. }
                | Self::Rejected {
                    status: Some(408 | 429 | 504),
                    ..
                }
        )
    }
}
