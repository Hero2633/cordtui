//! 控制面按需流订阅器：支持独立 Unix Socket 长连接、断线指数退避重连与取消即释放。

use std::path::PathBuf;
use std::time::Duration;

use cordtui_domain::{
    BackendError, CtlEnvelope, CtlMessage, CtlRequest, CtlResponse, CtlStreamFrame, CtlStreamKind,
    StreamEvent, StreamSubscription,
};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use tracing::debug;

use crate::frame::{CTL_WRITE_TIMEOUT, next_request_id, read_ctl_frame, write_ctl_frame};

const STREAM_CHANNEL_CAPACITY: usize = 64;
const UNSUBSCRIBE_TIMEOUT: Duration = Duration::from_millis(200);

/// 断线重连指数退避序列：`500ms -> 1s -> 2s -> 5s`（封顶 5 秒）。
pub(crate) fn reconnect_backoff(attempt: u32) -> Duration {
    match attempt {
        0 | 1 => Duration::from_millis(500),
        2 => Duration::from_secs(1),
        3 => Duration::from_secs(2),
        _ => Duration::from_secs(5),
    }
}

/// 启动一条按需控制面流订阅：
/// - 每条流独占一条 Unix Socket 长连接，避免与 unary 或其他流互相阻塞；
/// - 取消或 `StreamSubscription` 被 `Drop` 时，尽力发送 `Unsubscribe` 并立即关闭连接，零任务/连接泄漏。
pub(crate) fn spawn_ctl_stream<T, F>(
    socket_path: PathBuf,
    kind: CtlStreamKind,
    connect_timeout: Duration,
    extract: F,
) -> StreamSubscription<T>
where
    T: Send + 'static,
    F: Fn(CtlStreamFrame) -> Result<StreamEvent<T>, BackendError> + Send + 'static,
{
    let (tx, rx) = mpsc::channel::<StreamEvent<T>>(STREAM_CHANNEL_CAPACITY);
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();

    tokio::spawn(async move {
        let mut attempt: u32 = 0;

        loop {
            if task_cancel.is_cancelled() || tx.is_closed() {
                break;
            }

            let connect_res = task_cancel
                .run_until_cancelled(timeout(connect_timeout, UnixStream::connect(&socket_path)))
                .await;

            let Some(timed_conn) = connect_res else {
                break;
            };

            let mut stream = match timed_conn {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    attempt = attempt.saturating_add(1);
                    if !notify_reconnecting(
                        &tx,
                        &task_cancel,
                        attempt,
                        format!("connect failed: {err}"),
                    )
                    .await
                    {
                        break;
                    }
                    if wait_backoff(&task_cancel, attempt).await {
                        break;
                    }
                    continue;
                }
                Err(_) => {
                    attempt = attempt.saturating_add(1);
                    if !notify_reconnecting(&tx, &task_cancel, attempt, "connect timeout".into())
                        .await
                    {
                        break;
                    }
                    if wait_backoff(&task_cancel, attempt).await {
                        break;
                    }
                    continue;
                }
            };

            let sub_req_id = next_request_id();
            let sub_env = CtlEnvelope::request(sub_req_id, CtlRequest::Subscribe { kind });
            let write_budget = connect_timeout.min(CTL_WRITE_TIMEOUT);

            let subscribe_res = task_cancel
                .run_until_cancelled(async {
                    write_ctl_frame(&mut stream, &sub_env, write_budget).await?;
                    timeout(connect_timeout, read_ctl_frame(&mut stream))
                        .await
                        .map_err(|_| BackendError::Timeout {
                            timeout_ms: connect_timeout.as_millis().min(u128::from(u64::MAX))
                                as u64,
                        })?
                })
                .await;

            let Some(subscribe_reply) = subscribe_res else {
                break;
            };

            let stream_id = match subscribe_reply {
                Ok(env) if env.id == sub_req_id => match env.message {
                    CtlMessage::Response(CtlResponse::Subscribed { stream_id, .. }) => stream_id,
                    CtlMessage::Response(CtlResponse::Error(err)) => {
                        let domain_err: BackendError = err.into();
                        if !domain_err.is_retryable() {
                            let _ = send_event(
                                &tx,
                                &task_cancel,
                                StreamEvent::Closed {
                                    error: Some(domain_err.to_string()),
                                },
                            )
                            .await;
                            break;
                        }
                        attempt = attempt.saturating_add(1);
                        if !notify_reconnecting(&tx, &task_cancel, attempt, domain_err.to_string())
                            .await
                        {
                            break;
                        }
                        if wait_backoff(&task_cancel, attempt).await {
                            break;
                        }
                        continue;
                    }
                    other => {
                        let _ = send_event(
                            &tx,
                            &task_cancel,
                            StreamEvent::Closed {
                                error: Some(format!("unexpected subscribe reply: {other:?}")),
                            },
                        )
                        .await;
                        break;
                    }
                },
                Ok(env) => {
                    let _ = send_event(
                        &tx,
                        &task_cancel,
                        StreamEvent::Closed {
                            error: Some(format!(
                                "mismatched subscribe reply id: expected {sub_req_id}, got {}",
                                env.id
                            )),
                        },
                    )
                    .await;
                    break;
                }
                Err(err) => {
                    attempt = attempt.saturating_add(1);
                    if !notify_reconnecting(&tx, &task_cancel, attempt, err.to_string()).await {
                        break;
                    }
                    if wait_backoff(&task_cancel, attempt).await {
                        break;
                    }
                    continue;
                }
            };

            // 日志和 DNS 可能一直没有新记录，重订阅成功时即可清除重连提示。
            if attempt > 0
                && matches!(
                    kind,
                    CtlStreamKind::Traffic | CtlStreamKind::Logs { .. } | CtlStreamKind::Dns
                )
                && !send_event(&tx, &task_cancel, StreamEvent::ResyncRequired).await
            {
                send_unsubscribe_best_effort(&mut stream, stream_id).await;
                break;
            }
            // 订阅成功建立后重置退避计数。
            attempt = 0;
            debug!(?kind, stream_id, "ctl stream subscribed");

            // 持续消费服务端推送的流帧，直至取消或连接断开。
            let mut should_reconnect_reason: Option<String> = None;
            let mut terminate_cleanly = false;

            loop {
                let maybe_frame = tokio::select! {
                    biased;
                    _ = task_cancel.cancelled() => {
                        send_unsubscribe_best_effort(&mut stream, stream_id).await;
                        terminate_cleanly = true;
                        break;
                    }
                    _ = tx.closed() => {
                        send_unsubscribe_best_effort(&mut stream, stream_id).await;
                        terminate_cleanly = true;
                        break;
                    }
                    res = read_ctl_frame(&mut stream) => res,
                };

                match maybe_frame {
                    Ok(env) => match env.message {
                        CtlMessage::Response(CtlResponse::StreamFrame {
                            stream_id: frame_sid,
                            frame,
                        }) if frame_sid == stream_id => match extract(frame) {
                            Ok(event) => {
                                let is_closed = matches!(event, StreamEvent::Closed { .. });
                                if !send_event(&tx, &task_cancel, event).await {
                                    send_unsubscribe_best_effort(&mut stream, stream_id).await;
                                    terminate_cleanly = true;
                                    break;
                                }
                                if is_closed {
                                    terminate_cleanly = true;
                                    break;
                                }
                            }
                            Err(err) => {
                                let _ = send_event(
                                    &tx,
                                    &task_cancel,
                                    StreamEvent::Closed {
                                        error: Some(err.to_string()),
                                    },
                                )
                                .await;
                                terminate_cleanly = true;
                                break;
                            }
                        },
                        CtlMessage::Response(CtlResponse::Error(err)) => {
                            let domain_err: BackendError = err.into();
                            if domain_err.is_retryable() {
                                should_reconnect_reason = Some(domain_err.to_string());
                            } else {
                                let _ = send_event(
                                    &tx,
                                    &task_cancel,
                                    StreamEvent::Closed {
                                        error: Some(domain_err.to_string()),
                                    },
                                )
                                .await;
                                terminate_cleanly = true;
                            }
                            break;
                        }
                        _ => {
                            // 忽略与当前 stream_id 无关的控制确认帧（例如 Unsubscribe Ack）。
                        }
                    },
                    Err(err) => {
                        should_reconnect_reason = Some(err.to_string());
                        break;
                    }
                }
            }

            if terminate_cleanly || task_cancel.is_cancelled() || tx.is_closed() {
                break;
            }

            attempt = attempt.saturating_add(1);
            let reason = should_reconnect_reason.unwrap_or_else(|| "stream disconnected".into());
            if !notify_reconnecting(&tx, &task_cancel, attempt, reason).await {
                break;
            }
            if wait_backoff(&task_cancel, attempt).await {
                break;
            }
        }
    });

    StreamSubscription::new(rx, cancel)
}

