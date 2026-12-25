use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use clap::Parser;
use cordtui_app::cli::UninstallArgs;
use cordtui_app::manage::{ManageContext, execute_uninstall};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cordtui-manage-it-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone)]
struct MockResponse {
    status: &'static str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct MockReleaseServer {
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    handle: Option<tokio::task::JoinHandle<()>>,
}

impl MockReleaseServer {
    async fn start(routes: HashMap<String, MockResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock release server");
        let addr = listener.local_addr().expect("mock server addr");
        let routes = Arc::new(Mutex::new(routes));
        let (tx, mut rx) = oneshot::channel::<()>();

        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((mut stream, _)) = accepted else { break };
                        let routes = Arc::clone(&routes);
                        tokio::spawn(async move {
                            let mut buf = vec![0_u8; 8192];
                            let n = stream.read(&mut buf).await.unwrap_or(0);
                            if n == 0 {
                                return;
                            }
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let first_line = req.lines().next().unwrap_or("");
                            let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                            let path = target.split('?').next().unwrap_or(target);

                            let resp = {
                                let guard = routes.lock().expect("lock routes");
                                guard.get(path).cloned()
                            };

                            let resp = resp.unwrap_or_else(|| MockResponse {
                                status: "404 Not Found",
                                headers: vec![("Content-Type".to_owned(), "text/plain".to_owned())],
                                body: b"not found".to_vec(),
                            });

                            let mut head = format!(
                                "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                                resp.status,
                                resp.body.len()
                            );
                            for (k, v) in resp.headers {
                                head.push_str(&format!("{k}: {v}\r\n"));
                            }
                            head.push_str("\r\n");

                            let _ = stream.write_all(head.as_bytes()).await;
                            let _ = stream.write_all(&resp.body).await;
                            let _ = stream.flush().await;
                        });
                    }
                }
            }
        });

        Self {
            addr,
            stop: Some(tx),
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for MockReleaseServer {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.handle.take() {
            h.abort();
        }
    }
}

fn current_arch() -> String {
    let out = Command::new("uname")
        .arg("-m")
        .output()
        .expect("run uname -m");
    match String::from_utf8_lossy(&out.stdout).trim() {
        "x86_64" | "amd64" => "x86_64".to_owned(),
        "aarch64" | "arm64" => "aarch64".to_owned(),
        other => other.to_owned(),
    }
}

fn sha256_of(path: &Path) -> String {
    let out = Command::new("sha256sum")
        .arg(path)
        .output()
        .expect("run sha256sum");
    assert!(out.status.success(), "sha256sum failed");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .expect("sha256 hash")
        .to_owned()
}

fn make_tarball(
    work_dir: &Path,
    tar_name: &str,
    bin_name: &str,
    content: &[u8],
) -> (Vec<u8>, String) {
    let stage = work_dir.join(format!("stage-{tar_name}"));
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).expect("mkdir stage");
    let bin_path = stage.join(bin_name);
    fs::write(&bin_path, content).expect("write binary in stage");
    fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod stage bin");

    let tar_path = work_dir.join(tar_name);
    let status = Command::new("tar")
        .args(["-czf"])
        .arg(&tar_path)
        .args(["-C"])
        .arg(&stage)
        .arg(bin_name)
        .status()
        .expect("run tar");
    assert!(status.success(), "tar failed");

    let hash = sha256_of(&tar_path);
    let bytes = fs::read(&tar_path).expect("read tarball");
    (bytes, hash)
}

fn copy_test_cordtui(dest: &Path) {
    let src = Path::new(env!("CARGO_BIN_EXE_cordtui"));
    fs::create_dir_all(dest.parent().expect("dest parent")).expect("mkdir dest parent");
    fs::copy(src, dest).expect("copy cordtui binary");
    fs::set_permissions(dest, fs::Permissions::from_mode(0o755)).expect("chmod copied cordtui");
}

