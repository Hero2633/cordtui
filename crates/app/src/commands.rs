//! 非交互 CLI 子命令执行逻辑（Phase 2 T11）。
//! 所有输出与错误均经过脱敏处理，确保不泄露控制器 secret 或订阅 URL query token。

use std::fmt::Write as _;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use cordtui_domain::{
    ConfigReloadSource, ConnectionSnapshot, CoreBackend, CoreRuntimeInfo, CoreVersion,
    GeneralConfig, GeneralPatch, ProfileEntry, ProfileStore, ProfileValidationReport, ProxyCatalog,
    SystemProxyStatus, TunPatch, TunnelMode,
};

use crate::cli::{Command, ProfileAction, SysProxyAction};
use crate::config::BackendMode;
use crate::sanitize::{redact_text, sanitize_url};
use crate::sysproxy::{self, SysProxyContext};

/// 执行单条非交互 CLI 子命令并将结果写入 `out`。
pub async fn execute_command(
    command: &Command,
    backend_mode: BackendMode,
    backend: &dyn CoreBackend,
    profiles: &dyn ProfileStore,
    secret: Option<&str>,
    out: &mut dyn Write,
) -> Result<()> {
    let secrets: Vec<&str> = secret.into_iter().collect();
    let result = match command {
        Command::Status { json } => run_status(backend_mode, backend, *json, out).await,
        Command::Mode { value } => run_mode(backend, (*value).into(), out).await,
        Command::Switch { group, proxy } => run_switch(backend, group, proxy, out).await,
        Command::Tun { state } => run_tun(backend, state.is_enabled(), state.as_str(), out).await,
        Command::Sysproxy { action } => {
            let ctx = SysProxyContext::from_process(None);
            execute_sysproxy_command(action, &ctx, Some(backend), out).await
        }
        Command::ProxyEnv { port, unset } => {
            let ctx = SysProxyContext::from_process(None);
            execute_proxy_env_command(*port, *unset, &ctx, Some(backend), out).await
        }
        Command::Profile { action } => {
            run_profile_action(action, backend, profiles, &secrets, out).await
        }
        Command::Upgrade(args) => {
            let ctx = crate::manage::ManageContext::from_process();
            crate::manage::execute_upgrade(args, None, &ctx, out)
        }
        Command::Uninstall(args) => {
            let ctx = crate::manage::ManageContext::from_process();
            let mut empty = std::io::Cursor::new(Vec::<u8>::new());
            crate::manage::execute_uninstall(args, &ctx, out, &mut empty)
        }
    };

    result.map_err(|err| anyhow::anyhow!("{}", redact_text(&err.to_string(), &secrets)))
}

