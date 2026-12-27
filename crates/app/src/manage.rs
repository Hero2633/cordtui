//! 自管理子命令实现：`cordtui upgrade` 与 `cordtui uninstall`。
//!
//! 设计原则：
//! - 与 `scripts/install.sh` 同源，复用系统工具（`curl` / `tar` / `sha256sum` / `systemctl`），零新增 crates.io 依赖；
//! - 所有外部命令均通过 `Command::arg` 数组传参，严禁拼接 shell 字符串；
//! - 对 repo / tag / 资产文件名 / 删除路径做严格合法性校验，防止路径穿越、命令注入与误删根目录；
//! - 先校验全部程序，再按日志交换同文件系统的暂存副本，服务复验后释放备份；
//! - 所有输出与错误均经 `sanitize::redact_text` 脱敏，绝不泄露 `GITHUB_TOKEN` 或 URL 凭据/查询参数。

mod service;
mod transaction;
mod upgrade;

use std::collections::HashSet;
use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

use crate::cli::{UninstallArgs, UpgradeArgs};
use crate::sanitize::redact_text;

pub const DEFAULT_CORDTUI_REPO: &str = "Hero2633/cordtui";
pub const DEFAULT_CONCORD_REPO: &str = "concord-net/concord";
pub const DEFAULT_ALPINE_BRANCH: &str = "v3.21";
pub const DEFAULT_ALPINE_MIRROR: &str = "https://dl-cdn.alpinelinux.org/alpine";
const MIN_CONCORD_GNU_GLIBC: (u32, u32) = (2, 39);

const SYSTEMD_UNITS: [&str; 1] = ["cordd.service"];

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 临时目录/文件守卫，确保失败路径自动清理且不留垃圾。
struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new_in(base: &Path, prefix: &str) -> Result<Self> {
        let pid = std::process::id();
        for _ in 0..32 {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = base.join(format!(".cordtui-{prefix}-{pid}-{seq}"));
            match fs::DirBuilder::new().mode(0o700).create(&candidate) {
                Ok(()) => return Ok(Self { path: candidate }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(err).with_context(|| {
                        format!(
                            "failed to create temporary directory '{}'",
                            candidate.display()
                        )
                    });
                }
            }
        }
        bail!(
            "failed to allocate unique temporary directory under '{}'",
            base.display()
        )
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

/// 可注入的自管理运行环境上下文，便于生产运行与单元测试隔离。
#[derive(Debug, Clone)]
pub struct ManageContext {
    pub root: PathBuf,
    pub home: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_state_home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub current_exe: Option<PathBuf>,
    pub euid: u32,
    pub arch: String,
    pub cordtui_version: String,
    pub cordtui_repo_env: Option<String>,
    pub concord_repo_env: Option<String>,
    pub cordtui_release_base_url: Option<String>,
    pub concord_release_base_url: Option<String>,
    pub alpine_mirror: String,
    pub alpine_branch: String,
    pub github_token: Option<String>,
    pub stdin_is_tty: bool,
}

impl ManageContext {
    pub fn from_process() -> Self {
        Self {
            root: PathBuf::from("/"),
            home: non_empty_env_path("HOME"),
            xdg_config_home: non_empty_env_path("XDG_CONFIG_HOME"),
            xdg_state_home: non_empty_env_path("XDG_STATE_HOME"),
            xdg_data_home: non_empty_env_path("XDG_DATA_HOME"),
            current_exe: env::current_exe().ok(),
            euid: detect_euid(),
            arch: detect_arch_raw(),
            cordtui_version: env!("CARGO_PKG_VERSION").to_owned(),
            cordtui_repo_env: non_empty_env_string("CORDTUI_REPO"),
            concord_repo_env: non_empty_env_string("CONCORD_REPO"),
            cordtui_release_base_url: non_empty_env_string("CORDTUI_RELEASE_BASE_URL"),
            concord_release_base_url: non_empty_env_string("CONCORD_RELEASE_BASE_URL"),
            alpine_mirror: non_empty_env_string("ALPINE_MIRROR")
                .unwrap_or_else(|| DEFAULT_ALPINE_MIRROR.to_owned()),
            alpine_branch: non_empty_env_string("ALPINE_BRANCH")
                .unwrap_or_else(|| DEFAULT_ALPINE_BRANCH.to_owned()),
            github_token: non_empty_env_string("GITHUB_TOKEN"),
            stdin_is_tty: io::stdin().is_terminal(),
        }
    }

    fn secrets(&self) -> Vec<&str> {
        self.github_token.as_deref().into_iter().collect()
    }

    fn root_join(&self, abs_without_leading_slash: &str) -> PathBuf {
        self.root.join(abs_without_leading_slash)
    }

    fn user_state_dir(&self) -> Result<PathBuf> {
        let base = match (&self.xdg_state_home, &self.home) {
            (Some(xdg), _) => xdg.clone(),
            (None, Some(home)) => home.join(".local").join("state"),
            (None, None) => {
                bail!("cannot resolve user state directory: HOME and XDG_STATE_HOME are unset")
            }
        };
        Ok(base.join("cordtui"))
    }

    fn is_system_root(&self) -> bool {
        self.root == Path::new("/")
    }
}

/// 执行 `cordtui upgrade`。
pub fn execute_upgrade(
    args: &UpgradeArgs,
    configured_concord_bin: Option<&Path>,
    ctx: &ManageContext,
    out: &mut dyn Write,
) -> Result<()> {
    let secrets = ctx.secrets();
    let res = upgrade::run_upgrade(args, configured_concord_bin, ctx, out);
    res.map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))
}

