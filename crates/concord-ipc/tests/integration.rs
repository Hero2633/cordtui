use std::time::Duration;

use cordtui_concord_ipc::types::{
    ClientInfo, ConnectionDelta, ConnectionSnapshot, ConnectionWatchParams, DnsEntry,
    DnsWatchParams, Empty, EngineState, EngineStatus, HelloParams, ProtocolRange, ProxyDelta,
    ProxyGroups, ProxyWatchParams, Traffic, TrafficWatchParams, WatchOptions,
};
use cordtui_concord_ipc::{
    ClientConfig, ConcordProcess, IpcClient, IpcError, IpcStreamItem, MAX_MESSAGE, MAX_REPLY,
    RpcErrorData, SessionToken, TOKEN_LEN, generate_session_token, handshake_initiator,
    handshake_responder, handshake_responder_with_timeout, read_frame, validate_session_token,
    write_frame,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

#[test]
fn token_generation_validation_and_redacted_debug() {
    let token = generate_session_token();
    assert_eq!(token.len(), TOKEN_LEN);
    assert!(validate_session_token(&token).is_ok());

    // 非法令牌必须被拒绝（长度错误、大写十六进制、非十六进制字符）
    assert!(matches!(
        validate_session_token("short"),
        Err(IpcError::InvalidToken)
    ));
    assert!(matches!(
        validate_session_token(&token.to_ascii_uppercase()),
        Err(IpcError::InvalidToken)
    ));
    assert!(matches!(
        validate_session_token("00112233445566778899aabbccddeefg"),
        Err(IpcError::InvalidToken)
    ));

    let parsed = SessionToken::parse(&token).expect("valid token");
    let debug_str = format!("{parsed:?}");
    assert_eq!(debug_str, "SessionToken(..)");
    assert!(!debug_str.contains(&token));
}

#[tokio::test]
async fn handshake_succeeds_with_matching_token() {
    let token = generate_session_token();
    let (mut host_side, mut core_side) = tokio::io::duplex(4096);

    let t1 = token.clone();
    let host = tokio::spawn(async move { handshake_responder(&mut host_side, &t1).await });
    let core = tokio::spawn(async move { handshake_initiator(&mut core_side, &token).await });

    host.await.unwrap().expect("host handshake");
    core.await.unwrap().expect("core handshake");
}

#[tokio::test]
async fn handshake_rejects_wrong_token() {
    let host_token = generate_session_token();
    let core_token = generate_session_token();
    assert_ne!(host_token, core_token);

    let (mut host_side, mut core_side) = tokio::io::duplex(4096);
    let host = tokio::spawn(async move { handshake_responder(&mut host_side, &host_token).await });
    let core = tokio::spawn(async move { handshake_initiator(&mut core_side, &core_token).await });

    let core_res = core.await.unwrap();
    let host_res = host.await.unwrap();
    assert!(matches!(core_res, Err(IpcError::HandshakeFailed(_))));
    assert!(matches!(host_res, Err(IpcError::HandshakeFailed(_))));
}

#[tokio::test]
async fn handshake_rejects_tampered_initiator_proof() {
    let token = generate_session_token();
    let (mut host_side, mut core_side) = tokio::io::duplex(4096);

    let t1 = token.clone();
    let host = tokio::spawn(async move { handshake_responder(&mut host_side, &t1).await });

    // 手动扮演恶意 Initiator：发送合法 16 字节 nonce，读取 48 字节应答，但回复篡改后的 32 字节 proof
    let mut init_frame = Vec::with_capacity(20);
    init_frame.extend_from_slice(&16u32.to_le_bytes());
    init_frame.extend_from_slice(&[0x11u8; 16]);
    core_side.write_all(&init_frame).await.unwrap();

    let mut hdr = [0u8; 4];
    core_side.read_exact(&mut hdr).await.unwrap();
    assert_eq!(u32::from_le_bytes(hdr), 48);
    let mut reply = [0u8; 48];
    core_side.read_exact(&mut reply).await.unwrap();

    let mut bad_proof_frame = Vec::with_capacity(36);
    bad_proof_frame.extend_from_slice(&32u32.to_le_bytes());
    bad_proof_frame.extend_from_slice(&[0xFFu8; 32]);
    core_side.write_all(&bad_proof_frame).await.unwrap();

    let host_res = host.await.unwrap();
    assert!(matches!(host_res, Err(IpcError::HandshakeFailed(_))));
}

#[tokio::test]
async fn handshake_rejects_bad_length_and_times_out() {
    let token = generate_session_token();

    // 1. 畸形长度头（期望 16 字节 nonce，却发送长度 99）
    let (mut host_side, mut core_side) = tokio::io::duplex(1024);
    let t1 = token.clone();
    let host = tokio::spawn(async move { handshake_responder(&mut host_side, &t1).await });
    core_side.write_all(&99u32.to_le_bytes()).await.unwrap();
    assert!(matches!(
        host.await.unwrap(),
        Err(IpcError::HandshakeFailed(_))
    ));

    // 2. 握手超时
    let (mut host_side, _silent_core) = tokio::io::duplex(1024);
    let res =
        handshake_responder_with_timeout(&mut host_side, &token, Duration::from_millis(60)).await;
    assert!(matches!(res, Err(IpcError::HandshakeTimeout)));
}

#[tokio::test]
async fn frame_read_write_limits_and_clean_eof() {
    let (mut a, mut b) = tokio::io::duplex(1024);

    // 写超限拒绝
    let too_big = vec![b'x'; 65];
    assert!(matches!(
        write_frame(&mut a, &too_big, 64).await,
        Err(IpcError::FrameTooLarge { len: 65, limit: 64 })
    ));

    // 读超限拒绝
    write_frame(&mut a, b"hello-world", 64).await.unwrap();
    assert!(matches!(
        read_frame(&mut b, 5).await,
        Err(IpcError::FrameTooLarge { len: 11, limit: 5 })
    ));

    // 正常帧 + 空帧 + 干净 EOF
    let (mut a, mut b) = tokio::io::duplex(1024);
    write_frame(&mut a, b"{\"ok\":true}", MAX_MESSAGE)
        .await
        .unwrap();
    write_frame(&mut a, b"", MAX_MESSAGE).await.unwrap();
    drop(a);

    assert_eq!(
        read_frame(&mut b, MAX_REPLY).await.unwrap(),
        Some(b"{\"ok\":true}".to_vec())
    );
    assert_eq!(read_frame(&mut b, MAX_REPLY).await.unwrap(), Some(vec![]));
    assert_eq!(read_frame(&mut b, MAX_REPLY).await.unwrap(), None);
}

#[tokio::test]
async fn concurrent_requests_out_of_order_and_inflight_limit() {
    let (client_io, mut server_io) = tokio::io::duplex(64 * 1024);
    let client = IpcClient::with_config(
        client_io,
        ClientConfig {
            max_inflight: 3,
            ..ClientConfig::default()
        },
    );

    let server = tokio::spawn(async move {
        let mut reqs = Vec::new();
        for _ in 0..3 {
            let bytes = read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap();
            let val: Value = serde_json::from_slice(&bytes).unwrap();
            reqs.push(val);
        }
        // 逆序回包验证按 id 精确多路复用
        for req in reqs.into_iter().rev() {
            let id = req["id"].as_u64().unwrap();
            let method = req["method"].as_str().unwrap();
            let reply = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "echo": method, "id": id }
            });
            write_frame(
                &mut server_io,
                &serde_json::to_vec(&reply).unwrap(),
                MAX_REPLY,
            )
            .await
            .unwrap();
        }
        server_io
    });

    let c1 = client.clone();
    let c2 = client.clone();
    let c3 = client.clone();
    let f1 = tokio::spawn(async move { c1.call::<_, Value>("m.one", &Empty {}).await });
    let f2 = tokio::spawn(async move { c2.call::<_, Value>("m.two", &Empty {}).await });
    let f3 = tokio::spawn(async move { c3.call::<_, Value>("m.three", &Empty {}).await });

    // 等待 3 个并发槽位都占满后再试第 4 个，也可在未回包前验证限流
    let (r1, r2, r3) = tokio::join!(f1, f2, f3);
    assert_eq!(r1.unwrap().unwrap()["echo"], "m.one");
    assert_eq!(r2.unwrap().unwrap()["echo"], "m.two");
    assert_eq!(r3.unwrap().unwrap()["echo"], "m.three");

    let mut server_io = server.await.unwrap();

    // 验证超过 max_inflight=3 时立即触发 InflightLimitReached
    let mut held = Vec::new();
    for i in 0..3 {
        let c = client.clone();
        held.push(tokio::spawn(async move {
            c.call::<_, Value>(&format!("hold.{i}"), &Empty {}).await
        }));
    }
    // 确保 3 个请求已被服务端读走（均处于在途状态）
    let mut held_ids = Vec::new();
    for _ in 0..3 {
        let bytes = read_frame(&mut server_io, MAX_MESSAGE)
            .await
            .unwrap()
            .unwrap();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        held_ids.push(val["id"].as_u64().unwrap());
    }
    let overflow = client.call::<_, Value>("hold.overflow", &Empty {}).await;
    assert!(matches!(overflow, Err(IpcError::InflightLimitReached)));

    for id in held_ids {
        let reply = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
        write_frame(
            &mut server_io,
            &serde_json::to_vec(&reply).unwrap(),
            MAX_REPLY,
        )
        .await
        .unwrap();
    }
    for task in held {
        assert!(task.await.unwrap().is_ok());
    }
}

