//! 目标只解析一次。下载、成对冒烟、内核配置校验全部通过后才允许交换。
use super::transaction::Batch;
use super::*;
use anyhow::ensure;
use cordtui_domain::release::{
    Component as Product, InstalledBinary, Version, VersionStatus, compare,
};
use std::os::unix::fs::MetadataExt;

struct Release<'a> {
    tag: String,
    prefix: &'static str,
    base: String,
    token: Option<&'a str>,
    dir: PathBuf,
    arch: &'a str,
}

impl<'a> Release<'a> {
    fn resolve(
        ctx: &'a ManageContext,
        tmp: &Path,
        arch: &'a str,
        product: Product,
        repo: &str,
        requested: Option<&str>,
    ) -> Result<Self> {
        let (prefix, mirror) = match product {
            Product::Cordtui => ("cordtui", ctx.cordtui_release_base_url.as_deref()),
            Product::Concord => ("concord", ctx.concord_release_base_url.as_deref()),
        };
        let api = mirror
            .unwrap_or("https://api.github.com")
            .trim_end_matches('/');
        let web = mirror.unwrap_or("https://github.com").trim_end_matches('/');
        let dir = tmp.join(prefix);
        fs::create_dir(&dir)?;
        let metadata = dir.join("release.json");
        // 自定义源不接收 GitHub 凭据。指定目标不再查询 latest。
        let token = if mirror.is_none() {
            ctx.github_token.as_deref()
        } else {
            None
        };
        let tag = if let Some(tag) = requested {
            tag.to_owned()
        } else if curl_api_json(
            &format!("{api}/repos/{repo}/releases/latest"),
            &metadata,
            token,
        )
        .is_ok()
        {
            crate::release::stable_tag(&fs::read_to_string(metadata)?)
                .map_err(|_| anyhow::anyhow!("no stable {prefix} release"))?
        } else {
            let tag = resolve_redirect_tag(&format!("{web}/{repo}/releases/latest"))?;
            ensure!(Version::parse(&tag).is_some(), "no stable {prefix} release");
            tag
        };
        validate_tag(&tag)?;
        let base = format!("{web}/{repo}/releases/download/{}", url_encode_tag(&tag));
        Ok(Self {
            tag,
            prefix,
            base,
            token,
            dir,
            arch,
        })
    }

    fn manifest(&self) -> Result<String> {
        let file = self.dir.join("SHA256SUMS");
        curl_download(&format!("{}/SHA256SUMS", self.base), &file, self.token)
            .context("missing SHA256SUMS, refusing unverified upgrade")?;
        ensure!(
            fs::metadata(&file)?.len() <= 1024 * 1024,
            "oversized SHA256SUMS"
        );
        Ok(fs::read_to_string(file)?)
    }

    fn name(&self, abi: &str) -> String {
        let version = if self.prefix == "concord" {
            self.tag.replace('+', ".")
        } else {
            self.tag.clone()
        };
        format!(
            "{}-{}-{}-unknown-linux-{abi}.tar.gz",
            self.prefix, version, self.arch
        )
    }

    fn archive(&self, sums: &str, abi: &str, out: &mut dyn Write) -> Result<PathBuf> {
        let name = self.name(abi);
        validate_asset_name(&name)?;
        ensure!(
            find_sha256_entry(sums, &name).is_some(),
            "SHA256SUMS missing or ambiguous for {name}"
        );
        let tarball = self.dir.join(&name);
        writeln!(out, "[INFO] Downloading {name}")?;
        curl_download(&format!("{}/{name}", self.base), &tarball, self.token)?;
        verify_sha256(&tarball, &name, &self.dir.join("SHA256SUMS"))?;
        writeln!(out, "[INFO] SHA256 verified: {name}")?;
        let stage = self.dir.join(abi);
        fs::create_dir(&stage)?;
        extract_tar_gz(&tarball, &stage)?;
        Ok(stage)
    }

    fn receipt(&self, bin: &Path) -> Result<PathBuf> {
        let receipt = InstalledBinary {
            tag: self.tag.clone(),
            arch: self.arch.into(),
            sha256: compute_sha256(bin)?,
        };
        let file = bin.with_extension("release.json");
        write_new(&file, &serde_json::to_vec(&receipt)?, 0o644)?;
        Ok(file)
    }
}

fn write_new(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(data)?;
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    Ok(())
}

fn executable(stage: &Path, name: &str) -> Result<PathBuf> {
    let bin = find_binary_in_dir(stage, name, 2)?
        .with_context(|| format!("archive is missing {name}"))?;
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))?;
    Ok(bin)
}

