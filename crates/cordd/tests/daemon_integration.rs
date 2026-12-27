use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use cordtui_concord_ipc::{
    IpcClient, MAX_MESSAGE, MAX_REPLY, generate_session_token, handshake_initiator,
    handshake_responder, read_frame, write_frame,
};
use cordtui_cordd::cli::CorddPaths;
use cordtui_cordd::hub::DaemonHub;
use cordtui_cordd::ledger::PersistentLedger;
use cordtui_cordd::server::{CtlServer, wire};
use cordtui_cordd::settings::PersistentSettings;
use cordtui_domain::{
    CtlEnvelope, CtlMessage, CtlRequest, CtlResponse, CtlStreamEvent, CtlStreamFrame,
    CtlStreamKind, DaemonSettings, LogLevel, TailnetState, TrafficRange, TrafficSample,
};
use cordtui_profile_store::StorePaths;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

struct MockCoreStats {
    hello_calls: AtomicUsize,
    init_calls: AtomicUsize,
    apply_calls: AtomicUsize,
    reject_apply_once: AtomicBool,
    last_applied_path: StdMutex<Option<String>>,
    geo_updates: StdMutex<Vec<String>>,
    start_calls: AtomicUsize,
    stop_calls: AtomicUsize,
    events_sub_calls: AtomicUsize,
    log_watch_opened: AtomicUsize,
    log_watch_cancelled: AtomicBool,
    log_cancel_notify: Notify,
    resync_sent: AtomicBool,
}

impl Default for MockCoreStats {
    fn default() -> Self {
        Self {
            hello_calls: AtomicUsize::new(0),
            init_calls: AtomicUsize::new(0),
            apply_calls: AtomicUsize::new(0),
            reject_apply_once: AtomicBool::new(false),
            last_applied_path: StdMutex::new(None),
            geo_updates: StdMutex::new(Vec::new()),
            start_calls: AtomicUsize::new(0),
            stop_calls: AtomicUsize::new(0),
            events_sub_calls: AtomicUsize::new(0),
            log_watch_opened: AtomicUsize::new(0),
            log_watch_cancelled: AtomicBool::new(false),
            log_cancel_notify: Notify::new(),
            resync_sent: AtomicBool::new(false),
        }
    }
}