/// 执行 `cordtui uninstall`。
pub fn execute_uninstall(
    args: &UninstallArgs,
    ctx: &ManageContext,
    out: &mut dyn Write,
    input: &mut dyn BufRead,
) -> Result<()> {
    let secrets = ctx.secrets();
    let res = run_uninstall(args, ctx, out, input);
    res.map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))
}

fn resolve_concord_bin(
    cli_bin: Option<&Path>,
    cfg_bin: Option<&Path>,
    ctx: &ManageContext,
) -> PathBuf {
    if let Some(path) = cli_bin {
        return path.to_path_buf();
    }
    if let Some(path) = cfg_bin {
        if path != Path::new("concord") {
            return path.to_path_buf();
        }
    }
    ctx.root_join("usr/local/bin/concord")
}

fn infer_concord_root(entry: &Path, ctx: &ManageContext) -> Option<PathBuf> {
    // 绝不因自定义软链接指向名为 bin 的目录而整体替换其内容。
    (entry == ctx.root_join("usr/local/bin/concord")).then(|| ctx.root_join("opt/concord"))
}

fn fetch_alpine_musl_runtime(
    arch: &str,
    mirror: &str,
    branch: &str,
    dest_lib_dir: &Path,
    tmp_root: &Path,
) -> Result<()> {
    let base = mirror.trim_end_matches('/');
    let index_url = format!("{base}/{branch}/main/{arch}/APKINDEX.tar.gz");
    let index_tar = tmp_root.join("APKINDEX.tar.gz");
    curl_download(&index_url, &index_tar, None)?;
    extract_tar_gz(&index_tar, tmp_root)?;
    let index_txt = fs::read_to_string(tmp_root.join("APKINDEX"))
        .context("failed to read extracted Alpine APKINDEX")?;

    let pkgs = parse_alpine_runtime_packages(&index_txt);
    if pkgs.len() != 3 {
        bail!(
            "failed to resolve musl/libgcc/libstdc++ packages from Alpine {branch} index (found {})",
            pkgs.len()
        );
    }

    let extract_root = tmp_root.join("alpine_extract");
    if extract_root.exists() {
        fs::remove_dir_all(&extract_root)?;
    }
    fs::create_dir_all(&extract_root)?;
    fs::create_dir_all(dest_lib_dir)?;

    for pkg in pkgs {
        validate_asset_name(&pkg)?;
        let apk_url = format!("{base}/{branch}/main/{arch}/{pkg}");
        let apk_file = tmp_root.join(&pkg);
        curl_download(&apk_url, &apk_file, None)?;
        extract_apk_tar_gz(&apk_file, &extract_root)?;
    }

    for sub in ["lib", "usr/lib"] {
        let dir = extract_root.join(sub);
        if dir.is_dir() {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if name_str.contains(".so") {
                    let target = dest_lib_dir.join(&name);
                    let src = entry.path();
                    if let Ok(link_target) = fs::read_link(&src) {
                        let _ = fs::remove_file(&target);
                        std::os::unix::fs::symlink(link_target, &target)?;
                    } else if src.is_file() {
                        fs::copy(&src, &target)?;
                    }
                }
            }
        }
    }

    let loader = dest_lib_dir.join(format!("ld-musl-{arch}.so.1"));
    if !loader.exists() {
        bail!("missing Alpine musl loader '{}'", loader.display());
    }
    fs::set_permissions(&loader, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn parse_alpine_runtime_packages(index_txt: &str) -> Vec<String> {
    let mut pkgs = Vec::new();
    let mut cur_pkg = String::new();
    let mut cur_ver = String::new();
    let mut seen: HashSet<&str> = HashSet::new();

    let flush =
        |p: &mut String, v: &mut String, out: &mut Vec<String>, seen: &mut HashSet<&str>| {
            let matched = match p.as_str() {
                "musl" => Some("musl"),
                "libgcc" => Some("libgcc"),
                "libstdc++" => Some("libstdc++"),
                _ => None,
            };
            if let Some(key) = matched {
                if !v.is_empty() && seen.insert(key) {
                    out.push(format!("{p}-{v}.apk"));
                }
            }
            p.clear();
            v.clear();
        };

    for line in index_txt.lines() {
        if line.is_empty() {
            flush(&mut cur_pkg, &mut cur_ver, &mut pkgs, &mut seen);
        } else if let Some(rest) = line.strip_prefix("P:") {
            cur_pkg = rest.trim().to_owned();
        } else if let Some(rest) = line.strip_prefix("V:") {
            cur_ver = rest.trim().to_owned();
        }
    }
    flush(&mut cur_pkg, &mut cur_ver, &mut pkgs, &mut seen);
    pkgs
}

fn run_uninstall(
    args: &UninstallArgs,
    ctx: &ManageContext,
    out: &mut dyn Write,
    input: &mut dyn BufRead,
) -> Result<()> {
    if ctx.euid != 0 && !args.dry_run && ctx.is_system_root() {
        bail!(
            "uninstalling system deployment requires root privileges; please re-run with `sudo cordtui uninstall`"
        );
    }

    if args.purge && !args.dry_run && !args.yes {
        writeln!(
            out,
            "\n[WARNING] --purge will permanently delete the following data:"
        )?;
        writeln!(out, "  - {}", ctx.root_join("etc/cordtui").display())?;
        writeln!(out, "  - {}", ctx.root_join("var/lib/cordtui").display())?;
        writeln!(out, "  - system user/group cordtui")?;

        if !ctx.stdin_is_tty {
            bail!("--purge in non-interactive mode requires explicit `--yes` confirmation");
        }

        write!(out, "Confirm permanent deletion? [y/N] ")?;
        out.flush()?;
        let mut answer = String::new();
        let _ = input.read_line(&mut answer)?;
        match answer.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => {}
            _ => {
                writeln!(out, "[INFO] Uninstall cancelled.")?;
                return Ok(());
            }
        }
    }

    writeln!(
        out,
        "[INFO] Starting uninstall (mode=system, purge={}, keep_concord={})",
        args.purge, args.keep_concord
    )?;

    uninstall_system(args, ctx, out)?;

    if args.dry_run {
        writeln!(
            out,
            "[INFO] Uninstall dry-run complete (no files were removed)."
        )?;
    } else {
        writeln!(out, "[INFO] cordtui uninstall complete.")?;
    }
    Ok(())
}