fn smoke(path: &Path, name: &str, tag: &str) -> Result<String> {
    let line = probe_binary_version(path)
        .with_context(|| format!("{name} --version smoke test failed"))?;
    check_version(&line, name, tag)
}

fn check_version(line: &str, name: &str, tag: &str) -> Result<String> {
    let version = extract_version_token(line).with_context(|| format!("{name} version missing"))?;
    if name == "concord" {
        ensure!(
            line.split_whitespace()
                .next()
                .is_some_and(|label| label.eq_ignore_ascii_case("concord")
                    || label.starts_with("concord-")
                    || label == version),
            "incorrect binary in Concord package"
        );
        if let (Some(actual), Some(target)) = (Version::parse(&version), Version::parse(tag)) {
            ensure!(
                actual.base == target.base
                    && (actual.build.is_none() || actual.build == target.build),
                "Concord version does not match target"
            );
            return Ok(version);
        }
    } else {
        ensure!(
            line.split_whitespace().next() == Some(name),
            "incorrect binary in {name} package"
        );
    }
    ensure!(
        versions_equal(&version, tag),
        "{name} version does not match target"
    );
    Ok(version)
}

fn prepare_pair(
    release: &Release,
    client: &Path,
    batch: &mut Batch,
    out: &mut dyn Write,
) -> Result<()> {
    let sums = release.manifest()?;
    let abi = if find_sha256_entry(&sums, &release.name("musl")).is_some() {
        "musl"
    } else {
        "gnu"
    };
    let stage = release.archive(&sums, abi, out)?;
    let app = executable(&stage, "cordtui")?;
    smoke(&app, "cordtui", &release.tag)?;
    let daemon = executable(&stage, "cordd")?;
    smoke(&daemon, "cordd", &release.tag)?;
    for (bin, dest) in [
        (daemon, client.with_file_name("cordd")),
        (app, client.to_owned()),
    ] {
        batch.stage(
            &dest.with_extension("release.json"),
            &release.receipt(&bin)?,
        )?;
        batch.stage(&dest, &bin)?;
    }
    Ok(())
}

pub(super) fn physical_core(entry: &Path, root: Option<&Path>) -> PathBuf {
    if let Some(root) = root {
        let binary = root.join("bin/concord");
        if !entry.is_symlink()
            && fs::metadata(entry).is_ok_and(|m| m.len() < 4096)
            && fs::read_to_string(entry).is_ok_and(|s| {
                s.contains("--library-path") && s.contains(&*binary.to_string_lossy())
            })
        {
            return binary;
        }
    }
    fs::canonicalize(entry).unwrap_or_else(|_| entry.to_owned())
}

fn installed_core(
    entry: &Path,
    root: Option<&Path>,
    release: &Release,
    sums: &str,
) -> Option<String> {
    let line = probe_binary_version(entry)?;
    let reported = extract_version_token(&line)?;
    if Version::parse(&reported).is_none() {
        return Some(reported);
    };
    let physical = physical_core(entry, root);
    if let Ok(digest) = compute_sha256(&physical) {
        if crate::release::concord_digests(&release.tag, release.arch, sums).contains(&digest)
            && check_version(&line, "concord", &release.tag).is_ok()
        {
            return Some(release.tag.clone());
        }
        let receipt = physical.with_extension("release.json");
        if fs::metadata(&receipt).is_ok_and(|m| m.is_file() && m.len() <= 4096) {
            if let Some(record) = fs::read(receipt)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<InstalledBinary>(&bytes).ok())
            {
                if record.matches(release.arch, &digest)
                    && check_version(&line, "concord", &record.tag).is_ok()
                {
                    return Some(record.tag);
                }
            }
        }
    }
    Some(reported)
}

struct CoreCandidate {
    bin: PathBuf,
    lib: Option<PathBuf>,
    version: String,
}

