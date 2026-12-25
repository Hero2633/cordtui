//! 终端视图渲染分发：顶栏、Tab 栏、各页面工作区、底栏与弹窗覆盖层。

pub mod connections;
pub mod logs;
pub mod modals;
pub mod overview;
pub mod profiles;
pub mod proxies;
pub mod settings;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::action::Tab;
use crate::hit_map::{HitMap, MouseTarget};
use crate::state::{AppState, StatusTone};
use crate::theme;

/// 根据当前列表长度、选中下标与视口高度计算滚动偏移，确保选中项始终可见。
pub(crate) fn compute_scroll_offset(
    selected: usize,
    current_scroll: usize,
    viewport_height: usize,
    total_len: usize,
) -> usize {
    if viewport_height == 0 || total_len <= viewport_height {
        return 0;
    }
    let max_scroll = total_len.saturating_sub(viewport_height);
    let mut scroll = current_scroll.min(max_scroll);
    if selected < scroll {
        scroll = selected;
    } else if selected >= scroll + viewport_height {
        scroll = selected + 1 - viewport_height;
    }
    scroll.min(max_scroll)
}

/// 顶层渲染入口：每帧先清空 `HitMap`，再按绘制顺序渲染并注册可点击区域。
pub fn render(frame: &mut Frame<'_>, state: &mut AppState, hit_map: &mut HitMap) {
    hit_map.clear();
    let area = frame.area();
    if area.width < 10 || area.height < 4 {
        let msg = Paragraph::new("Terminal too small (min 10x4)");
        frame.render_widget(msg, area);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(2),
            Constraint::Length(1),
        ])
        .split(area);

    render_top_bar(frame, chunks[0], state, hit_map);
    render_tab_bar(frame, chunks[1], state, hit_map);

    match state.active_tab {
        Tab::Overview => overview::render(frame, chunks[2], state, hit_map),
        Tab::Proxies => proxies::render(frame, chunks[2], state, hit_map),
        Tab::Profiles => profiles::render(frame, chunks[2], state, hit_map),
        Tab::Connections => connections::render(frame, chunks[2], state, hit_map),
        Tab::Logs => logs::render(frame, chunks[2], state, hit_map),
        Tab::Settings => settings::render(frame, chunks[2], state, hit_map),
    }

    render_bottom_bar(frame, chunks[3], state, hit_map);

    if state.modal.is_some() {
        modals::render(frame, area, state, hit_map);
    }
}

fn render_top_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let status_dot = if state.connected { "●" } else { "○" };
    let status_color = if state.connected {
        theme::SUCCESS
    } else {
        theme::DANGER
    };
    let version = if state.core_version.version.is_empty() {
        "offline".to_owned()
    } else {
        format!("core {}", state.core_version.version)
    };

    let mode_label = format!(" Mode: {} ", state.general.mode.as_str().to_uppercase());
    let tun_label = if state.general.tun.enable {
        " TUN: ON "
    } else {
        " TUN: OFF "
    };
    let refresh_label = " ↻ ";

    let mode_w = mode_label.chars().count() as u16;
    let tun_w = tun_label.chars().count() as u16;
    let refresh_w = refresh_label.chars().count() as u16;
    let right_total = mode_w + 1 + tun_w + 1 + refresh_w;

    let left_w = area.width.saturating_sub(right_total);
    let left_area = Rect::new(area.x, area.y, left_w, 1);

    let mut left_spans = vec![
        Span::styled(" cordtui ", theme::title_style()),
        Span::styled(status_dot, Style::default().fg(status_color)),
        Span::raw(format!(" {version}")),
    ];
    if let Some(notice) = &state.stream_notice {
        left_spans.push(Span::styled(
            format!("  [{notice}]"),
            theme::status_warn_style(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(left_spans)), left_area);

    // 右侧交互徽章：Mode / TUN / Refresh
    let mut cursor_x = area.x.saturating_add(area.width);
    if cursor_x >= refresh_w {
        cursor_x -= refresh_w;
        let rect = Rect::new(cursor_x, area.y, refresh_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(refresh_label, theme::badge_style(Color::Gray))),
            rect,
        );
        hit_map.register(rect, MouseTarget::RefreshButton);
    }
    cursor_x = cursor_x.saturating_sub(1);
    if cursor_x >= area.x + tun_w {
        cursor_x -= tun_w;
        let rect = Rect::new(cursor_x, area.y, tun_w, 1);
        let bg = if state.general.tun.enable {
            theme::SUCCESS
        } else {
            Color::DarkGray
        };
        frame.render_widget(
            Paragraph::new(Span::styled(tun_label, theme::badge_style(bg))),
            rect,
        );
        hit_map.register(rect, MouseTarget::TunBadge);
    }
    cursor_x = cursor_x.saturating_sub(1);
    if cursor_x >= area.x + mode_w {
        cursor_x -= mode_w;
        let rect = Rect::new(cursor_x, area.y, mode_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(mode_label, theme::badge_style(theme::ACCENT))),
            rect,
        );
        hit_map.register(rect, MouseTarget::ModeBadge);
    }
}