fn uninstall_system(args: &UninstallArgs, ctx: &ManageContext, out: &mut dyn Write) -> Result<()> {
    let install = ctx.root_join("usr/local/bin");
    let _lock = if !args.dry_run && install.is_dir() {
        let file = File::open(&install)?;
        rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)
            .context("upgrade in progress, retry uninstall later")?;
        if install.join(".cordtui-upgrade.json").try_exists()? {
            bail!("recover interrupted upgrade with cordtui upgrade before uninstalling");
        }
        Some(file)
    } else {
        None
    };
    let has_systemctl = find_in_path("systemctl").is_some();
    let systemd_active = ctx.is_system_root() && Path::new("/run/systemd/system").is_dir();

    if has_systemctl {
        if args.dry_run {
            writeln!(
                out,
                "[DRY-RUN] systemctl disable --now {}",
                SYSTEMD_UNITS.join(" ")
            )?;
        } else if systemd_active {
            for unit in SYSTEMD_UNITS {
                let _ = Command::new("systemctl")
                    .args(["disable", "--now", unit])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            writeln!(
                out,
                "[INFO] Stopped and disabled systemd units (if present)."
            )?;
        } else {
            writeln!(
                out,
                "[WARN] systemd is not running as PID 1; skipping systemctl disable --now."
            )?;
        }
    }

    for unit in SYSTEMD_UNITS {
        let unit_path = ctx.root_join(&format!("etc/systemd/system/{unit}"));
        remove_path_if_exists(&unit_path, args.dry_run, out)?;
    }

    if has_systemctl {
        if args.dry_run {
            writeln!(out, "[DRY-RUN] systemctl daemon-reload")?;
            writeln!(out, "[DRY-RUN] systemctl reset-failed")?;
        } else if systemd_active {
            let _ = Command::new("systemctl").arg("daemon-reload").status();
            let _ = Command::new("systemctl")
                .arg("reset-failed")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            writeln!(out, "[INFO] Reloaded systemd daemon.")?;
        }
    }

    let cordtui_bin = ctx.root_join("usr/local/bin/cordtui");
    remove_path_if_exists(&cordtui_bin, args.dry_run, out)?;
    for name in ["cordtui.release.json", "cordd.release.json"] {
        remove_path_if_exists(
            &ctx.root_join("usr/local/bin").join(name),
            args.dry_run,
            out,
        )?;
    }
    let cordd_bin = ctx.root_join("usr/local/bin/cordd");
    remove_path_if_exists(&cordd_bin, args.dry_run, out)?;
    if let Some(exe) = &ctx.current_exe {
        if exe != &cordtui_bin
            && exe.starts_with(ctx.root_join("usr/local/bin"))
            && exe.file_name().and_then(|n| n.to_str()) == Some("cordtui")
        {
            remove_path_if_exists(exe, args.dry_run, out)?;
        }
    }

    let concord_bin = ctx.root_join("usr/local/bin/concord");
    let concord_opt = ctx.root_join("opt/concord");
    if args.keep_concord {
        writeln!(
            out,
            "[INFO] --keep-concord specified; preserving {} and {}.",
            concord_bin.display(),
            concord_opt.display()
        )?;
    } else {
        remove_path_if_exists(&concord_bin, args.dry_run, out)?;
        remove_path_if_exists(&concord_opt, args.dry_run, out)?;
    }

    let etc_dir = ctx.root_join("etc/cordtui");
    let var_dir = ctx.root_join("var/lib/cordtui");
    // 卸载时始终移除系统级代理文件与系统级 Bash 同步钩子，防止留下失效代理环境变量影响主机网络。
    for proxy_file in crate::sysproxy::system_proxy_file_paths(&ctx.root) {
        remove_path_if_exists(&proxy_file, args.dry_run, out)?;
    }
    remove_path_if_exists(
        &crate::sysproxy::system_hook_file_path(&ctx.root),
        args.dry_run,
        out,
    )?;
    let hook_ctx = crate::sysproxy::SysProxyContext {
        root: ctx.root.clone(),
        home: ctx.home.clone(),
        xdg_config_home: ctx.xdg_config_home.clone(),
        euid: ctx.euid,
        force_scope: Some(crate::sysproxy::SysProxyScope::System),
        sync_desktop_proxy: false,
    };
    if crate::sysproxy::detect_user_bashrc_hook(&hook_ctx) {
        if args.purge {
            if args.dry_run {
                writeln!(out, "[DRY-RUN] remove cordtui sysproxy hook from ~/.bashrc")?;
            } else {
                match crate::sysproxy::uninstall_shell_hook(&hook_ctx) {
                    Ok((path, true)) => {
                        writeln!(out, "[INFO] Removed sysproxy hook from {}", path.display())?;
                    }
                    Ok((_, false)) => {}
                    Err(err) => {
                        writeln!(out, "[WARN] Could not remove sysproxy hook: {err}")?;
                    }
                }
            }
        } else {
            writeln!(
                out,
                "[INFO] Detected cordtui sysproxy hook in ~/.bashrc; run `cordtui sysproxy uninstall-hook` or pass --purge to remove it."
            )?;
        }
    }
    if args.purge {
        remove_path_if_exists(&etc_dir, args.dry_run, out)?;
        remove_path_if_exists(&var_dir, args.dry_run, out)?;
        // 清理当前执行用户（如 root）在系统模式下运行 TUI 产生的日志状态目录。
        if let Ok(user_state_dir) = ctx.user_state_dir() {
            if user_state_dir != var_dir {
                remove_path_if_exists(&user_state_dir, args.dry_run, out)?;
            }
        }

        if args.dry_run {
            writeln!(
                out,
                "[DRY-RUN] userdel cordtui && groupdel cordtui (if present)"
            )?;
        } else if ctx.is_system_root() {
            if user_exists("cordtui") {
                match Command::new("userdel").arg("cordtui").status() {
                    Ok(s) if s.success() => writeln!(out, "[INFO] Removed system user: cordtui")?,
                    _ => writeln!(
                        out,
                        "[WARN] Could not remove system user 'cordtui'; ensure no processes remain and run `userdel cordtui`."
                    )?,
                }
            }
            if group_exists("cordtui") {
                match Command::new("groupdel").arg("cordtui").status() {
                    Ok(s) if s.success() => writeln!(out, "[INFO] Removed system group: cordtui")?,
                    _ => writeln!(
                        out,
                        "[WARN] Could not remove system group 'cordtui'; run `groupdel cordtui` manually if needed."
                    )?,
                }
            }
        }
    } else {
        writeln!(
            out,
            "[INFO] --purge not set; preserving configuration and data:"
        )?;
        writeln!(out, "  - {}", etc_dir.display())?;
        writeln!(out, "  - {}", var_dir.display())?;
        writeln!(out, "  - system user/group cordtui")?;
        writeln!(out, "[INFO] Re-run with --purge to remove everything.")?;
    }

    Ok(())
}

