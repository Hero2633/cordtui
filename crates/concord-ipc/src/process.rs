use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tracing::{debug, warn};

use crate::auth::{handshake_responder_with_timeout, validate_session_token};
use crate::client::IpcClient;
use crate::error::IpcError;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// 宿主托管模式下的 Concord 子进程句柄。
///
/// 按上游约定：
/// 1. 宿主在 `0700` 私有目录监听 `0600` Unix Domain Socket；
/// 2. 启动 `concord <socket_path>`，通过 `stdin` 写入 `<token>\n` 后关闭 `stdin`；
/// 3. 等待 `concord` 反向连接并完成 `concord-ipc/1` 双向 HMAC-SHA256 握手；
/// 4. 关闭 IPC 连接时，`concord` 收到 EOF 后会在 3s 内自动清理 TUN 并优雅退出。
pub struct ConcordProcess {
    child: Child,
    socket_path: PathBuf,
    stderr_task: Option<tokio::task::JoinHandle<()>>,
}

impl ConcordProcess {
    /// 启动受托管的 `concord` 子进程并等待其完成反向连接与双向认证握手。
    #[cfg(unix)]
    pub async fn spawn(
        concord_bin: impl AsRef<Path>,
        socket_path: impl AsRef<Path>,
        token: &str,
        timeout: Duration,
    ) -> Result<(IpcClient, Self), IpcError> {
        validate_session_token(token)?;

        let socket_path = socket_path.as_ref().to_path_buf();
        prepare_socket_parent(&socket_path)?;
        cleanup_stale_socket(&socket_path);

        let listener = tokio::net::UnixListener::bind(&socket_path)?;
        std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))?;

        let mut command = Command::new(concord_bin.as_ref());
        command
            .arg(&socket_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command
            .spawn()
            .map_err(|err| IpcError::ProcessSpawn(err.to_string()))?;

        // 将 32 位十六进制令牌写入 stdin 并立即关闭 stdin（上游 `read_token` 读第一行）。
        if let Some(mut stdin) = child.stdin.take() {
            let line = format!("{token}\n");
            let write_res = async {
                stdin.write_all(line.as_bytes()).await?;
                stdin.flush().await?;
                stdin.shutdown().await
            }
            .await;
            drop(stdin);
            if let Err(err) = write_res {
                let _ = child.kill().await;
                let _ = child.wait().await;
                cleanup_stale_socket(&socket_path);
                return Err(IpcError::Io(err));
            }
        } else {
            let _ = child.kill().await;
            let _ = child.wait().await;
            cleanup_stale_socket(&socket_path);
            return Err(IpcError::ProcessSpawn(
                "concord child stdin handle unavailable".to_string(),
            ));
        }

        let mut stderr = child.stderr.take();
        let accept_deadline = tokio::time::Instant::now() + timeout;

        let mut stream = tokio::select! {
            biased;
            accepted = tokio::time::timeout_at(accept_deadline, listener.accept()) => {
                match accepted {
                    Ok(Ok((stream, _addr))) => stream,
                    Ok(Err(err)) => {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        cleanup_stale_socket(&socket_path);
                        return Err(IpcError::Io(err));
                    }
                    Err(_) => {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        cleanup_stale_socket(&socket_path);
                        return Err(IpcError::HandshakeTimeout);
                    }
                }
            }
            exited = child.wait() => {
                let status = exited.ok().and_then(|s| s.code());
                let stderr_text = read_stderr_snippet(stderr.take()).await;
                cleanup_stale_socket(&socket_path);
                return Err(IpcError::ProcessExited {
                    status,
                    stderr: stderr_text,
                });
            }
        };

        // 反向连接已建立，立刻释放监听句柄避免其它进程再连接同一路径。
        drop(listener);

        let remaining = accept_deadline
            .saturating_duration_since(tokio::time::Instant::now())
            .max(Duration::from_millis(50));
        if let Err(err) = handshake_responder_with_timeout(&mut stream, token, remaining).await {
            let _ = child.kill().await;
            let _ = child.wait().await;
            cleanup_stale_socket(&socket_path);
            return Err(err);
        }

        let stderr_task = stderr.map(|pipe| {
            tokio::spawn(async move {
                let mut lines = BufReader::new(pipe).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        debug!(target: "concord_core_stderr", "{trimmed}");
                    }
                }
            })
        });

        let client = IpcClient::from_unix_stream(stream);
        Ok((
            client,
            Self {
                child,
                socket_path,
                stderr_task,
            },
        ))
    }

    /// 返回当前托管子进程 PID（已退出时为 `None`）。
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// 返回绑定的 Unix Socket 路径。
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// 非阻塞检查子进程是否已退出。
    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, IpcError> {
        Ok(self.child.try_wait()?)
    }

    /// 等待子进程退出（可用于监控内核异常崩溃）。
    pub async fn wait(&mut self) -> Result<ExitStatus, IpcError> {
        Ok(self.child.wait().await?)
    }

    /// 优雅关闭子进程：先关闭 IPC 连接触发上游自动清理退出，超时后强制终止并清理 Socket。
    pub async fn shutdown(
        mut self,
        client: &IpcClient,
        grace_timeout: Duration,
    ) -> Result<Option<ExitStatus>, IpcError> {
        client.close();
        let status = match tokio::time::timeout(grace_timeout, self.child.wait()).await {
            Ok(Ok(status)) => Some(status),
            Ok(Err(err)) => {
                cleanup_stale_socket(&self.socket_path);
                return Err(IpcError::Io(err));
            }
            Err(_) => {
                warn!("concord child did not exit within grace period; killing");
                let _ = self.child.kill().await;
                self.child.wait().await.ok()
            }
        };
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        cleanup_stale_socket(&self.socket_path);
        Ok(status)
    }
}

impl Drop for ConcordProcess {
    fn drop(&mut self) {
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        cleanup_stale_socket(&self.socket_path);
    }
}

#[cfg(unix)]
fn prepare_socket_parent(socket_path: &Path) -> Result<(), IpcError> {
    let Some(parent) = socket_path.parent() else {
        return Ok(());
    };
    if parent.as_os_str().is_empty() {
        return Ok(());
    }
    match std::fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(IpcError::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("refusing symlink socket parent {}", parent.display()),
                )));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(parent)?;
        }
        Err(err) => return Err(IpcError::Io(err)),
    }
    // 避免修改系统共享目录（如 `/tmp`、`/var/tmp`、`/run`）权限；仅对私有子目录收紧为 0700。
    let is_shared_root = matches!(parent.to_str(), Some("/tmp" | "/var/tmp" | "/run" | "/"));
    if !is_shared_root {
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn cleanup_stale_socket(path: &Path) {
    // 使用 `symlink_metadata` 兼容悬空符号链接残留，防止 `bind` 因 EADDRINUSE 失败。
    if std::fs::symlink_metadata(path).is_ok() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(unix)]
async fn read_stderr_snippet(stderr: Option<tokio::process::ChildStderr>) -> String {
    let Some(pipe) = stderr else {
        return String::new();
    };
    let mut lines = BufReader::new(pipe).lines();
    let mut collected = Vec::new();
    for _ in 0..8 {
        match tokio::time::timeout(Duration::from_millis(200), lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    collected.push(trimmed.to_string());
                }
            }
            _ => break,
        }
    }
    collected.join(" | ")
}
