//! 离线导出真实渲染器的单元格。仅使用仓库样例，不连接守护进程。
use cordtui_domain::{BackendCapabilities, MockBackend, ProfileEntry, UiLanguage};
use cordtui_tui::{
    Action, AppState, HitMap, RequestsLeftTab, Tab, ToolsSubpage, TuiConfig, render, theme,
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    style::{Color, Modifier},
};
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};

fn sample(language: UiLanguage) -> AppState {
    let data = MockBackend::with_daemon_sample_data().snapshot();
    let mut state = AppState::new(
        &TuiConfig {
            language,
            ..Default::default()
        },
        true,
        BackendCapabilities::daemon_native(),
    );
    state.connected = true;
    state.status = None;
    state.core_version = data.version;
    state.general = data.general;
    state.runtime_info = data.runtime_info;
    if let Some(runtime) = &mut state.runtime_info {
        runtime.started_at_unix = None;
    }
    state.proxies.catalog = data.proxies;
    state.connections.snapshot = data.connections;
    state.requests.left_tab = RequestsLeftTab::Connections;
    state.capture_overview = data.capture_overview;
    state.dns_records = data.recent_dns.into();
    state.overview.exit_ip = data.exit_ip;
    state.overview.intranet_ip = Some("192.0.2.10".into());
    state.overview.app_memory_bytes = 8 << 20;
    state.overview.current_memory.in_use_bytes = 32 << 20;
    state.overview.current_traffic.down_bytes_per_sec = 3145728;
    state.overview.current_traffic.up_bytes_per_sec = 131072;
    state.overview.up_history = (1..=48).map(|i| (i * 17 % 23) * 8192).collect();
    state.overview.down_history = (1..=48).map(|i| (i * 7 % 17) * 262144).collect();
    state.overview.peak_up = 23 * 8192;
    state.overview.peak_down = 17 * 262144;
    state.profiles.loaded = true;
    state.profiles.entries.push(ProfileEntry {
        id: "sample".into(),
        name: "示例 / Sample".into(),
        active: true,
        source_url: None,
        updated_at_rfc3339: None,
        subscription_info: None,
        auto_update: None,
        auto_update_interval_minutes: None,
        has_age_key: false,
    });
    state.persisted_traffic_report = data.traffic_report;
    state.tools.rules = data.rules;
    state.tools.providers = data.providers;
    state.tailnet_status = data.tailnet;
    state.mitm_status = data.mitm;
    state
}

fn rgb(color: Color, fallback: &str) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("{r:02x}{g:02x}{b:02x}"),
        Color::Reset => fallback.into(),
        other => panic!("unsupported snapshot color {other:?}"),
    }
}

fn capture(dir: &Path, size: (u16, u16), name: &str, mut state: AppState) -> io::Result<()> {
    let (width, height) = size;
    state.terminal_size = size;
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    let mut hits = HitMap::new();
    terminal.draw(|frame| render(frame, &mut state, &mut hits))?;
    let buf = terminal.backend().buffer();
    let mut out = io::BufWriter::new(fs::File::create(dir.join(format!("{name}.cells")))?);
    writeln!(out, "{width} {height}")?;
    for y in 0..height {
        let mut x = 0;
        while x < width {
            let cell = &buf[(x, y)];
            let symbol = cell.symbol();
            let step = theme::display_width(symbol).max(1) as u16;
            let fg = rgb(cell.fg, "ffffff");
            let bg = rgb(cell.bg, "000000");
            let bold = u8::from(cell.modifier.contains(Modifier::BOLD));
            writeln!(out, "{x} {y} {step} {fg} {bg} {bold} {symbol}")?;
            x += step;
        }
    }
    out.flush()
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
    let base = sample(lang);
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