#[test]
fn upgrade_and_uninstall_dry_run_and_injection_guards() {
    let bin = env!("CARGO_BIN_EXE_cordtui");

    let up = Command::new(bin)
        .args(["upgrade", "--dry-run"])
        .output()
        .expect("run upgrade --dry-run");
    assert!(
        up.status.success(),
        "upgrade --dry-run failed: {}",
        String::from_utf8_lossy(&up.stderr)
    );
    let up_stdout = String::from_utf8_lossy(&up.stdout);
    assert!(up_stdout.contains("[DRY-RUN] cordtui:"));
    assert!(up_stdout.contains("[DRY-RUN] concord:"));
    assert!(up_stdout.contains("Upgrade summary:"));

    let un = Command::new(bin)
        .args([
            "uninstall",
            "--mode",
            "system",
            "--purge",
            "--yes",
            "--dry-run",
        ])
        .output()
        .expect("run uninstall --dry-run");
    assert!(
        un.status.success(),
        "uninstall --dry-run failed: {}",
        String::from_utf8_lossy(&un.stderr)
    );
    let un_stdout = String::from_utf8_lossy(&un.stdout);
    assert!(un_stdout.contains("[DRY-RUN] systemctl disable --now"));
    assert!(un_stdout.contains("[DRY-RUN] rm -rf /etc/cordtui"));
    assert!(un_stdout.contains("[DRY-RUN] userdel cordtui"));

    // 注入拦截：非法 repo 与 tag 必须直接拒绝
    let bad_repo = Command::new(bin)
        .args(["upgrade", "--repo", "owner/name;id", "--dry-run"])
        .output()
        .expect("run upgrade bad repo");
    assert!(!bad_repo.status.success());
    assert!(String::from_utf8_lossy(&bad_repo.stderr).contains("invalid repository"));

    let bad_tag = Command::new(bin)
        .args(["upgrade", "--version", "../v1.0.0", "--dry-run"])
        .output()
        .expect("run upgrade bad tag");
    assert!(!bad_tag.status.success());
    assert!(String::from_utf8_lossy(&bad_tag.stderr).contains("invalid version tag"));
}

