use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use cordtui_backend_rest::{RestBackend, RestBackendConfig};
use cordtui_domain::{CoreBackend, LogLevel, StreamEvent};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

fn reject_http(status: u16, body: &str) -> ErrorResponse {
    tokio_tungstenite::tungstenite::http::Response::builder()
        .status(status)
        .body(Some(body.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn streams_all_four_ws_endpoints_with_auth_and_tolerant_parsing() {
    let secret = "ws-secret-token";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        for _ in 0..4 {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut uri = String::new();
                let mut ws = accept_hdr_async(stream, |req: &Request, resp: Response| {
                    let auth = req
                        .headers()
                        .get("authorization")
                        .and_then(|v| v.to_str().ok());
                    if auth != Some(&format!("Bearer {secret}")) {
                        return Err(reject_http(401, "unauthorized"));
                    }
                    uri = req.uri().to_string();
                    Ok(resp)
                })
                .await
                .unwrap();

                match uri.as_str() {
                    "/traffic" => {
                        // 先发一条坏帧，确认流会跳过坏帧并继续处理后续合法帧。
                        let _ = ws.send(Message::Text("not-json".into())).await;
                        let _ = ws
                            .send(Message::Text(
                                json!({ "up": 1200, "down": 3400, "unknown": 1 })
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                    }
                    "/memory" => {
                        let _ = ws
                            .send(Message::Text(
                                json!({ "inuse": 65536, "oslimit": 1048576 })
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                    }
                    "/connections" => {
                        let _ = ws
                            .send(Message::Text(
                                json!({
                                    "downloadTotal": 999,
                                    "uploadTotal": 111,
                                    "connections": null
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;
                    }
                    "/logs?level=warning" => {
                        let _ = ws
                            .send(Message::Text(
                                json!({
                                    "type": "warning",
                                    "payload": "route fallback triggered",
                                    "time": "2026-01-01T00:00:00Z"
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;
                    }
                    other => panic!("unexpected ws uri: {other}"),
                }

                // 保持连接直到客户端主动关闭。
                while let Some(Ok(_)) = ws.next().await {}
            });
        }
    });

    let backend = RestBackend::new(RestBackendConfig::new(
        format!("http://{addr}"),
        Some(secret.to_owned()),
    ))
    .unwrap();

    let mut traffic = backend.subscribe_traffic().await.unwrap();
    let sample = tokio::time::timeout(Duration::from_secs(2), traffic.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        sample,
        StreamEvent::Data(cordtui_domain::TrafficSample {
            up_bytes_per_sec: 1200,
            down_bytes_per_sec: 3400,
        })
    );
    drop(traffic);

    let mut memory = backend.subscribe_memory().await.unwrap();
    let sample = tokio::time::timeout(Duration::from_secs(2), memory.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        sample,
        StreamEvent::Data(cordtui_domain::MemorySample {
            in_use_bytes: 65536,
            os_limit_bytes: 1048576,
        })
    );
    drop(memory);

    let mut conns = backend.subscribe_connections().await.unwrap();
    let snapshot = tokio::time::timeout(Duration::from_secs(2), conns.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        snapshot,
        StreamEvent::Data(cordtui_domain::ConnectionSnapshot {
            download_total: 999,
            upload_total: 111,
            connections: Vec::new(),
        })
    );
    drop(conns);

    let mut logs = backend.subscribe_logs(LogLevel::Warning).await.unwrap();
    let entry = tokio::time::timeout(Duration::from_secs(2), logs.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        entry,
        StreamEvent::Data(cordtui_domain::LogEntry {
            timestamp_rfc3339: Some("2026-01-01T00:00:00Z".to_owned()),
            level: LogLevel::Warning,
            message: "route fallback triggered".to_owned(),
        })
    );
    drop(logs);

    tokio::time::timeout(Duration::from_secs(2), server_task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn reconnects_after_disconnect_and_emits_reconnecting_event() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let conn_counter = Arc::clone(&connections);

    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let idx = conn_counter.fetch_add(1, Ordering::SeqCst);
            let mut ws = accept_hdr_async(stream, |_req: &Request, resp: Response| Ok(resp))
                .await
                .unwrap();

            if idx == 0 {
                let _ = ws
                    .send(Message::Text(
                        json!({ "up": 10, "down": 20 }).to_string().into(),
                    ))
                    .await;
                let _ = ws.close(None).await;
            } else {
                let _ = ws
                    .send(Message::Text(
                        json!({ "up": 30, "down": 40 }).to_string().into(),
                    ))
                    .await;
                while let Some(Ok(_)) = ws.next().await {}
            }
        }
    });

    let backend = RestBackend::new(RestBackendConfig::new(format!("http://{addr}"), None)).unwrap();
    let mut sub = backend.subscribe_traffic().await.unwrap();

    let first = tokio::time::timeout(Duration::from_secs(2), sub.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first,
        StreamEvent::Data(cordtui_domain::TrafficSample {
            up_bytes_per_sec: 10,
            down_bytes_per_sec: 20,
        })
    );

    let reconnecting = tokio::time::timeout(Duration::from_secs(2), sub.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        reconnecting,
        StreamEvent::Reconnecting { attempt: 1, .. }
    ));

    let second = tokio::time::timeout(Duration::from_secs(3), sub.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        second,
        StreamEvent::Data(cordtui_domain::TrafficSample {
            up_bytes_per_sec: 30,
            down_bytes_per_sec: 40,
        })
    );
    assert_eq!(connections.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn stops_retrying_on_auth_failure_401_and_403() {
    for status in [401u16, 403u16] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&attempts);

        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = accept_hdr_async(stream, |_req: &Request, _resp: Response| {
                    Err(reject_http(status, "forbidden"))
                })
                .await;
            }
        });

        let backend = RestBackend::new(RestBackendConfig::new(
            format!("http://{addr}"),
            Some("bad-token".to_owned()),
        ))
        .unwrap();

        let mut sub = backend.subscribe_traffic().await.unwrap();
        let event = tokio::time::timeout(Duration::from_secs(2), sub.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(event, StreamEvent::Closed { error: Some(_) }));

        // 通道应当关闭，且不再继续发起重连。
        let next = tokio::time::timeout(Duration::from_secs(2), sub.recv())
            .await
            .unwrap();
        assert!(next.is_none());

        tokio::time::sleep(Duration::from_millis(650)).await;
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        server.abort();
    }
}

#[tokio::test]
async fn closes_ws_connection_immediately_on_cancel_and_drop() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let closed_notify = Arc::new(Notify::new());
    let notify_server = Arc::clone(&closed_notify);

    tokio::spawn(async move {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let notify = Arc::clone(&notify_server);
            tokio::spawn(async move {
                let mut ws = accept_hdr_async(stream, |_req: &Request, resp: Response| Ok(resp))
                    .await
                    .unwrap();
                let _ = ws
                    .send(Message::Text(
                        json!({ "up": 1, "down": 2 }).to_string().into(),
                    ))
                    .await;
                while let Some(frame) = ws.next().await {
                    match frame {
                        Ok(Message::Close(_)) | Err(_) => break,
                        _ => {}
                    }
                }
                notify.notify_one();
            });
        }
    });

    let backend = RestBackend::new(RestBackendConfig::new(format!("http://{addr}"), None)).unwrap();

    // 场景 1：显式调用 cancel()。
    let mut sub1 = backend.subscribe_traffic().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(2), sub1.recv())
        .await
        .unwrap()
        .unwrap();
    sub1.cancel();
    assert!(sub1.is_cancelled());
    assert!(
        tokio::time::timeout(Duration::from_millis(500), sub1.recv())
            .await
            .unwrap()
            .is_none()
    );
    tokio::time::timeout(Duration::from_secs(1), closed_notify.notified())
        .await
        .unwrap();

    // 场景 2：直接 Drop 句柄。
    let mut sub2 = backend.subscribe_traffic().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(2), sub2.recv())
        .await
        .unwrap()
        .unwrap();
    drop(sub2);
    tokio::time::timeout(Duration::from_secs(1), closed_notify.notified())
        .await
        .unwrap();
}