#[tokio::test]
async fn cancel_request_sends_dollar_cancel_notification() {
    let (client_io, mut server_io) = tokio::io::duplex(16 * 1024);
    let client = IpcClient::new(client_io);

    let cancel = CancellationToken::new();
    let cancel_child = cancel.clone();
    let call_task = tokio::spawn({
        let client = client.clone();
        async move {
            client
                .call_cancellable::<_, Value>("slow.op", &Empty {}, Some(cancel_child))
                .await
        }
    });

    // 服务端读取请求
    let req_bytes = read_frame(&mut server_io, MAX_MESSAGE)
        .await
        .unwrap()
        .unwrap();
    let req: Value = serde_json::from_slice(&req_bytes).unwrap();
    let req_id = req["id"].as_u64().unwrap();
    assert_eq!(req["method"], "slow.op");

    // 客户端触发取消
    cancel.cancel();
    let err = call_task.await.unwrap().unwrap_err();
    match err {
        IpcError::Rpc(rpc) => assert!(rpc.is_cancelled()),
        other => panic!("expected cancelled error, got {other:?}"),
    }

    // 服务端必须收到精确的 $/cancel 通知
    let notif_bytes = read_frame(&mut server_io, MAX_MESSAGE)
        .await
        .unwrap()
        .unwrap();
    let notif: Value = serde_json::from_slice(&notif_bytes).unwrap();
    assert_eq!(notif["jsonrpc"], "2.0");
    assert_eq!(notif["method"], "$/cancel");
    assert_eq!(notif["params"]["id"], req_id);
}

