//! 上游 `concord-net/concord` 原生 IPC 协议契约测试。
//!
//! 测试夹具 `tests/fixtures/concord_api_schema.json` 取自上游仓库
//! `https://github.com/concord-net/concord`（`GPL-3.0-or-later`）commit
//! `7305c410cbba7d09e75aef7f9e74c8cf85f375c3` 的 `schema/api.json`。

use std::collections::{BTreeMap, HashMap};

use cordtui_concord_ipc::types::{
    ApplyFallbackSource, ApplySource, ApplyWholeSource, ClientInfo, ConfigApplyParams,
    ConfigApplyResult, ConfigPatchParams, ConnectionDelta, CoreEvent, EngineStartParams,
    EngineState, EngineStatus, HelloParams, HelloResult, MeshLogin, MeshNetwork, MeshPath,
    MeshPeer, MeshPingParams, MeshPingResult, MeshState, MeshStatus, MitmBody, MitmBodyParams,
    MitmBodyResult, MitmCertificateInfo, MitmExchange, MitmExchangeParams, MitmExchangeResult,
    MitmExchangeSummary, MitmFetchModuleParams, MitmIssue, MitmIssueKind, MitmModuleStatus,
    MitmModuleStatusList, MitmQueryAnswer, MitmRateBucket, MitmScriptOutput, MitmScriptParams,
    MitmScriptResult, MitmValidateParams, MitmValidateResult, Options, ProtocolRange, ProxyDelta,
    ReplaySource, StateChangeKind, TunPatch, TunnelMode,
};
use cordtui_concord_ipc::{
    DEFAULT_BATCH_MS, DEFAULT_CREDIT, MAX_BATCH_BYTES, MAX_MESSAGE, MAX_REPLY, PROTOCOL_VERSION,
    RpcErrorData, SUPPORTED_METHODS,
};
use serde_json::Value;

fn load_schema() -> Value {
    if let Some(path) = std::env::var_os("CORDTUI_CONTRACT_SCHEMA") {
        let bytes = std::fs::read(path).expect("read pinned release schema");
        return serde_json::from_slice(&bytes).expect("release schema must be valid JSON");
    }
    let raw = include_str!("fixtures/concord_api_schema.json");
    serde_json::from_str(raw).expect("upstream schema/api.json fixture must be valid JSON")
}

#[test]
fn protocol_version_and_limits_match_upstream_schema() {
    let schema = load_schema();
    assert_eq!(
        schema["version"].as_u64(),
        Some(u64::from(PROTOCOL_VERSION))
    );

    let limits = &schema["limits"];
    assert_eq!(limits["maxMessage"].as_u64(), Some(MAX_MESSAGE));
    assert_eq!(limits["maxReply"].as_u64(), Some(MAX_REPLY));
    assert_eq!(
        limits["maxBatchBytes"].as_u64(),
        Some(u64::from(MAX_BATCH_BYTES))
    );
    assert_eq!(
        limits["defaultCredit"].as_u64(),
        Some(u64::from(DEFAULT_CREDIT))
    );
    assert_eq!(
        limits["defaultBatchMs"].as_u64(),
        Some(u64::from(DEFAULT_BATCH_MS))
    );
}

#[test]
fn all_supported_methods_match_upstream_registry() {
    let schema = load_schema();
    let methods = schema["methods"]
        .as_array()
        .expect("schema.methods must be an array");

    let by_name: HashMap<&str, &Value> = methods
        .iter()
        .filter_map(|entry| Some((entry["name"].as_str()?, entry)))
        .collect();

    assert!(
        SUPPORTED_METHODS.len() >= 40,
        "expected comprehensive Route 2 method coverage"
    );

    for desc in SUPPORTED_METHODS {
        let entry = by_name
            .get(desc.name)
            .unwrap_or_else(|| panic!("method `{}` missing from upstream schema", desc.name));
        assert_eq!(
            entry["kind"].as_str(),
            Some(desc.kind),
            "kind mismatch for `{}`",
            desc.name
        );
        let upstream_policy = entry
            .get("stream")
            .and_then(|stream| stream.get("policy"))
            .and_then(Value::as_str);
        assert_eq!(
            upstream_policy, desc.policy,
            "stream policy mismatch for `{}`",
            desc.name
        );
    }
}

