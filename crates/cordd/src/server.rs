//! `/run/cordtui/ctl.sock` 控制面多客户端 Unix Socket 服务器。
//!
//! 线协议与 `crates/backend-daemon` 严格一致：
//! **4 字节小端 `u32` 长度前缀 + UTF-8 JSON 编码的 [`cordtui_domain::CtlEnvelope`]**
//! （单帧上限 64 MiB，写超时 10 秒）。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cordtui_domain::{
    BackendError, CTL_PROTOCOL_VERSION, CtlEnvelope, CtlMessage, CtlRequest, CtlResponse,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::hub::{DaemonHub, HubSubscription};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// 控制面单帧上限（64 MiB，与 `backend-daemon` 一致）。
pub const CTL_MAX_FRAME: u64 = 64 * 1024 * 1024;
/// 控制面单帧写入超时（10 秒，与 `backend-daemon` 一致）。
pub const CTL_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

const CONN_OUTBOX_CAPACITY: usize = 256;

/// 控制面线协议帧读写辅助（公开给集成测试直接对接）。
pub mod wire {
    use super::*;

    /// 读取一帧 4 字节小端长度前缀的 `CtlEnvelope`；遇到帧边界 EOF 返回 `Ok(None)`。
    pub async fn read_envelope<R>(reader: &mut R) -> io::Result<Option<CtlEnvelope>>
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
        if len == 0 || len > CTL_MAX_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ctl frame {len} out of bounds (1..={CTL_MAX_FRAME})"),
            ));
        }
        let alloc_len = usize::try_from(len)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "ctl frame length overflow"))?;
        let mut payload = vec![0u8; alloc_len];
        reader.read_exact(&mut payload).await?;

        let env = serde_json::from_slice::<CtlEnvelope>(&payload)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        Ok(Some(env))
    }

    /// 将 `CtlEnvelope` 编码为 4 字节小端长度前缀帧并带 10s 超时写入。
    pub async fn write_envelope<W>(writer: &mut W, envelope: &CtlEnvelope) -> io::Result<()>
    where
        W: AsyncWrite + Unpin,
    {
        let payload = serde_json::to_vec(envelope)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        let len_u64 = payload.len() as u64;
        if len_u64 > CTL_MAX_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ctl frame {len_u64} exceeds limit {CTL_MAX_FRAME}"),
            ));
        }
        let len_u32 = u32::try_from(payload.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "ctl frame length overflow"))?;
        let header = len_u32.to_le_bytes();

        tokio::time::timeout(CTL_WRITE_TIMEOUT, async {
            writer.write_all(&header).await?;
            writer.write_all(&payload).await?;
            writer.flush().await?;
            Ok::<(), io::Error>(())
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ctl frame write timed out"))??;

        Ok(())
    }
}

/// 控制面 Unix Socket 监听服务句柄。
pub struct CtlServer {
    socket_path: PathBuf,
    listener: UnixListener,
    hub: Arc<DaemonHub>,
}

