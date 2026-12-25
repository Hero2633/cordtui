use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::IpcError;

/// Host → Core 单帧上限（与上游 `concord_proto::MAX_MESSAGE` 一致：64 MiB）。
pub const MAX_MESSAGE: u64 = 64 * 1024 * 1024;
/// Core → Host 单帧上限（与上游 `concord_proto::MAX_REPLY` 一致：1 GiB）。
pub const MAX_REPLY: u64 = 1024 * 1024 * 1024;
/// 单帧写入超时时间（与上游 `crates/ipc/src/frame.rs` 一致：10 秒）。
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// 读取一帧 4 字节小端长度前缀数据；遇到帧边界 EOF 返回 `Ok(None)`。
pub async fn read_frame<R>(reader: &mut R, max_len: u64) -> Result<Option<Vec<u8>>, IpcError>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; 4];
    let first = reader.read(&mut header[..1]).await?;
    if first == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut header[1..]).await?;

    let len = u64::from(u32::from_le_bytes(header));
    if len > max_len {
        return Err(IpcError::FrameTooLarge {
            len,
            limit: max_len,
        });
    }
    let alloc_len = usize::try_from(len).map_err(|_| IpcError::FrameTooLarge {
        len,
        limit: max_len,
    })?;
    let mut payload = vec![0u8; alloc_len];
    reader.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

/// 写入一帧 4 字节小端长度前缀数据，使用默认 `WRITE_TIMEOUT`（10s）。
pub async fn write_frame<W>(writer: &mut W, payload: &[u8], max_len: u64) -> Result<(), IpcError>
where
    W: AsyncWrite + Unpin,
{
    write_frame_with_timeout(writer, payload, max_len, WRITE_TIMEOUT).await
}

/// 写入一帧 4 字节小端长度前缀数据并指定写入超时。
pub async fn write_frame_with_timeout<W>(
    writer: &mut W,
    payload: &[u8],
    max_len: u64,
    timeout: Duration,
) -> Result<(), IpcError>
where
    W: AsyncWrite + Unpin,
{
    let len_u64 = payload.len() as u64;
    if len_u64 > max_len {
        return Err(IpcError::FrameTooLarge {
            len: len_u64,
            limit: max_len,
        });
    }
    let len_u32 = u32::try_from(payload.len()).map_err(|_| IpcError::FrameTooLarge {
        len: len_u64,
        limit: max_len,
    })?;
    let header = len_u32.to_le_bytes();

    tokio::time::timeout(timeout, async {
        writer.write_all(&header).await?;
        writer.write_all(payload).await?;
        writer.flush().await?;
        Ok::<(), io::Error>(())
    })
    .await
    .map_err(|_| IpcError::WriteTimeout)??;

    Ok(())
}
