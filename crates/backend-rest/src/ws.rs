use std::time::Duration;

use cordtui_domain::{BackendError, StreamEvent, StreamSubscription};
use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

const STREAM_CHANNEL_CAPACITY: usize = 64;
const CLOSE_GRACE_TIMEOUT: Duration = Duration::from_millis(100);
const RECONNECT_BACKOFF_MS: [u64; 4] = [500, 1_000, 2_000, 5_000];

/// 按指数退避序列计算重连等待时长：500ms -> 1s -> 2s -> 5s（上限）。
pub(crate) fn reconnect_backoff(attempt: u32) -> Duration {
    let index = attempt
        .saturating_sub(1)
        .min((RECONNECT_BACKOFF_MS.len() - 1) as u32) as usize;
    Duration::from_millis(RECONNECT_BACKOFF_MS[index])
}

/// 将 HTTP(S) 基础地址与相对路径（含可选查询串）转换为 WS(S) 地址。
pub(crate) fn build_ws_url(
    base_url: &str,
    path_and_query: &str,
    token_query: Option<&str>,
) -> Result<String, BackendError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_owned()
    } else {
        return Err(BackendError::Internal {
            message: format!("unsupported base_url scheme for websocket: {base_url}"),
        });
    };

    let mut url = format!("{ws_base}{path_and_query}");
    if let Some(secret) = token_query.filter(|s| !s.is_empty()) {
        let sep = if url.contains('?') { '&' } else { '?' };
        url.push(sep);
        url.push_str("token=");
        url.push_str(&crate::percent_encode(secret));
    }
    Ok(url)
}

fn build_ws_request(
    ws_url: &str,
    secret: Option<&str>,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, BackendError> {
    let mut request = ws_url
        .into_client_request()
        .map_err(|err| BackendError::Internal {
            message: format!("invalid websocket request url: {err}"),
        })?;

    if let Some(secret) = secret.filter(|s| !s.is_empty()) {
        let value = HeaderValue::from_str(&format!("Bearer {secret}")).map_err(|err| {
            BackendError::Internal {
                message: format!("invalid secret header value: {err}"),
            }
        })?;
        request.headers_mut().insert(AUTHORIZATION, value);
    }

    Ok(request)
}

fn is_auth_rejection(err: &WsError) -> Option<u16> {
    if let WsError::Http(response) = err {
        let status = response.status().as_u16();
        if matches!(status, 401 | 403) {
            return Some(status);
        }
    }
    None
}

async fn send_event<T>(
    tx: &mpsc::Sender<StreamEvent<T>>,
    cancel: &CancellationToken,
    event: StreamEvent<T>,
) -> bool {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => false,
        res = tx.send(event) => res.is_ok(),
    }
}