/// 在给定双向流上扮演上游 Concord 内核，完成 `handshake_initiator` 并响应全部核心 RPC 与流。
async fn run_mock_concord<S>(mut io: S, token: String, stats: Arc<MockCoreStats>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    handshake_initiator(&mut io, &token)
        .await
        .expect("mock concord initiator handshake");

    let mut next_sub: u64 = 1;
    let mut engine = "created";
    let mut log_req_id: Option<u64> = None;
    let mut general_seq: u64 = 10;

    while let Some(bytes) = read_frame(&mut io, MAX_MESSAGE).await.unwrap() {
        let msg: Value = serde_json::from_slice(&bytes).unwrap();
        let method = msg["method"].as_str().unwrap_or_default();

        // 处理 $/cancel 与 $/credit 通知
        if msg.get("id").is_none() || msg["id"].is_null() {
            if method == "$/cancel"
                && let Some(id) = msg["params"]["id"].as_u64()
                && log_req_id == Some(id)
            {
                stats.log_watch_cancelled.store(true, Ordering::SeqCst);
                stats.log_cancel_notify.notify_waiters();
            }
            continue;
        }

        let id = msg["id"].as_u64().unwrap();
        let reply = match method {
            "core.hello" => {
                stats.hello_calls.fetch_add(1, Ordering::SeqCst);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocol": 1,
                        "server": { "implementation": "concord", "version": "0.1.1", "build": "mock" },
                        "platform": { "os": "linux", "privileged": false, "capabilities": [] },
                        "limits": { "maxMessage": 67108864, "maxBatchBytes": 51200 },
                        "methods": [
                            "core.hello", "core.init", "core.stats", "config.apply", "config.general",
                            "config.patch", "engine.start", "engine.stop", "engine.state", "events.watch",
                            "traffic.watch", "connection.watch", "dns.watch", "log.watch",
                            "proxy.groups", "proxy.states", "proxy.watch", "proxy.select",
                            "rule.list", "mesh.status", "mesh.watch", "mitm.certificate", "mitm.query"
                        ],
                        "features": {
                            "mitm": true,
                            "ech": true,
                            "systemStack": false,
                            "checksProfileSha256": true
                        },
                        "engine": { "state": "created", "faults": [] }
                    }
                })
            }
            "core.init" => {
                stats.init_calls.fetch_add(1, Ordering::SeqCst);
                json!({ "jsonrpc": "2.0", "id": id, "result": {} })
            }
            "config.apply" => {
                stats.apply_calls.fetch_add(1, Ordering::SeqCst);
                if let Some(p) = msg["params"]["source"]["whole"]["path"].as_str() {
                    *stats.last_applied_path.lock().unwrap() = Some(p.to_string());
                }
                if stats.reject_apply_once.swap(false, Ordering::SeqCst) {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"apply failed"}})
                } else {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "warnings": [], "digest": "mock-digest-1" }
                    })
                }
            }
            "geo.update" => {
                if let Some(t) = msg["params"]["type"].as_str() {
                    stats.geo_updates.lock().unwrap().push(t.to_string());
                }
                json!({ "jsonrpc": "2.0", "id": id, "result": {} })
            }
            "engine.start" => {
                engine = "running";
                stats.start_calls.fetch_add(1, Ordering::SeqCst);
                json!({ "jsonrpc": "2.0", "id": id, "result": {} })
            }
            "engine.stop" => {
                engine = "configured";
                stats.stop_calls.fetch_add(1, Ordering::SeqCst);
                json!({ "jsonrpc": "2.0", "id": id, "result": {} })
            }
            "engine.state" => {
                let sub = next_sub;
                next_sub += 1;
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "sub": sub,
                        "snapshot": { "state": engine, "faults": [] }
                    }
                })
            }
            "events.watch" => {
                let count = stats.events_sub_calls.fetch_add(1, Ordering::SeqCst);
                let sub = next_sub;
                next_sub += 1;
                let open = json!({ "jsonrpc": "2.0", "id": id, "result": { "sub": sub } });
                write_frame(&mut io, &serde_json::to_vec(&open).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();

                if count == 0 {
                    // 先推一条 <= base_seq(10) 的旧事件（应被丢弃），再推一条 seq=11 的有效变更，再发 Resync 触发重建！
                    let ev = json!({
                        "jsonrpc": "2.0",
                        "method": "$/event",
                        "params": {
                            "sub": sub,
                            "seq": 1,
                            "data": [
                                {
                                    "type": "stateChanged",
                                    "seq": 9,
                                    "origin": "host",
                                    "change": { "type": "general", "seq": 9, "mode": "direct", "mixedPort": 1111 }
                                },
                                {
                                    "type": "stateChanged",
                                    "seq": 11,
                                    "origin": "host",
                                    "change": { "type": "general", "seq": 11, "mode": "global", "mixedPort": 7890 }
                                }
                            ]
                        }
                    });
                    write_frame(&mut io, &serde_json::to_vec(&ev).unwrap(), MAX_REPLY)
                        .await
                        .unwrap();

                    // 紧接着触发一次 Resync，要求 cordd 自动重跑四步同步法拉取新基准 seq=20
                    general_seq = 20;
                    stats.resync_sent.store(true, Ordering::SeqCst);
                    let resync = json!({
                        "jsonrpc": "2.0",
                        "method": "$/event",
                        "params": { "sub": sub, "seq": 2, "resync": true }
                    });
                    write_frame(&mut io, &serde_json::to_vec(&resync).unwrap(), MAX_REPLY)
                        .await
                        .unwrap();
                }
                continue;
            }
            "config.general" => {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "seq": general_seq,
                        "mixedPort": 7890,
                        "allowLan": false,
                        "mode": "rule",
                        "logLevel": "info",
                        "ipv6": false,
                        "tcpConcurrent": true,
                        "findProcessMode": "strict",
                        "tun": { "enable": false, "device": "utun0", "autoRoute": true, "autoDetectInterface": true, "dnsHijack": [], "mtu": 9000 },
                        "selections": {}
                    }
                })
            }
            "proxy.groups" => {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "order": ["PROXY"],
                        "groups": [{
                            "name": "PROXY",
                            "type": "Selector",
                            "now": "HK-01",
                            "fixed": "",
                            "all": ["HK-01", "DIRECT"],
                            "testUrl": "https://example.com",
                            "hidden": false,
                            "icon": "",
                            "emptyFallback": "DIRECT"
                        }],
                        "nodes": [{ "name": "HK-01", "type": "Shadowsocks", "provider": null }]
                    }
                })
            }
            "proxy.states" => {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "proxies": [{
                            "name": "HK-01",
                            "udp": true,
                            "alive": true,
                            "history": [{ "time": 1700000000000i64, "delay": 42 }],
                            "extra": []
                        }]
                    }
                })
            }
            "traffic.watch" => {
                let sub = next_sub;
                next_sub += 1;
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "sub": sub,
                        "snapshot": { "up": 100, "down": 500, "totalUp": 100, "totalDown": 500 }
                    }
                })
            }
            "connection.watch" => {
                let sub = next_sub;
                next_sub += 1;
                let open = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "sub": sub,
                        "snapshot": {
                            "connections": [{
                                "id": 101,
                                "start": 1700000000000i64,
                                "network": "tcp",
                                "sourceIp": "127.0.0.1",
                                "sourcePort": 50000,
                                "destinationIp": "93.184.216.34",
                                "destinationPort": 443,
                                "host": "example.com",
                                "inboundType": "Mixed",
                                "chains": ["HK-01", "PROXY"],
                                "rule": "DOMAIN",
                                "rulePayload": "example.com",
                                "upload": 1024,
                                "download": 4096,
                                "process": "curl"
                            }]
                        }
                    }
                });
                write_frame(&mut io, &serde_json::to_vec(&open).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();

                // 推送增量：101 流量增长 + 新开 102 + 101 结束（验证增量合并与 CaptureOverview 统计）
                let delta = json!({
                    "jsonrpc": "2.0",
                    "method": "$/event",
                    "params": {
                        "sub": sub,
                        "seq": 1,
                        "data": [{
                            "opened": [{
                                "id": 102,
                                "start": 1700000001000i64,
                                "network": "tcp",
                                "sourceIp": "127.0.0.1",
                                "sourcePort": 50001,
                                "destinationIp": "198.51.100.10",
                                "destinationPort": 443,
                                "host": "api.example.com",
                                "inboundType": "Mixed",
                                "chains": ["HK-01", "PROXY"],
                                "rule": "MATCH",
                                "rulePayload": "",
                                "upload": 512,
                                "download": 2048,
                                "process": "app"
                            }],
                            "counters": [{ "id": 101, "upload": 2048, "download": 8192 }],
                            "ended": [{ "id": 101, "reason": "finished", "endedAt": 1700000002000i64, "message": "" }],
                            "closed": []
                        }]
                    }
                });
                write_frame(&mut io, &serde_json::to_vec(&delta).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();
                continue;
            }
            "dns.watch" => {
                let sub = next_sub;
                next_sub += 1;
                let open = json!({ "jsonrpc": "2.0", "id": id, "result": { "sub": sub } });
                write_frame(&mut io, &serde_json::to_vec(&open).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();

                let ev = json!({
                    "jsonrpc": "2.0",
                    "method": "$/event",
                    "params": {
                        "sub": sub,
                        "seq": 1,
                        "data": [{
                            "id": 77,
                            "domain": "example.com",
                            "type": "A",
                            "initiator": "client",
                            "upstream": "1.1.1.1:53",
                            "cached": false,
                            "answers": ["93.184.216.34"],
                            "rcode": "NOERROR",
                            "error": "",
                            "delay": 15,
                            "time": 1700000005000i64
                        }]
                    }
                });
                write_frame(&mut io, &serde_json::to_vec(&ev).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();
                continue;
            }
            "log.watch" => {
                let open_idx = stats.log_watch_opened.fetch_add(1, Ordering::SeqCst);
                log_req_id = Some(id);
                let sub = next_sub;
                next_sub += 1;
                let open = json!({ "jsonrpc": "2.0", "id": id, "result": { "sub": sub } });
                write_frame(&mut io, &serde_json::to_vec(&open).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();
                let line = if open_idx == 0 {
                    "mock log line"
                } else {
                    "mock log line after resync"
                };
                let ev = json!({
                    "jsonrpc": "2.0",
                    "method": "$/event",
                    "params": {
                        "sub": sub,
                        "seq": 1,
                        "data": [{ "level": "info", "time": 1700000006000i64, "text": line }]
                    }
                });
                write_frame(&mut io, &serde_json::to_vec(&ev).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();
                if open_idx == 0 {
                    // 首次订阅后下发一次 Resync，验证按需 OnDemandSlot 自动重订阅自愈。
                    let resync = json!({
                        "jsonrpc": "2.0",
                        "method": "$/event",
                        "params": { "sub": sub, "seq": 2, "resync": true }
                    });
                    write_frame(&mut io, &serde_json::to_vec(&resync).unwrap(), MAX_REPLY)
                        .await
                        .unwrap();
                }
                continue;
            }
            "rule.list" => {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "rules": [{ "type": "MATCH", "payload": "", "target": "PROXY" }]
                    }
                })
            }
            "mesh.status" => {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "network": "tailscale",
                        "state": "running",
                        "login": { "state": "idle" },
                        "error": "",
                        "name": "srv-01",
                        "own": { "id": "self", "name": "srv-01", "dnsName": "srv-01.ts.net", "addrs": ["100.64.0.1"], "os": "linux", "online": true, "exitOption": false, "lastSeen": 0, "keyExpiry": 0, "routes": [], "rx": 0, "tx": 0 },
                        "exitNode": "",
                        "peers": []
                    }
                })
            }
            "mitm.certificate" => {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "certificate": {
                            "pem": "-----BEGIN CERTIFICATE-----",
                            "fingerprint": "sha256:abc",
                            "subject": "CN=mock-ca",
                            "not-before": "2026-01-01T00:00:00Z",
                            "not-after": "2027-01-01T00:00:00Z"
                        }
                    }
                })
            }
            "mitm.query" => {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "capturing": false,
                        "version": 1,
                        "oldest": 0,
                        "held": 1,
                        "matched": 1,
                        "exchanges": []
                    }
                })
            }
            _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        };

        write_frame(&mut io, &serde_json::to_vec(&reply).unwrap(), MAX_REPLY)
            .await
            .unwrap();
    }
}

async fn send_rpc(stream: &mut UnixStream, id: u64, req: CtlRequest) -> CtlResponse {
    wire::write_envelope(stream, &CtlEnvelope::request(id, req))
        .await
        .expect("write ctl request");
    loop {
        let env = wire::read_envelope(stream)
            .await
            .expect("read ctl response")
            .expect("ctl socket unexpectedly closed");
        if env.id == id {
            let CtlMessage::Response(resp) = env.message else {
                panic!("expected CtlMessage::Response");
            };
            return resp;
        }
    }
}

