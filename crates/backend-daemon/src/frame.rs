//! `ctl.sock` 控制面帧编解码与单次请求交换原语。
//!
//! 线协议约定（须与 `cordd` 服务端严格一致）：
//! - 传输层：Unix Domain Socket（`tokio::net::UnixStream`）
//! - 帧格式：`4 字节小端 u32 长度前缀 + UTF-8 JSON 编码的 cordtui_domain::CtlEnvelope`
//! - 单帧最大长度：`MAX_CTL_FRAME_BYTES = 64 MiB`，禁止 0 字节帧
//! - 写超时：`CTL_WRITE_TIMEOUT = 10s`

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cordtui_domain::{
    BackendError, CTL_PROTOCOL_VERSION, CtlEnvelope, CtlMessage, CtlRequest, CtlResponse,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::timeout;

/// 单帧 JSON 载荷最大允许字节数（64 MiB）。
pub const MAX_CTL_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// 单次写帧默认超时时长（10 秒）。
pub const CTL_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

/// 分配进程内单调递增的控制面请求关联 ID。
pub(crate) fn next_request_id() -> u64 {
    NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed)
}

/// 将 `CtlEnvelope` 编码为「4 字节小端长度前缀 + UTF-8 JSON」并写入流（受写超时保护）。
pub async fn write_ctl_frame<W>(
    writer: &mut W,
    envelope: &CtlEnvelope,
    write_timeout: Duration,
) -> Result<(), BackendError>
where
    W: AsyncWrite + Unpin,
{
    let payload = serde_json::to_vec(envelope).map_err(|err| BackendError::Protocol {
        message: format!("failed to serialize ctl envelope: {err}"),
    })?;
    if payload.is_empty() || payload.len() > MAX_CTL_FRAME_BYTES {
        return Err(BackendError::Protocol {
            message: format!(
                "ctl frame length {} out of bounds (1..={MAX_CTL_FRAME_BYTES})",
                payload.len()
            ),
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| BackendError::Protocol {
        message: "ctl frame length exceeds u32::MAX".into(),
    })?;
    let header = len.to_le_bytes();

    let timeout_ms = write_timeout.as_millis().min(u128::from(u64::MAX)) as u64;
    let write_fut = async {
        writer.write_all(&header).await?;
        writer.write_all(&payload).await?;
        writer.flush().await?;
        Ok::<(), std::io::Error>(())
    };

    timeout(write_timeout, write_fut)
        .await
        .map_err(|_| BackendError::Timeout { timeout_ms })?
        .map_err(|err| BackendError::StreamClosed {
            message: format!("failed to write ctl frame: {err}"),
        })
}

/// 从流中读取一帧「4 字节小端长度前缀 + UTF-8 JSON」并反序列化为 `CtlEnvelope`。
pub async fn read_ctl_frame<R>(reader: &mut R) -> Result<CtlEnvelope, BackendError>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; 4];
    reader
        .read_exact(&mut header)
        .await
        .map_err(|err| BackendError::StreamClosed {
            message: format!("failed to read ctl frame header: {err}"),
        })?;

    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_CTL_FRAME_BYTES {
        return Err(BackendError::Protocol {
            message: format!("received invalid ctl frame length {len} (1..={MAX_CTL_FRAME_BYTES})"),
        });
    }

    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .await
        .map_err(|err| BackendError::StreamClosed {
            message: format!("failed to read ctl frame payload: {err}"),
        })?;

    let envelope: CtlEnvelope =
        serde_json::from_slice(&buf).map_err(|err| BackendError::Protocol {
            message: format!("failed to parse ctl envelope JSON: {err}"),
        })?;

    if envelope.version != CTL_PROTOCOL_VERSION {
        return Err(BackendError::Protocol {
            message: format!(
                "unsupported ctl protocol version {} (expected {CTL_PROTOCOL_VERSION})",
                envelope.version
            ),
        });
    }

    Ok(envelope)
}

/// 发起一次单次控制面 RPC（短连接 Unix Socket，受 `request_timeout` 全链路超时保护）。
pub(crate) async fn exchange_unary(
    socket_path: &Path,
    request_timeout: Duration,
    request: CtlRequest,
) -> Result<CtlResponse, BackendError> {
    let timeout_ms = request_timeout.as_millis().min(u128::from(u64::MAX)) as u64;
    let id = next_request_id();
    let envelope = CtlEnvelope::request(id, request);

    let fut = async {
        let mut stream =
            UnixStream::connect(socket_path)
                .await
                .map_err(|err| BackendError::Unreachable {
                    message: format!(
                        "failed to connect to cordd socket '{}': {err}",
                        socket_path.display()
                    ),
                })?;

        let write_budget = request_timeout.min(CTL_WRITE_TIMEOUT);
        write_ctl_frame(&mut stream, &envelope, write_budget).await?;

        let reply = read_ctl_frame(&mut stream).await?;
        if reply.id != id {
            return Err(BackendError::Protocol {
                message: format!(
                    "mismatched ctl response id: expected {id}, got {}",
                    reply.id
                ),
            });
        }
        match reply.message {
            CtlMessage::Response(CtlResponse::Error(err)) => Err(err.into()),
            CtlMessage::Response(resp) => Ok(resp),
            CtlMessage::Request(_) => Err(BackendError::Protocol {
                message: "expected ctl response envelope, got request".into(),
            }),
        }
    };

    timeout(request_timeout, fut)
        .await
        .map_err(|_| BackendError::Timeout { timeout_ms })?
}

/// 辅助函数：将非预期响应变体统一映射为协议错误。
pub(crate) fn unexpected_response(expected: &'static str, actual: &CtlResponse) -> BackendError {
    BackendError::Protocol {
        message: format!(
            "unexpected ctl response: expected {expected}, got {:?}",
            std::mem::discriminant(actual)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_roundtrip_and_bounds_checks() {
        let (mut tx, mut rx) = tokio::io::duplex(4096);
        let req = CtlEnvelope::request(7, CtlRequest::GetCapabilities);
        write_ctl_frame(&mut tx, &req, CTL_WRITE_TIMEOUT)
            .await
            .expect("write frame");
        let decoded = read_ctl_frame(&mut rx).await.expect("read frame");
        assert_eq!(decoded, req);

        // 0 字节帧必须报错。
        tx.write_all(&0u32.to_le_bytes()).await.expect("write zero");
        let err = read_ctl_frame(&mut rx)
            .await
            .expect_err("zero frame must fail");
        assert!(matches!(err, BackendError::Protocol { .. }));

        // 超过 64 MiB 上限必须报错。
        let oversized = (MAX_CTL_FRAME_BYTES as u32) + 1;
        tx.write_all(&oversized.to_le_bytes())
            .await
            .expect("write oversized");
        let err = read_ctl_frame(&mut rx)
            .await
            .expect_err("oversized frame must fail");
        assert!(matches!(err, BackendError::Protocol { .. }));
    }

    #[tokio::test]
    async fn rejects_mismatched_protocol_version() {
        let (mut tx, mut rx) = tokio::io::duplex(4096);
        let bad = CtlEnvelope {
            version: CTL_PROTOCOL_VERSION + 99,
            id: 1,
            message: CtlMessage::Response(CtlResponse::Ack),
        };
        write_ctl_frame(&mut tx, &bad, CTL_WRITE_TIMEOUT)
            .await
            .expect("write bad version");
        let err = read_ctl_frame(&mut rx)
            .await
            .expect_err("wrong version must fail");
        assert!(matches!(err, BackendError::Protocol { .. }));
    }
}
