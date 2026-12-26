use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cordtui_domain::{BackendError, ConfigReloadSource, ProfileStore, SubscriptionUserInfo};
use cordtui_profile_store::{
    FileProfileStore, ProfileStoreConfig, StorePaths, parse_subscription_userinfo,
};
use serde_yaml_ng::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// 零外部依赖的 RAII 临时目录，测试结束自动清理。
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("cordtui-ps-test-{label}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn store_paths(&self) -> StorePaths {
        let config_dir = self.path.join("config");
        StorePaths {
            state_dir: config_dir.clone(),
            active_config_path: config_dir.join("runtime").join("active.yaml"),
            config_dir,
        }
    }

    fn write_file(&self, rel: &str, content: &str) -> PathBuf {
        let target = self.path.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&target, content).expect("write test file");
        target
    }

    #[cfg(unix)]
    fn write_fake_concord(&self, name: &str, script_body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script_path = self.write_file(name, &format!("#!/bin/sh\n{script_body}\n"));
        let mut perms = fs::metadata(&script_path).expect("metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script_path, perms).expect("chmod +x");
        script_path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone)]
struct MockHttpResponse {
    status_line: &'static str,
    headers: Vec<(String, String)>,
    body: String,
}

struct MockHttpServer {
    addr: String,
    request_headers: Arc<Mutex<Vec<HashMap<String, String>>>>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl MockHttpServer {
    async fn start(responses: Vec<MockHttpResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local mock listener");
        let addr = listener.local_addr().expect("local addr").to_string();
        let (tx, mut rx) = oneshot::channel();
        let responses = Arc::new(responses);
        let cursor = Arc::new(AtomicUsize::new(0));
        let request_headers = Arc::new(Mutex::new(Vec::new()));
        let recorded_headers = Arc::clone(&request_headers);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((mut stream, _)) = accepted else {
                            break;
                        };
                        let responses = Arc::clone(&responses);
                        let cursor = Arc::clone(&cursor);
                        let recorded_headers = Arc::clone(&recorded_headers);
                        tokio::spawn(async move {
                            let mut buf = [0u8; 4096];
                            let n = stream.read(&mut buf).await.unwrap_or(0);
                            let req_text = String::from_utf8_lossy(&buf[..n]);
                            let mut headers = HashMap::new();
                            for line in req_text.split("\r\n").skip(1) {
                                if line.is_empty() {
                                    break;
                                }
                                if let Some((k, v)) = line.split_once(':') {
                                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                                }
                            }
                            recorded_headers.lock().expect("lock headers").push(headers);
                            let idx = cursor.fetch_add(1, Ordering::Relaxed);
                            let resp = responses
                                .get(idx)
                                .or_else(|| responses.last())
                                .cloned()
                                .expect("at least one mock response");
                            let mut raw = format!(
                                "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                                resp.status_line,
                                resp.body.len()
                            );
                            for (k, v) in &resp.headers {
                                raw.push_str(&format!("{k}: {v}\r\n"));
                            }
                            raw.push_str("\r\n");
                            raw.push_str(&resp.body);
                            let _ = stream.write_all(raw.as_bytes()).await;
                            let _ = stream.shutdown().await;
                        });
                    }
                }
            }
        });

        Self {
            addr,
            request_headers,
            shutdown: Some(tx),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn recorded_headers(&self) -> Vec<HashMap<String, String>> {
        self.request_headers.lock().expect("lock headers").clone()
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

fn sample_yaml() -> &'static str {
    "mixed-port: 7890\nmode: rule\nexternal-controller: 0.0.0.0:9999\nsecret: remote-secret\ndns:\n  enable: true\n  ipv6: true\n  nameserver:\n    - 1.1.1.1\n    - 9.9.9.9\nproxies:\n  - name: demo-node\n    type: direct\n"
}

fn make_store(dir: &TestDir, concord_bin: PathBuf) -> FileProfileStore {
    FileProfileStore::new(ProfileStoreConfig::new(dir.store_paths(), concord_bin))
}

fn has_tmp_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.ends_with(".tmp"))
    })
}

#[test]
fn store_paths_user_and_system_layouts() {
    let xdg_paths = StorePaths::user_from_env(
        Some(PathBuf::from("/mock/xdg")),
        Some(PathBuf::from("/mock/user")),
    );
    assert_eq!(xdg_paths.config_dir, PathBuf::from("/mock/xdg/cordtui"));
    assert_eq!(xdg_paths.state_dir, PathBuf::from("/mock/xdg/cordtui"));
    assert_eq!(
        xdg_paths.active_config_path,
        PathBuf::from("/mock/xdg/cordtui/runtime/active.yaml")
    );
    assert_eq!(
        xdg_paths.sources_dir(),
        PathBuf::from("/mock/xdg/cordtui/sources")
    );
    assert_eq!(
        xdg_paths.profiles_index_path(),
        PathBuf::from("/mock/xdg/cordtui/profiles.json")
    );
    assert_eq!(
        xdg_paths.overrides_path(),
        PathBuf::from("/mock/xdg/cordtui/overrides.yaml")
    );

    let home_fallback = StorePaths::user_from_env(None, Some(PathBuf::from("/mock/user")));
    assert_eq!(
        home_fallback.config_dir,
        PathBuf::from("/mock/user/.config/cordtui")
    );
    assert_eq!(
        home_fallback.active_config_path,
        PathBuf::from("/mock/user/.config/cordtui/runtime/active.yaml")
    );

    let system = StorePaths::system_default();
    assert_eq!(system.config_dir, PathBuf::from("/etc/cordtui"));
    assert_eq!(system.state_dir, PathBuf::from("/var/lib/cordtui"));
    assert_eq!(
        system.active_config_path,
        PathBuf::from("/etc/cordtui/active.yaml")
    );
    assert_eq!(
        system.sources_dir(),
        PathBuf::from("/var/lib/cordtui/sources")
    );
    assert_eq!(
        system.profiles_index_path(),
        PathBuf::from("/etc/cordtui/profiles.json")
    );
    assert_eq!(
        system.overrides_path(),
        PathBuf::from("/etc/cordtui/overrides.yaml")
    );
}

#[test]
fn parse_subscription_userinfo_handles_case_whitespace_and_edge_cases() {
    let parsed = parse_subscription_userinfo(
        "Upload=1024; DOWNLOAD = 2048 ; total=10737418240; Expire=1735689600;",
    );
    assert_eq!(
        parsed,
        Some(SubscriptionUserInfo {
            upload_bytes: 1024,
            download_bytes: 2048,
            total_bytes: 10_737_418_240,
            expire_unix: Some(1_735_689_600),
        })
    );

    let no_expire = parse_subscription_userinfo("upload=10; download=20; total=100; expire=0");
    assert_eq!(
        no_expire,
        Some(SubscriptionUserInfo {
            upload_bytes: 10,
            download_bytes: 20,
            total_bytes: 100,
            expire_unix: None,
        })
    );

    let decimal_zero = parse_subscription_userinfo("upload=5.0; total=50; ignored=foo");
    assert_eq!(
        decimal_zero,
        Some(SubscriptionUserInfo {
            upload_bytes: 5,
            download_bytes: 0,
            total_bytes: 50,
            expire_unix: None,
        })
    );

    assert_eq!(parse_subscription_userinfo(""), None);
    assert_eq!(parse_subscription_userinfo("unknown=123; nope"), None);
}