async fn send_unsubscribe_best_effort(stream: &mut UnixStream, stream_id: u64) {
    let env = CtlEnvelope::request(next_request_id(), CtlRequest::Unsubscribe { stream_id });
    let _ = write_ctl_frame(stream, &env, UNSUBSCRIBE_TIMEOUT).await;
}

async fn send_event<T>(
    tx: &mpsc::Sender<StreamEvent<T>>,
    cancel: &CancellationToken,
    event: StreamEvent<T>,
) -> bool {
    matches!(
        cancel.run_until_cancelled(tx.send(event)).await,
        Some(Ok(()))
    )
}

async fn notify_reconnecting<T>(
    tx: &mpsc::Sender<StreamEvent<T>>,
    cancel: &CancellationToken,
    attempt: u32,
    reason: String,
) -> bool {
    send_event(tx, cancel, StreamEvent::Reconnecting { attempt, reason }).await
}

async fn wait_backoff(cancel: &CancellationToken, attempt: u32) -> bool {
    cancel
        .run_until_cancelled(sleep(reconnect_backoff(attempt)))
        .await
        .is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_sequence_matches_route2_spec() {
        assert_eq!(reconnect_backoff(1), Duration::from_millis(500));
        assert_eq!(reconnect_backoff(2), Duration::from_secs(1));
        assert_eq!(reconnect_backoff(3), Duration::from_secs(2));
        assert_eq!(reconnect_backoff(4), Duration::from_secs(5));
        assert_eq!(reconnect_backoff(10), Duration::from_secs(5));
    }
}
