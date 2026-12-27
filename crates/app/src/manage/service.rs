//! 仅管理系统安装对应的固定服务。探针只向本机随机回环端口发送请求。
use super::{
    ManageContext, compute_sha256, extract_version_token, probe_binary_version, versions_equal,
};
use anyhow::{Context, Result, bail, ensure};
use cordtui_backend_daemon::{DaemonBackend, DaemonBackendConfig};
use cordtui_domain::CoreBackend;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const UNIT: &str = "cordd.service";
const DAEMON: &str = "/usr/local/bin/cordd";

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub(super) struct Health {
    pub daemon: String,
    pub core: String,
    pub digest: Option<String>,
    pub active: bool,
    pub snapshot: Option<String>,
    pub port: u16,
    pub tun: bool,
    pub mode: String,
}

impl Health {
    fn verify(&self, expected: &Self) -> Result<()> {
        ensure!(
            versions_equal(&self.daemon, &expected.daemon),
            "unexpected running cordd version"
        );
        ensure!(
            versions_equal(&self.core, &expected.core),
            "unexpected running Concord version"
        );
        if expected.digest.is_some() {
            ensure!(
                expected.digest == self.digest,
                "unexpected or unverified running Concord build"
            );
        }
        ensure!(
            self.active == expected.active && self.snapshot == expected.snapshot,
            "active profile did not survive the restart"
        );
        ensure!(
            (self.port, self.tun, &self.mode) == (expected.port, expected.tun, &expected.mode),
            "routing settings changed during restart"
        );
        Ok(())
    }

    pub fn check_forwarding(&self) -> Result<()> {
        if self.active && self.port != 0 {
            for scheme in ["http", "socks5h"] {
                forward(self.port, scheme)
                    .with_context(|| format!("controlled {scheme} forwarding failed"))?;
            }
        }
        Ok(())
    }
}

pub(super) fn active(
    ctx: &ManageContext,
    client: &Path,
    core: &Path,
    core_only: bool,
) -> Result<bool> {
    if !ctx.is_system_root()
        || !Path::new("/run/systemd/system").is_dir()
        || !(if core_only {
            core == Path::new("/usr/local/bin/concord")
        } else {
            client == Path::new("/usr/local/bin/cordtui")
        })
    {
        return Ok(false);
    }
    let output = Command::new("systemctl")
        .args(["is-active", UNIT])
        .output()?;
    match String::from_utf8_lossy(&output.stdout).trim() {
        "active" if output.status.success() => Ok(true),
        "inactive" | "failed" | "unknown" => Ok(false),
        _ => bail!("cannot determine stable cordd.service state, retry after checking systemctl"),
    }
}

fn daemon_version() -> Result<(String, u32)> {
    let output = Command::new("systemctl")
        .args(["show", "--property=MainPID", "--value", UNIT])
        .output()?;
    let pid = std::str::from_utf8(&output.stdout)?.trim().parse::<u32>()?;
    ensure!(
        pid > 1 && output.status.success(),
        "cordd has no running main process"
    );
    let running = fs::metadata(format!("/proc/{pid}/exe"))?;
    let disk = fs::metadata(DAEMON)?;
    ensure!(
        (running.dev(), running.ino()) == (disk.dev(), disk.ino()),
        "running cordd differs from disk; restart cordd before upgrading"
    );
    let version = probe_binary_version(Path::new(DAEMON))
        .as_deref()
        .and_then(extract_version_token)
        .context("cannot identify running cordd")?;
    Ok((version, pid))
}

// 老守护进程没有上报摘要。只接受其直接子进程实际映射、且与受管文件 inode 相符的内核。
fn legacy_core_digest(pid: u32) -> Option<String> {
    let entry = Path::new("/usr/local/bin/concord");
    let binary = super::upgrade::physical_core(entry, Some(Path::new("/opt/concord")));
    let meta = fs::metadata(&binary).ok()?;
    for task in fs::read_dir(format!("/proc/{pid}/task")).ok()?.flatten() {
        let Ok(children) = fs::read_to_string(task.path().join("children")) else {
            continue;
        };
        for child in children
            .split_whitespace()
            .filter_map(|id| id.parse::<u32>().ok())
        {
            let Ok(maps) = fs::read_to_string(format!("/proc/{child}/maps")) else {
                continue;
            };
            if maps.lines().any(|line| {
                let fields: Vec<_> = line.split_whitespace().take(6).collect();
                fields.len() == 6
                    && fields[1].contains('x')
                    && fields[4].parse::<u64>().ok() == Some(meta.ino())
                    && Path::new(fields[5]) == binary
            }) {
                return compute_sha256(&binary).ok();
            }
        }
    }
    None
}