async fn check_node_sync_apply_count(
    stream: &mut UnixStream,
    local: &str,
    paths: &CorddPaths,
    stats: &MockCoreStats,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback");
    let url = format!("http://{}/feed", listener.local_addr().expect("addr"));
    let web = tokio::spawn(async move {
        for (name, kind) in [
            ("HK-01", "reject"),
            ("HK-01", "reject"),
            ("HK-01", "direct"),
            ("HK-01", "direct"),
            ("Renamed", "direct"),
            ("HK-01", "direct"),
        ] {
            let (mut sock, _) = listener.accept().await.expect("request");
            let mut buf = [0; 4096];
            let mut bytes = 0;
            while !buf[..bytes].ends_with(b"\r\n\r\n") {
                let n = sock.read(&mut buf[bytes..]).await.expect("headers");
                assert_ne!(n, 0);
                bytes += n;
            }
            let body = format!("proxies: [{{name: {name}, type: {kind}}}]\n");
            sock.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .expect("response");
        }
    });
    let CtlResponse::Profile(feed) = send_rpc(
        stream,
        201,
        CtlRequest::ProfileImportUrl {
            name: "A".into(),
            url,
        },
    )
    .await
    else {
        panic!("feed")
    };
    let CtlResponse::ProfileNodeSyncView(mut preview) = send_rpc(
        stream,
        202,
        CtlRequest::ProfileNodeSyncPreview {
            id: local.into(),
            sources: vec![feed.id.clone()],
        },
    )
    .await
    else {
        panic!("preview")
    };
    preview.sync.enabled = true;
    let save = CtlRequest::ProfileNodeSyncSave {
        id: local.into(),
        edit: cordtui_domain::NodeSyncEdit {
            version: preview.version,
            sync: preview.sync,
            confirm_unlink: false,
        },
    };
    let CtlResponse::ProfileNodeSyncResult(done) = send_rpc(stream, 203, save.clone()).await else {
        panic!("save")
    };
    assert_eq!(done.stats.updated, 1);
    assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 3);
    assert!(matches!(
        send_rpc(stream, 204, save).await,
        CtlResponse::Error(_)
    ));
    let update = CtlRequest::ProfileUpdateBatch {
        ids: vec![feed.id.clone(), feed.id.clone()],
    };
    let CtlResponse::ProfileUpdateBatch(unchanged) = send_rpc(stream, 205, update.clone()).await
    else {
        panic!("unchanged")
    };
    assert_eq!(unchanged.sources.len(), 1);
    assert_eq!(unchanged.targets[0].stats.unchanged, 1);
    assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 3);
    let managed = paths.store.sources_dir().join(format!("{local}.yaml"));
    let before = std::fs::read(&managed).expect("source");
    let active = std::fs::read(&paths.store.active_config_path).expect("active");
    stats.reject_apply_once.store(true, Ordering::SeqCst);
    let CtlResponse::ProfileUpdateBatch(rejected) = send_rpc(stream, 206, update.clone()).await
    else {
        panic!("failure")
    };
    assert!(rejected.sources[0].error.is_none());
    assert!(rejected.targets[0].error.is_some());
    assert_eq!(std::fs::read(&managed).expect("source"), before);
    assert_eq!(
        std::fs::read(&paths.store.active_config_path).expect("active"),
        active
    );
    assert!(
        std::fs::read_to_string(paths.store.sources_dir().join(format!("{}.yaml", feed.id)))
            .expect("downloaded")
            .contains("direct")
    );
    // 失败尝试后重新应用旧快照一次。
    assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 5);
    let CtlResponse::ProfileUpdateBatch(retry) = send_rpc(stream, 207, update.clone()).await else {
        panic!("retry")
    };
    assert_eq!(retry.targets[0].stats.updated, 1);
    assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 6);
    for (i, missing) in [true, false].into_iter().enumerate() {
        let CtlResponse::ProfileUpdateBatch(batch) =
            send_rpc(stream, 208 + 2 * i as u64, update.clone()).await
        else {
            panic!("update")
        };
        assert_eq!(batch.targets[0].stats.updated, 0);
        assert_eq!(batch.targets[0].stats.missing, usize::from(missing));
        let CtlResponse::Proxies(catalog) =
            send_rpc(stream, 209 + 2 * i as u64, CtlRequest::Proxies).await
        else {
            panic!("catalog")
        };
        assert_eq!(catalog.missing_nodes.contains("HK-01"), missing);
        let node = catalog.node("HK-01").expect("real probe");
        assert!(node.alive && node.delay_ms == Some(42));
        assert_eq!(
            catalog.group("PROXY").expect("group").now.as_deref(),
            Some("HK-01")
        );
        assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 6);
    }
    web.await.expect("loopback server");
}