async fn run_status(
    backend_mode: BackendMode,
    backend: &dyn CoreBackend,
    json: bool,
    out: &mut dyn Write,
) -> Result<()> {
    let (version, general, catalog, connections) = tokio::try_join!(
        backend.version(),
        backend.general(),
        backend.proxies(),
        backend.connections_snapshot()
    )?;
    // 路线 1 下 `runtime_info()` 返回 Unsupported，优雅回退为 None，不影响 status 成功返回。
    let runtime = backend.runtime_info().await.ok();
    let effective_mode = runtime
        .as_ref()
        .map(|r| r.backend_mode.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| backend_mode.as_str());
    let uptime_secs = runtime
        .as_ref()
        .and_then(|r| r.started_at_unix)
        .map(compute_uptime_secs);

    if json {
        let rendered = render_status_json(
            effective_mode,
            runtime.as_ref(),
            uptime_secs,
            &version,
            &general,
            &catalog,
            &connections,
        );
        writeln!(out, "{rendered}")?;
        return Ok(());
    }

    writeln!(out, "Backend:     {effective_mode}")?;
    writeln!(
        out,
        "Core:        {} (meta={})",
        if version.version.is_empty() {
            "unknown"
        } else {
            &version.version
        },
        version.meta
    )?;
    if let Some(rt) = &runtime {
        if !rt.engine_state.is_empty() {
            writeln!(out, "Engine:      {}", rt.engine_state)?;
        }
    }
    if let Some(secs) = uptime_secs {
        writeln!(out, "Uptime:      {}", format_uptime(secs))?;
    }
    writeln!(out, "Mode:        {}", general.mode)?;
    match general.tun.device.as_deref().filter(|d| !d.is_empty()) {
        Some(device) => writeln!(
            out,
            "TUN:         {} (device={device})",
            on_off(general.tun.enable)
        )?,
        None => writeln!(out, "TUN:         {}", on_off(general.tun.enable))?,
    }
    writeln!(out, "Mixed Port:  {}", general.mixed_port)?;
    writeln!(
        out,
        "Connections: {} active (up={}, down={})",
        connections.connections.len(),
        format_bytes(connections.upload_total),
        format_bytes(connections.download_total)
    )?;

    if catalog.groups.is_empty() {
        writeln!(out, "Proxy Groups: (none)")?;
    } else {
        writeln!(out, "Proxy Groups ({}):", catalog.groups.len())?;
        for group in &catalog.groups {
            let current = group.now.as_deref().unwrap_or("-");
            match group.fixed.as_deref() {
                Some(fixed) => writeln!(
                    out,
                    "  - {} [{}] -> {} (fixed={}, members={})",
                    group.name,
                    group.group_type,
                    current,
                    fixed,
                    group.members.len()
                )?,
                None => writeln!(
                    out,
                    "  - {} [{}] -> {} (members={})",
                    group.name,
                    group.group_type,
                    current,
                    group.members.len()
                )?,
            }
        }
    }

    Ok(())
}

async fn run_mode(backend: &dyn CoreBackend, mode: TunnelMode, out: &mut dyn Write) -> Result<()> {
    backend
        .patch_general(GeneralPatch {
            mode: Some(mode),
            ..GeneralPatch::default()
        })
        .await?;
    writeln!(out, "Mode switched to {mode}")?;
    Ok(())
}

async fn run_switch(
    backend: &dyn CoreBackend,
    group: &str,
    proxy: &str,
    out: &mut dyn Write,
) -> Result<()> {
    backend.select_proxy(group, proxy).await?;
    writeln!(out, "Switched group '{group}' to '{proxy}'")?;
    Ok(())
}

async fn run_tun(
    backend: &dyn CoreBackend,
    enabled: bool,
    label: &str,
    out: &mut dyn Write,
) -> Result<()> {
    backend
        .patch_general(GeneralPatch {
            tun: Some(TunPatch {
                enable: Some(enabled),
                ..TunPatch::default()
            }),
            ..GeneralPatch::default()
        })
        .await?;
    writeln!(out, "TUN set to {label}")?;
    Ok(())
}