#[tokio::test]
async fn upgrade_cordtui_verifies_sha256_atomically_replaces_and_protects_on_tamper() {
    let tmp = TempDirGuard::new("upgrade-cordtui");
    let arch = current_arch();
    let repo = "example/cordtui";
    let tag = "v9.9.9";
    let asset = format!("cordtui-{tag}-{arch}-unknown-linux-musl.tar.gz");
    let new_script = b"#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"cordtui 9.9.9\"; exit 0; fi\nexit 0\n";
    let (tar_bytes, good_hash) = make_tarball(tmp.path(), &asset, "cordtui", new_script);
    let good_sums = format!("{good_hash}  {asset}\n");
    let bad_sums = format!("{}  {asset}\n", "0".repeat(64));

    let dl_prefix = format!("/{repo}/releases/download/{tag}");
    let bad_bin_path = tmp.path().join("bin-bad").join("cordtui");
    copy_test_cordtui(&bad_bin_path);
    let original_bytes = fs::read(&bad_bin_path).expect("read original binary");

    // 1. 篡改 SHA256 必须失败，且旧二进制完好无损
    let mut bad_routes = HashMap::new();
    bad_routes.insert(
        format!("/repos/{repo}/releases/latest"),
        MockResponse {
            status: "403 Forbidden",
            headers: vec![],
            body: b"rate limited".to_vec(),
        },
    );
    bad_routes.insert(
        format!("/{repo}/releases/latest"),
        MockResponse {
            status: "302 Found",
            headers: vec![("Location".to_owned(), format!("/{repo}/releases/tag/{tag}"))],
            body: vec![],
        },
    );
    bad_routes.insert(
        format!("/{repo}/releases/tag/{tag}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: b"ok".to_vec(),
        },
    );
    bad_routes.insert(
        format!("{dl_prefix}/SHA256SUMS"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: bad_sums.into_bytes(),
        },
    );
    bad_routes.insert(
        format!("{dl_prefix}/{asset}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: tar_bytes.clone(),
        },
    );

    let bad_server = MockReleaseServer::start(bad_routes).await;
    let bad_url = bad_server.base_url();
    let bad_bin_clone = bad_bin_path.clone();
    let bad_out = tokio::task::spawn_blocking(move || {
        Command::new(&bad_bin_clone)
            .env("CORDTUI_RELEASE_BASE_URL", &bad_url)
            .args(["upgrade", "--cordtui-only", "--repo", repo, "--dry-run"])
            .output()
            .expect("dry run")
    })
    .await
    .expect("join dry-run");
    assert!(bad_out.status.success());

    let bad_url = bad_server.base_url();
    let bad_bin_clone = bad_bin_path.clone();
    let tamper_res = tokio::task::spawn_blocking(move || {
        Command::new(&bad_bin_clone)
            .env("CORDTUI_RELEASE_BASE_URL", &bad_url)
            .args(["upgrade", "--cordtui-only", "--repo", repo])
            .output()
            .expect("run tampered upgrade")
    })
    .await
    .expect("join tampered");
    assert!(!tamper_res.status.success(), "tampered SHA256 must fail");
    assert!(
        String::from_utf8_lossy(&tamper_res.stderr).contains("SHA256 mismatch"),
        "stderr={}",
        String::from_utf8_lossy(&tamper_res.stderr)
    );
    assert_eq!(
        fs::read(&bad_bin_path).expect("re-read original"),
        original_bytes,
        "original binary must remain untouched on SHA256 mismatch"
    );

    // 2. 冒烟测试失败（--version 退出非零）必须失败且旧二进制完好无损
    let broken_asset = format!("cordtui-v8.8.8-{arch}-unknown-linux-musl.tar.gz");
    let broken_script = b"#!/bin/sh\nexit 42\n";
    let (broken_bytes, broken_hash) =
        make_tarball(tmp.path(), &broken_asset, "cordtui", broken_script);
    let mut broken_routes = HashMap::new();
    let broken_dl = format!("/{repo}/releases/download/v8.8.8");
    broken_routes.insert(
        format!("/repos/{repo}/releases/tags/v8.8.8"),
        MockResponse {
            status: "404 Not Found",
            headers: vec![],
            body: vec![],
        },
    );
    broken_routes.insert(
        format!("{broken_dl}/SHA256SUMS"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: format!("{broken_hash}  {broken_asset}\n").into_bytes(),
        },
    );
    broken_routes.insert(
        format!("{broken_dl}/{broken_asset}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: broken_bytes,
        },
    );
    let broken_server = MockReleaseServer::start(broken_routes).await;
    let broken_url = broken_server.base_url();
    let bad_bin_clone = bad_bin_path.clone();
    let broken_res = tokio::task::spawn_blocking(move || {
        Command::new(&bad_bin_clone)
            .env("CORDTUI_RELEASE_BASE_URL", &broken_url)
            .args([
                "upgrade",
                "--cordtui-only",
                "--repo",
                repo,
                "--version",
                "v8.8.8",
            ])
            .output()
            .expect("run broken smoke upgrade")
    })
    .await
    .expect("join broken");
    assert!(
        !broken_res.status.success(),
        "broken binary must fail smoke test"
    );
    assert!(
        String::from_utf8_lossy(&broken_res.stderr).contains("smoke test"),
        "stderr={}",
        String::from_utf8_lossy(&broken_res.stderr)
    );
    assert_eq!(fs::read(&bad_bin_path).expect("re-read"), original_bytes);

    // 3. 合法 SHA256 + 冒烟测试通过（且通过 403 -> 302 重定向回退解析 tag）原子替换二进制
    let good_bin_path = tmp.path().join("bin-good").join("cordtui");
    copy_test_cordtui(&good_bin_path);
    let mut good_routes = HashMap::new();
    good_routes.insert(
        format!("/repos/{repo}/releases/latest"),
        MockResponse {
            status: "403 Forbidden",
            headers: vec![],
            body: b"rate limited".to_vec(),
        },
    );
    good_routes.insert(
        format!("/{repo}/releases/latest"),
        MockResponse {
            status: "302 Found",
            headers: vec![("Location".to_owned(), format!("/{repo}/releases/tag/{tag}"))],
            body: vec![],
        },
    );
    good_routes.insert(
        format!("/{repo}/releases/tag/{tag}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: b"ok".to_vec(),
        },
    );
    good_routes.insert(
        format!("{dl_prefix}/SHA256SUMS"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: good_sums.into_bytes(),
        },
    );
    good_routes.insert(
        format!("{dl_prefix}/{asset}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: tar_bytes,
        },
    );
    let good_server = MockReleaseServer::start(good_routes).await;
    let good_url = good_server.base_url();
    let good_bin_clone = good_bin_path.clone();
    let ok_res = tokio::task::spawn_blocking(move || {
        Command::new(&good_bin_clone)
            .env("CORDTUI_RELEASE_BASE_URL", &good_url)
            .args(["upgrade", "--cordtui-only", "--repo", repo])
            .output()
            .expect("run valid upgrade")
    })
    .await
    .expect("join valid");
    assert!(
        ok_res.status.success(),
        "valid upgrade failed: stderr={}",
        String::from_utf8_lossy(&ok_res.stderr)
    );
    let ok_stdout = String::from_utf8_lossy(&ok_res.stdout);
    assert!(ok_stdout.contains("SHA256 verified"));
    assert!(ok_stdout.contains("upgraded"));
    assert!(ok_stdout.contains("cordtui 9.9.9"));
    assert_eq!(
        fs::read(&good_bin_path).expect("read replaced bin"),
        new_script
    );
}