fn remove_path_if_exists(target: &Path, dry_run: bool, out: &mut dyn Write) -> Result<()> {
    validate_safe_removal_path(target)?;
    if dry_run {
        writeln!(out, "[DRY-RUN] rm -rf {}", target.display())?;
        return Ok(());
    }
    let Ok(meta) = fs::symlink_metadata(target) else {
        return Ok(());
    };
    let result = if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(target)
    } else {
        fs::remove_file(target)
    };
    if let Err(err) = result {
        return Err(permission_hint(err, target, "uninstall"));
    }
    writeln!(out, "[INFO] Removed: {}", target.display())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Release 解析、下载、校验与原子替换工具
// ---------------------------------------------------------------------------

fn render_alpine_wrapper(loader: &Path, lib_dir: &Path, bin_dir: &Path) -> String {
    let lib_path = format!("{}:{}", lib_dir.display(), bin_dir.display());
    let concord_bin = bin_dir.join("concord");
    format!(
        "#!/usr/bin/env bash\nexec {} --library-path {} {} \"$@\"\n",
        shell_single_quote(&loader.to_string_lossy()),
        shell_single_quote(&lib_path),
        shell_single_quote(&concord_bin.to_string_lossy()),
    )
}

fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

fn curl_api_json(url: &str, dest: &Path, github_token: Option<&str>) -> Result<()> {
    let mut cmd = Command::new("curl");
    cmd.arg("-q");
    if url.starts_with("https://") {
        cmd.args(["--proto", "=https"]);
    }
    cmd.args([
        "--max-time",
        "20",
        "--max-filesize",
        "1048576",
        "-fsSL",
        "--connect-timeout",
        "15",
        "--retry",
        "2",
        "--retry-delay",
        "1",
        "-H",
        "Accept: application/vnd.github+json",
        "-A",
        "cordtui-cli",
    ]);
    cmd.arg(url).arg("-o").arg(dest);
    let output = run_curl_with_optional_token(cmd, github_token)?;
    if !output.status.success() {
        bail!(
            "release metadata request failed for {url} (exit {})",
            output.status.code().unwrap_or(-1)
        );
    }
    Ok(())
}