async fn run_profile_action(
    action: &ProfileAction,
    backend: &dyn CoreBackend,
    profiles: &dyn ProfileStore,
    secrets: &[&str],
    out: &mut dyn Write,
) -> Result<()> {
    match action {
        ProfileAction::List => run_profile_list(profiles, out).await,
        ProfileAction::ImportUrl { name, url } => {
            let entry = profiles.import_url(name, url).await?;
            writeln!(
                out,
                "Imported remote profile '{}' (id={}, source={})",
                entry.name,
                entry.id,
                entry
                    .source_url
                    .as_deref()
                    .map(sanitize_url)
                    .unwrap_or_else(|| "-".to_owned())
            )?;
            Ok(())
        }
        ProfileAction::ImportFile { name, path } => {
            let entry = profiles.import_local_file(name, path).await?;
            writeln!(
                out,
                "Imported local profile '{}' (id={})",
                entry.name, entry.id
            )?;
            Ok(())
        }
        ProfileAction::Update { id, reload } => {
            run_profile_update(id.as_deref(), *reload, backend, profiles, secrets, out).await
        }
        ProfileAction::Validate { id } => {
            let report = profiles.validate_profile(id).await?;
            writeln!(
                out,
                "Profile '{id}' validation passed ({} warning(s))",
                report.warning_count()
            )?;
            write_warnings(&report, out)?;
            Ok(())
        }
        ProfileAction::Activate { id } => {
            let (source, report) = profiles.build_active_config(id).await?;
            backend.reload_config(source.clone()).await?;
            writeln!(out, "Activated and reloaded profile '{id}'")?;
            write_reload_notice(&source, out)?;
            write_warnings(&report, out)?;
            Ok(())
        }
        ProfileAction::Reload { id } => {
            let target_id = match id.as_deref() {
                Some(explicit) => explicit.to_owned(),
                None => {
                    let entries = profiles.list_profiles().await?;
                    let Some(active) = entries.into_iter().find(|entry| entry.active) else {
                        bail!(
                            "no active profile found; run `cordtui profile activate <id>` or pass a profile ID"
                        );
                    };
                    active.id
                }
            };
            let (source, report) = profiles.build_active_config(&target_id).await?;
            backend.reload_config(source.clone()).await?;
            writeln!(out, "Rebuilt and reloaded profile '{target_id}'")?;
            write_reload_notice(&source, out)?;
            write_warnings(&report, out)?;
            Ok(())
        }
        ProfileAction::Delete { id } => {
            profiles.delete_profile(id).await?;
            writeln!(out, "Deleted profile '{id}'")?;
            Ok(())
        }
    }
}

async fn run_profile_list(profiles: &dyn ProfileStore, out: &mut dyn Write) -> Result<()> {
    let entries = profiles.list_profiles().await?;
    if entries.is_empty() {
        writeln!(out, "No profiles imported.")?;
        return Ok(());
    }

    for entry in &entries {
        let marker = if entry.active { "*" } else { " " };
        let source_summary = match entry.source_url.as_deref() {
            Some(url) => format!("remote ({})", sanitize_url(url)),
            None => "local".to_owned(),
        };
        let updated = entry.updated_at_rfc3339.as_deref().unwrap_or("-");
        let traffic = entry
            .subscription_info
            .as_ref()
            .map(|info| {
                format!(
                    " usage={}/{}",
                    format_bytes(info.used_bytes()),
                    format_bytes(info.total_bytes)
                )
            })
            .unwrap_or_default();
        writeln!(
            out,
            "{marker} {}  name=\"{}\"  source={}  updated={}{}",
            entry.id, entry.name, source_summary, updated, traffic
        )?;
    }

    Ok(())
}