/// 启动带自动指数退避重连与取消保护的 WebSocket 订阅流。
pub(crate) fn spawn_ws_stream<Dto, T>(
    base_url: String,
    path_and_query: String,
    secret: Option<String>,
) -> Result<StreamSubscription<T>, BackendError>
where
    Dto: DeserializeOwned + Into<T> + Send + 'static,
    T: Send + 'static,
{
    // 提前校验 URL 与鉴权头，避免配置错误延迟到后台任务才暴露。
    let ws_url = build_ws_url(&base_url, &path_and_query, None)?;
    let _ = build_ws_request(&ws_url, secret.as_deref())?;

    let (tx, rx) = mpsc::channel(STREAM_CHANNEL_CAPACITY);
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();

    tokio::spawn(async move {
        let mut attempt: u32 = 0;

        loop {
            if task_cancel.is_cancelled() || tx.is_closed() {
                break;
            }

            let request = match build_ws_request(&ws_url, secret.as_deref()) {
                Ok(req) => req,
                Err(err) => {
                    let _ = send_event(
                        &tx,
                        &task_cancel,
                        StreamEvent::Closed {
                            error: Some(err.to_string()),
                        },
                    )
                    .await;
                    break;
                }
            };

            let connect_result = tokio::select! {
                biased;
                _ = task_cancel.cancelled() => break,
                res = connect_async(request) => res,
            };

            let mut ws_stream = match connect_result {
                Ok((stream, _response)) => {
                    debug!(endpoint = %path_and_query, "websocket stream connected");
                    stream
                }
                Err(err) => {
                    if let Some(status) = is_auth_rejection(&err) {
                        let _ = send_event(
                            &tx,
                            &task_cancel,
                            StreamEvent::Closed {
                                error: Some(format!(
                                    "websocket authentication rejected (HTTP {status})"
                                )),
                            },
                        )
                        .await;
                        break;
                    }

                    attempt = attempt.saturating_add(1);
                    let delay = reconnect_backoff(attempt);
                    let reason = err.to_string();
                    debug!(
                        endpoint = %path_and_query,
                        attempt,
                        delay_ms = delay.as_millis(),
                        error = %reason,
                        "websocket connect failed, scheduling reconnect"
                    );
                    if !send_event(
                        &tx,
                        &task_cancel,
                        StreamEvent::Reconnecting { attempt, reason },
                    )
                    .await
                    {
                        break;
                    }
                    tokio::select! {
                        biased;
                        _ = task_cancel.cancelled() => break,
                        _ = tokio::time::sleep(delay) => continue,
                    }
                }
            };

            let disconnect_reason: Option<String> = loop {
                let next_frame = tokio::select! {
                    biased;
                    _ = task_cancel.cancelled() => {
                        let _ = tokio::time::timeout(CLOSE_GRACE_TIMEOUT, ws_stream.close(None)).await;
                        return;
                    }
                    frame = ws_stream.next() => frame,
                };

                match next_frame {
                    Some(Ok(Message::Text(text))) => {
                        match serde_json::from_str::<Dto>(text.as_ref()) {
                            Ok(dto) => {
                                // 收到有效数据帧后再归零退避计数，避免握手即断时陷入热重连。
                                attempt = 0;
                                if !send_event(&tx, &task_cancel, StreamEvent::Data(dto.into()))
                                    .await
                                {
                                    let _ = tokio::time::timeout(
                                        CLOSE_GRACE_TIMEOUT,
                                        ws_stream.close(None),
                                    )
                                    .await;
                                    return;
                                }
                            }
                            Err(err) => {
                                warn!(
                                    endpoint = %path_and_query,
                                    error = %err,
                                    "ignoring malformed websocket text payload"
                                );
                            }
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        match serde_json::from_slice::<Dto>(&bytes) {
                            Ok(dto) => {
                                attempt = 0;
                                if !send_event(&tx, &task_cancel, StreamEvent::Data(dto.into()))
                                    .await
                                {
                                    let _ = tokio::time::timeout(
                                        CLOSE_GRACE_TIMEOUT,
                                        ws_stream.close(None),
                                    )
                                    .await;
                                    return;
                                }
                            }
                            Err(err) => {
                                warn!(
                                    endpoint = %path_and_query,
                                    error = %err,
                                    "ignoring malformed websocket binary payload"
                                );
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        tokio::select! {
                            biased;
                            _ = task_cancel.cancelled() => {
                                let _ = tokio::time::timeout(CLOSE_GRACE_TIMEOUT, ws_stream.close(None)).await;
                                return;
                            }
                            _ = ws_stream.send(Message::Pong(payload)) => {}
                        }
                    }
                    Some(Ok(Message::Pong(_) | Message::Frame(_))) => {}
                    Some(Ok(Message::Close(frame))) => {
                        let reason = frame
                            .map(|f| format!("closed by peer ({}): {}", f.code, f.reason))
                            .unwrap_or_else(|| "closed by peer".to_owned());
                        break Some(reason);
                    }
                    Some(Err(err)) => {
                        break Some(err.to_string());
                    }
                    None => {
                        break Some("stream ended".to_owned());
                    }
                }
            };

            if task_cancel.is_cancelled() || tx.is_closed() {
                break;
            }

            if let Some(reason) = disconnect_reason {
                attempt = attempt.saturating_add(1);
                let delay = reconnect_backoff(attempt);
                debug!(
                    endpoint = %path_and_query,
                    attempt,
                    delay_ms = delay.as_millis(),
                    reason = %reason,
                    "websocket stream disconnected, scheduling reconnect"
                );
                if !send_event(
                    &tx,
                    &task_cancel,
                    StreamEvent::Reconnecting { attempt, reason },
                )
                .await
                {
                    break;
                }
                tokio::select! {
                    biased;
                    _ = task_cancel.cancelled() => break,
                    _ = tokio::time::sleep(delay) => {}
                }
            }
        }
    });

    Ok(StreamSubscription::new(rx, cancel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_sequence_caps_at_five_seconds() {
        assert_eq!(reconnect_backoff(1), Duration::from_millis(500));
        assert_eq!(reconnect_backoff(2), Duration::from_millis(1_000));
        assert_eq!(reconnect_backoff(3), Duration::from_millis(2_000));
        assert_eq!(reconnect_backoff(4), Duration::from_millis(5_000));
        assert_eq!(reconnect_backoff(99), Duration::from_millis(5_000));
    }

    #[test]
    fn converts_http_and_https_to_ws_and_supports_token_query() {
        assert_eq!(
            build_ws_url("http://127.0.0.1:9090/", "/traffic", None).unwrap(),
            "ws://127.0.0.1:9090/traffic"
        );
        assert_eq!(
            build_ws_url(
                "https://example.com/api/",
                "/logs?level=info",
                Some("a/b c")
            )
            .unwrap(),
            "wss://example.com/api/logs?level=info&token=a%2Fb%20c"
        );
    }
}
