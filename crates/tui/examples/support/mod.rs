use cordtui_domain::{BackendCapabilities, MockBackend, ProfileEntry, UiLanguage};
use cordtui_tui::{AppState, RequestsLeftTab, TuiConfig, theme};
use ratatui::{
    buffer::Buffer,
    style::{Color, Modifier},
};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub fn sample(language: UiLanguage) -> AppState {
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
    state.proxies.catalog = data.proxies.into();
    state.connections.snapshot = data.connections.into();
    state.requests.left_tab = RequestsLeftTab::Connections;
    state.capture_overview = data.capture_overview;
    state.dns_records = data.recent_dns.into();
    state.overview.exit_ip = data.exit_ip;
    state.overview.exit_ip_probing = false;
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

pub fn write_cells(dir: &Path, name: &str, buf: &Buffer) -> io::Result<()> {
    let (width, height) = (buf.area.width, buf.area.height);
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
