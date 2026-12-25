//! 页面 6：内核设置、规则管理与资源 Providers（Settings / Rules / Providers）。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::Span;
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::action::SettingsSection;
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::state::{AppState, ProviderKind};
use crate::theme;
use crate::views::compute_scroll_offset;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3)])
        .split(area);

    render_section_bar(frame, chunks[0], state, hit_map);

    match state.settings.section {
        SettingsSection::General => render_general(frame, chunks[1], state, hit_map),
        SettingsSection::Rules => render_rules(frame, chunks[1], state, hit_map),
        SettingsSection::Providers => render_providers(frame, chunks[1], state, hit_map),
    }
}

fn render_section_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let mut x = area.x;
    let right_edge = area.x.saturating_add(area.width);

    let counts = [
        7usize,
        state.settings.rules.len(),
        state.settings.providers.proxies.len() + state.settings.providers.rules.len(),
    ];

    for (idx, section) in SettingsSection::ALL.into_iter().enumerate() {
        let label = format!(" {} ({}) ", section.label(), counts[idx]);
        let w = (label.chars().count() as u16).min(right_edge.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, area.y, w, 1);
        let style = if state.settings.section == section {
            theme::active_tab_style()
        } else {
            theme::inactive_tab_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        hit_map.register(rect, MouseTarget::SettingsSectionTab(section));
        x = x.saturating_add(w).saturating_add(1);
    }

    // 右侧运维按钮：清理缓存与更新 Geo
    let geo_btn = " [g] Update Geo ";
    let flush_btn = " [f] Flush Cache ";
    let geo_w = geo_btn.chars().count() as u16;
    let flush_w = flush_btn.chars().count() as u16;

    let mut rx = right_edge;
    if rx >= x + geo_w {
        rx -= geo_w;
        let rect = Rect::new(rx, area.y, geo_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(geo_btn, theme::badge_style(Color::Gray))),
            rect,
        );
        hit_map.register(rect, MouseTarget::SettingsUpdateGeoButton);
    }
    rx = rx.saturating_sub(1);
    if rx >= x + flush_w {
        rx -= flush_w;
        let rect = Rect::new(rx, area.y, flush_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(flush_btn, theme::badge_style(theme::WARNING))),
            rect,
        );
        hit_map.register(rect, MouseTarget::SettingsFlushCacheButton);
    }
}

fn render_general(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let block = Block::default()
        .title(" General Settings (Enter/Space to edit or toggle) ")
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(
        inner,
        MouseTarget::ScrollArea(ScrollRegion::SettingsGeneral),
    );

    let items: [(&str, String, &str); 7] = [
        (
            "mode",
            state.general.mode.as_str().to_uppercase(),
            "Cycle Rule / Global / Direct",
        ),
        (
            "tun.enable",
            bool_label(state.general.tun.enable),
            "Toggle TUN virtual network interface",
        ),
        (
            "allow-lan",
            bool_label(state.general.allow_lan),
            "Allow connections from LAN peers",
        ),
        (
            "ipv6",
            bool_label(state.general.ipv6),
            "Enable IPv6 routing and DNS",
        ),
        (
            "log-level",
            state.general.log_level.as_str().to_uppercase(),
            "Cycle core log verbosity",
        ),
        (
            "mixed-port",
            state.general.mixed_port.to_string(),
            "Press Enter/Space to edit mixed proxy port",
        ),
        (
            "tcp-concurrent",
            bool_label(state.general.tcp_concurrent),
            "Enable concurrent TCP dialing",
        ),
    ];

    for (idx, (key, val, desc)) in items.iter().enumerate() {
        if idx >= usize::from(inner.height) {
            break;
        }
        let row_rect = Rect::new(inner.x, inner.y + idx as u16, inner.width, 1);
        let is_selected = idx == state.settings.general_selected;
        let text = format!(" {:<18} {:<12} {}", key, val, desc);
        let style = if is_selected {
            theme::selected_row_style(true)
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), row_rect);
        hit_map.register(row_rect, MouseTarget::SettingsGeneralRow(idx));
    }
}

fn render_rules(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let show_search = state.settings.rule_searching || !state.settings.rule_search.is_empty();
    let (search_area, list_area) = if show_search {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(area);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, area)
    };

    if let Some(bar) = search_area {
        let text = if state.settings.rule_searching {
            format!(" Rule Filter: /{}_", state.settings.rule_search)
        } else {
            format!(" Rule Filter: /{}", state.settings.rule_search)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(text, Style::default().fg(theme::ACCENT))),
            bar,
        );
    }

    let rules = state.settings.filtered_rules();
    let total = rules.len();
    let block = Block::default()
        .title(format!(
            " Rules ({total}) [Enter/Space: Toggle Disable, /: Filter] "
        ))
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(list_area);
    frame.render_widget(block, list_area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::SettingsRules));

    let height = usize::from(inner.height);
    if height == 0 || total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(" No matching rules", theme::muted_style())),
            inner,
        );
        return;
    }

    let selected = state.settings.rule_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.settings.rule_scroll, height, total);
    let rows: Vec<(usize, bool, String)> = rules
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .map(|(abs_idx, rule)| {
            let status = if rule.disabled { "[OFF]" } else { "[ON] " };
            let line = format!(
                " #{:<4} {status} {:<16} {:<30} -> {}",
                rule.index, rule.rule_type, rule.payload, rule.proxy
            );
            (abs_idx, rule.disabled, line)
        })
        .collect();
    state.settings.rule_scroll = scroll;

    for (row_idx, (abs_idx, disabled, text)) in rows.into_iter().enumerate() {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let style = if abs_idx == selected {
            theme::selected_row_style(true)
        } else if disabled {
            theme::muted_style()
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), row_rect);
        hit_map.register(row_rect, MouseTarget::SettingsRuleRow(abs_idx));
    }
}

fn render_providers(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let rows = state.settings.provider_rows();
    let total = rows.len();
    let block = Block::default()
        .title(format!(
            " Providers ({total}) [Enter/u: Update  t: Healthcheck Proxy Provider] "
        ))
        .borders(Borders::ALL)
        .border_style(theme::focused_border_style());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(
        inner,
        MouseTarget::ScrollArea(ScrollRegion::SettingsProviders),
    );

    let height = usize::from(inner.height);
    if height == 0 || total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                " No proxy or rule providers configured",
                theme::muted_style(),
            )),
            inner,
        );
        return;
    }

    let selected = state.settings.provider_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.settings.provider_scroll, height, total);
    let rendered: Vec<(usize, String)> = rows
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .map(|(abs_idx, row)| {
            let kind = match row.kind {
                ProviderKind::Proxy => "PROXY",
                ProviderKind::Rule => "RULE ",
            };
            let updated = row.item.updated_at_rfc3339.as_deref().unwrap_or("-");
            let behavior = row.item.behavior.as_deref().unwrap_or("-");
            let text = format!(
                " [{kind}] {:<22} {:<8} {:<10} count={:<5} updated={updated}",
                row.item.name, row.item.vehicle_type, behavior, row.item.count
            );
            (abs_idx, text)
        })
        .collect();
    state.settings.provider_scroll = scroll;

    for (row_idx, (abs_idx, text)) in rendered.into_iter().enumerate() {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let style = if abs_idx == selected {
            theme::selected_row_style(true)
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), row_rect);
        hit_map.register(row_rect, MouseTarget::SettingsProviderRow(abs_idx));
    }
}

fn bool_label(value: bool) -> String {
    if value { "ON".into() } else { "OFF".into() }
}