fn curl_download(url: &str, dest: &Path, github_token: Option<&str>) -> Result<()> {
    let mut cmd = Command::new("curl");
    cmd.arg("-q");
    if url.starts_with("https://") {
        cmd.args(["--proto", "=https"]);
    }
    cmd.args([
        "--max-time",
        "180",
        "-fsSL",
        "--connect-timeout",
        "15",
        "--retry",
        "2",
        "--retry-delay",
        "1",
        "-A",
        "cordtui-cli",
    ]);
    cmd.arg(url).arg("-o").arg(dest);
    let output = run_curl_with_optional_token(cmd, github_token)?;
    if !output.status.success() {
        bail!(
            "download failed (curl exit {})",
            output.status.code().unwrap_or(-1)
        );
    }
    Ok(())
}

/// 通过标准输入 `-H @-` 传递 `Authorization` 头，避免 `GITHUB_TOKEN` 短时暴露在进程 argv 中。
fn run_curl_with_optional_token(mut cmd: Command, github_token: Option<&str>) -> Result<Output> {
    let Some(token) = github_token.filter(|t| !t.is_empty()) else {
        return cmd.output().context("failed to execute curl");
    };
    if token.contains('\r') || token.contains('\n') {
        bail!("GITHUB_TOKEN must not contain newline characters");
    }
    cmd.args(["-H", "@-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().context("failed to spawn curl")?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "Authorization: Bearer {token}")
            .context("failed to write authorization header to curl stdin")?;
    }
    child.wait_with_output().context("failed to wait for curl")
}

fn resolve_redirect_tag(latest_url: &str) -> Result<String> {
    let output = Command::new("curl")
        .args([
            "-q",
            "--max-time",
            "20",
            "-fsSL",
            "--connect-timeout",
            "15",
            "-A",
            "cordtui-cli",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            latest_url,
        ])
        .output()
        .context("failed to execute curl for redirect lookup")?;
    if !output.status.success() {
        bail!("failed to resolve latest release redirect from {latest_url}");
    }
    let eff = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let base = latest_url
        .strip_suffix("/latest")
        .context("invalid latest URL")?;
    let Some(tail) = eff.strip_prefix(&format!("{base}/tag/")) else {
        bail!("unexpected redirect target when resolving latest release: {eff}");
    };
    let tag = tail
        .split(['?', '#'])
        .next()
        .unwrap_or(tail)
        .replace("%2B", "+")
        .replace("%2b", "+");
    validate_tag(&tag)?;
    Ok(tag)
}

fn verify_sha256(file_path: &Path, asset_name: &str, sums_file: &Path) -> Result<()> {
    let sums_raw = fs::read_to_string(sums_file)
        .with_context(|| format!("failed to read SHA256SUMS file '{}'", sums_file.display()))?;
    let expected = find_sha256_entry(&sums_raw, asset_name).ok_or_else(|| {
        anyhow::anyhow!("SHA256SUMS does not contain an entry for '{asset_name}'")
    })?;
    let actual = compute_sha256(file_path)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        bail!("SHA256 mismatch for '{asset_name}': expected {expected}, actual {actual}");
    }
    Ok(())
}