fn snapshot() -> Result<Health> {
    let (daemon, pid) = daemon_version()?;
    // 升级命令同步执行。独立运行时避免阻塞外层运行时或启动第二个交互客户端。
    let (runtime, version, general) = std::thread::spawn(|| -> Result<_> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let backend = DaemonBackend::new(DaemonBackendConfig {
                    request_timeout_ms: 2500,
                    ..Default::default()
                });
                tokio::try_join!(backend.runtime_info(), backend.version(), backend.general())
                    .context("cordd IPC not ready")
            })
    })
    .join()
    .map_err(|_| anyhow::anyhow!("cordd health worker stopped"))??;
    ensure!(
        runtime.engine_state == "running",
        "Concord engine not running"
    );
    ensure!(
        !runtime.daemon_restart_required && !runtime.core_restart_required,
        "running program differs from disk"
    );
    ensure!(
        !runtime.using_fallback || !runtime.has_active_profile,
        "active profile rejected, using fallback"
    );
    ensure!(runtime.faults.is_empty(), "Concord reported startup faults");
    ensure!(
        runtime
            .daemon_version
            .as_deref()
            .is_none_or(|reported| versions_equal(reported, &daemon)),
        "unexpected daemon reported over IPC"
    );
    let snapshot = if runtime.has_active_profile {
        Some(compute_sha256(Path::new("/etc/cordtui/active.yaml"))?)
    } else {
        None
    };
    Ok(Health {
        daemon,
        core: version.version,
        digest: runtime.core_sha256.or_else(|| legacy_core_digest(pid)),
        active: runtime.has_active_profile,
        snapshot,
        port: general.mixed_port,
        tun: general.tun.enable,
        mode: general.mode.as_str().into(),
    })
}

pub(super) fn before() -> Result<Health> {
    let before = snapshot()
        .context("cannot verify current cordd and Concord, check service before upgrading")?;
    before.check_forwarding()?;
    Ok(before)
}

// 同版跳过时也要区分磁盘版本和进程。这里不做转发探测，不改变服务状态。
pub(super) fn installation_is_running() -> bool {
    snapshot().is_ok_and(|running| running.digest.is_some())
}

pub(super) fn restart(expected: &Health) -> Result<()> {
    let status = Command::new("systemctl").args(["restart", UNIT]).output()?;
    ensure!(
        status.status.success(),
        "systemctl restart cordd.service failed"
    );
    let start = Instant::now();
    loop {
        let check = snapshot().and_then(|s| s.verify(expected));
        if check.is_ok() {
            return expected.check_forwarding();
        }
        if start.elapsed() >= Duration::from_secs(45) {
            return check.context("cordd did not become healthy within 45 seconds");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn forward(port: u16, scheme: &str) -> Result<()> {
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/cordtui-upgrade", server.local_addr()?);
    server.set_nonblocking(true)?;
    let worker = std::thread::spawn(move || -> std::io::Result<bool> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(4) {
            match server.accept() {
                Ok((mut stream, _)) => {
                    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                    let mut req = [0; 1024];
                    let n = stream.read(&mut req)?;
                    if !req[..n].starts_with(b"GET /cordtui-upgrade ") {
                        return Ok(false);
                    }
                    stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")?;
                    return Ok(true);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    });
    let output = Command::new("curl")
        .args([
            "-q",
            "-s",
            "--max-time",
            "5",
            "--noproxy",
            "",
            "--proxy",
            &format!("{scheme}://127.0.0.1:{port}"),
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            &url,
        ])
        .output();
    let reached = worker.join().unwrap_or(Ok(false))?;
    let output = output?;
    ensure!(
        reached && output.status.success() && output.stdout == b"204",
        "loopback probe did not receive 204"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn health_rejects_missing_profiles_changed_builds_and_lost_settings() {
        let original = Health {
            daemon: "1.0.0".into(),
            core: "0.1.1".into(),
            active: true,
            digest: Some("a".repeat(64)),
            tun: true,
            ..Default::default()
        };
        original.verify(&original).unwrap();
        for after in [
            Health {
                active: false,
                ..original.clone()
            },
            Health {
                digest: Some("b".repeat(64)),
                ..original.clone()
            },
            Health {
                tun: false,
                ..original.clone()
            },
            Health {
                daemon: "0.9.0".into(),
                ..original.clone()
            },
        ] {
            assert!(after.verify(&original).is_err());
        }
    }
}