fn make_fake_validator_script(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script_path = dir.join("fake-concord-validate.sh");
    std::fs::write(
        &script_path,
        "#!/bin/sh\necho '{\"warnings\":[]}'\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700)).unwrap();
    script_path
}

#[tokio::test]
async fn end_to_end_handshake_bootstrap_resync_multiclient_streams_and_ledger_persistence() {
    let unique = format!(
        "cordd-e2e-{}-{}",
        std::process::id(),
        generate_session_token()
    );
    let base_dir = std::env::temp_dir().join(unique);
    let config_dir = base_dir.join("config");
    let state_dir = base_dir.join("state");
    let ctl_socket = base_dir.join("run").join("ctl.sock");
    let core_socket = state_dir.join("ipc").join("core.sock");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&state_dir).unwrap();

    // 准备一个假的 `concord -t` 校验脚本供 ProfileStore 激活使用
    let fake_concord_bin = make_fake_validator_script(&base_dir);

    let paths = CorddPaths {
        store: StorePaths {
            config_dir: config_dir.clone(),
            state_dir: state_dir.clone(),
            active_config_path: config_dir.join("runtime").join("active.yaml"),
        },
        ctl_socket: ctl_socket.clone(),
        core_socket: core_socket.clone(),
        traffic_ledger_path: state_dir.join("traffic_ledger.json"),
        settings_path: state_dir.join("cordd-settings.json"),
        last_apply_meta_path: state_dir.join("last_apply.json"),
    };

    let hub = DaemonHub::new(paths.clone(), fake_concord_bin);
    let stats = Arc::new(MockCoreStats::default());

    // 1. 真实临时 Unix Socket + `handshake_initiator` / `handshake_responder` 双向认证握手
    std::fs::create_dir_all(core_socket.parent().unwrap()).unwrap();
    let core_listener = UnixListener::bind(&core_socket).unwrap();
    let token = generate_session_token();

    let mock_task = tokio::spawn({
        let core_socket = core_socket.clone();
        let token = token.clone();
        let stats = Arc::clone(&stats);
        async move {
            let stream = UnixStream::connect(&core_socket).await.unwrap();
            run_mock_concord(stream, token, stats).await;
        }
    });

    let (mut host_stream, _) = core_listener.accept().await.unwrap();
    handshake_responder(&mut host_stream, &token)
        .await
        .expect("host responder handshake");
    let ipc_client = IpcClient::from_unix_stream(host_stream);

    // 2. 启动标准链 + seq 四步同步（含自动 Resync 恢复）
    hub.attach_and_bootstrap(ipc_client, 1_700_000_000, false)
        .await
        .expect("bootstrap concord session");

    // 启动控制面 ctl.sock 服务
    let shutdown = CancellationToken::new();
    let server = CtlServer::bind(&ctl_socket, Arc::clone(&hub))
        .await
        .expect("bind ctl.sock");
    let server_task = tokio::spawn(server.serve(shutdown.clone()));

    // 等待 Resync 重建与常驻增量流（connections / dns）落位
    tokio::time::sleep(Duration::from_millis(120)).await;

    assert_eq!(stats.hello_calls.load(Ordering::SeqCst), 1);
    assert_eq!(stats.init_calls.load(Ordering::SeqCst), 1);
    assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 1);
    assert_eq!(stats.start_calls.load(Ordering::SeqCst), 1);
    assert!(
        stats.events_sub_calls.load(Ordering::SeqCst) >= 2,
        "expected events.watch to re-subscribe automatically after Resync"
    );

    // 3. 多客户端并发连入 ctl.sock
    let mut c1 = UnixStream::connect(&ctl_socket).await.unwrap();
    let mut c2 = UnixStream::connect(&ctl_socket).await.unwrap();

    // 校验 RuntimeInfo（包含 Resync 后的新基准 config_seq = 20 与精确 started_at_unix）
    let CtlResponse::RuntimeInfo(rt) = send_rpc(&mut c1, 1, CtlRequest::RuntimeInfo).await else {
        panic!("expected RuntimeInfo");
    };
    assert_eq!(rt.backend_mode, "daemon");
    assert_eq!(
        rt.daemon_version.as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(rt.started_at_unix, Some(1_700_000_000));
    assert_eq!(rt.engine_state, "running");
    let patch = cordtui_domain::GeneralPatch {
        tun: Some(cordtui_domain::TunPatch {
            enable: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        hub.handle_request(CtlRequest::PatchGeneral { patch }).await,
        CtlResponse::Error(cordtui_domain::CtlError::Rejected {code: Some(code), ..}) if code == "no_active_profile"
    ));
    assert!(!paths.store.overrides_path().exists());
    assert!(rt.capabilities.supports_engine_control);
    assert!(
        rt.config_seq >= 20,
        "expected resynced seq >= 20, got {}",
        rt.config_seq
    );

    // 校验 StopEngine / StartEngine 端到端链路与 RuntimeInfo 状态同步
    let CtlResponse::Ack = send_rpc(&mut c1, 101, CtlRequest::StopEngine).await else {
        panic!("expected Ack for StopEngine");
    };
    assert_eq!(stats.stop_calls.load(Ordering::SeqCst), 1);
    let CtlResponse::RuntimeInfo(rt_stopped) =
        send_rpc(&mut c1, 102, CtlRequest::RuntimeInfo).await
    else {
        panic!("expected RuntimeInfo after StopEngine");
    };
    assert_eq!(rt_stopped.engine_state, "configured");
    assert_eq!(rt_stopped.started_at_unix, None);

    let CtlResponse::Ack = send_rpc(&mut c1, 103, CtlRequest::StartEngine).await else {
        panic!("expected Ack for StartEngine");
    };
    assert_eq!(stats.start_calls.load(Ordering::SeqCst), 2);
    let CtlResponse::RuntimeInfo(rt_started) =
        send_rpc(&mut c1, 104, CtlRequest::RuntimeInfo).await
    else {
        panic!("expected RuntimeInfo after StartEngine");
    };
    assert_eq!(rt_started.engine_state, "running");
    assert!(rt_started.started_at_unix.is_some());

    // 校验 connection.watch 增量合并结果（101 已关闭，102 活跃，总流量包含 101+102）
    let CtlResponse::Connections(snap) =
        send_rpc(&mut c1, 2, CtlRequest::ConnectionsSnapshot).await
    else {
        panic!("expected Connections");
    };
    assert_eq!(snap.connections.len(), 1);
    assert_eq!(snap.connections[0].id, "102");
    assert_eq!(snap.recent_closed.len(), 1);
    assert_eq!(snap.recent_closed[0].id, "101");
    assert_eq!(snap.recent_closed[0].download_bytes, 8192);
    assert_eq!(snap.connections[0].host, "api.example.com");
    assert_eq!(snap.upload_total, 2048 + 512);
    assert_eq!(snap.download_total, 8192 + 2048);

    // 校验 CaptureOverview 统计
    let CtlResponse::CaptureOverview(cap) = send_rpc(&mut c1, 3, CtlRequest::CaptureOverview).await
    else {
        panic!("expected CaptureOverview");
    };
    assert!(cap.http_requests >= 2);
    assert!(cap.total_closed_connections >= 1);

    // 校验 dns.watch 缓冲与 recent_dns_queries
    let CtlResponse::RecentDnsQueries(dns_list) =
        send_rpc(&mut c1, 4, CtlRequest::RecentDnsQueries { limit: 10 }).await
    else {
        panic!("expected RecentDnsQueries");
    };
    assert_eq!(dns_list.len(), 1);
    assert_eq!(dns_list[0].domain, "example.com");
    assert_eq!(dns_list[0].answers, vec!["93.184.216.34"]);

    // 校验 set_rules_disabled 返回明确 Unsupported("rule disable")
    let CtlResponse::Error(err) = send_rpc(
        &mut c1,
        5,
        CtlRequest::SetRulesDisabled {
            toggles: HashMap::from([(0, true)]),
        },
    )
    .await
    else {
        panic!("expected Unsupported error for SetRulesDisabled");
    };
    let back_err: cordtui_domain::BackendError = err.into();
    assert_eq!(
        back_err,
        cordtui_domain::BackendError::Unsupported("rule disable")
    );

    // 校验策略组空串 fixed 归一化为 None
    let CtlResponse::Proxies(catalog) = send_rpc(&mut c1, 6, CtlRequest::Proxies).await else {
        panic!("expected Proxies");
    };
    assert_eq!(catalog.groups[0].name, "PROXY");
    assert_eq!(catalog.groups[0].fixed, None);

    // 校验 UpdateGeo 使用大写 MMDB/ASN/GEOSITE
    let CtlResponse::Ack = send_rpc(&mut c1, 7, CtlRequest::UpdateGeo).await else {
        panic!("expected Ack for UpdateGeo");
    };
    assert_eq!(
        *stats.geo_updates.lock().unwrap(),
        vec!["MMDB", "ASN", "GEOSITE"]
    );

    // 校验 ProfileStore 远程导入本地文件 + 激活（纯落盘不重复 apply）+ ReloadConfig 单次 apply 且自动同步到 state_dir 内
    let sample_yaml = base_dir.join("sample.yaml");
    std::fs::write(
        &sample_yaml,
        "mixed-port: 7890\nexternal-controller: 0.0.0.0:9090\nsecret: leaked\nproxies:\n  - { name: HK-01, type: direct }\nrules:\n  - MATCH,DIRECT\n",
    )
    .unwrap();
    let CtlResponse::Profile(entry) = send_rpc(
        &mut c2,
        10,
        CtlRequest::ProfileImportLocalFile {
            name: "demo".to_string(),
            path: sample_yaml,
        },
    )
    .await
    else {
        panic!("expected Profile entry");
    };

    let save_extension = |expected: &str, content: &str| CtlRequest::ProfileSaveExtension {
        id: entry.id.clone(),
        expected: expected.into(),
        content: content.into(),
    };
    let first = "append-rules: []\n";
    assert!(
        matches!(send_rpc(&mut c2, 101, save_extension("", first)).await, CtlResponse::ProfileText(raw) if raw==first)
    );
    assert!(
        matches!(send_rpc(&mut c1, 102, save_extension("", "invalid input")).await,
        CtlResponse::Error(cordtui_domain::CtlError::Rejected { status:Some(409),code:Some(code),.. }) if code=="stale_extension")
    );
    assert!(
        matches!(send_rpc(&mut c1, 103, CtlRequest::ProfileExtension {id:entry.id.clone(),content:None}).await, CtlResponse::ProfileText(raw) if raw==first)
    );
    assert!(
        matches!(send_rpc(&mut c2, 104, save_extension(first,"")).await, CtlResponse::ProfileText(raw) if raw.is_empty())
    );

    let CtlResponse::ActiveConfig { source, .. } = send_rpc(
        &mut c2,
        11,
        CtlRequest::ProfileBuildActiveConfig {
            id: entry.id.clone(),
        },
    )
    .await
    else {
        panic!("expected ActiveConfig");
    };
    // ProfileBuildActiveConfig 仅构建落盘，不触发双重 config.apply
    assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 1);

    let CtlResponse::Ack = send_rpc(&mut c2, 110, CtlRequest::ReloadConfig { source }).await else {
        panic!("expected Ack on ReloadConfig");
    };
    assert_eq!(stats.apply_calls.load(Ordering::SeqCst), 2);
    // 确认传递给上游 config.apply(whole) 的路径已被原子同步到 state_dir（core.init home）内部
    let applied_path = stats
        .last_applied_path
        .lock()
        .unwrap()
        .clone()
        .expect("whole.path recorded");
    let canon_state = std::fs::canonicalize(&state_dir).unwrap();
    assert!(
        Path::new(&applied_path).starts_with(&canon_state),
        "expected applied path {applied_path} to be staged inside state_dir {}",
        canon_state.display()
    );
    // 确认宿主模式已自动剥离 external-controller 和 secret
    let active_content = std::fs::read_to_string(&paths.store.active_config_path).unwrap();
    assert!(!active_content.contains("external-controller"));
    assert!(!active_content.contains("leaked"));

    check_node_sync_apply_count(&mut c2, &entry.id, &paths, &stats).await;

    // 4. 验证按需引用计数 log.watch：客户端 2 订阅 -> 收到首条日志 -> Resync 自愈重订阅 -> 收到次条日志 -> 退订发 $/cancel
    assert_eq!(stats.log_watch_opened.load(Ordering::SeqCst), 0);
    let CtlResponse::Subscribed { stream_id, .. } = send_rpc(
        &mut c2,
        12,
        CtlRequest::Subscribe {
            kind: CtlStreamKind::Logs {
                level: LogLevel::Info,
            },
        },
    )
    .await
    else {
        panic!("expected Subscribed for Logs");
    };
    assert_eq!(hub.active_log_subscribers(LogLevel::Info), 1);

    // 依次消费：首条日志 -> ResyncRequired -> 自动重订阅后的第二条日志
    let mut saw_first_log = false;
    let mut saw_resync = false;
    let mut saw_recovered_log = false;
    for _ in 0..8 {
        let frame_env = tokio::time::timeout(Duration::from_secs(2), wire::read_envelope(&mut c2))
            .await
            .expect("log frame timeout")
            .unwrap()
            .unwrap();
        match frame_env.message {
            CtlMessage::Response(CtlResponse::StreamFrame {
                stream_id: sid,
                frame: CtlStreamFrame::Logs(CtlStreamEvent::Data { payload }),
            }) => {
                assert_eq!(sid, stream_id);
                if payload.message == "mock log line" {
                    saw_first_log = true;
                } else if payload.message == "mock log line after resync" {
                    saw_recovered_log = true;
                    break;
                }
            }
            CtlMessage::Response(CtlResponse::StreamFrame {
                stream_id: sid,
                frame: CtlStreamFrame::Logs(CtlStreamEvent::ResyncRequired),
            }) => {
                assert_eq!(sid, stream_id);
                saw_resync = true;
            }
            other => panic!("unexpected log frame: {other:?}"),
        }
    }
    assert!(saw_first_log, "expected initial log line");
    assert!(saw_resync, "expected ResyncRequired frame");
    assert!(
        saw_recovered_log,
        "expected OnDemandSlot to auto-resubscribe and deliver logs after Resync"
    );
    assert!(stats.log_watch_opened.load(Ordering::SeqCst) >= 2);

    // 退订日志流：验证引用计数归零且上游 mock concord 收到 $/cancel
    let CtlResponse::Ack = send_rpc(&mut c2, 13, CtlRequest::Unsubscribe { stream_id }).await
    else {
        panic!("expected Ack on Unsubscribe");
    };
    tokio::time::timeout(Duration::from_secs(2), stats.log_cancel_notify.notified())
        .await
        .expect("expected upstream log.watch to receive $/cancel after last subscriber left");
    assert!(stats.log_watch_cancelled.load(Ordering::SeqCst));
    assert_eq!(hub.active_log_subscribers(LogLevel::Info), 0);

    for node in [Some("sample-exit".to_string()), None] {
        let response = hub
            .handle_request(CtlRequest::SetTailnetExitNode { node: node.clone() })
            .await;
        assert!(matches!(response, CtlResponse::Ack));
        let saved = cordtui_cordd::tailnet::PersistentTailnetStore::load_or_default(
            paths.store.state_dir.join("tailnet.json"),
        );
        assert_eq!(saved.public_config().exit_node, node.unwrap_or_default());
    }
    let (first, second) = tokio::join!(
        hub.handle_request(CtlRequest::ChangeDaemonSetting {
            change: cordtui_domain::DaemonSetting::SubscriptionInterval(3600)
        }),
        hub.handle_request(CtlRequest::ChangeDaemonSetting {
            change: cordtui_domain::DaemonSetting::GeoAutoUpdate(true)
        })
    );
    assert!(matches!(first, CtlResponse::DaemonSettings(_)));
    assert!(matches!(second, CtlResponse::DaemonSettings(_)));
    let restored = PersistentSettings::load_or_default(paths.settings_path.clone(), 0).get();
    assert!(restored.geo_auto_update);
    assert_eq!(restored.subscription_update_interval_secs, 3600);

    // 5. 验证 24h TrafficLedger 原子落盘与重启后恢复查询
    let CtlResponse::TrafficReport(before_restart) = send_rpc(
        &mut c1,
        14,
        CtlRequest::TrafficReport {
            range: TrafficRange::Day,
            period_offset: 0,
            bucket_index: None,
        },
    )
    .await
    else {
        panic!("expected TrafficReport");
    };
    assert!(before_restart.total_bytes >= 2048 + 8192 + 512 + 2048);

    hub.ledger()
        .flush_now()
        .await
        .expect("flush ledger to disk");
    assert!(paths.traffic_ledger_path.exists());

    // 模拟守护进程重启：重新加载同一个 traffic_ledger.json
    let reloaded = PersistentLedger::load_or_new(paths.traffic_ledger_path.clone());
    let after_restart = reloaded.report(TrafficRange::Day, 0);
    assert_eq!(after_restart.total_bytes, before_restart.total_bytes);
    assert_eq!(after_restart.download_bytes, before_restart.download_bytes);
    assert_eq!(after_restart.upload_bytes, before_restart.upload_bytes);

    // 清理关闭
    drop(c1);
    drop(c2);
    shutdown.cancel();
    hub.detach_client().await;
    let _ = server_task.await;
    let _ = mock_task.await;
    assert!(!ctl_socket.exists());

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[tokio::test]
async fn client_disconnect_releases_on_demand_stream_and_legacy_core_omits_sha256() {
    let unique = format!(
        "cordd-disc-{}-{}",
        std::process::id(),
        generate_session_token()
    );
    let base_dir = std::env::temp_dir().join(unique);
    let config_dir = base_dir.join("config");
    let state_dir = base_dir.join("state");
    let ctl_socket = base_dir.join("run").join("ctl.sock");
    let core_socket = state_dir.join("ipc").join("core.sock");
    std::fs::create_dir_all(config_dir.join("runtime")).unwrap();
    std::fs::create_dir_all(&state_dir).unwrap();

    // 预置 active.yaml 验证老内核（checksProfileSha256=false）不携带 whole.sha256
    let active_yaml = config_dir.join("runtime").join("active.yaml");
    std::fs::write(&active_yaml, "mixed-port: 7890\nrules:\n  - MATCH,DIRECT\n").unwrap();

    let fake_concord_bin = make_fake_validator_script(&base_dir);
    let paths = CorddPaths {
        store: StorePaths {
            config_dir: config_dir.clone(),
            state_dir: state_dir.clone(),
            active_config_path: active_yaml,
        },
        ctl_socket: ctl_socket.clone(),
        core_socket: core_socket.clone(),
        traffic_ledger_path: state_dir.join("traffic_ledger.json"),
        settings_path: state_dir.join("cordd-settings.json"),
        last_apply_meta_path: state_dir.join("last_apply.json"),
    };

    let hub = DaemonHub::new(paths, fake_concord_bin);
    let saw_sha256 = Arc::new(AtomicBool::new(false));
    let log_cancelled = Arc::new(AtomicBool::new(false));
    let cancel_notify = Arc::new(Notify::new());

    let (client_io, mut server_io) = tokio::io::duplex(64 * 1024);
    let mock_task = tokio::spawn({
        let saw_sha256 = Arc::clone(&saw_sha256);
        let log_cancelled = Arc::clone(&log_cancelled);
        let cancel_notify = Arc::clone(&cancel_notify);
        async move {
            let mut next_sub = 1u64;
            let mut log_req_id: Option<u64> = None;
            while let Some(bytes) = read_frame(&mut server_io, MAX_MESSAGE).await.unwrap() {
                let msg: Value = serde_json::from_slice(&bytes).unwrap();
                let method = msg["method"].as_str().unwrap_or_default();
                if msg.get("id").is_none() || msg["id"].is_null() {
                    if method == "$/cancel" && msg["params"]["id"].as_u64() == log_req_id {
                        log_cancelled.store(true, Ordering::SeqCst);
                        cancel_notify.notify_waiters();
                    }
                    continue;
                }
                let id = msg["id"].as_u64().unwrap();
                let reply = match method {
                    "core.hello" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocol": 1,
                            "server": { "implementation": "concord", "version": "0.1.1", "build": "v0.1.1+3" },
                            "platform": { "os": "linux", "privileged": false, "capabilities": [] },
                            "limits": { "maxMessage": 67108864, "maxBatchBytes": 51200 },
                            "methods": ["core.hello", "core.init", "config.apply", "config.general", "engine.start", "engine.state", "events.watch", "traffic.watch", "connection.watch", "log.watch", "proxy.groups", "proxy.states", "mesh.status", "mitm.certificate", "mitm.query"],
                            "features": { "mitm": true, "ech": true, "systemStack": false },
                            "engine": { "state": "running", "faults": [] }
                        }
                    }),
                    "config.apply" => {
                        if msg["params"]["source"]["whole"].get("sha256").is_some()
                            && !msg["params"]["source"]["whole"]["sha256"].is_null()
                        {
                            saw_sha256.store(true, Ordering::SeqCst);
                        }
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "warnings": [] } })
                    }
                    "config.general" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "seq": 1, "mixedPort": 7890, "mode": "rule", "logLevel": "info", "findProcessMode": "strict", "tun": { "enable": false, "device": "", "autoRoute": false, "autoDetectInterface": false, "dnsHijack": [], "mtu": 0 }, "selections": {} }
                    }),
                    "proxy.groups" => {
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "order": [], "groups": [], "nodes": [] } })
                    }
                    "proxy.states" => {
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "proxies": [] } })
                    }
                    "mesh.status" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "network": "tailscale", "state": "needsLogin", "login": { "state": "ready", "url": "https://example.com/ts-login" }, "error": "", "name": "node-x", "own": null, "exitNode": "", "peers": [] }
                    }),
                    "mitm.certificate" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "certificate": { "pem": "PEM", "fingerprint": "fp", "subject": "CN=ca", "not-before": "2026-01-01T00:00:00Z", "not-after": "2027-01-01T00:00:00Z" } }
                    }),
                    "mitm.query" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "capturing": true, "version": 1, "oldest": 0, "held": 3, "matched": 3, "exchanges": [] }
                    }),
                    "engine.state" | "traffic.watch" | "connection.watch" | "events.watch" => {
                        let sub = next_sub;
                        next_sub += 1;
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "sub": sub } })
                    }
                    "log.watch" => {
                        log_req_id = Some(id);
                        let sub = next_sub;
                        next_sub += 1;
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "sub": sub } })
                    }
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                write_frame(
                    &mut server_io,
                    &serde_json::to_vec(&reply).unwrap(),
                    MAX_REPLY,
                )
                .await
                .unwrap();
            }
        }
    });

    let ipc_client = IpcClient::new(client_io);
    hub.attach_and_bootstrap(ipc_client, 1_700_000_123, false)
        .await
        .expect("bootstrap legacy v0.1.1+3 core");
    assert!(
        !saw_sha256.load(Ordering::SeqCst),
        "must not send whole.sha256 when checksProfileSha256 is false"
    );

    let shutdown = CancellationToken::new();
    let server = CtlServer::bind(&ctl_socket, Arc::clone(&hub))
        .await
        .unwrap();
    let server_task = tokio::spawn(server.serve(shutdown.clone()));

    let mut client = UnixStream::connect(&ctl_socket).await.unwrap();

    // 校验 Tailnet 与 MITM 查询
    let CtlResponse::TailnetStatus(ts) = send_rpc(&mut client, 1, CtlRequest::TailnetStatus).await
    else {
        panic!("expected TailnetStatus");
    };
    assert_eq!(ts.state, TailnetState::NeedsLogin);
    assert_eq!(
        ts.login_url.as_deref(),
        Some("https://example.com/ts-login")
    );

    let CtlResponse::MitmStatus(mitm) = send_rpc(&mut client, 2, CtlRequest::MitmStatus).await
    else {
        panic!("expected MitmStatus");
    };
    assert!(mitm.capture_enabled);
    assert_eq!(mitm.total_exchanges, 3);
    assert_eq!(
        mitm.ca.as_ref().and_then(|c| c.subject.as_deref()),
        Some("CN=ca")
    );

    // 订阅日志后直接断开 socket，验证按需引用计数归零并向上游发送 $/cancel
    let CtlResponse::Subscribed { .. } = send_rpc(
        &mut client,
        3,
        CtlRequest::Subscribe {
            kind: CtlStreamKind::Logs {
                level: LogLevel::Debug,
            },
        },
    )
    .await
    else {
        panic!("expected Subscribed");
    };
    assert_eq!(hub.active_log_subscribers(LogLevel::Debug), 1);

    drop(client);
    tokio::time::timeout(Duration::from_secs(2), cancel_notify.notified())
        .await
        .expect("expected upstream $/cancel when client socket disconnects");
    assert!(log_cancelled.load(Ordering::SeqCst));
    assert_eq!(hub.active_log_subscribers(LogLevel::Debug), 0);

    shutdown.cancel();
    hub.detach_client().await;
    let _ = server_task.await;
    let _ = mock_task.await;
    let _ = std::fs::remove_dir_all(&base_dir);
}