#[tokio::test]
async fn local_import_list_delete_and_reject_local_update() {
    let dir = TestDir::new("local-crud");
    let store = make_store(&dir, PathBuf::from("concord"));

    assert!(store.list_profiles().await.expect("empty list").is_empty());

    let local_src = dir.write_file("input/my-profile.yaml", sample_yaml());
    let entry = store
        .import_local_file("Office Profile", &local_src)
        .await
        .expect("import local YAML");

    assert_eq!(entry.name, "Office Profile");
    assert_eq!(entry.source_url, None);
    assert!(
        entry
            .updated_at_rfc3339
            .as_deref()
            .is_some_and(|ts| ts.ends_with('Z'))
    );
    assert!(!entry.active);
    assert_eq!(entry.subscription_info, None);

    let stored_source = dir
        .store_paths()
        .sources_dir()
        .join(format!("{}.yaml", entry.id));
    assert!(stored_source.is_file());
    assert_eq!(store.list_profiles().await.expect("list").len(), 1);

    // 本地配置不允许远端更新。
    let err = store
        .update_profile(&entry.id)
        .await
        .expect_err("local update should fail");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "local_profile_not_updatable"
    ));

    // 路径穿越 ID 必须被拒绝。
    let traversal = store
        .delete_profile("../escape")
        .await
        .expect_err("path traversal rejected");
    assert!(matches!(
        traversal,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "invalid_input"
    ));

    // 删除后元数据与源文件同步清除。
    store.delete_profile(&entry.id).await.expect("delete");
    assert!(!stored_source.exists());
    assert!(
        store
            .list_profiles()
            .await
            .expect("list after delete")
            .is_empty()
    );

    // 再次删除不存在的 ID 返回 404 Rejected。
    let missing = store
        .delete_profile(&entry.id)
        .await
        .expect_err("delete missing");
    assert!(matches!(
        missing,
        BackendError::Rejected {
            status: Some(404),
            ..
        }
    ));
}

#[tokio::test]
async fn local_import_rejects_invalid_or_non_mapping_yaml() {
    let dir = TestDir::new("local-invalid");
    let store = make_store(&dir, PathBuf::from("concord"));

    let bad_yaml = dir.write_file("bad.yaml", "mixed-port: [unclosed");
    let err = store
        .import_local_file("Broken", &bad_yaml)
        .await
        .expect_err("broken yaml");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "invalid_yaml"
    ));

    let html_file = dir.write_file("page.yaml", "<!DOCTYPE html><html><body>502</body></html>");
    let err = store
        .import_local_file("Html", &html_file)
        .await
        .expect_err("html rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "invalid_subscription_content"
    ));

    let scalar_file = dir.write_file("scalar.yaml", "just plain error text");
    let err = store
        .import_local_file("Scalar", &scalar_file)
        .await
        .expect_err("scalar rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "invalid_subscription_content"
    ));
}

#[tokio::test]
async fn import_url_and_update_profile_with_mock_http_server() {
    let dir = TestDir::new("http-sub");
    let store = make_store(&dir, PathBuf::from("concord"));

    let server = MockHttpServer::start(vec![
        MockHttpResponse {
            status_line: "200 OK",
            headers: vec![
                ("Content-Type".into(), "application/yaml".into()),
                (
                    "Subscription-Userinfo".into(),
                    "upload=100; download=200; total=1000; expire=1800000000".into(),
                ),
            ],
            body: sample_yaml().into(),
        },
        MockHttpResponse {
            status_line: "200 OK",
            headers: vec![
                ("Content-Type".into(), "text/plain; charset=utf-8".into()),
                (
                    "SUBSCRIPTION-USERINFO".into(),
                    "upload=500; download=600; total=2000; expire=1900000000".into(),
                ),
            ],
            body: "mixed-port: 8899\nmode: global\n".into(),
        },
    ])
    .await;

    let sub_url = server.url("/sub.yaml");
    let imported = store
        .import_url("Mock Airport", &sub_url)
        .await
        .expect("import from mock HTTP");

    assert_eq!(imported.name, "Mock Airport");
    assert_eq!(imported.source_url.as_deref(), Some(sub_url.as_str()));
    assert_eq!(
        imported.subscription_info,
        Some(SubscriptionUserInfo {
            upload_bytes: 100,
            download_bytes: 200,
            total_bytes: 1000,
            expire_unix: Some(1_800_000_000),
        })
    );

    let updated = store
        .update_profile(&imported.id)
        .await
        .expect("update remote profile");
    assert_eq!(updated.id, imported.id);
    assert_eq!(
        updated.subscription_info,
        Some(SubscriptionUserInfo {
            upload_bytes: 500,
            download_bytes: 600,
            total_bytes: 2000,
            expire_unix: Some(1_900_000_000),
        })
    );

    let stored = fs::read_to_string(
        dir.store_paths()
            .sources_dir()
            .join(format!("{}.yaml", imported.id)),
    )
    .expect("read updated source");
    assert!(stored.contains("mixed-port: 8899"));

    // 验证订阅请求默认携带兼容主流 Clash Meta 面板的 User-Agent。
    let headers = server.recorded_headers();
    assert_eq!(headers.len(), 2);
    for req_headers in &headers {
        assert_eq!(
            req_headers.get("user-agent").map(String::as_str),
            Some(concat!(
                "clash.meta/1.18.0 cordtui/",
                env!("CARGO_PKG_VERSION")
            ))
        );
    }
}

#[tokio::test]
async fn import_url_accepts_valid_yaml_with_text_html_content_type() {
    let dir = TestDir::new("http-text-html-yaml");
    let store = make_store(&dir, PathBuf::from("concord"));

    let server = MockHttpServer::start(vec![MockHttpResponse {
        status_line: "200 OK",
        headers: vec![
            ("Content-Type".into(), "text/html; charset=UTF-8".into()),
            (
                "Subscription-Userinfo".into(),
                "upload=12; download=34; total=5678; expire=1900000000".into(),
            ),
        ],
        body: format!("\u{feff}{}", sample_yaml()),
    }])
    .await;

    let entry = store
        .import_url("Compat PHP Panel", &server.url("/api/v1/client/subscribe"))
        .await
        .expect("valid YAML with text/html Content-Type must import cleanly");

    assert_eq!(entry.name, "Compat PHP Panel");
    assert_eq!(
        entry.subscription_info,
        Some(SubscriptionUserInfo {
            upload_bytes: 12,
            download_bytes: 34,
            total_bytes: 5678,
            expire_unix: Some(1_900_000_000),
        })
    );

    let headers = server.recorded_headers();
    assert_eq!(
        headers[0].get("user-agent").map(String::as_str),
        Some(concat!(
            "clash.meta/1.18.0 cordtui/",
            env!("CARGO_PKG_VERSION")
        ))
    );
}