#[test]
fn all_ten_rpc_error_kinds_and_codes_match_upstream_schema() {
    let schema = load_schema();
    let upstream_errors = schema["errors"]
        .as_array()
        .expect("schema.errors must be an array");

    let samples: [RpcErrorData; 10] = [
        RpcErrorData::InvalidParams {
            path: Some("mode".to_string()),
        },
        RpcErrorData::Unsupported {
            method: Some("foo.bar".to_string()),
            capability: None,
        },
        RpcErrorData::NotFound {
            entity: "proxy".to_string(),
            name: "HK-01".to_string(),
        },
        RpcErrorData::Rejected {
            issues: Vec::new(),
            fell_back: Some(true),
            reason: Some("profile_invalid".to_string()),
        },
        RpcErrorData::Conflict {
            state: Some("hello_required".to_string()),
        },
        RpcErrorData::Cancelled,
        RpcErrorData::Timeout { after: Some(5000) },
        RpcErrorData::Unavailable {
            target: Some("session".to_string()),
        },
        RpcErrorData::PayloadTooLarge { limit: MAX_MESSAGE },
        RpcErrorData::Internal,
    ];

    assert_eq!(upstream_errors.len(), samples.len());

    let upstream_map: HashMap<&str, i32> = upstream_errors
        .iter()
        .map(|item| {
            (
                item["kind"].as_str().expect("error kind"),
                item["code"].as_i64().expect("error code") as i32,
            )
        })
        .collect();

    for sample in &samples {
        let kind = sample.kind();
        let expected_code = upstream_map
            .get(kind)
            .unwrap_or_else(|| panic!("error kind `{kind}` not found in schema.errors"));
        assert_eq!(
            sample.default_code(),
            *expected_code,
            "error code mismatch for kind `{kind}`"
        );

        let encoded = serde_json::to_value(sample).expect("serialize RpcErrorData");
        assert_eq!(encoded["kind"].as_str(), Some(kind));
        let decoded: RpcErrorData =
            serde_json::from_value(encoded).expect("deserialize RpcErrorData");
        assert_eq!(&decoded, sample);
    }
}