#[tokio::test]
async fn corrupted_ledger_falls_back_cleanly_and_cli_paths_resolve_system_layout() {
    use clap::Parser;
    use cordtui_cordd::cli::Cli;
    use cordtui_cordd::probe::parse_exit_ip_body;

    let unique = format!(
        "cordd-unit-{}-{}",
        std::process::id(),
        generate_session_token()
    );
    let base_dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&base_dir).unwrap();
    let corrupt_path = base_dir.join("traffic_ledger.json");
    std::fs::write(&corrupt_path, "{broken json").unwrap();

    let ledger = PersistentLedger::load_or_new(corrupt_path);
    assert_eq!(ledger.report(TrafficRange::Day, 0).total_bytes, 0);

    // 默认参数统一指向系统级路径（无 XDG 单用户推导分支）。
    let default_cli = Cli::parse_from(["cordd"]);
    let resolved = CorddPaths::from_cli(&default_cli);
    assert_eq!(resolved.store.config_dir, PathBuf::from("/etc/cordtui"));
    assert_eq!(resolved.store.state_dir, PathBuf::from("/var/lib/cordtui"));
    assert_eq!(
        resolved.store.active_config_path,
        PathBuf::from("/etc/cordtui/active.yaml")
    );
    assert_eq!(
        resolved.core_socket,
        PathBuf::from("/var/lib/cordtui/ipc/core.sock")
    );
    assert_eq!(
        resolved.settings_path,
        PathBuf::from("/var/lib/cordtui/cordd-settings.json")
    );
    assert_eq!(resolved.ctl_socket, PathBuf::from("/run/cordtui/ctl.sock"));

    // 验证 PersistentSettings 原子持久化与重启恢复，以及已有文件优先于 CLI 默认值。
    let settings_file = base_dir.join("cordd-settings.json");
    let settings_store = PersistentSettings::load_or_default(settings_file.clone(), 3600);
    assert_eq!(settings_store.get().subscription_update_interval_secs, 3600);
    let mut rx = settings_store.subscribe_update_interval();
    settings_store
        .set(DaemonSettings {
            subscription_update_interval_secs: 21_600,
            ..DaemonSettings::default()
        })
        .await
        .expect("persist settings");
    rx.changed().await.expect("interval watch notified");
    assert_eq!(*rx.borrow(), 21_600);
    let reloaded = PersistentSettings::load_or_default(settings_file, 999);
    assert_eq!(reloaded.get().subscription_update_interval_secs, 21_600);

    let ip = parse_exit_ip_body(
        r#"{"ip":"203.0.113.10","country_code":"JP","country":"Japan","city":"Tokyo","asn":64512,"organization":"ExampleNet"}"#,
    )
    .expect("parse GeoIP json");
    assert_eq!(ip.ip, "203.0.113.10");
    assert_eq!(ip.country_code.as_deref(), Some("JP"));
    assert_eq!(ip.asn.as_deref(), Some("AS64512"));

    let plain = parse_exit_ip_body("198.51.100.42\n").expect("parse plain ip");
    assert_eq!(plain.ip, "198.51.100.42");

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[tokio::test]
async fn ledger_rejects_symlink_and_handles_concurrent_flushes_safely() {
    use std::os::unix::fs::symlink;

    let unique = format!(
        "cordd-ledger-sec-{}-{}",
        std::process::id(),
        generate_session_token()
    );
    let base_dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&base_dir).unwrap();

    // 1. 预置 symlink 目标，验证拒绝覆盖
    let victim = base_dir.join("victim.txt");
    std::fs::write(&victim, "untouched").unwrap();
    let sym_ledger = base_dir.join("traffic_ledger.json");
    symlink(&victim, &sym_ledger).unwrap();

    let ledger_sym = PersistentLedger::load_or_new(sym_ledger);
    ledger_sym.record_traffic_sample(
        TrafficSample {
            up_bytes_per_sec: 128,
            down_bytes_per_sec: 256,
        },
        1_700_000_000,
    );
    let err = ledger_sym
        .flush_now()
        .await
        .expect_err("must reject symlink target");
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");

    // 2. 并发 flush_if_dirty 与 flush_now 不发生临时文件冲突
    let real_ledger_path = base_dir.join("real_ledger.json");
    let ledger = PersistentLedger::load_or_new(real_ledger_path.clone());
    ledger.record_traffic_sample(
        TrafficSample {
            up_bytes_per_sec: 512,
            down_bytes_per_sec: 1024,
        },
        1_700_000_001,
    );
    let (r1, r2) = tokio::join!(ledger.flush_if_dirty(), ledger.flush_now());
    r1.expect("concurrent flush_if_dirty");
    r2.expect("concurrent flush_now");

    let reloaded = PersistentLedger::load_or_new(real_ledger_path);
    let report = reloaded.report_at(TrafficRange::Day, 0, 1_700_000_001);
    assert_eq!(report.upload_bytes, 512);
    assert_eq!(report.download_bytes, 1024);

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[tokio::test]
async fn daemon_hub_backup_export_inspect_restore_syncs_settings_watch() {
    let base_dir = std::env::temp_dir().join(format!(
        "cordd-backup-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config_dir = base_dir.join("etc");
    let state_dir = base_dir.join("var");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(state_dir.join("sources")).unwrap();

    let paths = CorddPaths::from_cli(&cordtui_cordd::cli::Cli {
        config_dir: config_dir.clone(),
        state_dir: state_dir.clone(),
        socket: base_dir.join("ctl.sock"),
        core_socket: Some(state_dir.join("ipc/core.sock")),
        concord_bin: PathBuf::from("/bin/false"),
        update_interval_secs: 0,
        log_level: "info".into(),
    });
    let hub = DaemonHub::new(paths.clone(), PathBuf::from("/bin/false"));
    let mut interval_rx = hub.subscribe_update_interval();

    // 写入一份示例配置、覆写与设置
    let profiles = vec![cordtui_domain::ProfileEntry {
        id: "demo-1".into(),
        name: "Demo".into(),
        source_url: Some("https://example.com/sub.yaml".into()),
        updated_at_rfc3339: Some("2025-01-01T00:00:00Z".into()),
        active: false,
        subscription_info: None,
        auto_update: None,
        auto_update_interval_minutes: None,
        has_age_key: false,
    }];
    std::fs::write(
        paths.store.profiles_index_path(),
        serde_json::to_vec_pretty(&profiles).unwrap(),
    )
    .unwrap();
    std::fs::write(
        paths.store.sources_dir().join("demo-1.yaml"),
        "mixed-port: 7890\n",
    )
    .unwrap();
    std::fs::write(paths.store.overrides_path(), "allow-lan: true\n").unwrap();
    let CtlResponse::Ack = hub
        .handle_request(CtlRequest::SetDaemonSettings {
            settings: cordtui_domain::DaemonSettings {
                subscription_update_interval_secs: 21_600,
                ..cordtui_domain::DaemonSettings::default()
            },
        })
        .await
    else {
        panic!("expected Ack setting interval");
    };
    assert_eq!(*interval_rx.borrow_and_update(), 21_600);

    // 导出备份归档
    let archive_path = base_dir.join("exports/demo.json");
    let CtlResponse::BackupExported(export_report) = hub
        .handle_request(CtlRequest::BackupExport {
            request: cordtui_domain::BackupExportRequest {
                path: archive_path.clone(),
                scope: cordtui_domain::BackupScope::all(),
            },
        })
        .await
    else {
        panic!("expected BackupExported");
    };
    assert_eq!(export_report.profile_count, 1);
    assert!(export_report.has_overrides);
    assert!(export_report.has_daemon_settings);

    // 篡改运行中数据与间隔，再从归档恢复
    std::fs::write(paths.store.overrides_path(), "allow-lan: false\n").unwrap();
    let CtlResponse::Ack = hub
        .handle_request(CtlRequest::SetDaemonSettings {
            settings: cordtui_domain::DaemonSettings {
                subscription_update_interval_secs: 86_400,
                ..cordtui_domain::DaemonSettings::default()
            },
        })
        .await
    else {
        panic!("expected Ack updating interval");
    };
    assert_eq!(*interval_rx.borrow_and_update(), 86_400);

    let CtlResponse::BackupInspected(inspect_report) = hub
        .handle_request(CtlRequest::BackupInspect {
            path: archive_path.clone(),
        })
        .await
    else {
        panic!("expected BackupInspected");
    };
    assert_eq!(inspect_report.sha256, export_report.sha256);

    let CtlResponse::BackupRestored(restore_report) = hub
        .handle_request(CtlRequest::BackupRestore {
            request: cordtui_domain::BackupRestoreRequest {
                path: archive_path,
                scope: cordtui_domain::BackupScope::all(),
                strategy: cordtui_domain::RestoreStrategy::Replace,
            },
        })
        .await
    else {
        panic!("expected BackupRestored");
    };
    assert!(restore_report.restored_overrides);
    assert!(restore_report.restored_daemon_settings);
    assert_eq!(
        std::fs::read_to_string(paths.store.overrides_path()).unwrap(),
        "allow-lan: true\n"
    );
    // 确认内存与调度器 watch 通道均已同步回 21600
    assert_eq!(
        hub.settings().get().subscription_update_interval_secs,
        21_600
    );
    assert_eq!(*interval_rx.borrow_and_update(), 21_600);

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[tokio::test]
async fn config_overrides_rpc_persists_losslessly_and_returns_reload_warning_without_dropping_disk()
{
    let unique = format!(
        "cordd-ovr-{}-{}",
        std::process::id(),
        generate_session_token()
    );
    let base_dir = std::env::temp_dir().join(unique);
    let config_dir = base_dir.join("config");
    let state_dir = base_dir.join("state");
    std::fs::create_dir_all(config_dir.join("runtime")).unwrap();
    std::fs::create_dir_all(&state_dir).unwrap();

    // 预置 overrides.yaml 含 mitm 与用户自定义键
    std::fs::write(
        config_dir.join("overrides.yaml"),
        "mitm:\n  enable: true\n  hostname:\n    - api.example.com\nuser-custom: keep\n",
    )
    .unwrap();

    let fake_concord_bin = make_fake_validator_script(&base_dir);
    let paths = CorddPaths {
        store: StorePaths {
            config_dir: config_dir.clone(),
            state_dir: state_dir.clone(),
            active_config_path: config_dir.join("runtime").join("active.yaml"),
        },
        ctl_socket: base_dir.join("run").join("ctl.sock"),
        core_socket: state_dir.join("ipc").join("core.sock"),
        traffic_ledger_path: state_dir.join("traffic_ledger.json"),
        settings_path: state_dir.join("cordd-settings.json"),
        last_apply_meta_path: state_dir.join("last_apply.json"),
    };
    let hub = DaemonHub::new(paths.clone(), fake_concord_bin);

    let CtlResponse::ConfigOverrides(mut loaded) =
        hub.handle_request(CtlRequest::GetConfigOverrides).await
    else {
        panic!("expected ConfigOverrides");
    };
    assert!(loaded.raw_yaml.contains("api.example.com"));

    // 写入 General/Network/TUN/DNS/Sniffer/NTP 覆写（此时无激活配置，应持久化并返回明确告警）
    loaded.general.mixed_port = Some(7890);
    loaded.general.unified_delay = Some(true);
    loaded.network.routing_mark = Some(6666);
    loaded.tun.mtu = Some(1500);
    loaded.dns.enable = Some(true);
    loaded.sniffer.enable = Some(true);
    loaded.ntp.enable = Some(true);

    let CtlResponse::ConfigOverrideSaved(saved) = hub
        .handle_request(CtlRequest::SaveConfigOverrides { overrides: loaded })
        .await
    else {
        panic!("expected ConfigOverrideSaved");
    };
    assert!(!saved.reload_applied);
    assert!(saved.reload_warning.is_some());
    let disk_yaml = std::fs::read_to_string(paths.store.overrides_path()).unwrap();
    assert!(disk_yaml.contains("api.example.com"));
    assert!(disk_yaml.contains("user-custom: keep"));
    assert!(disk_yaml.contains("routing-mark: 6666"));

    // 端口冲突被拒绝且不破坏磁盘现有文件
    let mut bad = saved.overrides.clone();
    bad.general.port = Some(7890);
    let CtlResponse::Error(err) = hub
        .handle_request(CtlRequest::SaveConfigOverrides {
            overrides: Box::new(bad),
        })
        .await
    else {
        panic!("expected port conflict error");
    };
    assert!(matches!(err, cordtui_domain::CtlError::Rejected { .. }));

    // 原始 YAML 保存自动剥离外部控制器键
    let CtlResponse::ConfigOverrideSaved(raw_saved) = hub
        .handle_request(CtlRequest::SaveRawOverridesYaml {
            expected: None,
            raw_yaml: "mixed-port: 7891\nexternal-controller: 0.0.0.0:9090\nsecret: s3cr3t\n"
                .into(),
        })
        .await
    else {
        panic!("expected ConfigOverrideSaved for raw yaml");
    };
    assert_eq!(raw_saved.overrides.general.mixed_port, Some(7891));
    let stale = CtlRequest::SaveRawOverridesYaml {
        expected: Some(String::new()),
        raw_yaml: "mixed-port: 9999\n".into(),
    };
    assert!(matches!(
        hub.handle_request(stale).await,
        CtlResponse::Error(cordtui_domain::CtlError::Rejected {
            status: Some(409),
            ..
        })
    ));
    assert!(
        matches!(hub.handle_request(CtlRequest::GetConfigOverrides).await,
            CtlResponse::ConfigOverrides(cfg) if cfg.general.mixed_port == Some(7891)
        )
    );
    assert!(!raw_saved.overrides.raw_yaml.contains("external-controller"));
    assert!(!raw_saved.overrides.raw_yaml.contains("s3cr3t"));

    let fragment =
        "rule-providers:\n  sample: {type: inline, behavior: domain, payload: [example.com]}";
    let CtlResponse::ConfigOverrideSaved(saved) = hub
        .handle_request(CtlRequest::ImportProviderYaml {
            raw_yaml: fragment.into(),
        })
        .await
    else {
        panic!("provider import failed")
    };
    assert_eq!(saved.overrides.general.mixed_port, Some(7891));
    assert!(saved.overrides.raw_yaml.contains("sample"));
    for invalid in [
        fragment,
        "mixed-port: 8080",
        "proxy-providers: {bad: {type: file, path: ../file}}",
        "rule-providers: {empty: {}}",
    ] {
        assert!(matches!(
            hub.handle_request(CtlRequest::ImportProviderYaml {
                raw_yaml: invalid.into()
            })
            .await,
            CtlResponse::Error(_)
        ));
    }
    assert_eq!(
        std::fs::read_to_string(config_dir.join("overrides.yaml")).unwrap(),
        saved.overrides.raw_yaml
    );
    let _ = std::fs::remove_dir_all(&base_dir);
}