#[tokio::test]
async fn import_url_rejects_html_error_page_and_http_errors() {
    let dir = TestDir::new("http-errors");
    let store = make_store(&dir, PathBuf::from("concord"));

    let html_server = MockHttpServer::start(vec![
        MockHttpResponse {
            status_line: "200 OK",
            headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
            body: "<!DOCTYPE html><html><body>Subscription expired</body></html>".into(),
        },
        MockHttpResponse {
            status_line: "200 OK",
            headers: vec![("Content-Type".into(), "text/html; charset=UTF-8".into())],
            body: "\u{feff}\n  <script>location.href='https://example.com/login'</script>".into(),
        },
    ])
    .await;

    for idx in 0..2 {
        let err = store
            .import_url("HTML Error", &html_server.url(&format!("/sub/{idx}")))
            .await
            .expect_err("HTML 200 must be rejected");
        assert!(matches!(
            err,
            BackendError::Rejected {
                code: Some(ref code),
                ..
            } if code == "invalid_subscription_content"
        ));
    }

    let unauthorized_server = MockHttpServer::start(vec![MockHttpResponse {
        status_line: "401 Unauthorized",
        headers: vec![("Content-Type".into(), "text/plain".into())],
        body: "invalid token".into(),
    }])
    .await;

    let err = store
        .import_url("Unauth", &unauthorized_server.url("/sub"))
        .await
        .expect_err("401 must map to Unauthorized");
    assert!(matches!(err, BackendError::Unauthorized { .. }));

    // 非法 URL scheme 拒绝。
    let err = store
        .import_url("Bad Scheme", "file:///etc/hosts")
        .await
        .expect_err("file:// scheme rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "invalid_input"
    ));

    assert!(store.list_profiles().await.expect("list").is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn overrides_deep_merge_controller_protection_and_atomic_activation() {
    let dir = TestDir::new("merge-activate");
    let fake_concord = dir.write_fake_concord(
        "bin/fake-concord",
        r#"
if [ "$1" != "-t" ] || [ "$2" != "-c" ] || [ ! -f "$3" ]; then
  echo '{"error":"bad arguments"}'
  exit 1
fi
echo '{"warnings":[{"level":"warning","code":"W001","path":"dns.ipv6","message":"ipv6 disabled"}]}'
exit 0
"#,
    );

    let store = make_store(&dir, fake_concord);
    let src_file = dir.write_file("input/base.yaml", sample_yaml());
    let first = store
        .import_local_file("Primary", &src_file)
        .await
        .expect("import first");
    let second = store
        .import_local_file("Secondary", &src_file)
        .await
        .expect("import second");

    // 覆写尝试合并 dns 字段、替换 nameserver 数组，并故意企图清空/劫持 external-controller 与 secret。
    let overrides = r#"
log-level: debug
external-controller: ""
secret: "hijacked-by-override"
dns:
  ipv6: false
  nameserver:
    - 8.8.8.8
"#;
    fs::create_dir_all(&dir.store_paths().config_dir).expect("mkdir config");
    fs::write(dir.store_paths().overrides_path(), overrides).expect("write overrides");

    // 1. validate_profile 返回结构化 warnings 并清理临时文件。
    let report = store
        .validate_profile(&first.id)
        .await
        .expect("validate_profile");
    assert_eq!(report.warning_count(), 1);
    assert_eq!(report.warnings[0].code, "W001");
    assert!(!has_tmp_files(&dir.store_paths().sources_dir()));

    // 2. build_active_config 校验后原子落盘并标记 active。
    let (source, active_report) = store
        .build_active_config(&first.id)
        .await
        .expect("activate first");
    assert_eq!(
        source,
        ConfigReloadSource::Path(dir.store_paths().active_config_path)
    );
    assert_eq!(active_report.warning_count(), 1);
    assert!(!has_tmp_files(
        dir.store_paths()
            .active_config_path
            .parent()
            .expect("active parent")
    ));

    // 验证深度合并与外部控制器键剥离结果。
    let rendered =
        fs::read_to_string(&dir.store_paths().active_config_path).expect("read active.yaml");
    let doc: Value = serde_yaml_ng::from_str(&rendered).expect("parse rendered active.yaml");
    assert!(doc.get("external-controller").is_none());
    assert!(doc.get("secret").is_none());
    assert_eq!(doc.get("log-level").and_then(Value::as_str), Some("debug"));
    let dns = doc.get("dns").expect("dns section");
    assert_eq!(dns.get("enable").and_then(Value::as_bool), Some(true));
    assert_eq!(dns.get("ipv6").and_then(Value::as_bool), Some(false));
    let nameservers: Vec<&str> = dns
        .get("nameserver")
        .and_then(Value::as_sequence)
        .expect("nameserver seq")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(nameservers, vec!["8.8.8.8"]);

    // 切换到 second 后，仅 second 为 active。
    let _ = store
        .build_active_config(&second.id)
        .await
        .expect("activate second");
    let list = store.list_profiles().await.expect("list");
    assert_eq!(list.iter().filter(|p| p.active).count(), 1);
    assert!(list.iter().any(|p| p.id == second.id && p.active));
    assert!(list.iter().any(|p| p.id == first.id && !p.active));
}

#[cfg(unix)]
#[tokio::test]
async fn failed_concord_validation_preserves_previous_active_config_and_cleans_temp() {
    let dir = TestDir::new("validate-fail");
    let failing_concord = dir.write_fake_concord(
        "bin/fail-concord",
        r#"
echo '{"error":"invalid proxy group reference"}'
exit 1
"#,
    );

    let store = make_store(&dir, failing_concord);
    let src_file = dir.write_file("input/base.yaml", sample_yaml());
    let entry = store
        .import_local_file("Broken Profile", &src_file)
        .await
        .expect("import");

    // 预置旧的 active.yaml，确保校验失败不会覆盖。
    let active_path = dir.store_paths().active_config_path;
    fs::create_dir_all(active_path.parent().expect("parent")).expect("mkdir runtime");
    fs::write(&active_path, "mode: direct\n# previous good config\n").expect("write old active");

    let err = store
        .build_active_config(&entry.id)
        .await
        .expect_err("activation must fail");
    match err {
        BackendError::Rejected {
            code: Some(code),
            message,
            ..
        } => {
            assert_eq!(code, "validation_failed");
            assert!(message.contains("invalid proxy group reference"));
        }
        other => panic!("unexpected error variant: {other:?}"),
    }

    // 旧 active.yaml 原封不动，active 标记未被置为 true，无遗留 .tmp 文件。
    let kept = fs::read_to_string(&active_path).expect("read kept active");
    assert!(kept.contains("previous good config"));
    assert!(!has_tmp_files(active_path.parent().expect("parent")));
    let list = store.list_profiles().await.expect("list");
    assert!(!list[0].active);
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_targets_and_directories_are_rejected() {
    use std::os::unix::fs::symlink;

    let dir = TestDir::new("symlink-guard");
    let fake_concord = dir.write_fake_concord(
        "bin/ok-concord",
        r#"
echo '{"warnings":[]}'
exit 0
"#,
    );
    let store = make_store(&dir, fake_concord);

    let src_file = dir.write_file("input/base.yaml", sample_yaml());
    let entry = store
        .import_local_file("Safe", &src_file)
        .await
        .expect("import");

    // 1. active_config_path 为指向外部文件的符号链接：必须拒绝且不能改写外部目标。
    let outside_victim = dir.write_file("outside/victim.yaml", "DO_NOT_TOUCH\n");
    let active_path = dir.store_paths().active_config_path;
    fs::create_dir_all(active_path.parent().expect("parent")).expect("mkdir runtime");
    symlink(&outside_victim, &active_path).expect("symlink active.yaml");

    let err = store
        .build_active_config(&entry.id)
        .await
        .expect_err("symlink active.yaml must be rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));
    assert_eq!(
        fs::read_to_string(&outside_victim).expect("read victim"),
        "DO_NOT_TOUCH\n"
    );
    fs::remove_file(&active_path).expect("cleanup active symlink");

    // 2. active_config_path 为悬空符号链接也必须拒绝。
    symlink(dir.path().join("outside/nonexistent.yaml"), &active_path).expect("dangling symlink");
    let err = store
        .build_active_config(&entry.id)
        .await
        .expect_err("dangling symlink active.yaml must be rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));
    fs::remove_file(&active_path).expect("cleanup dangling symlink");

    // 3. overrides.yaml 为符号链接时必须拒绝。
    symlink(&outside_victim, dir.store_paths().overrides_path()).expect("symlink overrides");
    let err = store
        .validate_profile(&entry.id)
        .await
        .expect_err("symlink overrides must be rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));
    fs::remove_file(dir.store_paths().overrides_path()).expect("cleanup overrides symlink");

    // 4. runtime 目录本身为符号链接时必须拒绝。
    let runtime_dir = active_path.parent().expect("runtime dir");
    fs::remove_dir_all(runtime_dir).expect("remove real runtime dir");
    let outside_dir = dir.path().join("outside-dir");
    fs::create_dir_all(&outside_dir).expect("mkdir outside-dir");
    symlink(&outside_dir, runtime_dir).expect("symlink runtime dir");
    let err = store
        .build_active_config(&entry.id)
        .await
        .expect_err("symlink runtime dir must be rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));
    fs::remove_file(runtime_dir).expect("cleanup runtime symlink");

    // 5. profiles.json 为符号链接时必须拒绝读写。
    let index_path = dir.store_paths().profiles_index_path();
    fs::remove_file(&index_path).expect("remove real profiles.json");
    symlink(&outside_victim, &index_path).expect("symlink profiles.json");
    let err = store
        .list_profiles()
        .await
        .expect_err("symlink profiles.json must be rejected");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));
    fs::remove_file(&index_path).expect("cleanup profiles.json symlink");

    // 6. sources/<id>.yaml 被替换为符号链接时，校验与删除均必须拒绝。
    let entry2 = store
        .import_local_file("SourceLink", &src_file)
        .await
        .expect("import second");
    let src_stored = dir
        .store_paths()
        .sources_dir()
        .join(format!("{}.yaml", entry2.id));
    fs::remove_file(&src_stored).expect("remove stored source");
    symlink(&outside_victim, &src_stored).expect("symlink source yaml");

    let err = store
        .validate_profile(&entry2.id)
        .await
        .expect_err("symlink source yaml must be rejected on validate");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));

    let err = store
        .delete_profile(&entry2.id)
        .await
        .expect_err("symlink source yaml must be rejected on delete");
    assert!(matches!(
        err,
        BackendError::Rejected {
            code: Some(ref code),
            ..
        } if code == "symlink_rejected"
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn validator_handles_missing_binary_and_bom_yaml_with_empty_overrides() {
    let dir = TestDir::new("validator-edge");
    let missing_bin = dir.path().join("bin/does-not-exist-concord");
    let store_missing = make_store(&dir, missing_bin);

    let bom_yaml = format!("\u{feff}{}", sample_yaml());
    let src_file = dir.write_file("input/bom.yaml", &bom_yaml);
    let entry = store_missing
        .import_local_file("BOM Profile", &src_file)
        .await
        .expect("import BOM yaml");

    // 仅含注释的 overrides.yaml 视为无操作而非语法错误。
    fs::write(dir.store_paths().overrides_path(), "# comment only\n")
        .expect("write empty override");

    let err = store_missing
        .validate_profile(&entry.id)
        .await
        .expect_err("missing validator binary must fail");
    assert!(matches!(err, BackendError::Internal { .. }));

    // 验证空标准输出且退出码为 0 的 concord -t 视为无告警成功。
    let silent_concord = dir.write_fake_concord("bin/silent-concord", "exit 0");
    let store_ok = make_store(&dir, silent_concord);
    let report = store_ok
        .validate_profile(&entry.id)
        .await
        .expect("silent exit 0 should succeed");
    assert!(!report.has_warnings());
}

#[test]
fn permission_denied_error_maps_to_rejected_403() {
    let err: BackendError = cordtui_profile_store::ProfileStoreError::PermissionDenied {
        path: PathBuf::from("/etc/cordtui/active.yaml"),
        message: "permission denied".into(),
    }
    .into();
    assert!(matches!(
        err,
        BackendError::Rejected {
            status: Some(403),
            code: Some(ref code),
            ..
        } if code == "permission_denied"
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn validate_profile_creates_private_0600_temp_file_even_in_group_writable_sources() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TestDir::new("validate-perm");
    let checking_concord = dir.write_fake_concord(
        "bin/check-perm-concord",
        r#"
mode=$(stat -c '%a' "$3")
if [ "$mode" != "600" ]; then
  echo "{\"error\":\"expected mode 600, got $mode\"}"
  exit 1
fi
echo '{"warnings":[]}'
exit 0
"#,
    );

    let store = make_store(&dir, checking_concord);
    let src_file = dir.write_file("input/base.yaml", sample_yaml());
    let entry = store
        .import_local_file("PermCheck", &src_file)
        .await
        .expect("import");

    // 即使 sources 目录设为 2770，仅供当前 UID 校验的临时文件也必须严格保持 0600。
    let sources_dir = dir.store_paths().sources_dir();
    fs::set_permissions(&sources_dir, fs::Permissions::from_mode(0o2770)).expect("chmod 2770");

    let report = store
        .validate_profile(&entry.id)
        .await
        .expect("validate_profile must pass with 0600 temp file");
    assert!(!report.has_warnings());
    assert!(!has_tmp_files(&sources_dir));
}

#[tokio::test]
async fn strip_external_controller_removes_remote_and_override_controller_keys() {
    let dir = TestDir::new("strip-controller");
    let fake_concord =
        dir.write_fake_concord("bin/fake-concord", "echo '{\"warnings\":[]}'\nexit 0\n");

    let store = FileProfileStore::new(ProfileStoreConfig::new(dir.store_paths(), fake_concord));

    // 原始订阅与 overrides.yaml 均含 external-controller / secret，宿主模式下应全部剥离。
    let src_yaml = concat!(
        "mixed-port: 7890\n",
        "mode: rule\n",
        "external-controller: 0.0.0.0:9090\n",
        "external-controller-tls: 0.0.0.0:9443\n",
        "secret: remote-secret\n",
        "proxies:\n",
        "  - name: demo-node\n",
        "    type: direct\n"
    );
    let src_file = dir.write_file("input/hosted.yaml", src_yaml);
    dir.write_file(
        "config/overrides.yaml",
        "external-controller: 127.0.0.1:9999\nsecret: override-secret\nallow-lan: true\n",
    );

    let entry = store
        .import_local_file("Hosted", &src_file)
        .await
        .expect("import");

    let (active_path, sha256, report) = store
        .build_active_config_with_sha256(&entry.id)
        .await
        .expect("build active config with sha256");
    assert!(!report.has_warnings());
    assert_eq!(active_path, dir.store_paths().active_config_path);
    assert_eq!(sha256.len(), 64);
    assert!(
        sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );

    let rendered = fs::read_to_string(&active_path).expect("read active.yaml");
    assert_eq!(
        sha256,
        cordtui_profile_store::compute_sha256_hex(rendered.as_bytes())
    );

    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&rendered).expect("parse yaml");
    let map = parsed.as_mapping().expect("root mapping");
    assert!(
        !map.contains_key(serde_yaml_ng::Value::String("external-controller".into())),
        "external-controller must be stripped in daemon hosted mode"
    );
    assert!(
        !map.contains_key(serde_yaml_ng::Value::String(
            "external-controller-tls".into()
        )),
        "external-controller-tls must be stripped in daemon hosted mode"
    );
    assert!(
        !map.contains_key(serde_yaml_ng::Value::String("secret".into())),
        "secret must be stripped in daemon hosted mode"
    );
    assert_eq!(
        map.get(serde_yaml_ng::Value::String("allow-lan".into()))
            .and_then(serde_yaml_ng::Value::as_bool),
        Some(true)
    );

    // active_config_with_sha256 应返回一致路径与摘要。
    let (loaded_path, loaded_sha) = store
        .active_config_with_sha256()
        .await
        .expect("active_config_with_sha256");
    assert_eq!(loaded_path, active_path);
    assert_eq!(loaded_sha, sha256);
}

#[tokio::test]
async fn compute_file_sha256_matches_known_vector_and_rejects_symlink() {
    let dir = TestDir::new("sha256-vector");
    let file = dir.write_file("input/hello.txt", "hello");
    // echo -n "hello" | sha256sum
    let expected = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    assert_eq!(
        cordtui_profile_store::compute_sha256_hex(b"hello"),
        expected
    );
    assert_eq!(
        cordtui_profile_store::compute_file_sha256(&file).expect("sync sha256"),
        expected
    );
    assert_eq!(
        cordtui_profile_store::compute_file_sha256_async(&file)
            .await
            .expect("async sha256"),
        expected
    );

    #[cfg(unix)]
    {
        let link = dir.path.join("input/hello-link.txt");
        std::os::unix::fs::symlink(&file, &link).expect("create symlink");
        let err = cordtui_profile_store::compute_file_sha256(&link)
            .expect_err("symlink must be rejected");
        assert!(matches!(
            err,
            cordtui_profile_store::ProfileStoreError::SymlinkRejected { .. }
        ));
    }
}

#[tokio::test]
async fn profile_edit_reorder_preview_and_private_export() {
    use cordtui_domain::{AgeKeyPatch, ProfilePatch, ProfileStore};

    let dir = TestDir::new("fc6-ops");
    let store = FileProfileStore::new(ProfileStoreConfig::new(
        dir.store_paths(),
        PathBuf::from("/bin/true"),
    ));
    let src_a = dir.path.join("input/a.yaml");
    let src_b = dir.path.join("input/b.yaml");
    fs::create_dir_all(dir.path.join("input")).expect("mkdir");
    fs::write(
        &src_a,
        "mixed-port: 7890\nexternal-controller: 0.0.0.0:9090\nsecret: leaked\nproxies: []\n",
    )
    .expect("write a");
    fs::write(&src_b, "mixed-port: 7891\nproxies: []\n").expect("write b");

    let a = store
        .import_local_file("Alpha", &src_a)
        .await
        .expect("imp a");
    let b = store
        .import_local_file("Beta", &src_b)
        .await
        .expect("imp b");

    // 1. 编辑元数据（含脱敏 Age 私钥，确认 Debug/ProfileEntry 不回传明文）
    let fake_key = "AGE-SECRET-KEY-1EXAMPLEONLYNOTREALKEY000000000000000000000000000";
    let patch = ProfilePatch {
        name: Some("Alpha Renamed".into()),
        source_url: Some("https://example.com/updated.yaml".into()),
        auto_update: Some(Some(true)),
        auto_update_interval_minutes: Some(Some(45)),
        age_key: AgeKeyPatch::Set(fake_key.into()),
    };
    assert!(!format!("{patch:?}").contains(fake_key));

    let edited = store
        .update_profile_meta(&a.id, patch)
        .await
        .expect("edit meta");
    assert_eq!(edited.name, "Alpha Renamed");
    assert_eq!(
        edited.source_url.as_deref(),
        Some("https://example.com/updated.yaml")
    );
    assert_eq!(edited.auto_update, Some(true));
    assert_eq!(edited.auto_update_interval_minutes, Some(45));
    assert!(edited.has_age_key);
    assert!(!format!("{edited:?}").contains(fake_key));

    // 清除 Age 私钥
    let cleared = store
        .update_profile_meta(
            &a.id,
            ProfilePatch {
                age_key: AgeKeyPatch::Clear,
                ..ProfilePatch::default()
            },
        )
        .await
        .expect("clear key");
    assert!(!cleared.has_age_key);

    // 拒绝非法间隔与非法 URL
    assert!(
        store
            .update_profile_meta(
                &a.id,
                ProfilePatch {
                    auto_update_interval_minutes: Some(Some(0)),
                    ..ProfilePatch::default()
                }
            )
            .await
            .is_err()
    );
    assert!(
        store
            .update_profile_meta(
                &a.id,
                ProfilePatch {
                    source_url: Some("ftp://example.com/bad.yaml".into()),
                    ..ProfilePatch::default()
                }
            )
            .await
            .is_err()
    );

    // 2. 重排顺序并验证持久化
    let reordered = store
        .reorder_profiles(&[b.id.clone(), a.id.clone()])
        .await
        .expect("reorder");
    assert_eq!(reordered[0].id, b.id);
    assert_eq!(reordered[1].id, a.id);
    let listed = store.list_profiles().await.expect("list");
    assert_eq!(listed[0].id, b.id);
    // 拒绝重复/缺项重排
    assert!(
        store
            .reorder_profiles(std::slice::from_ref(&a.id))
            .await
            .is_err()
    );
    assert!(
        store
            .reorder_profiles(&[a.id.clone(), a.id.clone()])
            .await
            .is_err()
    );

    // 3. 预览合并 YAML（已剥离外部控制器）
    fs::write(dir.path.join("config/overrides.yaml"), "allow-lan: true\n").expect("overrides");
    let preview = store.preview_profile(&a.id).await.expect("preview");
    assert!(preview.merged_yaml.contains("allow-lan: true"));
    assert!(!preview.merged_yaml.contains("external-controller"));
    assert!(!preview.merged_yaml.contains("secret"));
    assert!(!preview.truncated);

    // 4. 导出单条 YAML（权限 0600，拒绝 .. 与软链）
    let out_yaml = dir.path.join("exports/alpha.yaml");
    let exported = store
        .export_profile_yaml(&a.id, &out_yaml)
        .await
        .expect("export yaml");
    assert!(exported.byte_len > 0);
    let body = fs::read_to_string(&out_yaml).expect("read exported");
    assert!(!body.contains("external-controller"));
    assert!(body.contains("allow-lan: true"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&out_yaml).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let sym = dir.path.join("exports/sym.yaml");
        std::os::unix::fs::symlink(&out_yaml, &sym).expect("symlink");
        assert!(store.export_profile_yaml(&a.id, &sym).await.is_err());
    }
    assert!(
        store
            .export_profile_yaml(&a.id, &PathBuf::from("dir/../escape.yaml"))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn explicit_selections_follow_profile_identity_type_and_membership() {
    use cordtui_domain::ProxyGroupType::{Selector, UrlTest};
    let dir = TestDir::new("manual-choices");
    let bin = dir.write_fake_concord("validator", "exit 0");
    let store = make_store(&dir, bin.clone());
    let fixture = "proxy-groups:
  - {name: Route, type: select, proxies: [Auto, DIRECT]}
  - {name: Auto, type: url-test, proxies: [DIRECT, REJECT]}
rules: [MATCH,DIRECT]
";
    let input = dir.write_file("profile.yaml", fixture);
    let a = store.import_local_file("First", &input).await.unwrap();
    let b = store.import_local_file("Second", &input).await.unwrap();
    store.build_active_config(&a.id).await.unwrap();
    assert!(store.active_selections().await.unwrap().is_empty());
    store
        .save_selection("Route", Selector, "Auto")
        .await
        .unwrap();
    store
        .save_selection("Auto", UrlTest, "DIRECT")
        .await
        .unwrap();
    let store = make_store(&dir, bin);
    let choices = store.active_selections().await.unwrap();
    assert_eq!(choices["Route"], "Auto");
    assert_eq!(choices["Auto"], "DIRECT");
    store.build_active_config(&b.id).await.unwrap();
    assert!(store.active_selections().await.unwrap().is_empty());
    store.build_active_config(&a.id).await.unwrap();
    assert_eq!(store.active_selections().await.unwrap(), choices);
    store.save_selection("Auto", UrlTest, "").await.unwrap();
    assert_eq!(store.active_selections().await.unwrap().len(), 1);
    let active = &dir.store_paths().active_config_path;
    for changed in [
        fixture.replace("type: select", "type: url-test"),
        fixture.replace("[Auto, DIRECT]", "[DIRECT]"),
        fixture.replace("name: Route", "name: New"),
    ] {
        fs::write(active, changed).unwrap();
        assert!(store.active_selections().await.unwrap().is_empty());
    }
    store.delete_profile(&b.id).await.unwrap();
    assert!(active.exists());
    store.delete_profile(&a.id).await.unwrap();
    assert!(!active.exists());
    assert!(
        store
            .save_selection("Auto", UrlTest, "DIRECT")
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn interrupted_changes_restore_all_files_and_can_be_retried() {
    use cordtui_profile_store::{ConfigFile::*, ConfigTransaction};
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("journal");
    let mut paths = dir.store_paths();
    paths.state_dir = dir.path().join("data");
    let original = [
        (paths.active_config_path.clone(), "mode: rule"),
        (paths.profiles_index_path(), "[]"),
        (paths.sources_dir().join("sample.yaml"), "mode: direct"),
    ];
    for (file, data) in &original {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }
    let files = || vec![Active, Index, Overrides, Source("sample".into())];
    let _uncommitted = ConfigTransaction::begin(paths.clone(), files())
        .await
        .unwrap();
    let journal = paths.state_dir.join("pending-config.json");
    assert_eq!(
        fs::metadata(&journal).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        ConfigTransaction::begin(paths.clone(), files())
            .await
            .is_err()
    );
    fs::write(&original[0].0, "changed").unwrap();
    fs::remove_file(&original[1].0).unwrap();
    fs::write(paths.overrides_path(), "added").unwrap();
    fs::remove_file(&original[2].0).unwrap();
    assert!(ConfigTransaction::recover(paths.clone()).await.unwrap());
    assert!(!ConfigTransaction::recover(paths.clone()).await.unwrap());
    for (file, data) in &original {
        assert_eq!(fs::read_to_string(file).unwrap(), *data);
    }
    assert!(!paths.overrides_path().exists());
    let txn = ConfigTransaction::begin(paths.clone(), files())
        .await
        .unwrap();
    fs::write(paths.overrides_path(), "mode: global").unwrap();
    txn.commit().await.unwrap();
    assert!(!ConfigTransaction::recover(paths.clone()).await.unwrap());
    assert_eq!(
        fs::read_to_string(paths.overrides_path()).unwrap(),
        "mode: global"
    );
    assert!(
        ConfigTransaction::begin(paths.clone(), vec![Source("../bad".into())])
            .await
            .is_err()
    );
    fs::write(&journal, "broken").unwrap();
    assert!(ConfigTransaction::recover(paths.clone()).await.is_err());
    assert!(journal.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn quick_patches_preserve_pending_overrides_and_inherited_values() {
    use cordtui_domain::{GeneralPatch, TunPatch, TunnelMode};
    use cordtui_profile_store::persist_general_patch;
    let dir = TestDir::new("quick-patch");
    let validator = dir.write_fake_concord("validator", "exit 0");
    let paths = dir.store_paths();
    dir.write_file(
        "config/runtime/active.yaml",
        "mode: rule\nmixed-port: 7890\ntun:\n  stack: system\ndns:\n  enable: true\n",
    );
    dir.write_file(
        "config/overrides.yaml",
        "custom-key: [keep]\ntun:\n  mtu: 1400\n",
    );
    let patch = GeneralPatch {
        tun: Some(TunPatch {
            enable: Some(true),
            ..Default::default()
        }),
        mode: Some(TunnelMode::Global),
        ..Default::default()
    };
    let saved = persist_general_patch(paths.clone(), validator, patch)
        .await
        .unwrap();
    assert_eq!(saved.tun.enable, Some(true));
    let active: Value =
        serde_yaml_ng::from_str(&fs::read_to_string(paths.active_config_path).unwrap()).unwrap();
    assert_eq!(active["mode"], "global");
    assert_eq!(active["tun"]["enable"], true);
    assert_eq!(active["tun"]["stack"], "system");
    assert_eq!(active["dns"]["enable"], true);
    assert!(active["custom-key"].is_null());
    let disk: Value = serde_yaml_ng::from_str(&saved.raw_yaml).unwrap();
    assert!(disk["mixed-port"].is_null());
    assert!(disk["dns"].is_null());
    assert_eq!(disk["custom-key"][0], "keep");
    assert_eq!(disk["tun"]["mtu"], 1400);
}

#[tokio::test]
async fn node_sync_reopens_after_rename_and_cannot_turn_a_target_into_a_source() {
    let dir = TestDir::new("sync-reopen");
    let sync = serde_json::json!({
        "enabled": false, "checked_at":null, "sources":["feed"],
        "bindings": {"Local": {"source_id":"feed","upstream":"A", "enabled":true, "status":"matched"}}
    });
    let index = serde_json::json!([
        {"id":"feed","active":false,"name":"Old","source_url":"https://example.com/feed"},
        {"id":"handmade","active":true,"name":"Handmade","node_sync":sync}
    ]);
    let path = dir.write_file("config/profiles.json", &index.to_string());
    dir.write_file("config/sources/handmade.yaml", "proxies: []\n");
    let store = make_store(&dir, "unused".into());
    store
        .update_profile_meta(
            "feed",
            cordtui_domain::ProfilePatch {
                name: Some("New".into()),
                ..Default::default()
            },
        )
        .await
        .expect("rename source");
    drop(store);
    let restarted = make_store(&dir, "unused".into());
    let entries = restarted.list_profiles().await.expect("reopen");
    assert_eq!(entries[0].name, "New");
    assert!(
        !serde_json::to_string(&entries)
            .expect("public records")
            .contains("node_sync")
    );
    assert!(
        restarted
            .update_profile_meta(
                "handmade",
                cordtui_domain::ProfilePatch {
                    source_url: Some("https://example.com/other".into()),
                    ..Default::default()
                }
            )
            .await
            .is_err()
    );
    let read = || {
        serde_json::from_slice::<serde_json::Value>(&fs::read(&path).expect("file")).expect("index")
    };
    assert_eq!(read()[1]["node_sync"], sync);
    assert!(restarted.delete_profile("feed").await.is_err());
    restarted
        .delete_profile("handmade")
        .await
        .expect("remove local");
    assert_eq!(read().as_array().expect("records").len(), 1);
    assert!(!read().to_string().contains("node_sync"));
}

#[tokio::test]
async fn subscription_failure_does_not_echo_url_headers_or_response() {
    let dir = TestDir::new("private-errors");
    let store = make_store(&dir, "unused".into());
    let server = MockHttpServer::start(
        ["404 Not Found", "200 OK", "200 OK"]
            .into_iter()
            .enumerate()
            .map(|(i, status_line)| MockHttpResponse {
                status_line,
                headers: vec![(
                    "Content-Type".into(),
                    "text/html; note=private-header".into(),
                )],
                body: if i == 2 {
                    "private-body: [".into()
                } else {
                    "<html>private-body</html>".into()
                },
            })
            .collect(),
    )
    .await;
    let url = server.url("/private-path?key=demo");
    for _ in 0..3 {
        let error = store
            .import_url("Demo", &url)
            .await
            .expect_err("server error");
        assert!(!format!("{error:?}").contains("private-"));
    }
    let unused = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = unused.local_addr().expect("address");
    drop(unused);
    let err = store
        .import_url("Demo", &format!("http://{address}/private-path?key=demo"))
        .await
        .expect_err("connection refused");
    assert!(!format!("{err:?}").contains("private-path"));
    assert!(store.list_profiles().await.expect("index").is_empty());
}

#[tokio::test]
async fn node_sync_preview_is_exact_read_only_and_never_moves_existing_bindings() {
    let dir = TestDir::new("sync-preview");
    let store = make_store(&dir, "unused".into());
    let records = serde_json::json!([
        {"id":"a","active":false,"name":"A","source_url":"https://example.com/feed"},
        {"id":"b","active":false,"name":"B","source_url":"https://example.com/feed2"},
        {"id":"local","active":true,"name":"Local","node_sync":{
            "enabled":true,"sources":["a"],
            "bindings":{"fixed":{"source_id":"a","upstream":"manual","enabled":false,"status":"matched"}}
        }}
    ]);
    let index = dir.write_file("config/profiles.json", &records.to_string());
    dir.write_file(
        "config/sources/a.yaml",
        "proxies: [{name: 港 🚀}, {name: fixed}, {name: manual}]\n",
    );
    let b = dir.write_file("config/sources/b.yaml",
        "proxies: [{name: 港 🚀, server: example.com}, {name: 'Node'}, {name: fixed}, {name: 港 🚀}]\n");
    let yaml = "proxies: [{name: '港 🚀'}, {name: NODE}, {name: 'Node '}, {name: fixed}, {name: local}]\nproxy-groups: [{name: Node}]\n";
    let local = dir.write_file("config/sources/local.yaml", yaml);
    let list = store
        .node_sync_sources(Some("b".into()), 1, 2)
        .await
        .expect("names");
    assert_eq!(list.nodes, ["fixed", "港 🚀"]);
    assert_eq!(list.total, 3);
    assert!(
        !serde_json::to_string(&list)
            .expect("page")
            .contains("example.com")
    );
    assert!(
        store
            .node_sync_sources(Some("local".into()), 0, 10)
            .await
            .is_err()
    );
    assert!(store.node_sync_view("b", None).await.is_err());
    assert!(
        store
            .node_sync_view("local", Some(vec!["a".into(), "a".into()]))
            .await
            .is_err()
    );
    let mut preview = store
        .node_sync_view("local", Some(vec!["a".into(), "b".into()]))
        .await
        .expect("preview");
    assert_eq!(preview.suggested, ["港 🚀"]);
    assert_eq!(preview.sync.bindings["港 🚀"].source_id, "b");
    assert_eq!(preview.sync.bindings["fixed"].upstream, "manual");
    assert!(!preview.sync.bindings["fixed"].enabled);
    preview.edit_binding("港 🚀", None);
    preview.edit_binding(
        "local",
        Some(cordtui_domain::NodeBinding::new(
            "a".into(),
            "manual".into(),
        )),
    );
    assert_eq!(preview.sync.bindings["local"].upstream, "manual");
    assert!(preview.suggested.is_empty());
    assert_eq!(
        store
            .node_sync_view("local", None)
            .await
            .expect("get")
            .sync
            .bindings
            .len(),
        1
    );
    let reverse = store
        .node_sync_view("local", Some(vec!["b".into(), "a".into()]))
        .await
        .expect("preview");
    assert_eq!(reverse.sync.bindings["港 🚀"].source_id, "a");
    assert_ne!(preview.version, reverse.version);
    let remove = store
        .node_sync_view("local", Some(vec!["b".into()]))
        .await
        .expect("remove");
    assert_eq!(remove.unlinked, ["fixed"]);
    assert!(!remove.sync.bindings.contains_key("fixed"));
    assert_eq!(
        fs::read_to_string(index).expect("index"),
        records.to_string()
    );
    assert_eq!(fs::read_to_string(&local).expect("yaml"), yaml);
    store
        .save_selection("Route", cordtui_domain::ProxyGroupType::Selector, "fixed")
        .await
        .expect("select");
    let same = store
        .node_sync_view("local", Some(vec!["b".into()]))
        .await
        .expect("after selection");
    assert_eq!(same.version, remove.version);
    fs::write(b, "proxies: [{name: changed}]").expect("modify");
    let newer = store
        .node_sync_view("local", Some(vec!["b".into()]))
        .await
        .expect("refresh");
    assert_ne!(newer.version, remove.version);
    fs::write(local, "proxies: [{name: A}, {name: A}]").expect("duplicate");
    assert!(
        store
            .node_sync_view("local", None)
            .await
            .expect_err("duplicate")
            .to_string()
            .contains("Duplicate local")
    );
}

async fn local_pair(
    dir: &TestDir,
    local_yaml: &str,
    remote_yaml: &str,
) -> (FileProfileStore, String, String, PathBuf, PathBuf, PathBuf) {
    let file = dir.write_file("input/local.yaml", local_yaml);
    let server = MockHttpServer::start(vec![MockHttpResponse {
        status_line: "200 OK",
        headers: vec![],
        body: remote_yaml.into(),
    }])
    .await;
    let store = make_store(dir, "unused".into());
    let local = store
        .import_local_file("Local", &file)
        .await
        .expect("local import")
        .id;
    let remote = store
        .import_url("Remote", &server.url("/test"))
        .await
        .expect("remote import")
        .id;
    let paths = dir.store_paths();
    let managed = paths.sources_dir().join(format!("{local}.yaml"));
    let downloaded = paths.sources_dir().join(format!("{remote}.yaml"));
    (store, local, remote, file, managed, downloaded)
}

#[tokio::test]
async fn node_sync_splices_only_bound_nodes_and_recovers_missing_without_rewriting() {
    use cordtui_domain::{NodeBinding, NodeMatch, NodeSyncEdit};
    use cordtui_profile_store::NodeSyncOperation::{All, Save};
    let dir = TestDir::new("splice");
    let original = concat!(
        "# 🏔\nproxies:\n",
        "  - name: Local 🚀\n    type: http\n    server: example.com\n    port: 10 # note\n",
        "  - {name: Self, type: direct} # handmade\n",
        "  - {name: B, type: direct}\n",
        "proxy-groups: [{name: Group, proxies: ['Local 🚀', Self, B]}]\n",
        "dns: {enable: false}\nproxy-providers: {}\nrules: [MATCH]\n"
    );
    let feed = "proxies: [{name: A, type: http}, {name: B, type: reject}, {name: A, type: direct}, {name: EXTRA}]\n";
    let (store, local, remote, file, managed, downloaded) = local_pair(&dir, original, feed).await;
    let mut preview = store
        .node_sync_view(&local, Some(vec![remote.clone()]))
        .await
        .expect("suggest");
    preview.edit_binding(
        "Local 🚀",
        Some(NodeBinding::new(remote.clone(), "A".into())),
    );
    preview.sync.enabled = true;
    let edit = NodeSyncEdit {
        version: preview.version,
        sync: preview.sync,
        confirm_unlink: false,
    };
    let first = store
        .apply_node_sync(&local, Save(edit.clone()))
        .await
        .expect("sync");
    assert_eq!(first.stats.updated, 2);
    let changed = fs::read_to_string(&managed).expect("managed");
    assert!(changed.starts_with("# 🏔\nproxies:\n  - "));
    assert!(changed.contains(" # note\n  - {name: Self, type: direct} # handmade\n  - "));
    assert!(changed.ends_with(&original[original.find("proxy-groups").expect("groups")..]));
    let doc: Value = serde_yaml_ng::from_str(&changed).expect("changed");
    assert_eq!(doc["proxies"].as_sequence().expect("list").len(), 3);
    assert_eq!(doc["proxies"][0]["name"], "Local 🚀");
    assert_eq!(doc["proxies"][0]["type"], "direct");
    assert!(doc["proxies"][0].get("port").is_none());
    assert!(doc["proxies"][0].get("server").is_none());
    assert_eq!(doc["proxies"][2]["type"], "reject");
    assert!(matches!(
        store.apply_node_sync(&local, Save(edit)).await,
        Err(BackendError::Rejected {
            status: Some(409),
            ..
        })
    ));
    let modified = fs::metadata(&managed)
        .expect("stat")
        .modified()
        .expect("mtime");
    fs::write(&downloaded, "proxies: [{name: A, type: direct}]\n").expect("missing");
    let second = store.apply_node_sync(&local, All).await.expect("missing");
    assert_eq!((second.stats.missing, second.stats.unchanged), (1, 1));
    let view = store.node_sync_view(&local, None).await.expect("view");
    assert_eq!(view.sync.bindings["B"].status, NodeMatch::Missing);
    fs::write(&downloaded, feed).expect("restore");
    assert_eq!(
        store
            .apply_node_sync(&local, All)
            .await
            .expect("again")
            .stats
            .unchanged,
        2
    );
    let view = store.node_sync_view(&local, None).await.expect("view");
    assert_eq!(view.sync.bindings["B"].status, NodeMatch::Matched);
    assert_eq!(
        fs::metadata(&managed)
            .expect("stat")
            .modified()
            .expect("mtime"),
        modified
    );
    assert_eq!(fs::read_to_string(&managed).expect("managed"), changed);
    assert_eq!(fs::read_to_string(file).expect("original"), original);
}

#[tokio::test]
async fn unsafe_target_or_invalid_source_fails_without_changing_either_file() {
    use cordtui_domain::NodeSyncEdit;
    use cordtui_profile_store::NodeSyncOperation::Save;
    let dir = TestDir::new("refuse-splice");
    let yaml = "proxies:\n- &node {name: A, type: direct}\nshared: *node\n";
    let (store, local, remote, _, managed, downloaded) =
        local_pair(&dir, yaml, "proxies: [{name: A, type: reject}]\n").await;
    let index = dir.store_paths().profiles_index_path();
    let before = fs::read(&index).expect("index");
    let mut view = store
        .node_sync_view(&local, Some(vec![remote]))
        .await
        .expect("view");
    view.sync.enabled = true;
    let edit = NodeSyncEdit {
        version: view.version,
        sync: view.sync,
        confirm_unlink: false,
    };
    assert!(
        store
            .apply_node_sync(&local, Save(edit.clone()))
            .await
            .is_err()
    );
    fs::write(downloaded, "proxies: [").expect("broken");
    assert!(store.apply_node_sync(&local, Save(edit)).await.is_err());
    assert_eq!(fs::read(index).expect("index"), before);
    assert_eq!(fs::read_to_string(managed).expect("source"), yaml);
}

#[tokio::test]
async fn node_sync_pause_scopes_and_versioned_source_deletion() {
    use cordtui_domain::NodeSyncEdit;
    use cordtui_profile_store::NodeSyncOperation::{All, One, Save, Updated};
    let dir = TestDir::new("unlink");
    let (store, local, remote, _, managed, feed) = local_pair(
        &dir,
        "proxies: [{name: A, type: direct}, {name: B, type: direct}]\n",
        "proxies: [{name: A, type: reject}, {name: B, type: reject}]\n",
    )
    .await;
    let mut v = store
        .node_sync_view(&local, Some(vec![remote.clone()]))
        .await
        .expect("preview");
    v.sync.bindings.get_mut("A").unwrap().enabled = false;
    store
        .apply_node_sync(
            &local,
            Save(NodeSyncEdit {
                version: v.version,
                sync: v.sync,
                confirm_unlink: false,
            }),
        )
        .await
        .expect("save paused");
    let stale = store.deletion_impact(&remote).await.unwrap().unwrap();
    assert_eq!(stale.targets[0].bindings, 2);
    let skipped = store
        .apply_node_sync(&local, Updated([remote.clone()].into()))
        .await
        .expect("paused");
    assert_eq!(skipped.stats.skipped, 2);
    assert_eq!(
        store
            .apply_node_sync(&local, All)
            .await
            .expect("manual all")
            .stats
            .updated,
        1
    );
    assert_eq!(
        store
            .apply_node_sync(&local, One("A".into()))
            .await
            .expect("manual one")
            .stats
            .updated,
        1
    );
    let v = store.node_sync_view(&local, None).await.expect("read");
    assert!(!v.sync.enabled && !v.sync.bindings["A"].enabled);
    let before = fs::read(&managed).unwrap();
    assert!(store.delete_profile(&remote).await.is_err());
    assert!(
        store
            .delete_profile_checked(&remote, Some(stale.version))
            .await
            .is_err()
    );
    assert!(feed.exists());
    let fresh = store.deletion_impact(&remote).await.unwrap().unwrap();
    store
        .delete_profile_checked(&remote, Some(fresh.version))
        .await
        .expect("confirmed");
    assert!(!feed.exists());
    assert_eq!(before, fs::read(&managed).unwrap());
    let v = store.node_sync_view(&local, None).await.expect("unlinked");
    assert!(v.sync.sources.is_empty() && v.sync.bindings.is_empty());
}