#[tokio::test]
async fn upgrade_reports_already_up_to_date_and_supports_concord_upgrade() {
    let tmp = TempDirGuard::new("upgrade-current");
    let arch = current_arch();
    let cur_ver = env!("CARGO_PKG_VERSION");
    let cur_tag = format!("v{cur_ver}");
    let cordtui_repo = "example/cordtui";
    let concord_repo = "example/concord";

    let concord_tag = "v1.2.3";
    let concord_asset_gnu = format!("concord-{concord_tag}-{arch}-unknown-linux-gnu.tar.gz");
    let concord_asset_musl = format!("concord-{concord_tag}-{arch}-unknown-linux-musl.tar.gz");
    let new_concord = b"#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"concord 1.2.3\"; exit 0; fi\nexit 0\n";
    let (gnu_bytes, gnu_hash) =
        make_tarball(tmp.path(), &concord_asset_gnu, "concord", new_concord);
    let (musl_bytes, musl_hash) =
        make_tarball(tmp.path(), &concord_asset_musl, "concord", new_concord);

    let mut routes = HashMap::new();
    routes.insert(
        format!("/repos/{cordtui_repo}/releases/latest"),
        MockResponse {
            status: "200 OK",
            headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
            body: format!(r#"{{"tag_name":"{cur_tag}","assets":[]}}"#).into_bytes(),
        },
    );
    routes.insert(
        format!("/repos/{concord_repo}/releases/latest"),
        MockResponse {
            status: "403 Forbidden",
            headers: vec![],
            body: vec![],
        },
    );
    routes.insert(
        format!("/{concord_repo}/releases/latest"),
        MockResponse {
            status: "302 Found",
            headers: vec![(
                "Location".to_owned(),
                format!("/{concord_repo}/releases/tag/{concord_tag}"),
            )],
            body: vec![],
        },
    );
    routes.insert(
        format!("/{concord_repo}/releases/tag/{concord_tag}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: b"ok".to_vec(),
        },
    );
    routes.insert(
        format!("/{concord_repo}/releases/download/{concord_tag}/SHA256SUMS"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: format!("{gnu_hash}  {concord_asset_gnu}\n{musl_hash}  {concord_asset_musl}\n")
                .into_bytes(),
        },
    );
    routes.insert(
        format!("/{concord_repo}/releases/download/{concord_tag}/{concord_asset_gnu}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: gnu_bytes,
        },
    );
    routes.insert(
        format!("/{concord_repo}/releases/download/{concord_tag}/{concord_asset_musl}"),
        MockResponse {
            status: "200 OK",
            headers: vec![],
            body: musl_bytes,
        },
    );

    let server = MockReleaseServer::start(routes).await;
    let base_url = server.base_url();

    // 旧版伪 concord 二进制
    let concord_bin = tmp.path().join("custom-concord");
    fs::write(
        &concord_bin,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"concord 0.9.0\"; exit 0; fi\n",
    )
    .expect("write old concord");
    fs::set_permissions(&concord_bin, fs::Permissions::from_mode(0o755))
        .expect("chmod old concord");

    let bin = env!("CARGO_BIN_EXE_cordtui");
    let concord_clone = concord_bin.clone();
    let res = tokio::task::spawn_blocking(move || {
        Command::new(bin)
            .env("CORDTUI_RELEASE_BASE_URL", &base_url)
            .env("CONCORD_RELEASE_BASE_URL", &base_url)
            .args([
                "upgrade",
                "--repo",
                cordtui_repo,
                "--concord-repo",
                concord_repo,
                "--concord-bin",
                concord_clone.to_str().expect("utf8 concord"),
                "--skip-restart",
            ])
            .output()
            .expect("run combined upgrade")
    })
    .await
    .expect("join combined upgrade");

    assert!(
        res.status.success(),
        "combined upgrade failed: stderr={}",
        String::from_utf8_lossy(&res.stderr)
    );
    let stdout = String::from_utf8_lossy(&res.stdout);
    assert!(stdout.contains("already up to date"));
    assert!(stdout.contains("concord: upgraded v0.9.0 -> v1.2.3"));
    assert_eq!(
        fs::read(&concord_bin).expect("read upgraded concord"),
        new_concord
    );
}

#[test]
fn uninstall_user_modes_and_non_tty_purge_guard() {
    let tmp = TempDirGuard::new("uninstall-user");
    let home = tmp.path().join("home");
    let xdg_cfg = tmp.path().join("xdg-cfg");
    let xdg_state = tmp.path().join("xdg-state");
    let xdg_data = tmp.path().join("xdg-data");
    let bin_dir = home.join(".local").join("bin");
    let cfg_dir = xdg_cfg.join("cordtui");
    let state_dir = xdg_state.join("cordtui");
    let data_dir = xdg_data.join("cordtui");
    let concord_data = data_dir.join("concord");

    let populate = || {
        for d in [&bin_dir, &cfg_dir, &state_dir, &concord_data] {
            fs::create_dir_all(d).expect("mkdir");
        }
        copy_test_cordtui(&bin_dir.join("cordtui"));
        fs::write(bin_dir.join("concord"), b"fake-concord").expect("write concord");
        fs::write(cfg_dir.join("app.toml"), b"[backend]\n").expect("write app.toml");
        fs::write(state_dir.join("cordtui.log"), b"log").expect("write log");
        fs::write(concord_data.join("runtime.dat"), b"rt").expect("write rt");
    };

    // 1. 非 TTY 下 --purge 未传 --yes 必须拒绝且保留所有数据
    populate();
    let refused = Command::new(env!("CARGO_BIN_EXE_cordtui"))
        .stdin(Stdio::null())
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_DATA_HOME", &xdg_data)
        .args(["uninstall", "--mode", "user", "--purge"])
        .output()
        .expect("run refused purge");
    assert!(
        !refused.status.success(),
        "--purge without --yes must fail on non-TTY"
    );
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));
    assert!(cfg_dir.join("app.toml").exists());
    assert!(bin_dir.join("cordtui").exists());

    // 2. --mode user --keep-concord：删除 cordtui，保留 concord 与配置/状态
    let keep = Command::new(env!("CARGO_BIN_EXE_cordtui"))
        .stdin(Stdio::null())
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_DATA_HOME", &xdg_data)
        .args(["uninstall", "--mode", "user", "--keep-concord"])
        .output()
        .expect("run keep-concord uninstall");
    assert!(
        keep.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&keep.stderr)
    );
    assert!(!bin_dir.join("cordtui").exists());
    assert!(bin_dir.join("concord").exists());
    assert!(concord_data.exists());
    assert!(cfg_dir.join("app.toml").exists());
    assert!(state_dir.join("cordtui.log").exists());

    // 3. 默认 --mode user（保留配置与状态，删除 cordtui 与 concord）
    populate();
    let default_un = Command::new(env!("CARGO_BIN_EXE_cordtui"))
        .stdin(Stdio::null())
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_DATA_HOME", &xdg_data)
        .args(["uninstall", "--mode", "user"])
        .output()
        .expect("run default user uninstall");
    assert!(
        default_un.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&default_un.stderr)
    );
    assert!(!bin_dir.join("cordtui").exists());
    assert!(!bin_dir.join("concord").exists());
    assert!(!concord_data.exists());
    assert!(cfg_dir.join("app.toml").exists());
    assert!(state_dir.join("cordtui.log").exists());

    // 4. --mode user --purge --yes（彻底清除所有目录与二进制；甚至直接从被删除的二进制运行自身！）
    populate();
    let self_bin = bin_dir.join("cordtui");
    let purge_un = Command::new(&self_bin)
        .stdin(Stdio::null())
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_DATA_HOME", &xdg_data)
        .args(["uninstall", "--mode", "user", "--purge", "--yes"])
        .output()
        .expect("run purge uninstall");
    assert!(
        purge_un.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&purge_un.stderr)
    );
    assert!(!bin_dir.join("cordtui").exists());
    assert!(!bin_dir.join("concord").exists());
    assert!(!cfg_dir.exists());
    assert!(!state_dir.exists());
    assert!(!data_dir.exists());
}

