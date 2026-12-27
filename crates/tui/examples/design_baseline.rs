//! 离线导出真实渲染器的单元格。仅使用仓库样例，不连接守护进程。
mod support;
use cordtui_domain::UiLanguage;
use cordtui_tui::{Action, AppState, HitMap, RequestsLeftTab, Tab, ToolsSubpage, render};
use ratatui::{Terminal, backend::TestBackend};
use std::{env, fs, io, path::Path};
use support::sample;
fn capture(dir: &Path, size: (u16, u16), name: &str, mut state: AppState) -> io::Result<()> {
    let (width, height) = size;
    state.terminal_size = size;
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    let mut hits = HitMap::new();
    terminal.draw(|frame| render(frame, &mut state, &mut hits))?;
    support::write_cells(dir, name, terminal.backend().buffer())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let dir = args.next().ok_or("expected output directory")?;
    let size = (
        args.next().ok_or("width")?.parse()?,
        args.next().ok_or("height")?.parse()?,
    );
    let lang = match args.next().as_deref() {
        Some("en") => UiLanguage::EnUs,
        Some("zh") => UiLanguage::ZhCn,
        _ => return Err("expected en or zh".into()),
    };
    let dir = Path::new(&dir);
    fs::create_dir_all(dir)?;
    let mut base = sample(lang);
    use cordtui_tui::preferences::Density;
    base.preferences.density = match args.next().as_deref() {
        None | Some("comfortable") => Density::Comfortable,
        Some("balanced") => Density::Balanced,
        Some("compact") => Density::Compact,
        _ => return Err("expected comfortable, balanced or compact".into()),
    };
    let mode = args.next();
    if mode.as_deref() == Some("--gallery") {
        base.profiles.store_available = true;
        let zh = lang == UiLanguage::ZhCn;
        base.profiles.entries[0].name = if zh { "本地示例" } else { "Local sample" }.into();
        let mut remote = base.profiles.entries[0].clone();
        remote.name = if zh { "远程示例" } else { "Remote sample" }.into();
        remote.active = false;
        remote.id = "remote".into();
        remote.source_url = Some("https://example.com/demo.yaml".into());
        base.profiles.entries.push(remote);
        base.runtime_info.get_or_insert_default().daemon_version =
            Some(env!("CARGO_PKG_VERSION").into());
        if let Some(r) = base.persisted_traffic_report.as_mut() {
            use cordtui_domain::{TrafficBucket, TrafficRankItem};
            r.buckets = (0..24)
                .map(|i| TrafficBucket {
                    label: format!("{i:02}:00"),
                    proxy_bytes: ((i * 41 + 13) % 57 + 3) * 1048576,
                    direct_bytes: ((i * 7 + 4) % 16 + 1) * 1048576,
                })
                .collect();
            r.proxy_bytes = r.buckets.iter().map(|b| b.proxy_bytes).sum();
            r.direct_bytes = r.buckets.iter().map(|b| b.direct_bytes).sum();
            r.total_bytes = r.proxy_bytes + r.direct_bytes;
            r.proxy_ratio_percent = (100 * r.proxy_bytes / r.total_bytes) as u8;
            r.upload_bytes = r.total_bytes / 8;
            r.download_bytes = r.total_bytes - r.upload_bytes;
            let list = |ns: [&str; 3]| {
                ns.into_iter()
                    .zip([5, 2, 1])
                    .map(|(name, x)| TrafficRankItem {
                        name: name.into(),
                        total_bytes: r.total_bytes * x / 8,
                    })
                    .collect::<Vec<_>>()
            };
            r.top_apps = list(["Browser", "Terminal", "Updater"]);
            r.top_nodes = list(["HK-01", "JP-01", "DIRECT"]);
            r.top_domains = list(["example.com", "example.org", "example.net"]);
            r.all_apps = r.top_apps.clone();
            r.all_domains = r.top_domains.clone();
            r.all_nodes = r.top_nodes.clone();
            r.total_app_count = 3;
            r.total_domain_count = 3;
            r.total_node_count = 3;
        }

        let mut edit = base.clone();
        edit.reduce(Action::SwitchTab(Tab::Profiles));
        edit.reduce(Action::OpenEditProfileModal);
        capture(dir, size, "EditProfile", edit)?;
        let mut proxy = base.clone();
        let catalog = &mut proxy.proxies.catalog;
        for (i, region) in [
            "SG", "TW", "DE", "US", "GB", "FR", "CA", "AU", "NL", "IT", "ES", "KR", "IN", "BR",
            "FI", "SE",
        ]
        .iter()
        .enumerate()
        {
            let name = format!("{region}-01");
            catalog.groups[0].members.push(name.clone());
            catalog.nodes.push(cordtui_domain::ProxyNode {
                name,
                node_type: if i % 2 == 0 { "Trojan" } else { "Shadowsocks" }.into(),
                delay_ms: Some(32 + (i as u32 * 37) % 210),
                alive: true,
                udp: true,
            });
        }

        proxy.reduce(Action::SwitchTab(Tab::Proxies));
        proxy.proxies.selected_node = 1;
        let mut terminal = Terminal::new(TestBackend::new(size.0, size.1))?;
        let mut hits = HitMap::new();
        terminal.draw(|f| render(f, &mut proxy, &mut hits))?;
        if let Some((x, y)) = hits.center_of(&cordtui_tui::MouseTarget::ProxyNodeDelayButton {
            group_index: 0,
            node_index: 4,
        }) {
            hits.move_pointer(x, y);
            terminal.draw(|f| render(f, &mut proxy, &mut hits))?;
        }
        support::write_cells(dir, "Hover", terminal.backend().buffer())?;
    }
    if mode.as_deref() == Some("--updates") {
        use cordtui_domain::release::Release;
        use cordtui_tui::{UpgradeScope, state::now_unix_secs};
        let client = env!("CARGO_PKG_VERSION");
        base.runtime_info.get_or_insert_default().daemon_version = Some(client.into());
        base.core_version.version = "0.1.1+3".into();
        for (check, tag) in base.release_checks.iter_mut().zip(["v0.2.0", "v0.1.1+10"]) {
            check.finish(
                Ok(Release {
                    tag: tag.into(),
                    digests: vec![],
                }),
                now_unix_secs(),
            );
        }
        base.reduce(Action::OpenToolsSubpage(ToolsSubpage::About));
        capture(dir, size, "About", base.clone())?;
        base.reduce(Action::RequestUpgrade(UpgradeScope::All));
        return Ok(capture(dir, size, "Confirm", base)?);
    }
    let save = |name: &str, action: Action| {
        let mut state = base.clone();
        state.reduce(action);
        capture(dir, size, name, state)
    };
    for tab in Tab::ALL {
        save(&format!("{tab:?}"), Action::SwitchTab(tab))?;
    }
    use ToolsSubpage::*;
    for page in [
        Resources,
        Network,
        Dns,
        Logs,
        Tailscale,
        MitmCapture,
        MitmCertificate,
        MitmModules,
        MitmHostnames,
        MitmOptions,
        Theme,
        Keybindings,
        About,
        Backup,
        General,
        Tun,
        Sniffer,
        Ntp,
    ] {
        save(&format!("Tools-{page:?}"), Action::OpenToolsSubpage(page))?;
    }
    save("Commands", Action::OpenCommandPalette)?;
    save("Help", Action::ToggleHelpModal)?;
    for tab in [RequestsLeftTab::Http, RequestsLeftTab::Dns] {
        let mut state = base.clone();
        state.active_tab = Tab::Requests;
        state.requests.left_tab = tab;
        capture(dir, size, &format!("Requests-{tab:?}"), state)?;
    }
    Ok(())
}