impl CtlServer {
    /// 准备父目录权限（`0750`）、安全清理无监听者的残留 Socket 并绑定监听（`0660`）。
    pub async fn bind(socket_path: impl AsRef<Path>, hub: Arc<DaemonHub>) -> io::Result<Self> {
        let socket_path = socket_path.as_ref().to_path_buf();
        prepare_ctl_parent(&socket_path)?;
        ensure_stale_socket_removed(&socket_path).await?;

        let listener = UnixListener::bind(&socket_path)?;
        #[cfg(unix)]
        {
            std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o660))?;
        }
        info!(socket = %socket_path.display(), "cordd control socket listening");

        Ok(Self {
            socket_path,
            listener,
            hub,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// 接受多客户端并发连接直到 `shutdown` 触发，并在退出前删除 Socket 文件。
    pub async fn serve(self, shutdown: CancellationToken) {
        let mut conn_tasks = tokio::task::JoinSet::new();

        loop {
            while conn_tasks.try_join_next().is_some() {}

            let accepted = tokio::select! {
                biased;
                () = shutdown.cancelled() => break,
                res = self.listener.accept() => res,
            };

            match accepted {
                Ok((stream, _addr)) => {
                    let hub = Arc::clone(&self.hub);
                    let conn_shutdown = shutdown.child_token();
                    conn_tasks.spawn(async move {
                        handle_client(stream, hub, conn_shutdown).await;
                    });
                }
                Err(err) => {
                    warn!(error = %err, "ctl.sock accept error");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }

        drop(self.listener);
        // 关闭连接的同时允许已进入配置事务的请求完成。异常终止由启动恢复处理。
        while conn_tasks.join_next().await.is_some() {}
        if std::fs::symlink_metadata(&self.socket_path).is_ok() {
            let _ = std::fs::remove_file(&self.socket_path);
        }
        info!(socket = %self.socket_path.display(), "cordd control socket closed");
    }
}

async fn handle_client(stream: UnixStream, hub: Arc<DaemonHub>, shutdown: CancellationToken) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (outbox, mut outbox_rx) = mpsc::channel::<CtlEnvelope>(CONN_OUTBOX_CAPACITY);
    let conn_cancel = shutdown.child_token();

    let writer_cancel = conn_cancel.clone();
    let writer_task = tokio::spawn(async move {
        loop {
            let env = tokio::select! {
                biased;
                () = writer_cancel.cancelled() => break,
                msg = outbox_rx.recv() => match msg {
                    Some(env) => env,
                    None => break,
                },
            };
            if let Err(err) = wire::write_envelope(&mut writer, &env).await {
                debug!(error = %err, "ctl client writer stopped");
                writer_cancel.cancel();
                break;
            }
        }
    });

    let next_stream_id = Arc::new(AtomicU64::new(1));
    let active_streams: Arc<Mutex<HashMap<u64, CancellationToken>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let mut rpc_tasks = tokio::task::JoinSet::new();

    loop {
        while rpc_tasks.try_join_next().is_some() {}

        let read_res = tokio::select! {
            biased;
            () = conn_cancel.cancelled() => break,
            res = wire::read_envelope(&mut reader) => res,
        };

        let envelope = match read_res {
            Ok(Some(env)) => env,
            Ok(None) => break,
            Err(err) => {
                debug!(error = %err, "ctl client read error");
                break;
            }
        };

        let req_id = envelope.id;
        if envelope.version != CTL_PROTOCOL_VERSION {
            let err_env = CtlEnvelope::error(
                req_id,
                BackendError::Protocol {
                    message: format!(
                        "unsupported ctl protocol version {}, expected {CTL_PROTOCOL_VERSION}",
                        envelope.version
                    ),
                },
            );
            let _ = outbox.send(err_env).await;
            continue;
        }

        let CtlMessage::Request(req) = envelope.message else {
            let err_env = CtlEnvelope::error(
                req_id,
                BackendError::Protocol {
                    message: "server only accepts CtlMessage::Request".to_string(),
                },
            );
            let _ = outbox.send(err_env).await;
            continue;
        };

        match req {
            CtlRequest::Subscribe { kind } => match hub.subscribe(kind).await {
                Ok(sub) => {
                    let stream_id = next_stream_id.fetch_add(1, Ordering::Relaxed);
                    let sub_cancel = conn_cancel.child_token();
                    active_streams
                        .lock()
                        .await
                        .insert(stream_id, sub_cancel.clone());

                    let ack =
                        CtlEnvelope::response(req_id, CtlResponse::Subscribed { stream_id, kind });
                    if outbox.send(ack).await.is_err() {
                        break;
                    }
                    spawn_stream_pusher(
                        stream_id,
                        sub,
                        outbox.clone(),
                        sub_cancel,
                        Arc::clone(&active_streams),
                    );
                }
                Err(err) => {
                    let _ = outbox.send(CtlEnvelope::error(req_id, err)).await;
                }
            },
            CtlRequest::Unsubscribe { stream_id } => {
                if let Some(tok) = active_streams.lock().await.remove(&stream_id) {
                    tok.cancel();
                }
                let _ = outbox
                    .send(CtlEnvelope::response(req_id, CtlResponse::Ack))
                    .await;
            }
            other_req => {
                let hub_clone = Arc::clone(&hub);
                let outbox_clone = outbox.clone();
                rpc_tasks.spawn(async move {
                    let resp = hub_clone.handle_request(other_req).await;
                    let _ = outbox_clone.send(CtlEnvelope::response(req_id, resp)).await;
                });
            }
        }
    }

    // 客户端断开：立即取消所有挂起的流转发任务，触发 HubSubscription Drop 回收上游流。
    conn_cancel.cancel();
    {
        let mut streams = active_streams.lock().await;
        for (_, tok) in streams.drain() {
            tok.cancel();
        }
    }
    // 连接中断可能发生在磁盘写入与内核确认之间。让在途操作结束，响应通道可先关闭。
    while rpc_tasks.join_next().await.is_some() {}
    drop(outbox);
    let _ = writer_task.await;
}

fn spawn_stream_pusher(
    stream_id: u64,
    mut sub: HubSubscription,
    outbox: mpsc::Sender<CtlEnvelope>,
    cancel: CancellationToken,
    active_streams: Arc<Mutex<HashMap<u64, CancellationToken>>>,
) {
    tokio::spawn(async move {
        loop {
            let next_frame = tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                frame = sub.rx.recv() => frame,
            };
            let Some(frame) = next_frame else {
                break;
            };
            let env = CtlEnvelope::response(0, CtlResponse::StreamFrame { stream_id, frame });
            let send_res = tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                res = outbox.send(env) => res,
            };
            if send_res.is_err() {
                break;
            }
        }
        // 显式 drop `sub` 以立即释放引用计数，并从活跃表移除
        drop(sub);
        active_streams.lock().await.remove(&stream_id);
    });
}

fn prepare_ctl_parent(socket_path: &Path) -> io::Result<()> {
    let Some(parent) = socket_path.parent() else {
        return Ok(());
    };
    if parent.as_os_str().is_empty() {
        return Ok(());
    }
    match std::fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "refusing symlink or non-directory ctl socket parent {}",
                        parent.display()
                    ),
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(parent)?;
        }
        Err(err) => return Err(err),
    }
    #[cfg(unix)]
    {
        let is_shared_root = matches!(parent.to_str(), Some("/tmp" | "/var/tmp" | "/run" | "/"));
        if !is_shared_root {
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750))?;
        }
    }
    Ok(())
}

async fn ensure_stale_socket_removed(socket_path: &Path) -> io::Result<()> {
    // 使用 `symlink_metadata` 兼容悬空符号链接残留（`Path::exists` 对悬空 symlink 返回 false）。
    let meta = match std::fs::symlink_metadata(socket_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("ctl socket path is a directory: {}", socket_path.display()),
        ));
    }
    if meta.file_type().is_symlink() {
        return std::fs::remove_file(socket_path);
    }
    // 先探测该路径是否已有活跃守护进程在监听，防止误删正在服务的 socket。
    match UnixStream::connect(socket_path).await {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!(
                "another cordd instance is already listening on {}",
                socket_path.display()
            ),
        )),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            std::fs::remove_file(socket_path)
        }
        Err(err) => Err(err),
    }
}
