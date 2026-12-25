//! 自管理子命令实现：`cordtui upgrade` 与 `cordtui uninstall`。
//!
//! 设计原则：
//! - 与 `scripts/install.sh` 同源，复用系统工具（`curl` / `tar` / `sha256sum` / `systemctl`），零新增 crates.io 依赖；
//! - 所有外部命令均通过 `Command::arg` 数组传参，严禁拼接 shell 字符串；
//! - 对 repo / tag / 资产文件名 / 删除路径做严格合法性校验，防止路径穿越、命令注入与误删根目录；
//! - 二进制替换前必须在目标同级目录通过 `--version` 冒烟验证，再执行 POSIX 原子 `rename`；
//! - 所有输出与错误均经 `sanitize::redact_text` 脱敏，绝不泄露 `GITHUB_TOKEN` 或 URL 凭据/查询参数。

use std::collections::HashSet;
use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

use crate::cli::{UninstallArgs, UninstallModeArg, UpgradeArgs};
use crate::sanitize::redact_text;

pub const DEFAULT_CORDTUI_REPO: &str = "Hero2633/cordtui";
pub const DEFAULT_CONCORD_REPO: &str = "concord-net/concord";
pub const DEFAULT_ALPINE_BRANCH: &str = "v3.21";
pub const DEFAULT_ALPINE_MIRROR: &str = "https://dl-cdn.alpinelinux.org/alpine";
const MIN_CONCORD_GNU_GLIBC: (u32, u32) = (2, 39);