async fn run_profile_update(
    target_id: Option<&str>,
    force_reload: bool,
    backend: &dyn CoreBackend,
    profiles: &dyn ProfileStore,
    secrets: &[&str],
    out: &mut dyn Write,
) -> Result<()> {
    let before = profiles.list_profiles().await?;

    if let Some(id) = target_id {
        let was_active = before.iter().any(|entry| entry.id == id && entry.active);
        let updated = profiles.update_profile(id).await?;
        writeln!(
            out,
            "Updated profile '{}' (id={})",
            updated.name, updated.id
        )?;

        if was_active || force_reload {
            let (source, report) = profiles.build_active_config(&updated.id).await?;
            backend.reload_config(source.clone()).await?;
            writeln!(out, "Rebuilt and reloaded active profile '{}'", updated.id)?;
            write_reload_notice(&source, out)?;
            write_warnings(&report, out)?;
        }
        return Ok(());
    }

    let remote_entries: Vec<ProfileEntry> = before
        .iter()
        .filter(|entry| entry.source_url.is_some())
        .cloned()
        .collect();
    if remote_entries.is_empty() {
        writeln!(out, "No remote subscription profiles to update.")?;
        return Ok(());
    }

    let active_id = before
        .iter()
        .find(|entry| entry.active)
        .map(|entry| entry.id.clone());

    let mut succeeded = Vec::new();
    let mut failures: Vec<(String, String, String)> = Vec::new();

    for entry in &remote_entries {
        match profiles.update_profile(&entry.id).await {
            Ok(updated) => {
                writeln!(
                    out,
                    "Updated profile '{}' (id={})",
                    updated.name, updated.id
                )?;
                succeeded.push(updated.id);
            }
            Err(err) => {
                let msg = redact_text(&err.to_string(), secrets);
                writeln!(
                    out,
                    "Failed to update profile '{}' (id={}): {msg}",
                    entry.name, entry.id
                )?;
                failures.push((entry.id.clone(), entry.name.clone(), msg));
            }
        }
    }

    let mut reload_error: Option<String> = None;
    if let Some(active_id) = active_id {
        let active_updated = succeeded.iter().any(|id| id == &active_id);
        if active_updated || force_reload {
            match profiles.build_active_config(&active_id).await {
                Ok((source, report)) => {
                    if let Err(err) = backend.reload_config(source.clone()).await {
                        reload_error = Some(redact_text(&err.to_string(), secrets));
                    } else {
                        writeln!(out, "Rebuilt and reloaded active profile '{active_id}'")?;
                        write_reload_notice(&source, out)?;
                        write_warnings(&report, out)?;
                    }
                }
                Err(err) => {
                    reload_error = Some(redact_text(&err.to_string(), secrets));
                }
            }
        }
    }

    writeln!(
        out,
        "Update summary: {} succeeded, {} failed",
        succeeded.len(),
        failures.len()
    )?;

    if let Some(err) = reload_error {
        bail!(
            "profile update finished ({} succeeded, {} failed), but reloading active config failed: {err}",
            succeeded.len(),
            failures.len()
        );
    }

    if !failures.is_empty() {
        let failed_ids: Vec<&str> = failures.iter().map(|(id, _, _)| id.as_str()).collect();
        bail!(
            "{} of {} remote profile(s) failed to update: {}",
            failures.len(),
            remote_entries.len(),
            failed_ids.join(", ")
        );
    }

    Ok(())
}

fn write_warnings(report: &ProfileValidationReport, out: &mut dyn Write) -> Result<()> {
    for warning in &report.warnings {
        let path_part = if warning.path.is_empty() {
            String::new()
        } else {
            format!(" ({})", warning.path)
        };
        let code_part = if warning.code.is_empty() {
            String::new()
        } else {
            format!("[{}] ", warning.code)
        };
        writeln!(
            out,
            "  warning [{}]: {code_part}{}{path_part}",
            warning.level, warning.message
        )?;
    }
    Ok(())
}

fn write_reload_notice(source: &ConfigReloadSource, out: &mut dyn Write) -> Result<()> {
    if matches!(source, ConfigReloadSource::Payload(_)) {
        writeln!(
            out,
            "Notice: reloaded using transient payload (changes will not persist across restart or SIGHUP)"
        )?;
    }
    Ok(())
}

fn on_off(enabled: bool) -> &'static str {
    if enabled { "on" } else { "off" }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut idx = 0;
    while value >= 1024.0 && idx + 1 < UNITS.len() {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[idx])
    }
}

fn compute_uptime_secs(started_at_unix: u64) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    now.saturating_sub(started_at_unix)
}

fn format_uptime(total_secs: u64) -> String {
    let days = total_secs / 86_400;
    let rem = total_secs % 86_400;
    let hours = rem / 3600;
    let mins = (rem % 3600) / 60;
    let secs = rem % 60;
    if days > 0 {
        format!("{days}d {hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{hours:02}:{mins:02}:{secs:02}")
    }
}