#[test]
fn core_dto_fields_align_with_schema_defs_and_support_dual_versions() {
    let schema = load_schema();
    let defs = schema["$defs"].as_object().expect("$defs object");

    // 校验 HelloParams 必填字段
    let hello_params = HelloParams {
        protocol: ProtocolRange { min: 1, max: 1 },
        client: ClientInfo {
            name: "cordd".to_string(),
            version: "0.1.0".to_string(),
        },
        capabilities: vec![],
    };
    let hello_json = serde_json::to_value(&hello_params).expect("serialize HelloParams");
    for req in defs["HelloParams"]["required"].as_array().unwrap() {
        let key = req.as_str().unwrap();
        assert!(
            hello_json.get(key).is_some(),
            "HelloParams missing required key `{key}`"
        );
    }

    // 校验 v0.1.1+3 风格 HelloResult（缺少 checksProfileSha256 字段）可正常反序列化
    let legacy_hello_reply = serde_json::json!({
        "protocol": 1,
        "server": { "implementation": "concord", "version": "0.1.1", "build": "0.1.1" },
        "platform": { "os": "linux", "privileged": false, "capabilities": [] },
        "limits": { "maxMessage": 67108864, "maxBatchBytes": 51200 },
        "methods": ["core.hello", "core.init"],
        "features": { "mitm": true, "ech": true, "systemStack": false },
        "engine": { "state": "created", "faults": [] }
    });
    let parsed_hello: HelloResult =
        serde_json::from_value(legacy_hello_reply).expect("decode v0.1.1+3 HelloResult");
    assert_eq!(parsed_hello.protocol, 1);
    assert!(!parsed_hello.features.checks_profile_sha256);
    assert_eq!(parsed_hello.engine.state, EngineState::Created);

    // 校验 engine.start 默认空对象，兼容 v0.1.1+3（Empty）与 main（EngineStartParams）
    let start_json = serde_json::to_value(EngineStartParams::default()).unwrap();
    assert_eq!(start_json, serde_json::json!({}));

    // 校验 config.apply 三种源格式与 v0.1.1+3 额外 compose 字段兼容性
    let whole = ConfigApplyParams {
        source: ApplySource::Whole(ApplyWholeSource {
            path: "/var/lib/cordtui/active.yaml".to_string(),
            sha256: Some("0123456789abcdef".to_string()),
            selection: BTreeMap::from([("Proxy".to_string(), "Node-A".to_string())]),
            options: Some(Options {
                mitm_capture: true,
                ..Options::default()
            }),
            ..ApplyWholeSource::default()
        }),
    };
    let whole_json = serde_json::to_value(&whole).unwrap();
    assert_eq!(
        whole_json["source"]["whole"]["path"].as_str(),
        Some("/var/lib/cordtui/active.yaml")
    );
    assert_eq!(
        whole_json["source"]["whole"]["sha256"].as_str(),
        Some("0123456789abcdef")
    );

    let fallback_json = serde_json::to_value(ConfigApplyParams {
        source: ApplySource::Fallback(ApplyFallbackSource {
            reason: "no active profile".to_string(),
            ..ApplyFallbackSource::default()
        }),
    })
    .unwrap();
    assert_eq!(
        fallback_json["source"]["fallback"]["reason"].as_str(),
        Some("no active profile")
    );

    let replay_json = serde_json::to_value(ConfigApplyParams {
        source: ApplySource::Replay(ReplaySource::default()),
    })
    .unwrap();
    assert!(replay_json["source"]["replay"].is_object());

    // v0.1.1+3 返回的 ConfigApplyResult 可能包含 compose 字段，不得报错
    let legacy_apply_res: ConfigApplyResult = serde_json::from_value(serde_json::json!({
        "warnings": [],
        "compose": { "steps": 1 },
        "digest": "abcd"
    }))
    .expect("decode v0.1.1+3 ConfigApplyResult with extra compose field");
    assert_eq!(legacy_apply_res.digest.as_deref(), Some("abcd"));

    // 校验 config.patch camelCase 字段映射
    let patch_json = serde_json::to_value(ConfigPatchParams {
        mode: Some(TunnelMode::Rule),
        allow_lan: Some(false),
        mixed_port: Some(7890),
        tun: Some(TunPatch {
            enable: true,
            device: Some("utun0".to_string()),
            auto_route: Some(true),
        }),
        ..ConfigPatchParams::default()
    })
    .unwrap();
    let patch_props = defs["ConfigPatchParams"]["properties"].as_object().unwrap();
    for key in patch_json.as_object().unwrap().keys() {
        assert!(
            patch_props.contains_key(key),
            "ConfigPatchParams serialized unexpected key `{key}`"
        );
    }

    // 校验 CoreEvent / StateChangeKind / MeshStatus / Mitm kebab-case 字段
    let event: CoreEvent = serde_json::from_value(serde_json::json!({
        "type": "stateChanged",
        "seq": 42,
        "origin": "host",
        "change": { "type": "selected", "group": "Proxy", "proxy": "HK-01" }
    }))
    .expect("decode CoreEvent::StateChanged");
    match event {
        CoreEvent::StateChanged { seq, change, .. } => {
            assert_eq!(seq, 42);
            assert!(matches!(change, StateChangeKind::Selected { .. }));
        }
        other => panic!("unexpected event variant: {other:?}"),
    }

    let mesh: MeshStatus = serde_json::from_value(serde_json::json!({
        "network": "tailscale",
        "state": "needsLogin",
        "login": { "state": "ready", "url": "https://example.com/login" },
        "error": "",
        "name": "node-1",
        "own": null,
        "exitNode": "",
        "peers": [{
            "id": "peer-1",
            "name": "router",
            "dnsName": "router.example.ts.net.",
            "addrs": ["100.64.0.2"],
            "os": "linux",
            "online": true,
            "exitOption": true,
            "lastSeen": 1700000000000i64,
            "keyExpiry": 1800000000000i64,
            "routes": ["10.0.0.0/24"],
            "rx": 128,
            "tx": 256
        }]
    }))
    .expect("decode MeshStatus");
    assert_eq!(mesh.network, MeshNetwork::Tailscale);
    assert_eq!(mesh.state, MeshState::NeedsLogin);
    assert!(matches!(mesh.login, MeshLogin::Ready { .. }));
    assert_eq!(mesh.peers.len(), 1);
    let peer: &MeshPeer = &mesh.peers[0];
    assert_eq!(peer.os, "linux");
    assert_eq!(peer.last_seen, 1_700_000_000_000);
    assert_eq!(peer.key_expiry, 1_800_000_000_000);
    assert_eq!(peer.routes, vec!["10.0.0.0/24"]);

    // 校验 mesh.login / mesh.logout / mesh.ping 契约字段
    let ping_params_props = defs["MeshPingParams"]["properties"].as_object().unwrap();
    let ping_params_json = serde_json::to_value(MeshPingParams {
        network: MeshNetwork::Tailscale,
        addr: "100.64.0.2".to_string(),
        timeout_ms: 5000,
    })
    .expect("serialize MeshPingParams");
    for req in defs["MeshPingParams"]["required"].as_array().unwrap() {
        let key = req.as_str().unwrap();
        assert!(
            ping_params_json.get(key).is_some(),
            "MeshPingParams missing required key `{key}`"
        );
    }
    for key in ping_params_json.as_object().unwrap().keys() {
        assert!(
            ping_params_props.contains_key(key),
            "MeshPingParams serialized unexpected key `{key}`"
        );
    }

    let ping_res_props = defs["MeshPingResult"]["properties"].as_object().unwrap();
    let ping_res: MeshPingResult = serde_json::from_value(serde_json::json!({
        "latencyUs": 1520,
        "path": "relay",
        "via": "fra"
    }))
    .expect("decode MeshPingResult");
    assert_eq!(ping_res.latency_us, 1520);
    assert_eq!(ping_res.path, MeshPath::Relay);
    assert_eq!(ping_res.via, "fra");
    let ping_res_json = serde_json::to_value(&ping_res).expect("serialize MeshPingResult");
    for key in ping_res_json.as_object().unwrap().keys() {
        assert!(
            ping_res_props.contains_key(key),
            "MeshPingResult serialized unexpected key `{key}`"
        );
    }
    let peer_ping: MeshPingResult = serde_json::from_value(serde_json::json!({
        "latencyUs": 8400,
        "path": "peer",
        "via": "198.51.100.1:41641:vni:12"
    }))
    .expect("decode peer relay MeshPingResult");
    assert_eq!(peer_ping.path, MeshPath::Peer);
    let direct_ping: MeshPingResult = serde_json::from_value(serde_json::json!({
        "latencyUs": 920,
        "path": "direct",
        "via": "203.0.113.5:41641"
    }))
    .expect("decode direct MeshPingResult");
    assert_eq!(direct_ping.path, MeshPath::Direct);

    // 校验 MITM kebab-case 字段严格匹配上游 schema
    let cert_props = defs["MitmCertificateInfo"]["properties"]
        .as_object()
        .unwrap();
    let cert_json = serde_json::to_value(MitmCertificateInfo {
        pem: "-----BEGIN CERTIFICATE-----".to_string(),
        fingerprint: "sha256:test".to_string(),
        subject: "CN=test".to_string(),
        not_before: "2026-01-01T00:00:00Z".to_string(),
        not_after: "2027-01-01T00:00:00Z".to_string(),
    })
    .unwrap();
    for key in cert_json.as_object().unwrap().keys() {
        assert!(
            cert_props.contains_key(key),
            "MitmCertificateInfo key `{key}` not in upstream schema"
        );
    }

    let summary_props = defs["MitmExchangeSummary"]["properties"]
        .as_object()
        .unwrap();
    let summary_json = serde_json::to_value(MitmExchangeSummary::default()).unwrap();
    for key in summary_json.as_object().unwrap().keys() {
        assert!(
            summary_props.contains_key(key),
            "MitmExchangeSummary key `{key}` not in upstream schema"
        );
    }

    let query_ans_props = defs["MitmQueryAnswer"]["properties"].as_object().unwrap();
    let query_ans_json = serde_json::to_value(MitmQueryAnswer::default()).unwrap();
    for key in query_ans_json.as_object().unwrap().keys() {
        assert!(
            query_ans_props.contains_key(key),
            "MitmQueryAnswer key `{key}` not in upstream schema"
        );
    }

    let rate_bucket_props = defs["MitmRateBucket"]["properties"].as_object().unwrap();
    let rate_bucket_json = serde_json::to_value(MitmRateBucket::default()).unwrap();
    for key in rate_bucket_json.as_object().unwrap().keys() {
        assert!(
            rate_bucket_props.contains_key(key),
            "MitmRateBucket key `{key}` not in upstream schema"
        );
    }
    let decoded_query: MitmQueryAnswer = serde_json::from_value(serde_json::json!({
        "capturing": true,
        "version": 7,
        "oldest": 1,
        "held": 2,
        "matched": 2,
        "exchanges": [],
        "rate": [{ "t": 1700000000000i64, "requests": 12, "errors": 2 }],
        "median-duration": 35
    }))
    .expect("decode MitmQueryAnswer with MitmRateBucket rate");
    let buckets = decoded_query.rate.expect("rate buckets present");
    assert_eq!(
        buckets,
        vec![MitmRateBucket {
            t: 1_700_000_000_000,
            requests: 12,
            errors: 2,
        }]
    );
    assert_eq!(decoded_query.median_duration, Some(35));

    // 校验增量流 DTO
    let _: ProxyDelta = serde_json::from_value(serde_json::json!({
        "order": ["Proxy"],
        "groups": [],
        "nodes": [],
        "removed": ["OldNode"]
    }))
    .expect("decode ProxyDelta");
    let _: ConnectionDelta = serde_json::from_value(serde_json::json!({
        "opened": [],
        "closed": [1, 2],
        "counters": [{ "id": 3, "upload": 100, "download": 200 }],
        "ended": [{ "id": 1, "reason": "finished", "endedAt": 1700000000000i64, "message": "" }]
    }))
    .expect("decode ConnectionDelta");
    let _: EngineStatus = serde_json::from_value(serde_json::json!({
        "state": "running",
        "faults": [{ "service": "tun", "reason": "permission_denied", "message": "denied" }]
    }))
    .expect("decode EngineStatus");
}