#[tokio::test]
async fn stream_snapshot_credit_refill_dropped_resync_and_cancel() {
    let (client_io, mut server_io) = tokio::io::duplex(64 * 1024);
    let client = IpcClient::new(client_io);

    let server = tokio::spawn(async move {
        // 1. 打开 proxy.watch（带 snapshot + 紧接着立刻发首帧 $/event 验证无首帧竞态）
        let req1: Value = serde_json::from_slice(
            &read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(req1["method"], "proxy.watch");
        let req1_id = req1["id"].as_u64().unwrap();
        assert_eq!(req1["params"]["credit"], 4);

        let open_reply = json!({
            "jsonrpc": "2.0",
            "id": req1_id,
            "result": {
                "sub": 1,
                "snapshot": { "order": ["Proxy"], "groups": [], "nodes": [] }
            }
        });
        write_frame(
            &mut server_io,
            &serde_json::to_vec(&open_reply).unwrap(),
            MAX_REPLY,
        )
        .await
        .unwrap();

        // 紧贴响应立刻连发 2 批 $/event（credit 4 -> 消费 2 批触及低水位 2，触发自动 $/credit n=2）
        for seq in 1..=2u64 {
            let ev = json!({
                "jsonrpc": "2.0",
                "method": "$/event",
                "params": {
                    "sub": 1,
                    "seq": seq,
                    "data": [{ "removed": [format!("node-{seq}")] }]
                }
            });
            write_frame(&mut server_io, &serde_json::to_vec(&ev).unwrap(), MAX_REPLY)
                .await
                .unwrap();
        }

        // 等待客户端自动发来 $/credit { sub: 1, n: 2 }
        let credit_msg: Value = serde_json::from_slice(
            &read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(credit_msg["method"], "$/credit");
        assert_eq!(credit_msg["params"], json!({ "sub": 1, "n": 2 }));

        // 等待客户端 flush_batch() 发来 $/credit { sub: 1, n: 0 }
        let flush_msg: Value = serde_json::from_slice(
            &read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(flush_msg["method"], "$/credit");
        assert_eq!(flush_msg["params"], json!({ "sub": 1, "n": 0 }));

        // 等待客户端 Drop/cancel 发来 $/cancel { id: req1_id }
        let cancel_msg: Value = serde_json::from_slice(
            &read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cancel_msg["method"], "$/cancel");
        assert_eq!(cancel_msg["params"], json!({ "id": req1_id }));

        // 2. 打开 dns.watch（测试 dropped 计数）
        let req2: Value = serde_json::from_slice(
            &read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(req2["method"], "dns.watch");
        let req2_id = req2["id"].as_u64().unwrap();
        write_frame(
            &mut server_io,
            &serde_json::to_vec(&json!({
                "jsonrpc": "2.0",
                "id": req2_id,
                "result": { "sub": 2 }
            }))
            .unwrap(),
            MAX_REPLY,
        )
        .await
        .unwrap();
        write_frame(
            &mut server_io,
            &serde_json::to_vec(&json!({
                "jsonrpc": "2.0",
                "method": "$/event",
                "params": {
                    "sub": 2,
                    "seq": 1,
                    "dropped": 7,
                    "data": [{
                        "id": 9,
                        "domain": "example.com",
                        "type": "A",
                        "initiator": "client",
                        "answers": ["93.184.216.34"],
                        "delay": 12,
                        "time": 1700000000000i64
                    }]
                }
            }))
            .unwrap(),
            MAX_REPLY,
        )
        .await
        .unwrap();

        let cancel2: Value = serde_json::from_slice(
            &read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cancel2["method"], "$/cancel");
        assert_eq!(cancel2["params"]["id"], req2_id);

        // 3. 打开 connection.watch（测试 resync: true 终止流）
        let req3: Value = serde_json::from_slice(
            &read_frame(&mut server_io, MAX_MESSAGE)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(req3["method"], "connection.watch");
        let req3_id = req3["id"].as_u64().unwrap();
        write_frame(
            &mut server_io,
            &serde_json::to_vec(&json!({
                "jsonrpc": "2.0",
                "id": req3_id,
                "result": { "sub": 3, "snapshot": { "connections": [] } }
            }))
            .unwrap(),
            MAX_REPLY,
        )
        .await
        .unwrap();
        write_frame(
            &mut server_io,
            &serde_json::to_vec(&json!({
                "jsonrpc": "2.0",
                "method": "$/event",
                "params": { "sub": 3, "seq": 1, "resync": true }
            }))
            .unwrap(),
            MAX_REPLY,
        )
        .await
        .unwrap();
    });

    // 验证 proxy.watch
    let mut proxy_stream = client
        .proxy_watch(&ProxyWatchParams {
            watch: WatchOptions {
                credit: Some(4),
                ..WatchOptions::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(proxy_stream.sub_id(), 1);
    assert_eq!(
        proxy_stream.snapshot(),
        Some(&ProxyGroups {
            order: vec!["Proxy".to_string()],
            groups: vec![],
            nodes: vec![],
        })
    );

    let batch1 = proxy_stream.next().await.unwrap().unwrap();
    assert_eq!(
        batch1,
        IpcStreamItem::Batch {
            seq: 1,
            events: vec![ProxyDelta {
                removed: vec!["node-1".to_string()],
                ..ProxyDelta::default()
            }],
            dropped: 0,
        }
    );
    let batch2 = proxy_stream.next().await.unwrap().unwrap();
    assert_eq!(
        batch2,
        IpcStreamItem::Batch {
            seq: 2,
            events: vec![ProxyDelta {
                removed: vec!["node-2".to_string()],
                ..ProxyDelta::default()
            }],
            dropped: 0,
        }
    );
    proxy_stream.flush_batch().await.unwrap();
    drop(proxy_stream);

    // 验证 dns.watch + dropped
    let mut dns_stream = client.dns_watch(&DnsWatchParams::default()).await.unwrap();
    assert!(dns_stream.snapshot().is_none());
    let dns_item = dns_stream.next().await.unwrap().unwrap();
    match dns_item {
        IpcStreamItem::Batch {
            seq,
            events,
            dropped,
        } => {
            assert_eq!(seq, 1);
            assert_eq!(dropped, 7);
            assert_eq!(
                events,
                vec![DnsEntry {
                    id: 9,
                    domain: "example.com".to_string(),
                    qtype: "A".to_string(),
                    initiator: "client".to_string(),
                    answers: vec!["93.184.216.34".to_string()],
                    delay: 12,
                    time: 1700000000000,
                    ..DnsEntry::default()
                }]
            );
        }
        other => panic!("expected Batch, got {other:?}"),
    }
    dns_stream.cancel().await.unwrap();

    // 验证 connection.watch + resync
    let mut conn_stream = client
        .connection_watch(&ConnectionWatchParams::default())
        .await
        .unwrap();
    assert_eq!(
        conn_stream.take_snapshot(),
        Some(ConnectionSnapshot {
            connections: vec![]
        })
    );
    let resync_item = conn_stream.next().await.unwrap().unwrap();
    assert_eq!(resync_item, IpcStreamItem::Resync { seq: 1 });
    assert_eq!(conn_stream.next().await.unwrap(), None);

    // 确保 ConnectionDelta 类型也被正确引用
    let _: Option<ConnectionDelta> = None;

    server.await.unwrap();
}

#[tokio::test]
async fn rpc_error_mapping_roundtrip() {
    let (client_io, mut server_io) = tokio::io::duplex(16 * 1024);
    let client = IpcClient::new(client_io);

    let cases = vec![
        (
            "e.invalid",
            -32602,
            json!({ "kind": "invalid_params", "path": "mode" }),
            "invalid_params",
        ),
        (
            "e.unsupported",
            -32601,
            json!({ "kind": "unsupported", "capability": "mitm" }),
            "unsupported",
        ),
        (
            "e.notfound",
            -32010,
            json!({ "kind": "not_found", "entity": "proxy", "name": "HK" }),
            "not_found",
        ),
        (
            "e.rejected",
            -32011,
            json!({ "kind": "rejected", "issues": [{ "message": "bad yaml" }], "fellBack": true }),
            "rejected",
        ),
        (
            "e.conflict",
            -32012,
            json!({ "kind": "conflict", "state": "profile_changed" }),
            "conflict",
        ),
        (
            "e.cancelled",
            -32014,
            json!({ "kind": "cancelled" }),
            "cancelled",
        ),
        (
            "e.timeout",
            -32015,
            json!({ "kind": "timeout", "after": 3000 }),
            "timeout",
        ),
        (
            "e.unavailable",
            -32016,
            json!({ "kind": "unavailable", "target": "session" }),
            "unavailable",
        ),
        (
            "e.toolarge",
            -32017,
            json!({ "kind": "payload_too_large", "limit": 1024 }),
            "payload_too_large",
        ),
        (
            "e.internal",
            -32603,
            json!({ "kind": "internal" }),
            "internal",
        ),
    ];

    let server_cases = cases.clone();
    let server = tokio::spawn(async move {
        for (method, code, data, _) in server_cases {
            let req: Value = serde_json::from_slice(
                &read_frame(&mut server_io, MAX_MESSAGE)
                    .await
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(req["method"], method);
            let reply = json!({
                "jsonrpc": "2.0",
                "id": req["id"],
                "error": {
                    "code": code,
                    "message": format!("failed {method}"),
                    "data": data
                }
            });
            write_frame(
                &mut server_io,
                &serde_json::to_vec(&reply).unwrap(),
                MAX_REPLY,
            )
            .await
            .unwrap();
        }
    });

    for (method, code, _, expected_kind) in cases {
        let err = client
            .call::<_, Empty>(method, &Empty {})
            .await
            .unwrap_err();
        match err {
            IpcError::Rpc(rpc) => {
                assert_eq!(rpc.code, code);
                assert_eq!(rpc.kind(), expected_kind);
                if expected_kind == "rejected" {
                    assert!(matches!(
                        rpc.data,
                        Some(RpcErrorData::Rejected {
                            fell_back: Some(true),
                            ..
                        })
                    ));
                }
            }
            other => panic!("expected RpcError, got {other:?}"),
        }
    }

    server.await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn managed_process_spawn_handshake_hello_and_graceful_shutdown() {
    use std::io::BufRead;
    use std::os::unix::fs::PermissionsExt;

    const FAKE_CORE_ENV: &str = "CORDTUI_IPC_TEST_FAKE_CORE";

    // 当作为被拉起的模拟内核子进程运行时：从 stdin 读 token，连接 socket_path，完成握手并服务 core.hello
    if std::env::var_os(FAKE_CORE_ENV).is_some() {
        let socket_path = std::env::var("CORDTUI_IPC_TEST_SOCKET").expect("socket path env");
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .expect("read token line");
        let token = line.trim_end_matches(['\r', '\n']).to_string();

        let mut stream = tokio::net::UnixStream::connect(&socket_path)
            .await
            .expect("dial host unix socket");
        handshake_initiator(&mut stream, &token)
            .await
            .expect("fake core initiator handshake");

        // 服务 1 次 core.hello，然后等待宿主关闭连接（EOF）后优雅退出
        while let Some(bytes) = read_frame(&mut stream, MAX_MESSAGE).await.unwrap() {
            let req: Value = serde_json::from_slice(&bytes).unwrap();
            if req["method"] == "core.hello" {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {
                        "protocol": 1,
                        "server": { "implementation": "concord", "version": "0.1.1", "build": "test" },
                        "platform": { "os": "linux", "privileged": false, "capabilities": [] },
                        "limits": { "maxMessage": 67108864, "maxBatchBytes": 51200 },
                        "methods": ["core.hello", "traffic.watch"],
                        "features": { "mitm": false, "ech": true, "systemStack": false, "checksProfileSha256": true },
                        "engine": { "state": "created", "faults": [] }
                    }
                });
                write_frame(&mut stream, &serde_json::to_vec(&reply).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();
            } else if req["method"] == "traffic.watch" {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {
                        "sub": 1,
                        "snapshot": { "up": 10, "down": 20, "totalUp": 100, "totalDown": 200 }
                    }
                });
                write_frame(&mut stream, &serde_json::to_vec(&reply).unwrap(), MAX_REPLY)
                    .await
                    .unwrap();
            }
        }
        return;
    }

    // 主测试：创建一个薄 shell wrapper 转发 argv[1] 到本测试二进制（仅传 1 个位置参数给 ConcordProcess::spawn）
    let unique = format!(
        "cordtui-ipc-proc-test-{}-{}",
        std::process::id(),
        generate_session_token()
    );
    let base_dir = std::env::temp_dir().join(unique);
    let sock_dir = base_dir.join("run");
    let sock_path = sock_dir.join("core.sock");
    let wrapper = base_dir.join("fake-concord.sh");
    std::fs::create_dir_all(&base_dir).unwrap();

    let exe = std::env::current_exe().unwrap();
    let script = format!(
        "#!/bin/sh\nexport {FAKE_CORE_ENV}=1\nexport CORDTUI_IPC_TEST_SOCKET=\"$1\"\nexec \"{}\" --exact managed_process_spawn_handshake_hello_and_graceful_shutdown --nocapture\n",
        exe.display()
    );
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();

    let token = generate_session_token();
    let (client, proc) =
        ConcordProcess::spawn(&wrapper, &sock_path, &token, Duration::from_secs(5))
            .await
            .expect("spawn managed fake concord");

    // 校验私有目录 0700 与 socket 0600 权限
    let dir_mode = std::fs::metadata(&sock_dir).unwrap().permissions().mode() & 0o777;
    let sock_mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(sock_mode, 0o600);
    assert!(proc.id().is_some());

    // 发起 core.hello 验证端到端 RPC 正常
    let hello = client
        .core_hello(&HelloParams {
            protocol: ProtocolRange { min: 1, max: 1 },
            client: ClientInfo {
                name: "cordd".to_string(),
                version: "0.1.0".to_string(),
            },
            capabilities: vec![],
        })
        .await
        .expect("core.hello over unix socket");
    assert_eq!(hello.protocol, 1);
    assert_eq!(
        hello.engine,
        EngineStatus {
            state: EngineState::Created,
            kind: None,
            faults: vec![],
        }
    );

    // 验证 traffic.watch 快照
    let traffic = client
        .traffic_watch(&TrafficWatchParams::default())
        .await
        .expect("traffic.watch");
    assert_eq!(
        traffic.snapshot(),
        Some(&Traffic {
            up: 10,
            down: 20,
            total_up: 100,
            total_down: 200,
        })
    );
    drop(traffic);

    // 优雅关闭并确认 socket 已清理
    let exit = proc
        .shutdown(&client, Duration::from_secs(3))
        .await
        .expect("graceful shutdown");
    assert!(exit.is_some_and(|s| s.success()));
    assert!(!sock_path.exists());

    let _ = std::fs::remove_dir_all(&base_dir);
}
