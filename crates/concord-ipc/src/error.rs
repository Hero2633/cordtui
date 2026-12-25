use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 标准 JSON-RPC 2.0 错误码。
pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const INTERNAL_ERROR: i32 = -32603;

/// 上游 Concord 扩展 JSON-RPC 2.0 错误码（-32010 区间）。
pub const ERR_NOT_FOUND: i32 = -32010;
pub const ERR_REJECTED: i32 = -32011;
pub const ERR_CONFLICT: i32 = -32012;
pub const ERR_CANCELLED: i32 = -32014;
pub const ERR_TIMEOUT: i32 = -32015;
pub const ERR_UNAVAILABLE: i32 = -32016;
pub const ERR_PAYLOAD_TOO_LARGE: i32 = -32017;

/// 配置校验或拒绝错误中的单条问题描述。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Issue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    pub message: String,
}

/// 上游 Concord JSON-RPC 错误的结构化 `data` 字段（客户端应按 `kind` 分支）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RpcErrorData {
    InvalidParams {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    Unsupported {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capability: Option<String>,
    },
    NotFound {
        #[serde(default)]
        entity: String,
        #[serde(default)]
        name: String,
    },
    #[serde(rename_all = "camelCase")]
    Rejected {
        #[serde(default)]
        issues: Vec<Issue>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fell_back: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    Conflict {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
    },
    Cancelled,
    Timeout {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<u64>,
    },
    Unavailable {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    PayloadTooLarge {
        #[serde(default)]
        limit: u64,
    },
    Internal,
    /// 兼容未来内核扩展的未知错误类型。
    #[serde(other)]
    Unknown,
}

impl RpcErrorData {
    /// 返回上游 `schema/api.json` 定义的稳定 `kind` 名称。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidParams { .. } => "invalid_params",
            Self::Unsupported { .. } => "unsupported",
            Self::NotFound { .. } => "not_found",
            Self::Rejected { .. } => "rejected",
            Self::Conflict { .. } => "conflict",
            Self::Cancelled => "cancelled",
            Self::Timeout { .. } => "timeout",
            Self::Unavailable { .. } => "unavailable",
            Self::PayloadTooLarge { .. } => "payload_too_large",
            Self::Internal => "internal",
            Self::Unknown => "unknown",
        }
    }

    /// 返回对应的标准或扩展 JSON-RPC 错误码。
    pub fn default_code(&self) -> i32 {
        match self {
            Self::InvalidParams { .. } => INVALID_PARAMS,
            Self::Unsupported { .. } => METHOD_NOT_FOUND,
            Self::NotFound { .. } => ERR_NOT_FOUND,
            Self::Rejected { .. } => ERR_REJECTED,
            Self::Conflict { .. } => ERR_CONFLICT,
            Self::Cancelled => ERR_CANCELLED,
            Self::Timeout { .. } => ERR_TIMEOUT,
            Self::Unavailable { .. } => ERR_UNAVAILABLE,
            Self::PayloadTooLarge { .. } => ERR_PAYLOAD_TOO_LARGE,
            Self::Internal | Self::Unknown => INTERNAL_ERROR,
        }
    }
}

/// JSON-RPC 2.0 响应中的错误对象。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<RpcErrorData>,
}

impl Default for RpcError {
    fn default() -> Self {
        Self {
            code: INTERNAL_ERROR,
            message: String::new(),
            data: None,
        }
    }
}

impl RpcError {
    pub fn kind(&self) -> &'static str {
        if let Some(data) = &self.data {
            return data.kind();
        }
        match self.code {
            INVALID_PARAMS => "invalid_params",
            METHOD_NOT_FOUND => "unsupported",
            ERR_NOT_FOUND => "not_found",
            ERR_REJECTED => "rejected",
            ERR_CONFLICT => "conflict",
            ERR_CANCELLED => "cancelled",
            ERR_TIMEOUT => "timeout",
            ERR_UNAVAILABLE => "unavailable",
            ERR_PAYLOAD_TOO_LARGE => "payload_too_large",
            _ => "internal",
        }
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self.data, Some(RpcErrorData::NotFound { .. })) || self.code == ERR_NOT_FOUND
    }

    pub fn is_unsupported(&self) -> bool {
        matches!(self.data, Some(RpcErrorData::Unsupported { .. })) || self.code == METHOD_NOT_FOUND
    }

    pub fn is_rejected(&self) -> bool {
        matches!(self.data, Some(RpcErrorData::Rejected { .. })) || self.code == ERR_REJECTED
    }

    pub fn is_conflict(&self) -> bool {
        matches!(self.data, Some(RpcErrorData::Conflict { .. })) || self.code == ERR_CONFLICT
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self.data, Some(RpcErrorData::Cancelled)) || self.code == ERR_CANCELLED
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "rpc {} ({}): {}", self.kind(), self.code, self.message)
    }
}

/// `cordtui-concord-ipc` 统一错误类型。
#[derive(Debug, Error)]
pub enum IpcError {
    #[error("session token must be 32 lowercase hex ASCII characters")]
    InvalidToken,

    #[error("IPC handshake timed out")]
    HandshakeTimeout,

    #[error("IPC handshake failed: {0}")]
    HandshakeFailed(String),

    #[error("IPC frame size {len} exceeds limit {limit} bytes")]
    FrameTooLarge { len: u64, limit: u64 },

    #[error("IPC frame write timed out")]
    WriteTimeout,

    #[error("IPC I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("IPC JSON serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("IPC protocol violation: {0}")]
    Protocol(String),

    #[error("{0}")]
    Rpc(RpcError),

    #[error("IPC session is closed")]
    Closed,

    #[error("too many in-flight RPC requests")]
    InflightLimitReached,

    #[error("failed to spawn concord process: {0}")]
    ProcessSpawn(String),

    #[error("concord process exited before IPC handshake completed (code={status:?}): {stderr}")]
    ProcessExited { status: Option<i32>, stderr: String },
}