const SYSTEMD_UNITS: [&str; 4] = [
    "cordtui-update.timer",
    "cordtui-update.service",
    "cordd.service",
    "concord.service",
];

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 临时目录/文件守卫，确保失败路径自动清理且不留垃圾。
struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Result<Self> {
        let base = env::temp_dir();
        let pid = std::process::id();
        for _ in 0..32 {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = base.join(format!("cordtui-{prefix}-{pid}-{seq}"));
            match fs::create_dir(&candidate) {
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

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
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

    fn user_cfg_dir(&self) -> Result<PathBuf> {
        let base = match (&self.xdg_config_home, &self.home) {
            (Some(xdg), _) => xdg.clone(),
            (None, Some(home)) => home.join(".config"),
            (None, None) => {
                bail!("cannot resolve user config directory: HOME and XDG_CONFIG_HOME are unset")
            }
        };
        Ok(base.join("cordtui"))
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

    fn user_data_dir(&self) -> Result<PathBuf> {
        let base = match (&self.xdg_data_home, &self.home) {
            (Some(xdg), _) => xdg.clone(),
            (None, Some(home)) => home.join(".local").join("share"),
            (None, None) => {
                bail!("cannot resolve user data directory: HOME and XDG_DATA_HOME are unset")
            }
        };
        Ok(base.join("cordtui"))
    }

    fn user_bin_dir(&self) -> Result<PathBuf> {
        let Some(home) = &self.home else {
            bail!("cannot resolve user bin directory: HOME is unset");
        };
        Ok(home.join(".local").join("bin"))
    }

    fn is_system_root(&self) -> bool {
        self.root == Path::new("/")
    }
}

/// 部署模式（内部使用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetMode {
    System,
    User,
}

impl TargetMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
        }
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
    let res = run_upgrade(args, configured_concord_bin, ctx, out);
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

fn run_upgrade(
    args: &UpgradeArgs,
    configured_concord_bin: Option<&Path>,
    ctx: &ManageContext,
    out: &mut dyn Write,
) -> Result<()> {
    if args.cordtui_only && args.concord_only {
        bail!("--cordtui-only and --concord-only cannot be used together");
    }

    let arch = normalize_arch(&ctx.arch)?;

    let cordtui_repo = args
        .repo
        .as_deref()
        .or(ctx.cordtui_repo_env.as_deref())
        .unwrap_or(DEFAULT_CORDTUI_REPO);
    validate_repo(cordtui_repo)?;

    let concord_repo = args
        .concord_repo
        .as_deref()
        .or(ctx.concord_repo_env.as_deref())
        .unwrap_or(DEFAULT_CONCORD_REPO);
    validate_repo(concord_repo)?;

    if let Some(tag) = args.version.as_deref() {
        validate_tag(tag)?;
    }
    if let Some(tag) = args.concord_version.as_deref() {
        validate_tag(tag)?;
    }

    if let Some(base) = ctx.cordtui_release_base_url.as_deref() {
        validate_base_url(base)?;
    }
    if let Some(base) = ctx.concord_release_base_url.as_deref() {
        validate_base_url(base)?;
    }

    let current_exe = match &ctx.current_exe {
        Some(path) => path.clone(),
        None => bail!("cannot determine current cordtui executable path"),
    };
    let mode = infer_upgrade_mode(&current_exe, configured_concord_bin, ctx);

    writeln!(
        out,
        "Upgrade target: arch={arch}, mode={}, dry_run={}",
        mode.as_str(),
        args.dry_run
    )?;

    let mut summary: Vec<String> = Vec::new();

    if !args.concord_only {
        let msg = upgrade_cordtui(args, ctx, arch, cordtui_repo, mode, &current_exe, out)?;
        summary.push(format!("cordtui: {msg}"));
    }

    if !args.cordtui_only {
        let concord_entry = resolve_concord_bin(
            args.concord_bin.as_deref(),
            configured_concord_bin,
            mode,
            ctx,
        );
        let msg = upgrade_concord(args, ctx, arch, concord_repo, mode, &concord_entry, out)?;
        summary.push(format!("concord: {msg}"));
    }

    writeln!(out, "\nUpgrade summary:")?;
    for line in summary {
        writeln!(out, "  - {line}")?;
    }
    Ok(())
}

fn infer_upgrade_mode(
    current_exe: &Path,
    configured_concord_bin: Option<&Path>,
    ctx: &ManageContext,
) -> TargetMode {
    let sys_cordtui = ctx.root_join("usr/local/bin/cordtui");
    let sys_concord = ctx.root_join("usr/local/bin/concord");
    let sys_service = ctx.root_join("etc/systemd/system/concord.service");
    let sys_cordd_service = ctx.root_join("etc/systemd/system/cordd.service");

    if current_exe == sys_cordtui
        || current_exe.starts_with(ctx.root_join("usr/local/bin"))
        || current_exe.starts_with(ctx.root_join("usr/bin"))
        || configured_concord_bin.is_some_and(|p| p == sys_concord)
        || sys_service.exists()
        || sys_cordd_service.exists()
    {
        TargetMode::System
    } else {
        TargetMode::User
    }
}

fn resolve_concord_bin(
    cli_bin: Option<&Path>,
    cfg_bin: Option<&Path>,
    mode: TargetMode,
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
    match mode {
        TargetMode::System => ctx.root_join("usr/local/bin/concord"),
        TargetMode::User => {
            if let Ok(bin_dir) = ctx.user_bin_dir() {
                let candidate = bin_dir.join("concord");
                if candidate.exists() {
                    return candidate;
                }
            }
            if let Some(found) = find_in_path("concord") {
                return found;
            }
            ctx.user_bin_dir()
                .map(|dir| dir.join("concord"))
                .unwrap_or_else(|_| PathBuf::from("concord"))
        }
    }
}

fn infer_concord_root(
    concord_entry: &Path,
    mode: TargetMode,
    ctx: &ManageContext,
) -> Option<PathBuf> {
    if let Ok(target) = fs::read_link(concord_entry) {
        let resolved = if target.is_absolute() {
            target
        } else {
            concord_entry
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(target)
        };
        if resolved.file_name().and_then(|n| n.to_str()) == Some("concord")
            && resolved
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                == Some("bin")
        {
            return resolved
                .parent()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf);
        }
    }

    if concord_entry == ctx.root_join("usr/local/bin/concord") {
        return Some(ctx.root_join("opt/concord"));
    }
    if mode == TargetMode::User {
        if let (Ok(bin_dir), Ok(data_dir)) = (ctx.user_bin_dir(), ctx.user_data_dir()) {
            if concord_entry == bin_dir.join("concord") {
                return Some(data_dir.join("concord"));
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
struct ReleaseInfo {
    tag: String,
    musl_url: Option<String>,
    gnu_url: Option<String>,
    sums_file: Option<PathBuf>,
}

fn upgrade_cordtui(
    args: &UpgradeArgs,
    ctx: &ManageContext,
    arch: &str,
    repo: &str,
    mode: TargetMode,
    current_exe: &Path,
    out: &mut dyn Write,
) -> Result<String> {
    let current_ver = ctx.cordtui_version.trim();
    if args.dry_run {
        writeln!(
            out,
            "[DRY-RUN] cordtui: current=v{current_ver}, repo={repo}, target={}, dest={}, prefer={arch}-unknown-linux-musl (fallback gnu)",
            args.version.as_deref().unwrap_or("latest"),
            current_exe.display()
        )?;
        writeln!(
            out,
            "[DRY-RUN] cordtui: would download tarball + SHA256SUMS, verify SHA256, smoke-test `--version`, and atomically rename into place"
        )?;
        return Ok(format!(
            "dry-run (current=v{current_ver}, target={})",
            args.version.as_deref().unwrap_or("latest")
        ));
    }

    require_cmd("curl")?;
    require_cmd("tar")?;
    ensure_sha256_tool()?;

    let tmp = TempDirGuard::new("upgrade-cordtui")?;
    let release = resolve_release(
        repo,
        args.version.as_deref(),
        "cordtui",
        arch,
        ctx.cordtui_release_base_url.as_deref(),
        ctx.github_token.as_deref(),
        tmp.path(),
        "cordtui",
    )?;
    validate_tag(&release.tag)?;

    if versions_equal(&release.tag, current_ver) {
        let msg = format!("already up to date ({})", display_tag(&release.tag));
        writeln!(out, "[INFO] cordtui: {msg}")?;
        return Ok(msg);
    }

    let chosen_url = match (&release.musl_url, &release.gnu_url) {
        (Some(url), _) => url.as_str(),
        (None, Some(url)) => {
            writeln!(
                out,
                "[WARN] cordtui release {} has no musl asset for {arch}, falling back to gnu",
                release.tag
            )?;
            url.as_str()
        }
        (None, None) => {
            bail!(
                "no cordtui tarball found for architecture '{arch}' in release '{}'",
                release.tag
            );
        }
    };

    let sums_file = release.sums_file.as_deref().ok_or_else(|| {
        anyhow::anyhow!(
            "release '{}' for '{repo}' did not provide SHA256SUMS; refusing unverified upgrade",
            release.tag
        )
    })?;

    let asset_name = extract_asset_name(chosen_url)?;
    validate_asset_name(&asset_name)?;
    let tarball = tmp.path().join(&asset_name);

    writeln!(
        out,
        "[INFO] Downloading cordtui {} ({asset_name})...",
        release.tag
    )?;
    curl_download(chosen_url, &tarball, ctx.github_token.as_deref())?;
    verify_sha256(&tarball, &asset_name, sums_file)?;
    writeln!(out, "[INFO] SHA256 verified: {asset_name}")?;

    let stage_dir = tmp.path().join("stage");
    fs::create_dir_all(&stage_dir)?;
    extract_tar_gz(&tarball, &stage_dir)?;

    let extracted_bin = find_binary_in_dir(&stage_dir, "cordtui", 2)?.ok_or_else(|| {
        anyhow::anyhow!("archive '{asset_name}' does not contain 'cordtui' binary")
    })?;

    let verified_ver = atomic_replace_binary(&extracted_bin, current_exe, &["--version"])?;
    let mut cordd_note = String::new();
    if let Some(extracted_cordd) = find_binary_in_dir(&stage_dir, "cordd", 2)? {
        if let Some(bin_dir) = current_exe.parent() {
            let cordd_dest = bin_dir.join("cordd");
            let cordd_ver = atomic_replace_binary(&extracted_cordd, &cordd_dest, &["--version"])?;
            let restarted = if mode == TargetMode::System {
                maybe_restart_unit("cordd.service", args.skip_restart, ctx, out)
            } else {
                false
            };
            cordd_note = if restarted {
                format!(", cordd updated ({cordd_ver}, service restarted)")
            } else {
                format!(", cordd updated ({cordd_ver})")
            };
        }
    }
    let msg = format!(
        "upgraded {} -> {} ({}){cordd_note}",
        display_tag(current_ver),
        display_tag(&release.tag),
        verified_ver
    );
    writeln!(out, "[INFO] cordtui: {msg}")?;
    Ok(msg)
}

fn upgrade_concord(
    args: &UpgradeArgs,
    ctx: &ManageContext,
    arch: &str,
    repo: &str,
    mode: TargetMode,
    concord_entry: &Path,
    out: &mut dyn Write,
) -> Result<String> {
    let current_ver_line = probe_binary_version(concord_entry);
    let current_token = current_ver_line.as_deref().and_then(extract_version_token);
    let glibc_ver = detect_glibc_version();

    if args.dry_run {
        let strategy = if glibc_ver.is_some_and(|v| v >= MIN_CONCORD_GNU_GLIBC) {
            "prefer gnu (auto-fallback musl + Alpine isolated runtime if needed)"
        } else {
            "musl (auto-fetch Alpine isolated runtime if needed)"
        };
        writeln!(
            out,
            "[DRY-RUN] concord: current={}, repo={repo}, target={}, dest={}, strategy={strategy}",
            current_ver_line
                .as_deref()
                .unwrap_or("not installed/unknown"),
            args.concord_version.as_deref().unwrap_or("latest"),
            concord_entry.display()
        )?;
        if mode == TargetMode::System && !args.skip_restart {
            writeln!(
                out,
                "[DRY-RUN] concord: would run `systemctl restart concord.service` / `cordd.service` if active"
            )?;
        }
        return Ok(format!(
            "dry-run (current={}, target={})",
            current_token.as_deref().unwrap_or("unknown"),
            args.concord_version.as_deref().unwrap_or("latest")
        ));
    }

    require_cmd("curl")?;
    require_cmd("tar")?;
    ensure_sha256_tool()?;

    let tmp = TempDirGuard::new("upgrade-concord")?;
    let release = resolve_release(
        repo,
        args.concord_version.as_deref(),
        "concord",
        arch,
        ctx.concord_release_base_url.as_deref(),
        ctx.github_token.as_deref(),
        tmp.path(),
        "concord",
    )?;
    validate_tag(&release.tag)?;

    if let Some(cur) = current_token.as_deref() {
        if versions_equal(&release.tag, cur) {
            let msg = format!("already up to date ({})", display_tag(&release.tag));
            writeln!(out, "[INFO] concord: {msg}")?;
            return Ok(msg);
        }
    }

    if release.sums_file.is_none() {
        writeln!(
            out,
            "[WARN] concord release {} did not provide SHA256SUMS; skipping hash verification",
            release.tag
        )?;
    }

    let concord_root = infer_concord_root(concord_entry, mode, ctx);
    let mut verified_ver: Option<String> = None;

    // 新 glibc 环境优先尝试 gnu 包，失败或旧 glibc 自动切换 musl 兼容模式（与 install.sh 一致）。
    if glibc_ver.is_some_and(|v| v >= MIN_CONCORD_GNU_GLIBC) {
        if let Some(gnu_url) = release.gnu_url.as_deref() {
            let asset_name = extract_asset_name(gnu_url)?;
            validate_asset_name(&asset_name)?;
            let tarball = tmp.path().join(&asset_name);
            writeln!(
                out,
                "[INFO] Downloading concord {} gnu ({asset_name})...",
                release.tag
            )?;
            match install_concord_variant(
                gnu_url,
                &asset_name,
                &tarball,
                release.sums_file.as_deref(),
                concord_root.as_deref(),
                concord_entry,
                arch,
                false,
                ctx,
                tmp.path(),
            ) {
                Ok(ver) => {
                    verified_ver = Some(ver);
                }
                Err(err) => {
                    writeln!(
                        out,
                        "[WARN] concord gnu install failed ({err}); falling back to musl mode..."
                    )?;
                }
            }
        }
    }

    if verified_ver.is_none() {
        let musl_url = release.musl_url.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "no concord musl tarball found for architecture '{arch}' in release '{}'",
                release.tag
            )
        })?;
        let asset_name = extract_asset_name(musl_url)?;
        validate_asset_name(&asset_name)?;
        let tarball = tmp.path().join(&asset_name);
        writeln!(
            out,
            "[INFO] Downloading concord {} musl ({asset_name})...",
            release.tag
        )?;
        let ver = install_concord_variant(
            musl_url,
            &asset_name,
            &tarball,
            release.sums_file.as_deref(),
            concord_root.as_deref(),
            concord_entry,
            arch,
            true,
            ctx,
            tmp.path(),
        )?;
        verified_ver = Some(ver);
    }

    let final_ver = verified_ver.unwrap_or_else(|| display_tag(&release.tag));
    let restarted = maybe_restart_concord_service(mode, args.skip_restart, ctx, out);
    let restart_note = if restarted {
        " (service restarted)"
    } else {
        ""
    };
    let prev = current_token.as_deref().unwrap_or("unknown");
    let msg = format!(
        "upgraded {} -> {} ({final_ver}){restart_note}",
        display_tag(prev),
        display_tag(&release.tag)
    );
    writeln!(out, "[INFO] concord: {msg}")?;
    Ok(msg)
}

#[allow(clippy::too_many_arguments)]
fn install_concord_variant(
    url: &str,
    asset_name: &str,
    tarball: &Path,
    sums_file: Option<&Path>,
    concord_root: Option<&Path>,
    concord_entry: &Path,
    arch: &str,
    allow_alpine_runtime: bool,
    ctx: &ManageContext,
    tmp_root: &Path,
) -> Result<String> {
    curl_download(url, tarball, ctx.github_token.as_deref())?;
    if let Some(sums) = sums_file {
        verify_sha256(tarball, asset_name, sums)?;
    }

    let stage_dir = tmp_root.join(if allow_alpine_runtime {
        "concord_stage_musl"
    } else {
        "concord_stage_gnu"
    });
    if stage_dir.exists() {
        fs::remove_dir_all(&stage_dir)?;
    }
    fs::create_dir_all(&stage_dir)?;
    extract_tar_gz(tarball, &stage_dir)?;

    let found_bin = find_binary_in_dir(&stage_dir, "concord", 2)?.ok_or_else(|| {
        anyhow::anyhow!("archive '{asset_name}' does not contain 'concord' binary")
    })?;

    // 无独立 concord_root 时直接原地原子替换单一二进制文件。
    let Some(root) = concord_root else {
        return atomic_replace_binary(&found_bin, concord_entry, &["--version"]);
    };

    let src_dir = found_bin
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid extracted concord path"))?;
    let bin_dir = root.join("bin");
    let lib_dir = root.join("lib");
    fs::create_dir_all(root).map_err(|err| permission_hint(err, root, "upgrade"))?;
    if let Some(parent) = concord_entry.parent() {
        fs::create_dir_all(parent).map_err(|err| permission_hint(err, parent, "upgrade"))?;
    }

    // 先在 root 同级暂存并验证可运行，再原子替换 bin 目录，避免升级失败损坏当前可用内核。
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let staged_bin_dir = root.join(format!(".bin.upgrade.{}.{seq}", std::process::id()));
    let backup_bin_dir = root.join(format!(".bin.backup.{}.{seq}", std::process::id()));
    if staged_bin_dir.exists() {
        let _ = fs::remove_dir_all(&staged_bin_dir);
    }
    copy_dir_recursive(src_dir, &staged_bin_dir)
        .map_err(|err| permission_hint(err, root, "upgrade"))?;
    let staged_exe = staged_bin_dir.join("concord");
    fs::set_permissions(&staged_exe, fs::Permissions::from_mode(0o755))?;

    let direct_smoke = probe_binary_version(&staged_exe);
    let use_alpine_wrapper = if direct_smoke.is_some() {
        false
    } else if allow_alpine_runtime {
        true
    } else {
        let _ = fs::remove_dir_all(&staged_bin_dir);
        bail!("concord gnu binary failed `--version` smoke test");
    };

    let verified_ver = if !use_alpine_wrapper {
        direct_smoke.unwrap_or_default()
    } else {
        let staged_lib_dir = root.join(format!(".lib.upgrade.{}.{seq}", std::process::id()));
        if let Err(err) = fetch_alpine_musl_runtime(
            arch,
            &ctx.alpine_mirror,
            &ctx.alpine_branch,
            &staged_lib_dir,
            tmp_root,
        ) {
            let _ = fs::remove_dir_all(&staged_bin_dir);
            let _ = fs::remove_dir_all(&staged_lib_dir);
            return Err(err);
        }
        let loader_name = format!("ld-musl-{arch}.so.1");
        let staged_loader = staged_lib_dir.join(&loader_name);
        let test_out = Command::new(&staged_loader)
            .arg("--library-path")
            .arg(format!(
                "{}:{}",
                staged_lib_dir.display(),
                staged_bin_dir.display()
            ))
            .arg(&staged_exe)
            .arg("--version")
            .output();
        let ok_ver = match test_out {
            Ok(out) if out.status.success() => first_non_empty_line(&out),
            _ => None,
        };
        let Some(ver) = ok_ver else {
            let _ = fs::remove_dir_all(&staged_bin_dir);
            let _ = fs::remove_dir_all(&staged_lib_dir);
            bail!("concord musl binary with Alpine runtime failed `--version` smoke test");
        };

        // 切换 lib 目录
        let backup_lib_dir = root.join(format!(".lib.backup.{}.{seq}", std::process::id()));
        if lib_dir.exists() {
            fs::rename(&lib_dir, &backup_lib_dir)?;
        }
        if let Err(err) = fs::rename(&staged_lib_dir, &lib_dir) {
            if backup_lib_dir.exists() {
                let _ = fs::rename(&backup_lib_dir, &lib_dir);
            }
            let _ = fs::remove_dir_all(&staged_bin_dir);
            return Err(err.into());
        }
        if backup_lib_dir.exists() {
            let _ = fs::remove_dir_all(&backup_lib_dir);
        }
        ver
    };

    // 原子交换 bin 目录
    if bin_dir.exists() {
        fs::rename(&bin_dir, &backup_bin_dir)
            .map_err(|err| permission_hint(err, &bin_dir, "upgrade"))?;
    }
    if let Err(err) = fs::rename(&staged_bin_dir, &bin_dir) {
        if backup_bin_dir.exists() {
            let _ = fs::rename(&backup_bin_dir, &bin_dir);
        }
        let _ = fs::remove_dir_all(&staged_bin_dir);
        return Err(permission_hint(err, &bin_dir, "upgrade"));
    }
    if backup_bin_dir.exists() {
        let _ = fs::remove_dir_all(&backup_bin_dir);
    }

    if use_alpine_wrapper {
        let loader = lib_dir.join(format!("ld-musl-{arch}.so.1"));
        let wrapper = render_alpine_wrapper(&loader, &lib_dir, &bin_dir);
        atomic_write_executable(concord_entry, wrapper.as_bytes())?;
    } else {
        atomic_symlink(&bin_dir.join("concord"), concord_entry)?;
    }

    Ok(verified_ver)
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
        let _ = extract_apk_tar_gz(&apk_file, &extract_root);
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

fn maybe_restart_unit(
    unit: &str,
    skip_restart: bool,
    ctx: &ManageContext,
    out: &mut dyn Write,
) -> bool {
    if skip_restart || !ctx.is_system_root() {
        return false;
    }
    if find_in_path("systemctl").is_none() || !Path::new("/run/systemd/system").is_dir() {
        return false;
    }
    let active = Command::new("systemctl")
        .args(["is-active", "--quiet", unit])
        .status()
        .is_ok_and(|s| s.success());
    if !active {
        return false;
    }
    match Command::new("systemctl").args(["restart", unit]).status() {
        Ok(s) if s.success() => {
            let _ = writeln!(out, "[INFO] Restarted {unit}");
            true
        }
        _ => {
            let _ = writeln!(
                out,
                "[WARN] Failed to restart {unit} automatically; please run `sudo systemctl restart {unit}`"
            );
            false
        }
    }
}

fn maybe_restart_concord_service(
    mode: TargetMode,
    skip_restart: bool,
    ctx: &ManageContext,
    out: &mut dyn Write,
) -> bool {
    if mode != TargetMode::System {
        return false;
    }
    let restarted_cordd = maybe_restart_unit("cordd.service", skip_restart, ctx, out);
    let restarted_concord = maybe_restart_unit("concord.service", skip_restart, ctx, out);
    restarted_cordd || restarted_concord
}

// ---------------------------------------------------------------------------
// uninstall 实现（完整等价原 scripts/uninstall.sh）
// ---------------------------------------------------------------------------

fn run_uninstall(
    args: &UninstallArgs,
    ctx: &ManageContext,
    out: &mut dyn Write,
    input: &mut dyn BufRead,
) -> Result<()> {
    let mode = resolve_uninstall_mode(args.mode, ctx, out)?;

    if mode == TargetMode::System && ctx.euid != 0 && !args.dry_run && ctx.is_system_root() {
        bail!(
            "uninstalling system deployment requires root privileges; please re-run with `sudo cordtui uninstall` (or pass `--mode user`)"
        );
    }

    if args.purge && !args.dry_run && !args.yes {
        writeln!(
            out,
            "\n[WARNING] --purge will permanently delete the following data:"
        )?;
        match mode {
            TargetMode::System => {
                writeln!(out, "  - {}", ctx.root_join("etc/cordtui").display())?;
                writeln!(out, "  - {}", ctx.root_join("var/lib/cordtui").display())?;
                writeln!(out, "  - system user/group cordtui")?;
            }
            TargetMode::User => {
                writeln!(out, "  - {}", ctx.user_cfg_dir()?.display())?;
                writeln!(out, "  - {}", ctx.user_state_dir()?.display())?;
                if !args.keep_concord {
                    writeln!(out, "  - {}", ctx.user_data_dir()?.display())?;
                }
            }
        }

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
        "[INFO] Starting uninstall (mode={}, purge={}, keep_concord={})",
        mode.as_str(),
        args.purge,
        args.keep_concord
    )?;

    match mode {
        TargetMode::System => uninstall_system(args, ctx, out)?,
        TargetMode::User => uninstall_user(args, ctx, out)?,
    }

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

fn resolve_uninstall_mode(
    requested: UninstallModeArg,
    ctx: &ManageContext,
    out: &mut dyn Write,
) -> Result<TargetMode> {
    let mode = match requested {
        UninstallModeArg::System => TargetMode::System,
        UninstallModeArg::User => TargetMode::User,
        UninstallModeArg::Auto => {
            let sys_found = has_system_install(ctx);
            let user_found = has_user_install(ctx);
            let detected = if sys_found && !user_found {
                TargetMode::System
            } else if user_found && !sys_found {
                TargetMode::User
            } else if ctx.euid == 0 {
                TargetMode::System
            } else {
                TargetMode::User
            };
            writeln!(
                out,
                "[INFO] Auto-detected uninstall mode: {}",
                detected.as_str()
            )?;
            detected
        }
    };
    Ok(mode)
}

fn has_system_install(ctx: &ManageContext) -> bool {
    let checks = [
        "usr/local/bin/cordtui",
        "usr/local/bin/cordd",
        "etc/systemd/system/cordd.service",
        "etc/systemd/system/concord.service",
        "etc/systemd/system/cordtui-update.service",
        "etc/systemd/system/cordtui-update.timer",
        "etc/cordtui",
        "var/lib/cordtui",
        "opt/concord",
    ];
    checks
        .iter()
        .any(|rel| path_exists_or_symlink(&ctx.root_join(rel)))
}

fn has_user_install(ctx: &ManageContext) -> bool {
    let bin_exists = ctx
        .user_bin_dir()
        .is_ok_and(|d| path_exists_or_symlink(&d.join("cordtui")));
    let cfg_exists = ctx.user_cfg_dir().is_ok_and(|d| path_exists_or_symlink(&d));
    let state_exists = ctx
        .user_state_dir()
        .is_ok_and(|d| path_exists_or_symlink(&d));
    let data_exists = ctx
        .user_data_dir()
        .is_ok_and(|d| path_exists_or_symlink(&d));
    bin_exists || cfg_exists || state_exists || data_exists
}

fn uninstall_system(args: &UninstallArgs, ctx: &ManageContext, out: &mut dyn Write) -> Result<()> {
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
    // 清理 systemd 持久化定时器时间戳，避免卸载后在 /var/lib/systemd/timers 留下残留。
    let timer_stamp = ctx.root_join("var/lib/systemd/timers/stamp-cordtui-update.timer");
    remove_path_if_exists(&timer_stamp, args.dry_run, out)?;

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

fn uninstall_user(args: &UninstallArgs, ctx: &ManageContext, out: &mut dyn Write) -> Result<()> {
    let cfg_dir = ctx.user_cfg_dir()?;
    let state_dir = ctx.user_state_dir()?;
    let data_dir = ctx.user_data_dir()?;
    let bin_dir = ctx.user_bin_dir()?;

    // 仅尝试终止归属当前用户配置路径的后台 concord 进程，避免误伤其他进程。
    if args.dry_run {
        writeln!(
            out,
            "[DRY-RUN] stop background concord processes owned by current user matching {}",
            cfg_dir.display()
        )?;
    } else if ctx.root == Path::new("/") && find_in_path("pgrep").is_some() {
        stop_user_concord_processes(ctx.euid, &cfg_dir, out);
    }

    let cordtui_bin = bin_dir.join("cordtui");
    remove_path_if_exists(&cordtui_bin, args.dry_run, out)?;
    let cordd_bin = bin_dir.join("cordd");
    remove_path_if_exists(&cordd_bin, args.dry_run, out)?;
    if let Some(exe) = &ctx.current_exe {
        if exe != &cordtui_bin
            && exe.starts_with(&bin_dir)
            && exe.file_name().and_then(|n| n.to_str()) == Some("cordtui")
        {
            remove_path_if_exists(exe, args.dry_run, out)?;
        }
    }

    let concord_bin = bin_dir.join("concord");
    let concord_data = data_dir.join("concord");
    if args.keep_concord {
        writeln!(
            out,
            "[INFO] --keep-concord specified; preserving {} and {}.",
            concord_bin.display(),
            concord_data.display()
        )?;
    } else {
        remove_path_if_exists(&concord_bin, args.dry_run, out)?;
        remove_path_if_exists(&concord_data, args.dry_run, out)?;
        if !args.dry_run && data_dir.is_dir() {
            let _ = fs::remove_dir(&data_dir);
        }
    }

    // 卸载时始终移除用户级代理环境变量文件，避免残留失效代理。
    let user_proxy_file = crate::sysproxy::user_proxy_env_path(&cfg_dir);
    remove_path_if_exists(&user_proxy_file, args.dry_run, out)?;
    let hook_ctx = crate::sysproxy::SysProxyContext {
        root: ctx.root.clone(),
        home: ctx.home.clone(),
        xdg_config_home: ctx.xdg_config_home.clone(),
        euid: ctx.euid,
        force_scope: Some(crate::sysproxy::SysProxyScope::User),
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
        remove_path_if_exists(&cfg_dir, args.dry_run, out)?;
        remove_path_if_exists(&state_dir, args.dry_run, out)?;
        if !args.keep_concord {
            remove_path_if_exists(&data_dir, args.dry_run, out)?;
        }
    } else {
        writeln!(
            out,
            "[INFO] --purge not set; preserving user configuration and state:"
        )?;
        writeln!(out, "  - {}", cfg_dir.display())?;
        writeln!(out, "  - {}", state_dir.display())?;
        writeln!(out, "[INFO] Re-run with --purge to remove everything.")?;
    }

    Ok(())
}

fn stop_user_concord_processes(euid: u32, cfg_dir: &Path, out: &mut dyn Write) {
    let pattern = format!("concord run.*{}", escape_regex(&cfg_dir.to_string_lossy()));
    let uid_str = euid.to_string();
    let Ok(output) = Command::new("pgrep")
        .args(["-u", &uid_str, "-f", &pattern])
        .output()
    else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let self_pid = std::process::id();
    let mut signaled = false;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Ok(pid) = line.trim().parse::<u32>() {
            if pid != self_pid {
                let _ = Command::new("kill")
                    .arg(pid.to_string())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                signaled = true;
            }
        }
    }
    if signaled {
        let _ = writeln!(
            out,
            "[INFO] Sent termination signal to background concord process(es)."
        );
    }
}

fn escape_regex(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(
            ch,
            '\\' | '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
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

#[allow(clippy::too_many_arguments)]
fn resolve_release(
    repo: &str,
    wanted_ver: Option<&str>,
    prefix: &str,
    arch: &str,
    override_base_url: Option<&str>,
    github_token: Option<&str>,
    tmp_dir: &Path,
    label: &str,
) -> Result<ReleaseInfo> {
    let base_api = match override_base_url {
        Some(base) => base.trim_end_matches('/').to_owned(),
        None => "https://api.github.com".to_owned(),
    };
    let base_web = match override_base_url {
        Some(base) => base.trim_end_matches('/').to_owned(),
        None => "https://github.com".to_owned(),
    };

    let api_url = match wanted_ver {
        Some(ver) => format!(
            "{base_api}/repos/{repo}/releases/tags/{}",
            url_encode_tag(ver)
        ),
        None => format!("{base_api}/repos/{repo}/releases/latest"),
    };

    let json_path = tmp_dir.join(format!("{label}_release.json"));
    if curl_api_json(&api_url, &json_path, github_token).is_ok() {
        let json_raw = fs::read_to_string(&json_path).unwrap_or_default();
        if let Some(tag) = json_extract_string_field(&json_raw, "tag_name") {
            let urls = json_extract_all_string_fields(&json_raw, "browser_download_url");
            let musl_suffix = format!("-{arch}-unknown-linux-musl.tar.gz");
            let gnu_suffix = format!("-{arch}-unknown-linux-gnu.tar.gz");
            let musl_url = urls
                .iter()
                .find(|u| {
                    extract_asset_name(u).is_ok_and(|n| {
                        n.starts_with(&format!("{prefix}-")) && n.ends_with(&musl_suffix)
                    })
                })
                .cloned();
            let gnu_url = urls
                .iter()
                .find(|u| {
                    extract_asset_name(u).is_ok_and(|n| {
                        n.starts_with(&format!("{prefix}-")) && n.ends_with(&gnu_suffix)
                    })
                })
                .cloned();
            let sums_url = urls
                .iter()
                .find(|u| extract_asset_name(u).is_ok_and(|n| n == "SHA256SUMS"))
                .cloned();
            let sums_file = if let Some(surl) = sums_url {
                let dest = tmp_dir.join(format!("{label}_SHA256SUMS"));
                if curl_download(&surl, &dest, github_token).is_ok() {
                    Some(dest)
                } else {
                    None
                }
            } else {
                None
            };
            return Ok(ReleaseInfo {
                tag,
                musl_url,
                gnu_url,
                sums_file,
            });
        }
    }

    // API 不可用（如匿名 403 限流）时回退至 Web 302 重定向 + SHA256SUMS 索引解析。
    let tag = match wanted_ver {
        Some(ver) => ver.to_owned(),
        None => {
            let latest_url = format!("{base_web}/{repo}/releases/latest");
            resolve_redirect_tag(&latest_url)?
        }
    };
    validate_tag(&tag)?;
    let enc_tag = url_encode_tag(&tag);
    let dl_base = format!("{base_web}/{repo}/releases/download/{enc_tag}");
    let sums_dest = tmp_dir.join(format!("{label}_SHA256SUMS"));
    let sums_url = format!("{dl_base}/SHA256SUMS");

    if curl_download(&sums_url, &sums_dest, github_token).is_ok() {
        let sums_raw = fs::read_to_string(&sums_dest).unwrap_or_default();
        let musl_suffix = format!("-{arch}-unknown-linux-musl.tar.gz");
        let gnu_suffix = format!("-{arch}-unknown-linux-gnu.tar.gz");
        let musl_url =
            sums_find_asset(&sums_raw, prefix, &musl_suffix).map(|n| format!("{dl_base}/{n}"));
        let gnu_url =
            sums_find_asset(&sums_raw, prefix, &gnu_suffix).map(|n| format!("{dl_base}/{n}"));
        return Ok(ReleaseInfo {
            tag,
            musl_url,
            gnu_url,
            sums_file: Some(sums_dest),
        });
    }

    let file_ver = if prefix == "concord" {
        tag.replace('+', ".")
    } else {
        tag.clone()
    };
    Ok(ReleaseInfo {
        tag,
        musl_url: Some(format!(
            "{dl_base}/{prefix}-{file_ver}-{arch}-unknown-linux-musl.tar.gz"
        )),
        gnu_url: Some(format!(
            "{dl_base}/{prefix}-{file_ver}-{arch}-unknown-linux-gnu.tar.gz"
        )),
        sums_file: None,
    })
}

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
    cmd.args([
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
    cmd.args([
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
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("download failed for {url}: {}", stderr.trim());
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
    let Some((_, tail)) = eff.split_once("/releases/tag/") else {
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

fn find_sha256_entry(sums_raw: &str, asset_name: &str) -> Option<String> {
    for line in sums_raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(raw_name) = parts.next() else {
            continue;
        };
        let normalized = raw_name.trim_start_matches('*').trim_start_matches("./");
        if normalized == asset_name && is_hex_sha256(hash) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn sums_find_asset(sums_raw: &str, prefix: &str, suffix: &str) -> Option<String> {
    let start = format!("{prefix}-");
    for line in sums_raw.lines() {
        let mut parts = line.split_whitespace();
        let _hash = parts.next()?;
        let raw_name = parts.next()?;
        let normalized = raw_name.trim_start_matches('*').trim_start_matches("./");
        if normalized.starts_with(&start)
            && normalized.ends_with(suffix)
            && validate_asset_name(normalized).is_ok()
        {
            return Some(normalized.to_owned());
        }
    }
    None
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
        .arg("-xzf")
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

/// 在目标同级目录创建临时文件并执行冒烟验证，全部通过后再原子 `rename` 覆盖 `dest`。
fn atomic_replace_binary(src: &Path, dest: &Path, smoke_args: &[&str]) -> Result<String> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("destination '{}' has no parent directory", dest.display())
        })?;
    fs::create_dir_all(parent).map_err(|err| permission_hint(err, parent, "upgrade"))?;

    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("binary");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.upgrade.{}.{seq}", std::process::id()));
    let mut guard = TempFileGuard::new(tmp_path.clone());

    copy_file_synced(src, &tmp_path).map_err(|err| permission_hint(err, parent, "upgrade"))?;
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755))
        .map_err(|err| permission_hint(err, &tmp_path, "upgrade"))?;

    let smoke = Command::new(&tmp_path)
        .args(smoke_args)
        .output()
        .with_context(|| format!("failed to run smoke test on '{}'", tmp_path.display()))?;
    if !smoke.status.success() {
        let stderr = String::from_utf8_lossy(&smoke.stderr);
        bail!(
            "downloaded binary failed smoke test (`{}` exit {}): {}",
            smoke_args.join(" "),
            smoke.status.code().unwrap_or(-1),
            stderr.trim()
        );
    }
    let ver = first_non_empty_line(&smoke)
        .ok_or_else(|| anyhow::anyhow!("downloaded binary produced empty `--version` output"))?;

    fs::rename(&tmp_path, dest).map_err(|err| permission_hint(err, dest, "upgrade"))?;
    guard.disarm();
    Ok(ver)
}

fn atomic_write_executable(dest: &Path, content: &[u8]) -> Result<()> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("destination '{}' has no parent directory", dest.display())
        })?;
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wrapper");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
    let mut guard = TempFileGuard::new(tmp_path.clone());

    let mut f = File::create(&tmp_path).map_err(|err| permission_hint(err, parent, "upgrade"))?;
    f.write_all(content)?;
    f.sync_all()?;
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755))?;
    fs::rename(&tmp_path, dest).map_err(|err| permission_hint(err, dest, "upgrade"))?;
    guard.disarm();
    Ok(())
}

fn atomic_symlink(target: &Path, link_path: &Path) -> Result<()> {
    let parent = link_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("symlink '{}' has no parent directory", link_path.display())
        })?;
    let file_name = link_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("link");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_link = parent.join(format!(".{file_name}.lnk.{}.{seq}", std::process::id()));
    let mut guard = TempFileGuard::new(tmp_link.clone());

    std::os::unix::fs::symlink(target, &tmp_link)
        .map_err(|err| permission_hint(err, parent, "upgrade"))?;
    fs::rename(&tmp_link, link_path).map_err(|err| permission_hint(err, link_path, "upgrade"))?;
    guard.disarm();
    Ok(())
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

fn copy_dir_recursive(src: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dest.join(entry.file_name());
        let meta = fs::symlink_metadata(&src_path)?;
        if meta.file_type().is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if meta.file_type().is_symlink() {
            let link_target = fs::read_link(&src_path)?;
            std::os::unix::fs::symlink(link_target, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
            fs::set_permissions(&dst_path, meta.permissions())?;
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
// 轻量级 JSON 字段提取（零外部 JSON 依赖）
// ---------------------------------------------------------------------------

fn json_extract_string_field(json: &str, key: &str) -> Option<String> {
    json_extract_all_string_fields(json, key).into_iter().next()
}

fn json_extract_all_string_fields(json: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let mut results = Vec::new();
    let mut pos = 0;

    while let Some(rel) = json[pos..].find(&needle) {
        let after_key = pos + rel + needle.len();
        let bytes = json.as_bytes();
        let mut i = after_key;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            pos = after_key;
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'"' {
            pos = i;
            continue;
        }
        if let Some((decoded, next_pos)) = parse_json_string(json, i) {
            results.push(decoded);
            pos = next_pos;
        } else {
            break;
        }
    }
    results
}

fn parse_json_string(input: &str, start_quote: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut chars = input[start_quote + 1..].char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, start_quote + 1 + idx + 1)),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{08}'),
                    'f' => out.push('\u{0C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            hex.push(chars.next()?.1);
                        }
                        if let Ok(code) = u32::from_str_radix(&hex, 16) {
                            if let Some(c) = char::from_u32(code) {
                                out.push(c);
                            }
                        }
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 平台探测与辅助函数
// ---------------------------------------------------------------------------

fn url_encode_tag(tag: &str) -> String {
    tag.replace('%', "%25")
        .replace('+', "%2B")
        .replace(' ', "%20")
}

fn extract_asset_name(url: &str) -> Result<String> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let name = without_query.rsplit('/').next().unwrap_or("").to_owned();
    if name.is_empty() {
        bail!("cannot extract asset filename from URL");
    }
    Ok(name)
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
    let output = Command::new(bin).arg("--version").output().ok()?;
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

fn path_exists_or_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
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
    fn parse_json_sha256_glibc_and_alpine_index() {
        let json = r#"{
            "tag_name": "v1.2.3",
            "assets": [
                {"browser_download_url": "https://example.com/cordtui-v1.2.3-x86_64-unknown-linux-musl.tar.gz"},
                {"browser_download_url": "https://example.com/SHA256SUMS"}
            ]
        }"#;
        assert_eq!(
            json_extract_string_field(json, "tag_name").as_deref(),
            Some("v1.2.3")
        );
        assert_eq!(
            json_extract_all_string_fields(json, "browser_download_url").len(),
            2
        );

        let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  *./cordtui-v1.2.3-x86_64-unknown-linux-musl.tar.gz\n";
        assert_eq!(
            find_sha256_entry(sums, "cordtui-v1.2.3-x86_64-unknown-linux-musl.tar.gz").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            sums_find_asset(sums, "cordtui", "-x86_64-unknown-linux-musl.tar.gz").as_deref(),
            Some("cordtui-v1.2.3-x86_64-unknown-linux-musl.tar.gz")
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