#[test]
fn uninstall_system_isolated_root_removes_units_bins_and_purges_dirs() {
    let tmp = TempDirGuard::new("uninstall-system");
    let root = tmp.path();
    let sys_units = root.join("etc/systemd/system");
    let local_bin = root.join("usr/local/bin");
    let opt_concord = root.join("opt/concord");
    let etc_cordtui = root.join("etc/cordtui");
    let var_cordtui = root.join("var/lib/cordtui");

    for d in [
        &sys_units,
        &local_bin,
        &opt_concord,
        &etc_cordtui,
        &var_cordtui,
    ] {
        fs::create_dir_all(d).expect("mkdir sys fixture");
    }
    fs::write(sys_units.join("concord.service"), b"[Unit]\n").expect("write unit");
    fs::write(sys_units.join("cordd.service"), b"[Unit]\n").expect("write unit");
    fs::write(sys_units.join("cordtui-update.service"), b"[Unit]\n").expect("write unit");
    fs::write(sys_units.join("cordtui-update.timer"), b"[Unit]\n").expect("write unit");
    fs::write(local_bin.join("cordtui"), b"bin").expect("write cordtui");
    fs::write(local_bin.join("cordd"), b"bin").expect("write cordd");
    fs::write(local_bin.join("concord"), b"bin").expect("write concord");
    fs::write(opt_concord.join("lib.so"), b"lib").expect("write opt lib");
    fs::write(etc_cordtui.join("app.toml"), b"cfg").expect("write app.toml");
    fs::write(var_cordtui.join("sub.yaml"), b"sub").expect("write sub");

    let ctx = ManageContext {
        root: root.to_path_buf(),
        home: Some(tmp.path().join("home")),
        xdg_config_home: None,
        xdg_state_home: None,
        xdg_data_home: None,
        current_exe: Some(local_bin.join("cordtui")),
        euid: 0,
        arch: current_arch(),
        cordtui_version: env!("CARGO_PKG_VERSION").to_owned(),
        cordtui_repo_env: None,
        concord_repo_env: None,
        cordtui_release_base_url: None,
        concord_release_base_url: None,
        alpine_mirror: "https://example.com".to_owned(),
        alpine_branch: "v3.21".to_owned(),
        github_token: None,
        stdin_is_tty: false,
    };

    // 默认保留 /etc/cordtui 与 /var/lib/cordtui
    let args = cordtui_app::cli::Cli::try_parse_from(["cordtui", "uninstall", "--mode", "system"])
        .expect("parse args");
    let Some(cordtui_app::cli::Command::Uninstall(uninstall_args)) = args.command else {
        panic!("expected Uninstall command");
    };
    let mut out = Vec::new();
    let mut input = Cursor::new(Vec::<u8>::new());
    execute_uninstall(&uninstall_args, &ctx, &mut out, &mut input).expect("system uninstall");
    assert!(!sys_units.join("concord.service").exists());
    assert!(!sys_units.join("cordd.service").exists());
    assert!(!sys_units.join("cordtui-update.service").exists());
    assert!(!sys_units.join("cordtui-update.timer").exists());
    assert!(!local_bin.join("cordtui").exists());
    assert!(!local_bin.join("cordd").exists());
    assert!(!local_bin.join("concord").exists());
    assert!(!opt_concord.exists());
    assert!(etc_cordtui.exists());
    assert!(var_cordtui.exists());

    // --purge --yes 彻底删除配置与状态目录
    let purge_args = UninstallArgs {
        purge: true,
        yes: true,
        ..uninstall_args
    };
    let mut out2 = Vec::new();
    let mut input2 = Cursor::new(Vec::<u8>::new());
    execute_uninstall(&purge_args, &ctx, &mut out2, &mut input2).expect("system purge");
    assert!(!etc_cordtui.exists());
    assert!(!var_cordtui.exists());
}

#[test]
fn repository_has_no_uninstall_script_or_stale_doc_references() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root");

    assert!(
        !repo_root.join("scripts/uninstall.sh").exists(),
        "scripts/uninstall.sh must be removed"
    );

    for rel in ["scripts/install.sh", "README.md", "docs/user-guide.md"] {
        let content = fs::read_to_string(repo_root.join(rel)).expect("read doc/script");
        assert!(
            !content.contains("uninstall.sh"),
            "{rel} still contains stale reference to uninstall.sh"
        );
    }
}