fn core_candidate(
    ctx: &ManageContext,
    release: &Release,
    sums: &str,
    managed: bool,
    out: &mut dyn Write,
) -> Result<CoreCandidate> {
    let mut options = vec!["musl"];
    if detect_glibc_version().is_some_and(|v| v >= MIN_CONCORD_GNU_GLIBC)
        && find_sha256_entry(sums, &release.name("gnu")).is_some()
    {
        options.insert(0, "gnu");
    }
    for abi in options {
        let stage = release.archive(sums, abi, out)?;
        let bin = executable(&stage, "concord")?;
        let standalone = release.name(abi).trim_end_matches(".tar.gz").to_owned();
        if find_sha256_entry(sums, &standalone).is_some() {
            verify_sha256(&bin, &standalone, &release.dir.join("SHA256SUMS"))?;
        }
        if let Some(line) = probe_binary_version(&bin) {
            let version = check_version(&line, "concord", &release.tag)?;
            return Ok(CoreCandidate {
                bin,
                lib: None,
                version,
            });
        }
        if abi == "gnu" {
            writeln!(
                out,
                "[WARN] GNU runtime unavailable, trying verified musl package"
            )?;
            continue;
        }
        ensure!(
            managed,
            "custom Concord binary cannot start, verify local runtime libraries"
        );
        let lib = release.dir.join("runtime");
        fetch_alpine_musl_runtime(
            release.arch,
            &ctx.alpine_mirror,
            &ctx.alpine_branch,
            &lib,
            &release.dir,
        )?;
        let launcher = release.dir.join("probe");
        let loader = lib.join(format!("ld-musl-{}.so.1", release.arch));
        let wrapper = render_alpine_wrapper(
            &loader,
            &lib,
            bin.parent().context("missing Concord directory")?,
        );
        write_new(&launcher, wrapper.as_bytes(), 0o755)?;
        let version = smoke(&launcher, "concord", &release.tag)?;
        return Ok(CoreCandidate {
            bin,
            lib: Some(lib),
            version,
        });
    }
    bail!("no usable Concord package")
}