fn render_tab_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let mut x = area.x;
    let right_edge = area.x.saturating_add(area.width);

    for tab in Tab::ALL {
        let text = format!(" {} ", tab.label());
        let width = text.chars().count() as u16;
        if x >= right_edge {
            break;
        }
        let clipped_w = width.min(right_edge - x);
        let rect = Rect::new(x, area.y, clipped_w, 1);
        let style = if tab == state.active_tab {
            theme::active_tab_style()
        } else {
            theme::inactive_tab_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), rect);
        hit_map.register(rect, MouseTarget::Tab(tab));
        x = x.saturating_add(clipped_w).saturating_add(1);
    }
}

fn render_bottom_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let help_label = " ? Help ";
    let cmd_label = " Ctrl+P Commands ";
    let help_w = help_label.chars().count() as u16;
    let cmd_w = cmd_label.chars().count() as u16;
    let buttons_w = help_w + 1 + cmd_w;

    let left_w = area.width.saturating_sub(buttons_w + 1);
    let left_rect = Rect::new(area.x, area.y, left_w, 1);

    let left_line = if let Some(status) = &state.status {
        let style = match status.tone {
            StatusTone::Info => Style::default().fg(theme::ACCENT),
            StatusTone::Success => theme::status_ok_style(),
            StatusTone::Warning => theme::status_warn_style(),
            StatusTone::Error => theme::status_error_style(),
        };
        Line::from(Span::styled(format!(" {}", status.text), style))
    } else {
        Line::from(Span::styled(
            format!(" {}", default_hint(state.active_tab)),
            theme::muted_style(),
        ))
    };
    frame.render_widget(Paragraph::new(left_line), left_rect);

    let mut x = area.x.saturating_add(area.width);
    if x >= area.x + cmd_w {
        x -= cmd_w;
        let rect = Rect::new(x, area.y, cmd_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                cmd_label,
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Gray)
                    .add_modifier(Modifier::BOLD),
            )),
            rect,
        );
        hit_map.register(rect, MouseTarget::CommandPaletteButton);
    }
    x = x.saturating_sub(1);
    if x >= area.x + help_w {
        x -= help_w;
        let rect = Rect::new(x, area.y, help_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                help_label,
                Style::default()
                    .fg(Color::Black)
                    .bg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            )),
            rect,
        );
        hit_map.register(rect, MouseTarget::HelpButton);
    }
}

fn default_hint(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "m: Mode  T/Space: TUN  r: Refresh  q: Quit",
        Tab::Proxies => {
            "h/l: Pane  Enter: Select  t: Test  T: Test Group  u: Unfix  s: Sort  /: Filter"
        }
        Tab::Profiles => {
            "Enter: Activate  a: Import  u: Update  U: Update All  v: Validate  d: Delete"
        }
        Tab::Connections => "s: Sort  /: Filter  Space: Pause  x: Close  X: Close All",
        Tab::Logs => "Space: Pause  f: Min Level  c: Clear  /: Filter",
        Tab::Settings => "h/l: Section  Enter/Space: Toggle  f: Flush Cache  g: Update Geo",
    }
}