pub(crate) fn find_sha256_entry(sums_raw: &str, asset_name: &str) -> Option<String> {
    let mut found = None;
    for line in sums_raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(raw_name) = parts.next() else {
            continue;
        };
        let normalized = raw_name.trim_start_matches('*').trim_start_matches("./");
        if normalized == asset_name {
            if found.is_some() || !is_hex_sha256(hash) || parts.next().is_some() {
                return None;
            }
            found = Some(hash.to_ascii_lowercase());
        }
    }
    found
}

fn compute_sha256(path: &Path) -> Result<String> {
    let (tool, args): (&str, &[&str]) = if find_in_path("sha256sum").is_some() {
        ("sha256sum", &[])
    } else if find_in_path("shasum").is_some() {
        ("shasum", &["-a", "256"])
    } else {
        bail!("missing SHA256 tool: install 'sha256sum' or 'shasum'");
    };
    let output = Command::new(tool)
        .args(args)
        .arg(path)
        .output()
        .with_context(|| format!("failed to execute {tool}"))?;
    if !output.status.success() {
        bail!("{tool} failed for '{}'", path.display());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let hash = stdout.split_whitespace().next().unwrap_or("");
    if !is_hex_sha256(hash) {
        bail!("unexpected {tool} output for '{}'", path.display());
    }
    Ok(hash.to_ascii_lowercase())
}

fn is_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn ensure_sha256_tool() -> Result<()> {
    if find_in_path("sha256sum").is_some() || find_in_path("shasum").is_some() {
        Ok(())
    } else {
        bail!("missing SHA256 tool: please install 'sha256sum' or 'shasum'")
    }
}

fn extract_tar_gz(tarball: &Path, dest: &Path) -> Result<()> {
    let output = Command::new("tar")
        .args(["--no-same-owner", "--no-same-permissions", "-xzf"])
        .arg(tarball)
        .arg("-C")
        .arg(dest)
        .output()
        .context("failed to execute tar")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "failed to extract '{}': {}",
            tarball.display(),
            stderr.trim()
        );
    }
    Ok(())
}

fn extract_apk_tar_gz(tarball: &Path, dest: &Path) -> Result<()> {
    let mut cmd = Command::new("tar");
    if let Ok(help) = Command::new("tar").arg("--help").output() {
        let txt = format!(
            "{}{}",
            String::from_utf8_lossy(&help.stdout),
            String::from_utf8_lossy(&help.stderr)
        );
        if txt.contains("--warning") {
            cmd.arg("--warning=no-unknown-keyword");
        }
    }
    let output = cmd
        .arg("-xzf")
        .arg(tarball)
        .arg("-C")
        .arg(dest)
        .output()
        .context("failed to execute tar for APK")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "failed to extract APK '{}': {}",
            tarball.display(),
            stderr.trim()
        );
    }
    Ok(())
}

