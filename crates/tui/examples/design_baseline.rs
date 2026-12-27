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
    if args.next().as_deref() == Some("--updates") {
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