/// 生成 `cordtui status --json` 的合法 RFC 8259 JSON 输出（零额外依赖）。
fn render_status_json(
    backend_mode: &str,
    runtime: Option<&CoreRuntimeInfo>,
    uptime_secs: Option<u64>,
    version: &CoreVersion,
    general: &GeneralConfig,
    catalog: &ProxyCatalog,
    connections: &ConnectionSnapshot,
) -> String {
    let engine_state = runtime
        .map(|r| r.engine_state.as_str())
        .filter(|s| !s.is_empty());
    let started_at_unix = runtime.and_then(|r| r.started_at_unix);

    let mut out = String::from("{\n");
    let _ = writeln!(out, "  \"backend_mode\": {},", json_string(backend_mode));
    let _ = writeln!(
        out,
        "  \"engine_state\": {},",
        json_opt_string(engine_state)
    );
    let _ = writeln!(
        out,
        "  \"started_at_unix\": {},",
        started_at_unix.map_or_else(|| "null".to_owned(), |v| v.to_string())
    );
    let _ = writeln!(
        out,
        "  \"uptime_secs\": {},",
        uptime_secs.map_or_else(|| "null".to_owned(), |v| v.to_string())
    );
    let _ = writeln!(out, "  \"version\": {},", json_string(&version.version));
    let _ = writeln!(out, "  \"meta\": {},", version.meta);
    let _ = writeln!(out, "  \"mode\": {},", json_string(general.mode.as_str()));
    let _ = writeln!(out, "  \"tun\": {{");
    let _ = writeln!(out, "    \"enable\": {},", general.tun.enable);
    let _ = writeln!(
        out,
        "    \"device\": {}",
        json_opt_string(general.tun.device.as_deref())
    );
    let _ = writeln!(out, "  }},");
    let _ = writeln!(out, "  \"mixed_port\": {},", general.mixed_port);
    let _ = writeln!(out, "  \"allow_lan\": {},", general.allow_lan);
    let _ = writeln!(out, "  \"ipv6\": {},", general.ipv6);
    let _ = writeln!(
        out,
        "  \"log_level\": {},",
        json_string(general.log_level.as_str())
    );
    let _ = writeln!(out, "  \"connections\": {{");
    let _ = writeln!(out, "    \"active\": {},", connections.connections.len());
    let _ = writeln!(out, "    \"upload_total\": {},", connections.upload_total);
    let _ = writeln!(
        out,
        "    \"download_total\": {}",
        connections.download_total
    );
    let _ = writeln!(out, "  }},");
    let _ = write!(out, "  \"proxy_groups\": [");
    if catalog.groups.is_empty() {
        out.push_str("]\n");
    } else {
        out.push('\n');
        for (idx, group) in catalog.groups.iter().enumerate() {
            let _ = writeln!(out, "    {{");
            let _ = writeln!(out, "      \"name\": {},", json_string(&group.name));
            let _ = writeln!(
                out,
                "      \"type\": {},",
                json_string(group.group_type.as_str())
            );
            let _ = writeln!(
                out,
                "      \"now\": {},",
                json_opt_string(group.now.as_deref())
            );
            let _ = writeln!(
                out,
                "      \"fixed\": {},",
                json_opt_string(group.fixed.as_deref())
            );
            let _ = writeln!(out, "      \"member_count\": {}", group.members.len());
            if idx + 1 == catalog.groups.len() {
                let _ = writeln!(out, "    }}");
            } else {
                let _ = writeln!(out, "    }},");
            }
        }
        out.push_str("  ]\n");
    }
    out.push('}');
    out
}

fn json_opt_string(value: Option<&str>) -> String {
    match value {
        Some(s) => json_string(s),
        None => "null".to_owned(),
    }
}