fn prepare_core(
    ctx: &ManageContext,
    release: &Release,
    sums: &str,
    entry: &Path,
    root: Option<&Path>,
    batch: &mut Batch,
    out: &mut dyn Write,
) -> Result<(String, String)> {
    let candidate = core_candidate(ctx, release, sums, root.is_some(), out)?;
    let config = ctx.root_join("etc/cordtui/active.yaml");
    if (!ctx.is_system_root() || entry == Path::new("/usr/local/bin/concord"))
        && config.try_exists()?
    {
        let launcher = if candidate.lib.is_some() {
            release.dir.join("probe")
        } else {
            candidate.bin.clone()
        };
        let check = Command::new("timeout")
            .arg("30")
            .arg(&launcher)
            .args(["-t", "-c"])
            .arg(&config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        ensure!(
            check.success(),
            "candidate Concord rejected current configuration or timed out"
        );
    }
    let receipt = release.receipt(&candidate.bin)?;
    let digest = compute_sha256(&candidate.bin)?;
    let src = candidate
        .bin
        .parent()
        .context("missing Concord directory")?;
    if let Some(root) = root {
        if !root.try_exists()? {
            fs::create_dir_all(root)?;
            fs::set_permissions(root, fs::Permissions::from_mode(0o755))?;
        }
        let bin_dir = root.join("bin");
        let link = release.dir.join("entry");
        if let Some(lib) = candidate.lib {
            let lib_dir = root.join("lib");
            batch.stage(&lib_dir, &lib)?;
            let loader = lib_dir.join(format!("ld-musl-{}.so.1", release.arch));
            let wrapper = render_alpine_wrapper(&loader, &lib_dir, &bin_dir);
            write_new(&link, wrapper.as_bytes(), 0o755)?;
        } else {
            std::os::unix::fs::symlink(bin_dir.join("concord"), &link)?;
        }
        batch.stage(&bin_dir, src)?;
        batch.stage(entry, &link)?;
    } else {
        // 自定义入口可能和其他程序共用父目录，不能整目录交换。
        let dest = physical_core(entry, None);
        let library = src.join("libconcord_tsnet.so");
        if library.is_file() {
            fs::set_permissions(&library, fs::Permissions::from_mode(0o644))?;
            batch.stage(&dest.with_file_name("libconcord_tsnet.so"), &library)?;
        }
        batch.stage(&dest.with_extension("release.json"), &receipt)?;
        batch.stage(&dest, &candidate.bin)?;
    }
    Ok((candidate.version, digest))
}

pub(super) fn run_upgrade(
    args: &UpgradeArgs,
    configured_concord_bin: Option<&Path>,
    ctx: &ManageContext,
    out: &mut dyn Write,
) -> Result<()> {
    if args.cordtui_only && args.concord_only {
        bail!("--cordtui-only and --concord-only cannot be used together");
    }

    if let Some(client) = &args.from_ui {
        ensure!(
            client == &ctx.cordtui_version,
            "client changed, reopen cordtui"
        );
        ensure!(
            args.version.is_some() != args.concord_only
                && args.concord_version.is_some() != args.cordtui_only,
            "missing confirmed version"
        );
        ensure!(
            args.version
                .iter()
                .chain(&args.concord_version)
                .all(|v| Version::parse(v).is_some()),
            "invalid confirmed release"
        );
        ensure!(
            args.repo.is_none()
                && args.concord_repo.is_none()
                && args.concord_bin.is_none()
                && ctx.cordtui_repo_env.is_none()
                && ctx.concord_repo_env.is_none()
                && ctx.cordtui_release_base_url.is_none()
                && ctx.concord_release_base_url.is_none(),
            "the UI supports official releases only"
        );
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
    writeln!(
        out,
        "Upgrade target: arch={arch}, mode=system, dry_run={}",
        args.dry_run
    )?;

    let entry = resolve_concord_bin(args.concord_bin.as_deref(), configured_concord_bin, ctx);
    if args.from_ui.is_some() {
        ensure!(
            current_exe == ctx.root_join("usr/local/bin/cordtui")
                && entry == ctx.root_join("usr/local/bin/concord"),
            "the UI supports the default system installation only"
        );
    }
    let dir = current_exe.parent().context("invalid client path")?;
    if args.dry_run {
        if !args.concord_only {
            writeln!(
                out,
                "[DRY-RUN] cordtui: v{} -> {}, verify SHA256SUMS and paired cordd in {}",
                ctx.cordtui_version,
                args.version.as_deref().unwrap_or("latest stable"),
                dir.display()
            )?;
        }
        if !args.cordtui_only {
            writeln!(
                out,
                "[DRY-RUN] concord: {} -> {}, verify SHA256SUMS and active configuration",
                entry.display(),
                args.concord_version.as_deref().unwrap_or("latest stable")
            )?;
        }
        writeln!(
            out,
            "Upgrade summary: dry-run, no writes. Restart active service at most once: {}",
            !args.skip_restart
        )?;
        return Ok(());
    }
    ensure!(
        current_exe.is_absolute() && current_exe.is_file(),
        "running client has been replaced, reopen cordtui"
    );
    if !args.cordtui_only {
        ensure!(
            entry.is_absolute() && entry.file_name().is_some(),
            "use an absolute --concord-bin path"
        );
    }
    if ctx.is_system_root()
        && ctx.euid != 0
        && (current_exe.starts_with("/usr/local/bin")
            || (!args.cordtui_only && entry.starts_with("/usr/local/bin")))
    {
        bail!("system installation requires root privileges, use sudo cordtui upgrade");
    }
    let mut batch = Batch::open(dir, service::restart)?;
    if ctx.is_system_root() {
        let running = fs::metadata("/proc/self/exe")?;
        let disk = fs::metadata(&current_exe)?;
        ensure!(
            (running.dev(), running.ino()) == (disk.dev(), disk.ino()),
            "client changed while acquiring upgrade lock, reopen cordtui"
        );
    }
    if !args.cordtui_only {
        let physical = physical_core(&entry, infer_concord_root(&entry, ctx).as_deref());
        ensure!(
            physical != current_exe && physical != current_exe.with_file_name("cordd"),
            "Concord must be separate from the paired programs"
        );
        batch.lock(entry.parent().context("invalid Concord path")?)?;
    }
    for tool in ["curl", "tar", "timeout"] {
        require_cmd(tool)?;
    }
    ensure_sha256_tool()?;
    let active = service::active(ctx, &current_exe, &entry, args.concord_only)?;
    let temp = TempDirGuard::new_in(dir, "upgrade")?;
    let mut summary = vec![];
    let mut new_daemon = None;
    let mut new_core = None;

    if !args.concord_only {
        let release = Release::resolve(
            ctx,
            temp.path(),
            arch,
            Product::Cordtui,
            cordtui_repo,
            args.version.as_deref(),
        )?;
        let daemon = probe_binary_version(&dir.join("cordd"))
            .as_deref()
            .and_then(extract_version_token);
        let same = versions_equal(&ctx.cordtui_version, &release.tag)
            && daemon
                .as_deref()
                .is_some_and(|v| versions_equal(v, &release.tag));
        if same {
            summary.push(format!("cordtui: already up to date ({})", release.tag));
        } else if (args.version.is_none() || args.from_ui.is_some())
            && std::iter::once(ctx.cordtui_version.as_str())
                .chain(daemon.as_deref())
                .any(|v| compare(Product::Cordtui, v, &release.tag) == VersionStatus::Newer)
        {
            ensure!(
                args.from_ui.is_none(),
                "paired version changed, reopen cordtui"
            );
            summary.push("cordtui: local version is newer, skipped".into());
        } else {
            prepare_pair(&release, &current_exe, &mut batch, out)?;
            if versions_equal(&ctx.cordtui_version, &release.tag) {
                summary.push(format!(
                    "cordtui: repaired paired binaries ({})",
                    release.tag
                ));
            } else {
                summary.push(format!(
                    "cordtui: upgraded v{} -> {} (cordtui {} + cordd)",
                    ctx.cordtui_version,
                    release.tag,
                    release.tag.trim_start_matches('v')
                ));
            }
            new_daemon = Some(release.tag);
        }
    }
    if !args.cordtui_only {
        let release = Release::resolve(
            ctx,
            temp.path(),
            arch,
            Product::Concord,
            concord_repo,
            args.concord_version.as_deref(),
        )?;
        let sums = release.manifest()?;
        let root = infer_concord_root(&entry, ctx);
        let current = installed_core(&entry, root.as_deref(), &release, &sums);
        let status = compare(
            Product::Concord,
            current.as_deref().unwrap_or(""),
            &release.tag,
        );
        if status == VersionStatus::Current {
            summary.push(format!("concord: already up to date ({})", release.tag));
        } else if (args.concord_version.is_none() || args.from_ui.is_some())
            && entry.exists()
            && matches!(status, VersionStatus::Unverified | VersionStatus::Newer)
        {
            ensure!(
                args.from_ui.is_none(),
                "Concord version changed or build unverified, reopen cordtui"
            );
            let reason = if status == VersionStatus::Newer {
                "local version is newer"
            } else {
                "build unverified, specify --concord-version to select a build"
            };
            summary.push(format!("concord: skipped ({reason})"));
        } else if args.concord_version.is_none()
            && concord_repo == DEFAULT_CONCORD_REPO
            && cordtui_domain::compatibility::lookup(
                new_daemon.as_deref().unwrap_or(&ctx.cordtui_version),
                &release.tag,
                arch,
            ) != cordtui_domain::compatibility::Compatibility::Verified
        {
            summary.push(format!(
                "concord: skipped ({} has no verified compatible combination for {arch})",
                release.tag
            ));
        } else {
            new_core = Some(prepare_core(
                ctx,
                &release,
                &sums,
                &entry,
                root.as_deref(),
                &mut batch,
                out,
            )?);
            summary.push(format!(
                "concord: upgraded {} -> {}",
                display_tag(current.as_deref().unwrap_or("unknown")),
                release.tag
            ));
        }
    }

    // 暂存副本已独立落盘。进入可恢复阶段前释放下载和解包目录，
    // 避免重启期间升级进程中断后遗留整份归档及运行库。
    drop(temp);
    if !batch.is_empty() {
        ensure!(
            service::active(ctx, &current_exe, &entry, args.concord_only)? == active,
            "service state changed during preparation, retry"
        );
        let before = if active && !args.skip_restart {
            Some(service::before()?)
        } else {
            None
        };
        let verified_forwarding = before.as_ref().is_some_and(|s| s.active && s.port != 0);
        batch.commit(before, |original, rollback| {
            let mut expected = original.clone();
            if !rollback {
                if let Some(daemon) = &new_daemon {
                    expected.daemon.clone_from(daemon);
                }
                if let Some((core, digest)) = &new_core {
                    expected.core.clone_from(core);
                    expected.digest = Some(digest.clone());
                }
            }
            service::restart(&expected)
        })?;
        if args.skip_restart {
            writeln!(
                out,
                "[PENDING] --skip-restart: files installed, runtime unverified. Restart cordd.service when ready."
            )?;
        } else if !active {
            writeln!(
                out,
                "[PENDING] Service inactive or unmanaged, left unchanged. Runtime not verified."
            )?;
        } else {
            writeln!(
                out,
                "[INFO] Restarted cordd.service once, IPC, versions, engine and configuration verified."
            )?;
            if verified_forwarding {
                writeln!(out, "[INFO] Local HTTP and SOCKS5 forwarding verified.")?;
            } else {
                writeln!(
                    out,
                    "[PENDING] No active mixed listener, forwarding not verified."
                )?;
            }
        }
        if new_daemon.is_some() {
            writeln!(out, "[INFO] Reopen existing cordtui sessions.")?;
        }
    } else if !active {
        writeln!(
            out,
            "[PENDING] Service inactive or unmanaged. Only files on disk were checked."
        )?;
    } else if !service::installation_is_running() {
        writeln!(
            out,
            "[PENDING] Running versions could not be confirmed. Check cordd.service and restart it if needed."
        )?;
    }
    writeln!(out, "Upgrade summary:")?;
    for msg in summary {
        writeln!(out, "  - {msg}")?;
    }
    Ok(())
}