#[test]
fn mitm_extended_dtos_match_upstream_schema() {
    let schema = load_schema();
    let defs = schema["$defs"].as_object().expect("$defs object");

    let validate_params = serde_json::to_value(MitmValidateParams {
        config: serde_json::json!({ "hostname": ["example.com"] }),
    })
    .unwrap();
    for key in validate_params.as_object().unwrap().keys() {
        assert!(
            defs["MitmValidateParams"]["properties"]
                .as_object()
                .unwrap()
                .contains_key(key),
            "MitmValidateParams key `{key}` not in schema"
        );
    }

    let validate_result: MitmValidateResult = serde_json::from_value(serde_json::json!({
        "issues": {
            "hostname": [{ "index": 1, "kind": "invalid", "message": "bad host" }]
        },
        "views": {}
    }))
    .expect("decode MitmValidateResult");
    assert_eq!(
        validate_result.issues["hostname"],
        vec![MitmIssue {
            index: 1,
            kind: MitmIssueKind::Invalid,
            message: "bad host".into(),
        }]
    );

    let mod_status_props = defs["MitmModuleStatus"]["properties"].as_object().unwrap();
    let mod_status_json = serde_json::to_value(MitmModuleStatus::default()).unwrap();
    for key in mod_status_json.as_object().unwrap().keys() {
        assert!(
            mod_status_props.contains_key(key),
            "MitmModuleStatus key `{key}` not in schema"
        );
    }

    let mod_list: MitmModuleStatusList = serde_json::from_value(serde_json::json!({
        "modules": [{
            "name": "sample-mod",
            "enabled": true,
            "inForce": false,
            "problem": { "reason": "unreadable", "detail": "missing file" },
            "off": null,
            "resources": [{
                "url": "https://example.com/mod.js",
                "kind": "script",
                "lines": [3],
                "file": null,
                "state": "failed",
                "error": { "reason": "http", "status": 404, "detail": "not found" }
            }],
            "refusedRules": [{ "line": 7, "detail": "unknown policy" }],
            "hostNetwork": { "nameserver": null, "routeAddress": [] }
        }]
    }))
    .expect("decode MitmModuleStatusList");
    assert_eq!(mod_list.modules.len(), 1);
    assert_eq!(mod_list.modules[0].name, "sample-mod");
    assert!(!mod_list.modules[0].in_force);

    let fetch_json = serde_json::to_value(MitmFetchModuleParams {
        name: Some("sample-mod".into()),
    })
    .unwrap();
    assert_eq!(fetch_json, serde_json::json!({ "name": "sample-mod" }));

    let script_params = serde_json::to_value(MitmScriptParams {
        name: "demo".into(),
    })
    .unwrap();
    assert_eq!(script_params, serde_json::json!({ "name": "demo" }));

    let script_result: MitmScriptResult = serde_json::from_value(serde_json::json!({
        "result": {
            "logs": ["ok"],
            "result": "{\"done\":true}"
        }
    }))
    .expect("decode MitmScriptResult");
    assert_eq!(
        script_result.result,
        MitmScriptOutput {
            logs: vec!["ok".into()],
            result: Some("{\"done\":true}".into()),
            error: None,
        }
    );

    let ex_params = serde_json::to_value(MitmExchangeParams { id: 42 }).unwrap();
    assert_eq!(ex_params, serde_json::json!({ "id": 42 }));
    let ex_props = defs["MitmExchange"]["properties"].as_object().unwrap();
    let ex_json = serde_json::to_value(MitmExchange::default()).unwrap();
    for key in ex_json.as_object().unwrap().keys() {
        assert!(
            ex_props.contains_key(key),
            "MitmExchange key `{key}` not in schema"
        );
    }
    let ex_res: MitmExchangeResult = serde_json::from_value(serde_json::json!({
        "result": {
            "id": 42,
            "start": "2026-01-01T00:00:00Z",
            "duration": 25,
            "method": "GET",
            "url": "https://example.com/api",
            "status": 200,
            "request-size": 120,
            "response-size": 512,
            "host": "example.com",
            "path": "/api",
            "status-class": "2xx",
            "kind": "json",
            "proto": "HTTP/2.0",
            "ttfb": 12,
            "connection-id": 7,
            "request-header": { "Accept": ["application/json"] },
            "response-header": { "Content-Type": ["application/json"] },
            "actions": [{ "kind": "header-rewrite", "phase": "response", "detail": "ok" }],
            "route": { "rule": "DOMAIN", "rule-payload": "example.com", "chains": ["Proxy"] }
        }
    }))
    .expect("decode MitmExchangeResult");
    let ex = ex_res.result.expect("exchange present");
    assert_eq!(ex.connection_id, Some(7));
    assert_eq!(ex.proto, "HTTP/2.0");

    let body_params = serde_json::to_value(MitmBodyParams {
        id: 42,
        response: true,
    })
    .unwrap();
    assert_eq!(
        body_params,
        serde_json::json!({ "id": 42, "response": true })
    );
    let body_res: MitmBodyResult = serde_json::from_value(serde_json::json!({
        "result": {
            "data": "aGVsbG8=",
            "truncated": false,
            "encoding": ""
        }
    }))
    .expect("decode MitmBodyResult");
    assert_eq!(
        body_res.result,
        Some(MitmBody {
            data: "aGVsbG8=".into(),
            truncated: false,
            encoding: String::new(),
        })
    );
}