fn find_binary_in_dir(dir: &Path, name: &str, max_depth: usize) -> Result<Option<PathBuf>> {
    if max_depth == 0 {
        return Ok(None);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_file() && path.file_name().and_then(|n| n.to_str()) == Some(name) {
            return Ok(Some(path));
        }
        if meta.file_type().is_dir() {
            if let Some(found) = find_binary_in_dir(&path, name, max_depth - 1)? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

fn copy_file_synced(src: &Path, dest: &Path) -> io::Result<()> {
    let mut src_file = File::open(src)?;
    let mut dst_file = File::create(dest)?;
    let mut buf = [0_u8; 32 * 1024];
    loop {
        let n = src_file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst_file.write_all(&buf[..n])?;
    }
    dst_file.sync_all()
}

// 仅复制受管的程序与运行库。管理员的 umask 可能让解包目录仅限 root 访问，
// 服务账号需要读取库并执行程序。外层暂存目录与原文件的权限保持不变。
fn copy_runtime_tree(src: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    fs::set_permissions(dest, fs::Permissions::from_mode(0o755))?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dest.join(entry.file_name());
        let meta = fs::symlink_metadata(&src_path)?;
        if meta.file_type().is_dir() {
            copy_runtime_tree(&src_path, &dst_path)?;
        } else if meta.file_type().is_symlink() {
            let link_target = fs::read_link(&src_path)?;
            std::os::unix::fs::symlink(link_target, &dst_path)?;
        } else if meta.is_file() {
            copy_file_synced(&src_path, &dst_path)?;
            let mode = if meta.permissions().mode() & 0o111 != 0 {
                0o755
            } else {
                0o644
            };
            fs::set_permissions(&dst_path, fs::Permissions::from_mode(mode))?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected runtime file type",
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 参数合法性校验（防注入 / 路径穿越 / 误删根目录）
// ---------------------------------------------------------------------------

pub fn validate_repo(repo: &str) -> Result<()> {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        bail!("invalid repository '{repo}': expected 'owner/name'");
    };
    for seg in [owner, name] {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || !seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            bail!("invalid repository segment '{seg}' in '{repo}'");
        }
    }
    Ok(())
}

pub fn validate_tag(tag: &str) -> Result<()> {
    if tag.is_empty()
        || tag.starts_with('.')
        || tag.starts_with('-')
        || tag.contains("..")
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    {
        bail!("invalid version tag '{tag}'");
    }
    Ok(())
}

pub fn validate_asset_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.starts_with('.')
        || name.starts_with('-')
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    {
        bail!("invalid asset filename '{name}'");
    }
    Ok(())
}

fn validate_base_url(url: &str) -> Result<()> {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        bail!("invalid release base URL: must start with http:// or https://");
    }
    Ok(())
}

fn validate_safe_removal_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || path == Path::new("/") {
        bail!("refusing to remove unsafe path '{}'", path.display());
    }
    let normal_count = path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    if normal_count == 0 {
        bail!(
            "refusing to remove unsafe root-like path '{}'",
            path.display()
        );
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!(
            "refusing to remove path containing '..': '{}'",
            path.display()
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 平台探测与辅助函数
// ---------------------------------------------------------------------------

pub(crate) fn url_encode_tag(tag: &str) -> String {
    tag.replace('%', "%25")
        .replace('+', "%2B")
        .replace(' ', "%20")
}

fn normalize_arch(raw: &str) -> Result<&'static str> {
    match raw {
        "x86_64" | "amd64" => Ok("x86_64"),
        "aarch64" | "arm64" => Ok("aarch64"),
        other => bail!("unsupported CPU architecture '{other}' (expected x86_64 or aarch64)"),
    }
}

fn detect_arch_raw() -> String {
    if let Ok(out) = Command::new("uname").arg("-m").output() {
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout).trim().to_owned();
        }
    }
    env::consts::ARCH.to_owned()
}

fn detect_glibc_version() -> Option<(u32, u32)> {
    let output = Command::new("ldd").arg("--version").output().ok()?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let first = text.lines().next()?;
    parse_glibc_version_line(first)
}

fn parse_glibc_version_line(line: &str) -> Option<(u32, u32)> {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("glibc") && !lower.contains("gnu libc") {
        return None;
    }
    extract_major_minor(line)
}

fn extract_major_minor(text: &str) -> Option<(u32, u32)> {
    let mut last: Option<(u32, u32)> = None;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'.' {
                let maj_str = &text[start..i];
                i += 1;
                let min_start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i > min_start {
                    if let (Ok(maj), Ok(min)) =
                        (maj_str.parse::<u32>(), text[min_start..i].parse::<u32>())
                    {
                        last = Some((maj, min));
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    last
}

fn probe_binary_version(bin: &Path) -> Option<String> {
    let output = Command::new("timeout")
        .arg("10")
        .arg(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    first_non_empty_line(&output)
}

fn first_non_empty_line(output: &Output) -> Option<String> {
    let combined = if !output.stdout.is_empty() {
        String::from_utf8_lossy(&output.stdout)
    } else {
        String::from_utf8_lossy(&output.stderr)
    };
    combined
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(ToOwned::to_owned)
}

fn extract_version_token(version_line: &str) -> Option<String> {
    for part in version_line.split_whitespace() {
        let cleaned = part.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';'));
        if cleaned.chars().any(|c| c.is_ascii_digit()) && cleaned.contains('.') {
            let stripped = cleaned
                .trim_start_matches("concord-")
                .trim_start_matches("cordtui-");
            return Some(stripped.to_owned());
        }
    }
    None
}

fn versions_equal(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> &str {
        s.trim().trim_start_matches('v').trim_start_matches('V')
    }
    norm(a) == norm(b)
}

fn display_tag(ver: &str) -> String {
    let trimmed = ver.trim();
    if trimmed.starts_with('v') || trimmed.starts_with('V') {
        trimmed.to_owned()
    } else {
        format!("v{trimmed}")
    }
}

pub(crate) fn detect_euid() -> u32 {
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(euid_str) = rest.split_whitespace().nth(1) {
                    if let Ok(uid) = euid_str.parse::<u32>() {
                        return uid;
                    }
                }
            }
        }
    }
    if let Ok(out) = Command::new("id").arg("-u").output() {
        if out.status.success() {
            if let Ok(uid) = String::from_utf8_lossy(&out.stdout).trim().parse::<u32>() {
                return uid;
            }
        }
    }
    u32::MAX
}