fn json_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 执行 `cordtui sysproxy <on|off|status|install-hook|uninstall-hook>`（离线操作无需后端连接）。
pub async fn execute_sysproxy_command(
    action: &SysProxyAction,
    ctx: &SysProxyContext,
    backend: Option<&dyn CoreBackend>,
    out: &mut dyn Write,
) -> Result<()> {
    match action {
        SysProxyAction::On { port } => {
            let resolved_port = match port {
                Some(p) if *p > 0 => *p,
                Some(_) => bail!("invalid proxy port 0: expected 1..=65535"),
                None => resolve_port_from_backend(backend).await?,
            };
            let status = sysproxy::apply_enabled(ctx, true, resolved_port)?;
            writeln!(
                out,
                "System proxy enabled (127.0.0.1:{}, scope={})",
                status.port, status.scope
            )?;
            if !status.has_shell_hook {
                writeln!(
                    out,
                    "Tip: run `cordtui sysproxy install-hook` so idle Bash shells auto-sync on next prompt."
                )?;
            }
            writeln!(
                out,
                "Note: running non-shell daemons are unaffected; enable TUN for transparent traffic capture."
            )?;
            Ok(())
        }
        SysProxyAction::Off => {
            let status = sysproxy::apply_enabled(ctx, false, 0)?;
            writeln!(out, "System proxy disabled (scope={})", status.scope)?;
            Ok(())
        }
        SysProxyAction::Status { json } => {
            let status = sysproxy::inspect_status(ctx)?;
            if *json {
                writeln!(out, "{}", render_sysproxy_status_json(&status))?;
            } else {
                writeln!(out, "Enabled:     {}", on_off(status.enabled))?;
                writeln!(out, "Port:        {}", status.port)?;
                writeln!(out, "Scope:       {}", status.scope)?;
                writeln!(out, "Shell Hook:  {}", on_off(status.has_shell_hook))?;
                writeln!(out, "No Proxy:    {}", status.no_proxy)?;
            }
            Ok(())
        }
        SysProxyAction::InstallHook => {
            let path = sysproxy::install_shell_hook(ctx)?;
            writeln!(
                out,
                "Installed cordtui sysproxy hook into {}",
                path.display()
            )?;
            writeln!(
                out,
                "Reload current shell with `source {}` or open a new Bash session.",
                path.display()
            )?;
            Ok(())
        }
        SysProxyAction::UninstallHook => {
            let (path, removed) = sysproxy::uninstall_shell_hook(ctx)?;
            if removed {
                writeln!(out, "Removed cordtui sysproxy hook from {}", path.display())?;
            } else {
                writeln!(out, "No cordtui sysproxy hook found in {}", path.display())?;
            }
            Ok(())
        }
    }
}

/// 执行 `cordtui proxy-env [--port N] [--unset]`（输出标准 POSIX export/unset 片段）。
pub async fn execute_proxy_env_command(
    port: Option<u16>,
    unset: bool,
    ctx: &SysProxyContext,
    backend: Option<&dyn CoreBackend>,
    out: &mut dyn Write,
) -> Result<()> {
    if unset {
        write!(out, "{}", sysproxy::render_proxy_env_unset())?;
        return Ok(());
    }
    let resolved_port = match port {
        Some(p) if p > 0 => p,
        Some(_) => bail!("invalid proxy port 0: expected 1..=65535"),
        None => {
            let status = sysproxy::inspect_status(ctx)?;
            if status.enabled && status.port > 0 {
                status.port
            } else {
                resolve_port_from_backend(backend).await?
            }
        }
    };
    let script = sysproxy::render_proxy_env_exports(resolved_port, sysproxy::DEFAULT_NO_PROXY)?;
    write!(out, "{script}")?;
    Ok(())
}

async fn resolve_port_from_backend(backend: Option<&dyn CoreBackend>) -> Result<u16> {
    let Some(backend) = backend else {
        bail!("cannot determine proxy port: pass `--port <N>` or ensure concord core is reachable");
    };
    let general = backend.general().await?;
    if general.mixed_port == 0 {
        bail!(
            "running core reports mixed_port=0; configure a non-zero mixed-port or pass `--port <N>`"
        );
    }
    Ok(general.mixed_port)
}

fn render_sysproxy_status_json(status: &SystemProxyStatus) -> String {
    format!(
        "{{\n  \"enabled\": {},\n  \"port\": {},\n  \"scope\": {},\n  \"has_shell_hook\": {},\n  \"no_proxy\": {}\n}}",
        status.enabled,
        status.port,
        json_string(&status.scope),
        status.has_shell_hook,
        json_string(&status.no_proxy),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_escapes_quotes_backslashes_and_controls() {
        assert_eq!(
            json_string("a\"b\\c\n\t\x01"),
            "\"a\\\"b\\\\c\\n\\t\\u0001\""
        );
    }
}
