//! Concord 路线 2 原生 IPC 协议客户端库。
//!
//! 精确对接上游 `concord-net/concord`（`PROTOCOL_VERSION = 1`）：
//! - `concord-ipc/1` 双向 HMAC-SHA256 握手认证（`auth`）；
//! - 4 字节小端长度前缀帧传输（`frame`）；
//! - JSON-RPC 2.0 并发多路复用、`$/cancel` 取消与 `$/credit` 背压流（`client`）；
//! - 面向双版本兼容（`v0.1.1+3` 与上游 `main`）的强类型 DTO 与方法封装（`types`, `api`）；
//! - `concord <socket>` 宿主托管子进程启动与生命周期管理（`process`）。

pub mod api;
pub mod auth;
pub mod client;
pub mod error;
pub mod frame;
pub mod process;
pub mod types;

/// 上游 Concord 原生 IPC 协议版本（与 `schema/api.json` `version` 一致）。
pub const PROTOCOL_VERSION: u32 = 1;

pub use api::{MethodDescriptor, SUPPORTED_METHODS};
pub use auth::{
    HANDSHAKE_TIMEOUT, SessionToken, TOKEN_LEN, generate_session_token, handshake_initiator,
    handshake_initiator_with_timeout, handshake_responder, handshake_responder_with_timeout,
    validate_session_token,
};
pub use client::{
    ClientConfig, DEFAULT_BATCH_MS, DEFAULT_CREDIT, IpcClient, IpcStream, IpcStreamItem,
    MAX_BATCH_BYTES, MAX_INFLIGHT,
};
pub use error::{
    ERR_CANCELLED, ERR_CONFLICT, ERR_NOT_FOUND, ERR_PAYLOAD_TOO_LARGE, ERR_REJECTED, ERR_TIMEOUT,
    ERR_UNAVAILABLE, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, IpcError, Issue,
    METHOD_NOT_FOUND, PARSE_ERROR, RpcError, RpcErrorData,
};
pub use frame::{MAX_MESSAGE, MAX_REPLY, WRITE_TIMEOUT, read_frame, write_frame};
pub use process::ConcordProcess;