fn user_exists(name: &str) -> bool {
    Command::new("id")
        .args(["-u", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn group_exists(name: &str) -> bool {
    Command::new("getent")
        .args(["group", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub(crate) fn find_in_path(cmd: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(cmd);
        if candidate.is_file() {
            if let Ok(meta) = fs::metadata(&candidate) {
                if meta.permissions().mode() & 0o111 != 0 {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn require_cmd(cmd: &str) -> Result<()> {
    if find_in_path(cmd).is_some() {
        Ok(())
    } else {
        bail!("missing required command '{cmd}'; please install it and retry")
    }
}

fn permission_hint(err: io::Error, target: &Path, subcommand: &str) -> anyhow::Error {
    if err.kind() == io::ErrorKind::PermissionDenied {
        anyhow::anyhow!(
            "permission denied for '{}': please re-run with `sudo cordtui {subcommand}`",
            target.display()
        )
    } else {
        anyhow::anyhow!("I/O error on '{}': {err}", target.display())
    }
}

fn non_empty_env_string(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn non_empty_env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_repo_tag_asset_and_removal_path() {
        assert!(validate_repo("Hero2633/cordtui").is_ok());
        assert!(validate_repo("concord-net/concord").is_ok());
        assert!(validate_repo("../evil").is_err());
        assert!(validate_repo("a/b/c").is_err());
        assert!(validate_repo("owner/name;rm -rf /").is_err());
        assert!(validate_repo("owner/..").is_err());

        assert!(validate_tag("v0.2.0").is_ok());
        assert!(validate_tag("v0.9.1+build.1").is_ok());
        assert!(validate_tag("../v1").is_err());
        assert!(validate_tag("v1;id").is_err());
        assert!(validate_tag("-v1").is_err());
        assert!(validate_tag("").is_err());

        assert!(validate_asset_name("cordtui-v0.2.0-x86_64-unknown-linux-musl.tar.gz").is_ok());
        assert!(validate_asset_name("../cordtui.tar.gz").is_err());
        assert!(validate_asset_name("a/b.tar.gz").is_err());
        assert!(validate_asset_name("").is_err());

        assert!(validate_safe_removal_path(Path::new("/")).is_err());
        assert!(validate_safe_removal_path(Path::new("")).is_err());
        assert!(validate_safe_removal_path(Path::new("/etc/../etc/cordtui")).is_err());
        assert!(validate_safe_removal_path(Path::new("/etc/cordtui")).is_ok());
    }

    #[test]
    fn parse_sha256_glibc_and_alpine_index() {
        let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  *./cordtui-v1.2.3-x86_64-unknown-linux-musl.tar.gz\n";
        assert_eq!(
            find_sha256_entry(sums, "cordtui-v1.2.3-x86_64-unknown-linux-musl.tar.gz").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            parse_glibc_version_line("ldd (Ubuntu GLIBC 2.39-0ubuntu8) 2.39"),
            Some((2, 39))
        );
        assert_eq!(
            parse_glibc_version_line("ldd (Debian GLIBC 2.36-9) 2.36"),
            Some((2, 36))
        );
        assert_eq!(parse_glibc_version_line("musl libc (x86_64)"), None);

        let idx = "P:musl\nV:1.2.5-r9\n\nP:other\nV:1.0\n\nP:libgcc\nV:14.2.0-r4\n\nP:libstdc++\nV:14.2.0-r4\n";
        assert_eq!(
            parse_alpine_runtime_packages(idx),
            vec![
                "musl-1.2.5-r9.apk",
                "libgcc-14.2.0-r4.apk",
                "libstdc++-14.2.0-r4.apk"
            ]
        );

        assert!(versions_equal("v0.1.0", "0.1.0"));
        assert!(!versions_equal("v0.2.0", "0.1.0"));
        assert_eq!(
            extract_version_token("concord 0.9.1+abc"),
            Some("0.9.1+abc".to_owned())
        );
        assert_eq!(
            extract_version_token("cordtui 0.1.0"),
            Some("0.1.0".to_owned())
        );
    }

    #[test]
    fn alpine_wrapper_uses_single_quote_escaping_and_token_rejects_newlines() {
        let wrapper = render_alpine_wrapper(
            Path::new("/opt/concord's/lib/ld-musl-x86_64.so.1"),
            Path::new("/opt/concord's/lib"),
            Path::new("/opt/concord's/bin"),
        );
        assert_eq!(
            wrapper,
            "#!/usr/bin/env bash\nexec '/opt/concord'\\''s/lib/ld-musl-x86_64.so.1' --library-path '/opt/concord'\\''s/lib:/opt/concord'\\''s/bin' '/opt/concord'\\''s/bin/concord' \"$@\"\n"
        );

        let err = run_curl_with_optional_token(Command::new("curl"), Some("bad\ntoken"))
            .expect_err("newline token must be rejected");
        assert!(!err.to_string().contains("bad"));
        assert!(err.to_string().contains("newline"));
    }
}
