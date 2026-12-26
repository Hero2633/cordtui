//! 页面 1：FlClash 1:1 仪表盘（Dashboard — 4 行无硬边框纯色块浮起卡片网格）。
//! - Row 1 (2:1:1): 状态与出口 IP 卡 + UP 上传 Braille 波形卡 + DN 下载 Braille 波形卡
//! - Row 2 (2:1:1): 出站三段胶囊卡 + 系统代理卡 + 虚拟网卡 TUN 卡
//! - Row 3 (23:25:28:24): 内网 IP/局域网代理卡 + 配置进度卡 + 2x2 服务状态卡 + 内存双色卡
//! - Row 4 (60:40): 3 胶囊连接/请求/DNS 切换卡 + 2 列策略组快捷卡

use cordtui_domain::TunnelMode;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::canvas::{Canvas, Line as CanvasLine};
use ratatui::widgets::{Block, Paragraph};

use crate::action::DashboardActivityTab;
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, icons};

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 6 || area.width < 12 {
        return;
    }

    // 无硬边框后每张卡减少 2 行边框占用，在 36~42 行终端上信息密度更均衡通透。
    let (r1, r2, r3) = if area.height >= 28 {
        (6, 3, 6)
    } else if area.height >= 20 {
        (5, 3, 5)
    } else {
        (4, 2, 4)
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(r1),
            Constraint::Length(r2),
            Constraint::Length(r3),
            Constraint::Min(0),
        ])
        .split(area);

    render_row1(frame, rows[0], state, hit_map);
    render_row2(frame, rows[1], state, hit_map);
    render_row3(frame, rows[2], state, hit_map);
    if rows[3].height >= 3 {
        render_row4(frame, rows[3], state, hit_map);
    }
}

fn card_col_gap(width: u16) -> u16 {
    if width >= 110 { 2 } else { 1 }
}

/// Row 1 (2:1:1)：状态卡（50%） + UP 上传波形卡（25%） + DN 下载波形卡（25%）
fn render_row1(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    if area.height < 2 || area.width < 12 {
        return;
    }
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(card_col_gap(area.width))
        .constraints([
            Constraint::Percentage(50),
            Constraint::Percentage(25),
            Constraint::Percentage(25),
        ])
        .split(area);

    render_status_card(frame, cols[0], state, hit_map);
    render_traffic_wave_card(
        frame,
        cols[1],
        state,
        true,
        state.overview.current_traffic.up_bytes_per_sec,
        state.overview.peak_up,
        state
            .connections
            .snapshot
            .upload_total
            .max(state.overview.session_upload_total),
        &state.overview.up_series(),
        theme::ACCENT,
    );
    render_traffic_wave_card(
        frame,
        cols[2],
        state,
        false,
        state.overview.current_traffic.down_bytes_per_sec,
        state.overview.peak_down,
        state
            .connections
            .snapshot
            .download_total
            .max(state.overview.session_download_total),
        &state.overview.down_series(),
        theme::SUCCESS,
    );
}

fn render_status_card(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    // 右侧预留暖琥珀橙纯色块状态徽章
    let (content_area, emblem_area) = if inner.width >= 32 {
        let split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(10), Constraint::Length(7)])
            .split(inner);
        (split[0], Some(split[1]))
    } else {
        (inner, None)
    };

    // 行 1：状态 + 运行/停止/离线胶囊 + 右上 [ 刷新 ]
    let top_row = Rect::new(content_area.x, content_area.y, content_area.width, 1);
    let engine_running = state.is_engine_running();
    let (pill_label, pill_fg, pill_bg) = if !state.connected {
        (
            format!(" {} {} ", icons::DOT_SOLID, t(lang, "离线", "Offline")),
            theme::TEXT_ON_ACCENT,
            theme::DANGER,
        )
    } else if engine_running {
        (
            format!(" {} {} ", icons::DOT_SOLID, t(lang, "运行中", "Running")),
            theme::TEXT_ON_ACCENT,
            theme::SUCCESS,
        )
    } else {
        (
            format!(" {} {} ", icons::DOT_SOLID, t(lang, "已停止", "Stopped")),
            theme::TEXT_ON_ACCENT,
            theme::WARNING,
        )
    };

    let refresh_label = format!("[ {} ]", t(lang, "刷新", "Refresh"));
    let refresh_w = theme::display_width(&refresh_label) as u16;
    if top_row.width > refresh_w + 2 {
        let rx = top_row.x + top_row.width - refresh_w;
        let refresh_rect = Rect::new(rx, top_row.y, refresh_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(refresh_label, theme::pill_subtle_style())),
            refresh_rect,
        );
        hit_map.register(refresh_rect, MouseTarget::OverviewRefreshExitIp);
    }
    let header_line = Line::from(vec![
        Span::styled(
            format!("{} ", t(lang, "状态", "Status")),
            theme::secondary_text_style(),
        ),
        Span::styled(pill_label, theme::pill_badge_style(pill_fg, pill_bg)),
    ]);
    frame.render_widget(
        Paragraph::new(header_line).style(theme::card_style()),
        Rect::new(
            top_row.x,
            top_row.y,
            top_row.width.saturating_sub(refresh_w + 1),
            1,
        ),
    );

    // 行 2：出口 IP + 国旗 Emoji（或 [CC] 回退）
    if content_area.height >= 2 {
        let ip_row = Rect::new(content_area.x, content_area.y + 1, content_area.width, 1);
        let ip_line = if let Some(info) = &state.overview.exit_ip {
            let prefix = info
                .flag_emoji()
                .or_else(|| {
                    info.country_code
                        .as_deref()
                        .map(|cc| format!("[{}]", cc.to_ascii_uppercase()))
                })
                .unwrap_or_else(|| icons::DOT_SOLID.into());
            Line::from(vec![
                Span::styled(format!("{prefix} "), Style::default().fg(theme::ACCENT)),
                Span::styled(
                    theme::truncate_display(
                        &info.ip,
                        usize::from(content_area.width.saturating_sub(4)),
                    ),
                    theme::heading_style(),
                ),
            ])
        } else if state.overview.exit_ip_probing {
            Line::from(Span::styled(
                t(lang, "探测出口 IP 中...", "Probing exit IP..."),
                Style::default().fg(theme::WARNING),
            ))
        } else {
            Line::from(Span::styled(
                t(lang, "核心就绪", "Core ready"),
                theme::heading_style(),
            ))
        };
        frame.render_widget(Paragraph::new(ip_line).style(theme::card_style()), ip_row);
    }

    // 行 3：紧凑胶囊标签（国家码 / 规则数 / 节点数）
    if content_area.height >= 3 {
        let tag_row = Rect::new(content_area.x, content_area.y + 2, content_area.width, 1);
        let mut tags = Vec::new();
        if let Some(cc) = state
            .overview
            .exit_ip
            .as_ref()
            .and_then(|e| e.country_code.as_deref())
        {
            tags.push(Span::styled(
                format!(" {} ", cc.to_ascii_uppercase()),
                theme::pill_active_tint_style(),
            ));
            tags.push(Span::raw(" "));
        }
        let rule_count = state.tools.rules.len();
        tags.push(Span::styled(
            match lang {
                crate::UiLanguage::ZhCn => format!(" {rule_count} 规则 "),
                crate::UiLanguage::EnUs => format!(" {rule_count} rules "),
            },
            theme::pill_subtle_style(),
        ));
        tags.push(Span::raw(" "));
        let node_count = state.proxies.catalog.nodes.len();
        tags.push(Span::styled(
            match lang {
                crate::UiLanguage::ZhCn => format!(" {node_count} 节点 "),
                crate::UiLanguage::EnUs => format!(" {node_count} nodes "),
            },
            theme::pill_subtle_style(),
        ));
        if let Some(faults) = state
            .runtime_info
            .as_ref()
            .map(|info| info.faults.len())
            .filter(|&n| n > 0)
        {
            tags.push(Span::raw(" "));
            tags.push(Span::styled(
                match lang {
                    crate::UiLanguage::ZhCn => format!(" ! {faults} 异常 "),
                    crate::UiLanguage::EnUs => format!(" ! {faults} fault(s) "),
                },
                theme::pill_badge_style(theme::TEXT_ON_ACCENT, theme::WARNING),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(tags)).style(theme::card_style()),
            tag_row,
        );
    }

    // 底部行：内核精确运行时长 + 组织 / 引擎异常摘要
    if content_area.height >= 4 {
        let foot_y = content_area.y + content_area.height - 1;
        let foot_row = Rect::new(content_area.x, foot_y, content_area.width, 1);
        let (label_up, uptime) = if state.connected && !engine_running {
            (
                t(lang, "内核", "Core"),
                t(lang, "已停止", "Stopped").to_owned(),
            )
        } else {
            match state.core_uptime_secs() {
                Some(secs) => (t(lang, "内核", "Core"), theme::format_duration_hms(secs)),
                None => (t(lang, "内核", "Core"), "--".to_owned()),
            }
        };
        let fault_hint = state
            .runtime_info
            .as_ref()
            .and_then(|info| info.faults.first())
            .map(String::as_str);
        let combined = if let Some(fault) = fault_hint {
            let label_fault = t(lang, "异常", "Fault");
            format!(
                "{label_up} {uptime}  {}  {label_fault}: {fault}",
                icons::PIPE
            )
        } else {
            let org = state
                .overview
                .exit_ip
                .as_ref()
                .and_then(|info| info.org.as_deref().or(info.country.as_deref()))
                .unwrap_or("--");
            let label_org = t(lang, "组织", "Org");
            format!("{label_up} {uptime}  {}  {label_org} {org}", icons::PIPE)
        };
        let foot_style = if fault_hint.is_some() {
            theme::status_warn_style()
        } else {
            theme::secondary_text_style()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&combined, usize::from(content_area.width)),
                foot_style,
            ))
            .style(theme::card_style()),
            foot_row,
        );
    }

    // 右侧纯色块暖琥珀橙运行状态方块徽章（零框线字符，点击启停核心引擎）
    if let Some(emblem) = emblem_area {
        let (fg, bg, label) = if engine_running {
            (theme::TEXT_ON_ACCENT, theme::ACCENT, "  ON ")
        } else {
            (theme::TEXT_MUTED, theme::BG_CARD_INNER, " OFF ")
        };
        let box_h = emblem.height.min(3);
        let box_y = emblem.y + emblem.height.saturating_sub(box_h) / 2;
        let badge_rect = Rect::new(emblem.x + 1, box_y, 5.min(emblem.width), box_h);
        frame.render_widget(Block::default().style(Style::default().bg(bg)), badge_rect);
        let mid_y = badge_rect.y + badge_rect.height / 2;
        frame.render_widget(
            Paragraph::new(Span::styled(
                label,
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD),
            )),
            Rect::new(badge_rect.x, mid_y, badge_rect.width, 1),
        );
        hit_map.register(badge_rect, MouseTarget::OverviewToggleEngine);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_traffic_wave_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    is_upload: bool,
    rate: u64,
    peak: u64,
    total: u64,
    series: &[u64],
    color: Color,
) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let w = usize::from(inner.width);
    let title_str = if is_upload {
        format!("UP {}", t(lang, "上传", "Upload"))
    } else {
        format!("DN {}", t(lang, "下载", "Download"))
    };
    let peak_label = t(lang, "峰值", "Peak");
    let peak_full = format!("{peak_label} {}", theme::format_rate(peak));
    let peak_compact = format!("{peak_label} {}", theme::format_rate_compact(peak));

    // 行 1：标题 + 右上峰值（按宽度自动回退紧凑单位）
    let top_row = Rect::new(inner.x, inner.y, inner.width, 1);
    let title_w = theme::display_width(&title_str);
    let selected_peak = if title_w + 1 + theme::display_width(&peak_full) <= w {
        Some(peak_full)
    } else if title_w + 1 + theme::display_width(&peak_compact) <= w {
        Some(peak_compact)
    } else {
        None
    };
    let header_line = if let Some(peak_str) = selected_peak {
        let gap = w.saturating_sub(title_w + theme::display_width(&peak_str));
        Line::from(vec![
            Span::styled(title_str, Style::default().fg(color)),
            Span::raw(" ".repeat(gap)),
            Span::styled(peak_str, theme::muted_style()),
        ])
    } else {
        Line::from(Span::styled(
            theme::truncate_display(&title_str, w),
            Style::default().fg(color),
        ))
    };
    frame.render_widget(
        Paragraph::new(header_line).style(theme::card_style()),
        top_row,
    );

    // 行 2：醒目当前速率 + 右对齐累计流量（零截断）
    if inner.height >= 2 {
        let rate_full = theme::format_rate(rate);
        let rate_compact = theme::format_rate_compact(rate);
        let total_label = t(lang, "累计", "Total");
        let total_full = format!("{total_label} {}", theme::format_bytes(total));
        let total_compact = format!("{total_label} {}", theme::format_bytes_compact(total));
        let total_bare = theme::format_bytes_compact(total);

        let (rate_text, total_text) = if theme::display_width(&rate_full)
            + 1
            + theme::display_width(&total_full)
            <= w
        {
            (rate_full, Some(total_full))
        } else if theme::display_width(&rate_full) + 1 + theme::display_width(&total_compact) <= w {
            (rate_full, Some(total_compact))
        } else if theme::display_width(&rate_compact) + 1 + theme::display_width(&total_compact)
            <= w
        {
            (rate_compact, Some(total_compact))
        } else if theme::display_width(&rate_compact) + 1 + theme::display_width(&total_bare) <= w {
            (rate_compact, Some(total_bare))
        } else {
            (theme::truncate_display(&rate_compact, w), None)
        };

        let val_line = if let Some(tot) = total_text {
            let gap =
                w.saturating_sub(theme::display_width(&rate_text) + theme::display_width(&tot));
            Line::from(vec![
                Span::styled(
                    rate_text,
                    Style::default()
                        .fg(theme::TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" ".repeat(gap)),
                Span::styled(tot, theme::muted_style()),
            ])
        } else {
            Line::from(Span::styled(
                rate_text,
                Style::default()
                    .fg(theme::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            ))
        };
        frame.render_widget(
            Paragraph::new(val_line).style(theme::card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }

    // 底部：Braille 平滑折线波形
    if inner.height >= 3 {
        let wave_rect = Rect::new(inner.x, inner.y + 2, inner.width, inner.height - 2);
        render_braille_wave(frame, wave_rect, series, color);
    }
}

pub(crate) fn render_braille_wave(frame: &mut Frame<'_>, area: Rect, data: &[u64], color: Color) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let max_val = data.iter().copied().max().unwrap_or(0).max(1024) as f64;
    let count = data.len();

    let canvas = Canvas::default()
        .background_color(theme::BG_CARD)
        .marker(Marker::Braille)
        .x_bounds([0.0, 100.0])
        .y_bounds([0.0, 100.0])
        .paint(move |ctx| {
            if count < 2 {
                ctx.draw(&CanvasLine {
                    x1: 0.0,
                    y1: 12.0,
                    x2: 100.0,
                    y2: 12.0,
                    color: theme::BORDER_SUBTLE,
                });
                return;
            }
            let step = 100.0 / (count - 1) as f64;
            for i in 0..(count - 1) {
                let x1 = i as f64 * step;
                let x2 = (i + 1) as f64 * step;
                let y1 = ((data[i] as f64 / max_val) * 86.0 + 8.0).clamp(8.0, 96.0);
                let y2 = ((data[i + 1] as f64 / max_val) * 86.0 + 8.0).clamp(8.0, 96.0);
                ctx.draw(&CanvasLine {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                });
            }
        });
    frame.render_widget(canvas, area);
}

/// Row 2 (2:1:1)：出站三段居中胶囊卡 + 系统代理卡 + 虚拟网卡 TUN 卡
fn render_row2(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    if area.height < 2 || area.width < 12 {
        return;
    }
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(card_col_gap(area.width))
        .constraints([
            Constraint::Percentage(50),
            Constraint::Percentage(25),
            Constraint::Percentage(25),
        ])
        .split(area);

    render_outbound_mode_card(frame, cols[0], state, hit_map);
    let sysproxy_port = if state.sysproxy.enabled && state.sysproxy.port > 0 {
        state.sysproxy.port
    } else {
        state.general.mixed_port
    };
    let sysproxy_sub = if !state.sysproxy_available {
        t(state.language, "未挂载", "Unavailable").to_owned()
    } else {
        format!("{} {sysproxy_port}", t(state.language, "端口", "Port"))
    };
    render_toggle_control_card(
        frame,
        cols[1],
        t(state.language, "系统代理", "System Proxy"),
        &sysproxy_sub,
        state.sysproxy.enabled,
        MouseTarget::SystemProxyToggle,
        hit_map,
    );
    render_toggle_control_card(
        frame,
        cols[2],
        t(state.language, "虚拟网卡", "TUN Mode"),
        if state.general.tun.enable {
            t(state.language, "已开启", "Enabled")
        } else {
            t(state.language, "已关闭", "Disabled")
        },
        state.general.tun.enable,
        MouseTarget::OverviewTunToggle,
        hit_map,
    );
}

fn render_outbound_mode_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let (title_area, seg_area) = if inner.height >= 2 {
        (
            Some(Rect::new(inner.x, inner.y, inner.width, 1)),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        )
    } else {
        (None, Rect::new(inner.x, inner.y, inner.width, 1))
    };

    if let Some(ta) = title_area {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "出站", "Outbound"),
                theme::secondary_text_style(),
            ))
            .style(theme::card_style()),
            ta,
        );
    }

    let segs = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .split(seg_area);

    let options = [
        (
            TunnelMode::Rule,
            format!(
                "[   {}   ]",
                i18n::tunnel_mode_label(TunnelMode::Rule, lang)
            ),
        ),
        (
            TunnelMode::Global,
            format!(
                "[   {}   ]",
                i18n::tunnel_mode_label(TunnelMode::Global, lang)
            ),
        ),
        (
            TunnelMode::Direct,
            format!(
                "[   {}   ]",
                i18n::tunnel_mode_label(TunnelMode::Direct, lang)
            ),
        ),
    ];

    for (idx, (mode, label)) in options.into_iter().enumerate() {
        let rect = segs[idx];
        let active = state.general.mode == mode;
        let style = if active {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        let text = theme::truncate_display(&label, usize::from(rect.width));
        frame.render_widget(
            Paragraph::new(Span::styled(text, style))
                .centered()
                .style(style),
            rect,
        );
        hit_map.register(rect, MouseTarget::ModeOption(mode));
    }
}

fn render_toggle_control_card(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    subtitle: &str,
    enabled: bool,
    target: MouseTarget,
    hit_map: &mut HitMap,
) {
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(area, target);

    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let row1 = Rect::new(inner.x, inner.y, inner.width, 1);
    let pill = theme::toggle_pill_span(enabled);
    let pill_w = theme::display_width(pill.content.as_ref());
    let title_budget = usize::from(inner.width).saturating_sub(pill_w + 1);
    let short_title = theme::truncate_display(title, title_budget);
    let gap = usize::from(inner.width).saturating_sub(theme::display_width(&short_title) + pill_w);

    let line1 = Line::from(vec![
        Span::styled(short_title, theme::heading_style()),
        Span::raw(" ".repeat(gap)),
        pill,
    ]);
    frame.render_widget(Paragraph::new(line1).style(theme::card_style()), row1);

    if inner.height >= 2 {
        let row2 = Rect::new(inner.x, inner.y + 1, inner.width, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(subtitle, usize::from(inner.width)),
                theme::secondary_text_style(),
            ))
            .style(theme::card_style()),
            row2,
        );
    }
}

/// Row 3（4 微卡片）：内网 IP(含 Allow LAN) / 配置 / 2x2 服务状态 / 内存信息
fn render_row3(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 16 {
        return;
    }
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(card_col_gap(area.width))
        .constraints([
            Constraint::Percentage(23),
            Constraint::Percentage(25),
            Constraint::Percentage(28),
            Constraint::Percentage(24),
        ])
        .split(area);

    if state.preferences.today {
        let block = theme::card_block();
        let inner = block.inner(cols[0]);
        frame.render_widget(block, cols[0]);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    t(state.language, "今日流量 (UTC)", "Today (UTC)"),
                    theme::title_style(),
                )),
                Line::from(
                    state
                        .today_bytes
                        .map(theme::format_bytes)
                        .unwrap_or_else(|| "-".into()),
                ),
            ]),
            inner,
        );
        hit_map.register(cols[0], MouseTarget::Tab(crate::action::Tab::Traffic));
    } else {
        render_intranet_card(frame, cols[0], state, hit_map);
    }
    render_profile_card(frame, cols[1], state, hit_map);
    render_services_card(frame, cols[2], state, hit_map);
    render_memory_card(frame, cols[3], state, hit_map);
}

fn render_intranet_card(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(lang, "内网 IP", "Intranet IP"),
            theme::secondary_text_style(),
        ))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    if inner.height >= 2 {
        let ip = state.overview.intranet_ip.as_deref().unwrap_or("--");
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(ip, usize::from(inner.width)),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }

    if inner.height >= 4 {
        let port_text = if state.general.mixed_port > 0 {
            match lang {
                crate::UiLanguage::ZhCn => format!("混合端口 {}", state.general.mixed_port),
                crate::UiLanguage::EnUs => format!("Mixed port {}", state.general.mixed_port),
            }
        } else {
            t(lang, "混合端口已禁用", "Mixed port disabled").to_owned()
        };
        let port_style = if state.general.mixed_port > 0 {
            theme::muted_style()
        } else {
            Style::default().fg(theme::WARNING).bg(theme::BG_CARD)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&port_text, usize::from(inner.width)),
                port_style,
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 2, inner.width, 1),
        );
    }

    if inner.height >= 3 {
        let lan_y = inner.y + inner.height - 1;
        let lan_rect = Rect::new(inner.x, lan_y, inner.width, 1);
        let pill = theme::toggle_pill_span(state.general.allow_lan);
        let pill_w = theme::display_width(pill.content.as_ref());
        let avail_label = usize::from(inner.width).saturating_sub(pill_w + 1);
        let full_label = t(lang, "局域网代理", "Allow LAN");
        let short_label = if theme::display_width(full_label) <= avail_label {
            full_label.to_owned()
        } else {
            theme::truncate_display(t(lang, "局域网", "LAN"), avail_label)
        };
        let label_w = theme::display_width(&short_label);
        let gap = usize::from(inner.width).saturating_sub(label_w + pill_w);
        let line = Line::from(vec![
            Span::styled(short_label, theme::secondary_text_style()),
            Span::raw(" ".repeat(gap)),
            pill,
        ]);
        frame.render_widget(Paragraph::new(line).style(theme::card_style()), lan_rect);
        hit_map.register(lan_rect, MouseTarget::OverviewAllowLanToggle);
    }
}

fn render_profile_card(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let active = state
        .profiles
        .entries
        .iter()
        .find(|p| p.active)
        .or_else(|| state.profiles.entries.first());

    if state.has_no_profiles() {
        hit_map.register(area, MouseTarget::Tab(crate::action::Tab::Profiles));
        let title = t(lang, "尚未导入配置", "No Profile Imported");
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(title, usize::from(inner.width)),
                theme::status_warn_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        if inner.height >= 2 {
            let hint = t(
                lang,
                "请到「配置」页导入订阅",
                "Go to Profiles to import a subscription",
            );
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(hint, usize::from(inner.width)),
                    theme::muted_style(),
                ))
                .style(theme::card_style()),
                Rect::new(inner.x, inner.y + 1, inner.width, 1),
            );
        }
        if inner.height >= 4 {
            let btn = format!("[ {} › ]", t(lang, "前往配置页", "Open Profiles"));
            let btn_y = inner.y + inner.height - 1;
            let btn_w = (theme::display_width(&btn) as u16).min(inner.width);
            frame.render_widget(
                Paragraph::new(Span::styled(btn, theme::pill_accent_style())),
                Rect::new(inner.x, btn_y, btn_w, 1),
            );
        }
        return;
    }

    // 先注册整卡打开详情弹窗，再注册右上 `[ 更新 ]` 保证按钮优先命中。
    hit_map.register(area, MouseTarget::OverviewProfileCard);

    let refresh_label = format!("[ {} ]", t(lang, "更新", "Upd"));
    let refresh_w = theme::display_width(&refresh_label) as u16;
    if inner.width > refresh_w + 4 {
        let rect = Rect::new(inner.x + inner.width - refresh_w, inner.y, refresh_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(refresh_label, theme::pill_subtle_style())),
            rect,
        );
        hit_map.register(rect, MouseTarget::OverviewUpdateActiveProfile);
    }

    let name = active
        .map(|p| p.name.as_str())
        .unwrap_or(t(lang, "未配置", "No Profile"));
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(name, usize::from(inner.width.saturating_sub(refresh_w + 1))),
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(
            inner.x,
            inner.y,
            inner.width.saturating_sub(refresh_w + 1),
            1,
        ),
    );

    if inner.height >= 2 {
        let (sub, sub_color) = active
            .and_then(|p| {
                p.subscription_info
                    .as_ref()
                    .and_then(|i| i.expire_unix)
                    .map(|exp| crate::views::overview_modals::expire_status(exp, lang))
                    .or_else(|| {
                        p.updated_at_rfc3339
                            .as_deref()
                            .map(|ts| (ts.chars().take(16).collect(), theme::TEXT_MUTED))
                    })
            })
            .unwrap_or_else(|| {
                (
                    t(lang, "本地 / 默认", "Local / Default").to_owned(),
                    theme::TEXT_MUTED,
                )
            });
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&sub, usize::from(inner.width)),
                Style::default().fg(sub_color).bg(theme::BG_CARD),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }

    let (ratio, quota_text) = active
        .and_then(|p| p.subscription_info.as_ref())
        .filter(|info| info.total_bytes > 0)
        .map(|info| {
            let used = info.used_bytes();
            let ratio = (used as f64 / info.total_bytes as f64).clamp(0.0, 1.0);
            let pct = (ratio * 100.0).round() as u32;
            let txt = format!(
                "{pct}% {}  {} / {}",
                t(lang, "已用", "used"),
                theme::format_bytes_compact(used),
                theme::format_bytes_compact(info.total_bytes)
            );
            (ratio, txt)
        })
        .unwrap_or_else(|| (0.0, t(lang, "无流量配额信息", "No quota info").to_owned()));

    let quota_color = if ratio >= 0.90 {
        theme::DANGER
    } else {
        theme::ACCENT
    };

    if inner.height >= 3 {
        let txt_style = if ratio >= 0.90 {
            Style::default()
                .fg(theme::DANGER)
                .bg(theme::BG_CARD)
                .add_modifier(Modifier::BOLD)
        } else {
            theme::secondary_text_style()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&quota_text, usize::from(inner.width)),
                txt_style,
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 2, inner.width, 1),
        );
    }

    if inner.height >= 4 {
        let bar_y = inner.y + inner.height - 1;
        let bar = theme::progress_bar_line(ratio, usize::from(inner.width), quota_color);
        frame.render_widget(
            Paragraph::new(bar).style(theme::card_style()),
            Rect::new(inner.x, bar_y, inner.width, 1),
        );
    }
}

fn render_services_card(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let probes = &state.overview.service_probes;
    let total_count = probes.len();
    let ok_count = probes.iter().filter(|p| p.ok).count();

    let (badge_text, badge_color) = if state.overview.service_probing {
        (t(lang, "测速中", "Probing"), theme::WARNING)
    } else if total_count > 0 && ok_count == total_count {
        (t(lang, "全部可用", "All OK"), theme::SUCCESS)
    } else if ok_count > 0 {
        (t(lang, "部分异常", "Degraded"), theme::WARNING)
    } else {
        (t(lang, "待探测", "Pending"), theme::TEXT_MUTED)
    };

    // 先注册整卡打开全量服务详情弹窗，再注册右上 `[ 测速 ]` 保证按钮优先命中。
    hit_map.register(area, MouseTarget::OverviewServicesCard);

    let btn = format!("[ {} ]", t(lang, "测速", "Test"));
    let btn_w = theme::display_width(&btn) as u16;
    if inner.width > btn_w + 4 {
        let rect = Rect::new(inner.x + inner.width - btn_w, inner.y, btn_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(btn, theme::pill_active_tint_style())),
            rect,
        );
        hit_map.register(rect, MouseTarget::OverviewRefreshProbes);
    }

    let head = Line::from(vec![
        Span::styled(
            format!("{} ", t(lang, "服务状态", "Services")),
            theme::secondary_text_style(),
        ),
        Span::styled(
            badge_text,
            Style::default()
                .fg(badge_color)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(head).style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width.saturating_sub(btn_w + 1), 1),
    );

    if inner.height < 3 || probes.is_empty() {
        return;
    }
    let grid_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    let grid_rows = Layout::default()
        .direction(Direction::Vertical)
        .spacing(if grid_area.height >= 5 { 1 } else { 0 })
        .constraints([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)])
        .split(grid_area);

    for r in 0..2 {
        let row_cols = Layout::default()
            .direction(Direction::Horizontal)
            .spacing(1)
            .constraints([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)])
            .split(grid_rows[r]);
        for c in 0..2 {
            let idx = r * 2 + c;
            let Some(item) = probes.get(idx) else {
                continue;
            };
            let cell = row_cols[c];
            if cell.width == 0 || cell.height == 0 {
                continue;
            }
            let (dot_color, val_text) = if state.overview.service_probing && item.delay_ms.is_none()
            {
                (theme::WARNING, "...".to_owned())
            } else if item.ok {
                let ms = item.delay_ms.unwrap_or(0);
                let col = if ms < 150 {
                    theme::SUCCESS
                } else if ms <= 400 {
                    theme::WARNING
                } else {
                    theme::DANGER
                };
                (col, format!("{ms}ms"))
            } else {
                (theme::DANGER, t(lang, "超时", "err").to_owned())
            };

            let w = usize::from(cell.width);
            if cell.height >= 2 {
                let name = theme::truncate_display(&item.name, w.saturating_sub(2));
                let line1 = Line::from(vec![
                    Span::styled(
                        format!("{} ", icons::DOT_SOLID),
                        Style::default().fg(dot_color).bg(theme::BG_CARD_INNER),
                    ),
                    Span::styled(
                        name,
                        Style::default()
                            .fg(theme::TEXT_PRIMARY)
                            .bg(theme::BG_CARD_INNER),
                    ),
                ]);
                let line2 = Line::from(Span::styled(
                    format!(
                        "  {}",
                        theme::truncate_display(&val_text, w.saturating_sub(2))
                    ),
                    Style::default()
                        .fg(dot_color)
                        .bg(theme::BG_CARD_INNER)
                        .add_modifier(Modifier::BOLD),
                ));
                frame.render_widget(
                    Paragraph::new(vec![line1, line2]).style(theme::inner_card_style()),
                    Rect::new(cell.x, cell.y, cell.width, 2),
                );
            } else {
                let val_w = theme::display_width(&val_text);
                let name_budget = w.saturating_sub(val_w + 3);
                let name = theme::truncate_display(&item.name, name_budget);
                let gap = w.saturating_sub(theme::display_width(&name) + val_w + 2);
                let line = Line::from(vec![
                    Span::styled(
                        format!("{} ", icons::DOT_SOLID),
                        Style::default().fg(dot_color).bg(theme::BG_CARD_INNER),
                    ),
                    Span::styled(
                        name,
                        Style::default()
                            .fg(theme::TEXT_PRIMARY)
                            .bg(theme::BG_CARD_INNER),
                    ),
                    Span::styled(" ".repeat(gap), theme::inner_card_style()),
                    Span::styled(
                        val_text,
                        Style::default().fg(dot_color).bg(theme::BG_CARD_INNER),
                    ),
                ]);
                frame.render_widget(
                    Paragraph::new(line).style(theme::inner_card_style()),
                    Rect::new(cell.x, cell.y, cell.width, 1),
                );
            }
        }
    }
}

fn render_memory_card(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(area, MouseTarget::OverviewMemoryCard);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let core_bytes = state.overview.current_memory.in_use_bytes;
    let app_bytes = state.overview.app_memory_bytes;
    let total_bytes = core_bytes.saturating_add(app_bytes);
    let denom = state
        .overview
        .current_memory
        .os_limit_bytes
        .max(total_bytes.saturating_mul(2))
        .max(64 * 1024 * 1024);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(lang, "内存信息", "Memory"),
            theme::secondary_text_style(),
        ))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    if inner.height >= 2 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::format_bytes(total_bytes),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }

    if inner.height >= 3 {
        let ratio_core = core_bytes as f64 / denom as f64;
        let ratio_app = app_bytes as f64 / denom as f64;
        let bar = theme::dual_progress_bar_line(
            ratio_core,
            ratio_app,
            usize::from(inner.width),
            theme::ACCENT,
            theme::INFO,
        );
        frame.render_widget(
            Paragraph::new(bar).style(theme::card_style()),
            Rect::new(inner.x, inner.y + 2, inner.width, 1),
        );
    }

    if inner.height >= 4 {
        let w = usize::from(inner.width);
        let core_label = t(lang, "内核", "Core");
        let app_label = t(lang, "应用", "App");
        let core_val = theme::format_bytes_compact(core_bytes);
        let app_val = theme::format_bytes_compact(app_bytes);
        let core_part = format!("{core_label} {core_val}");
        let app_part = format!("{app_label} {app_val}");
        let core_part_w = theme::display_width(&core_part);
        let app_part_w = theme::display_width(&app_part);

        let foot_y = inner.y + inner.height - 1;
        if 2 + core_part_w + 3 + 2 + app_part_w <= w {
            let legend = Line::from(vec![
                Span::styled(
                    format!("{} ", icons::DOT_SOLID),
                    Style::default().fg(theme::ACCENT),
                ),
                Span::styled(core_part, theme::muted_style()),
                Span::styled("   ", theme::muted_style()),
                Span::styled(
                    format!("{} ", icons::DOT_SOLID),
                    Style::default().fg(theme::INFO),
                ),
                Span::styled(app_part, theme::muted_style()),
            ]);
            frame.render_widget(
                Paragraph::new(legend).style(theme::card_style()),
                Rect::new(inner.x, foot_y, inner.width, 1),
            );
        } else if 2 + core_part_w + 1 + 2 + app_part_w <= w {
            let legend = Line::from(vec![
                Span::styled(
                    format!("{} ", icons::DOT_SOLID),
                    Style::default().fg(theme::ACCENT),
                ),
                Span::styled(core_part, theme::muted_style()),
                Span::styled(" ", theme::muted_style()),
                Span::styled(
                    format!("{} ", icons::DOT_SOLID),
                    Style::default().fg(theme::INFO),
                ),
                Span::styled(app_part, theme::muted_style()),
            ]);
            frame.render_widget(
                Paragraph::new(legend).style(theme::card_style()),
                Rect::new(inner.x, foot_y, inner.width, 1),
            );
        } else if inner.height >= 5 {
            let core_line = Line::from(vec![
                Span::styled(
                    format!("{} ", icons::DOT_SOLID),
                    Style::default().fg(theme::ACCENT),
                ),
                Span::styled(
                    theme::truncate_display(&core_part, w.saturating_sub(2)),
                    theme::muted_style(),
                ),
            ]);
            let app_line = Line::from(vec![
                Span::styled(
                    format!("{} ", icons::DOT_SOLID),
                    Style::default().fg(theme::INFO),
                ),
                Span::styled(
                    theme::truncate_display(&app_part, w.saturating_sub(2)),
                    theme::muted_style(),
                ),
            ]);
            frame.render_widget(
                Paragraph::new(core_line).style(theme::card_style()),
                Rect::new(inner.x, foot_y.saturating_sub(1), inner.width, 1),
            );
            frame.render_widget(
                Paragraph::new(app_line).style(theme::card_style()),
                Rect::new(inner.x, foot_y, inner.width, 1),
            );
        } else {
            let fallback = format!("{core_val}/{app_val}");
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&fallback, w),
                    theme::muted_style(),
                ))
                .style(theme::card_style()),
                Rect::new(inner.x, foot_y, inner.width, 1),
            );
        }
    }
}

/// Row 4 (60:40)：左 3 胶囊活动卡（实时连接 / 最近请求 / DNS查询）+ 右 2 列策略组快捷卡
fn render_row4(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 16 {
        return;
    }
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(card_col_gap(area.width))
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(area);

    render_activity_preview_card(frame, cols[0], state, hit_map);
    render_groups_shortcut_card(frame, cols[1], state, hit_map);
}

fn render_activity_preview_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let conns = &state.connections.snapshot.connections;
    let tcp_count = conns
        .iter()
        .filter(|c| c.network.eq_ignore_ascii_case("tcp"))
        .count();
    let udp_count = conns
        .iter()
        .filter(|c| c.network.eq_ignore_ascii_case("udp"))
        .count();

    // 顶部 3 段可点击胶囊：[ N 实时连接 ] [ N 最近请求 ] [ N DNS查询 ] + 右上 TCP/UDP
    let recent_count = state
        .capture_overview
        .map(|ov| {
            ov.http_requests
                .saturating_add(ov.total_closed_connections)
                .max(state.connections.recent_requests.len() as u64)
        })
        .unwrap_or(state.connections.recent_requests.len() as u64);
    let tabs = [
        (
            DashboardActivityTab::LiveConnections,
            format!("[ {} {} ]", conns.len(), t(lang, "实时连接", "Live")),
        ),
        (
            DashboardActivityTab::RecentRequests,
            format!("[ {} {} ]", recent_count, t(lang, "最近请求", "Recent")),
        ),
        (
            DashboardActivityTab::DnsQueries,
            format!(
                "[ {} {} ]",
                state.dns_records.len(),
                t(lang, "DNS查询", "DNS")
            ),
        ),
    ];

    let stats = format!("TCP {tcp_count}  UDP {udp_count}");
    let stats_w = theme::display_width(&stats) as u16;
    let right_limit = if inner.width > stats_w + 10 {
        let sx = inner.x + inner.width - stats_w;
        frame.render_widget(
            Paragraph::new(Span::styled(stats, theme::secondary_text_style()))
                .style(theme::card_style()),
            Rect::new(sx, inner.y, stats_w, 1),
        );
        sx.saturating_sub(1)
    } else {
        inner.x.saturating_add(inner.width)
    };

    let mut tx = inner.x;
    for (tab, label) in tabs {
        let tw = theme::display_width(&label) as u16;
        if tx.saturating_add(tw) > right_limit {
            break;
        }
        let rect = Rect::new(tx, inner.y, tw, 1);
        let style = if state.overview.activity_tab == tab {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        hit_map.register(rect, MouseTarget::DashboardActivityTab(tab));
        tx = tx.saturating_add(tw).saturating_add(1);
    }

    if inner.height < 2 {
        return;
    }

    let body_rect = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    let body_target = if state.overview.activity_tab == DashboardActivityTab::DnsQueries {
        MouseTarget::OverviewDnsCard
    } else {
        MouseTarget::OverviewConnectionsCard
    };
    hit_map.register(body_rect, body_target);
    let avail_rows = usize::from(body_rect.height);
    let w = usize::from(body_rect.width);

    match state.overview.activity_tab {
        DashboardActivityTab::LiveConnections => {
            if conns.is_empty() {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        t(
                            lang,
                            "当前无活跃连接快照（点击打开请求工作台）",
                            "No active connections (click to open Requests)",
                        ),
                        theme::muted_style(),
                    ))
                    .style(theme::card_style()),
                    Rect::new(body_rect.x, body_rect.y, body_rect.width, 1),
                );
                return;
            }
            for (idx, conn) in conns.iter().take(avail_rows).enumerate() {
                render_compact_conn_row(
                    frame,
                    Rect::new(body_rect.x, body_rect.y + idx as u16, body_rect.width, 1),
                    conn,
                    w,
                );
            }
        }
        DashboardActivityTab::RecentRequests => {
            if state.connections.recent_requests.is_empty() {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        t(
                            lang,
                            "暂无近期连接记录（点击进入请求页）",
                            "No recent requests observed yet (click for Requests)",
                        ),
                        theme::muted_style(),
                    ))
                    .style(theme::card_style()),
                    Rect::new(body_rect.x, body_rect.y, body_rect.width, 1),
                );
                return;
            }
            for (idx, conn) in state
                .connections
                .recent_requests
                .iter()
                .take(avail_rows)
                .enumerate()
            {
                render_compact_conn_row(
                    frame,
                    Rect::new(body_rect.x, body_rect.y + idx as u16, body_rect.width, 1),
                    conn,
                    w,
                );
            }
        }
        DashboardActivityTab::DnsQueries => {
            if state.dns_records.is_empty() {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        t(
                            lang,
                            "暂无 DNS 查询记录（点击前往请求 -> DNS 发起实时查询）",
                            "No DNS records yet (click to open Requests -> DNS)",
                        ),
                        theme::muted_style(),
                    ))
                    .style(theme::card_style()),
                    Rect::new(body_rect.x, body_rect.y, body_rect.width, 1),
                );
                return;
            }
            for (idx, rec) in state.dns_records.iter().take(avail_rows).enumerate() {
                let row_rect = Rect::new(body_rect.x, body_rect.y + idx as u16, body_rect.width, 1);
                let answer = rec.answers.first().map(String::as_str).unwrap_or("--");
                let right_info = format!(
                    "  {}  {}ms",
                    theme::truncate_display(answer, 18),
                    rec.delay_ms
                );
                let badge = format!(" {:<4} ", rec.record_type);
                let left_budget = w.saturating_sub(
                    theme::display_width(&badge) + theme::display_width(&right_info) + 1,
                );
                let dom = theme::truncate_display(&rec.domain, left_budget);
                let pad = w.saturating_sub(
                    theme::display_width(&badge)
                        + 1
                        + theme::display_width(&dom)
                        + theme::display_width(&right_info),
                );
                let line = Line::from(vec![
                    Span::styled(badge, theme::pill_active_tint_style()),
                    Span::raw(" "),
                    Span::styled(dom, theme::primary_text_style()),
                    Span::raw(" ".repeat(pad)),
                    Span::styled(right_info, theme::secondary_text_style()),
                ]);
                frame.render_widget(Paragraph::new(line).style(theme::card_style()), row_rect);
            }
        }
    }
}

fn render_compact_conn_row(
    frame: &mut Frame<'_>,
    row_rect: Rect,
    conn: &cordtui_domain::ConnectionItem,
    w: usize,
) {
    let target = if conn.host.is_empty() {
        format!("{}:{}", conn.destination_ip, conn.destination_port)
    } else if conn.destination_port.is_empty() {
        conn.host.clone()
    } else {
        format!("{}:{}", conn.host, conn.destination_port)
    };
    let chain = conn.chains.first().map(String::as_str).unwrap_or("-");
    let net = conn.network.to_ascii_uppercase();
    let down = theme::format_bytes_compact(conn.download_bytes);
    let up = theme::format_bytes_compact(conn.upload_bytes);

    let right_info = format!(
        " {net:<3}  {}  DN {down} UP {up}",
        theme::truncate_display(chain, 12)
    );
    let left_budget = w.saturating_sub(theme::display_width(&right_info) + 1);
    let host_txt = theme::truncate_display(&target, left_budget);
    let pad = w.saturating_sub(theme::display_width(&host_txt) + theme::display_width(&right_info));

    let line = Line::from(vec![
        Span::styled(host_txt, theme::primary_text_style()),
        Span::raw(" ".repeat(pad)),
        Span::styled(right_info, theme::secondary_text_style()),
    ]);
    frame.render_widget(Paragraph::new(line).style(theme::card_style()), row_rect);
}

fn render_groups_shortcut_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let groups_len = state.proxies.catalog.groups.len();
    let header_left = format!("{} {groups_len}", t(lang, "策略组", "Groups"));

    if inner.height < 2 || groups_len == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(header_left, theme::heading_style()))
                .style(theme::card_style()),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        return;
    }

    let grid_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    hit_map.register(
        grid_area,
        MouseTarget::ScrollArea(ScrollRegion::DashboardGroups),
    );
    let cols = if grid_area.width >= 30 {
        2usize
    } else {
        1usize
    };
    let card_h: u16 = if grid_area.height >= 4 { 2 } else { 1 };
    let stride: u16 = if grid_area.height >= 6 {
        card_h + 1
    } else {
        card_h
    };
    let rows_fit = usize::from(grid_area.height.saturating_add(1) / stride.max(1)).max(1);
    let total_rows = groups_len.div_ceil(cols);
    let max_row_scroll = total_rows.saturating_sub(rows_fit);
    let row_scroll = state.overview.groups_scroll.min(max_row_scroll);
    state.overview.groups_scroll = row_scroll;

    // 当策略组超出一屏时在标题栏右侧渲染翻页箭头与范围，不丢弃后续分组。
    if max_row_scroll > 0 && inner.width >= 16 {
        let first_idx = row_scroll * cols + 1;
        let last_idx = ((row_scroll + rows_fit) * cols).min(groups_len);
        let range_txt = format!("{first_idx}-{last_idx}/{groups_len}");
        let prev_lbl = format!("[{}]", icons::CHEVRON_LEFT);
        let next_lbl = format!("[{}]", icons::CHEVRON_RIGHT);
        let prev_w = theme::display_width(&prev_lbl) as u16;
        let next_w = theme::display_width(&next_lbl) as u16;
        let range_w = theme::display_width(&range_txt) as u16;
        let ctrl_w = prev_w + 1 + range_w + 1 + next_w;
        let left_w = inner.width.saturating_sub(ctrl_w + 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&header_left, usize::from(left_w)),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y, left_w, 1),
        );
        let next_x = inner.x + inner.width - next_w;
        let range_x = next_x - range_w - 1;
        let prev_x = range_x - prev_w - 1;
        let prev_rect = Rect::new(prev_x, inner.y, prev_w, 1);
        let next_rect = Rect::new(next_x, inner.y, next_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(prev_lbl, theme::pill_subtle_style())),
            prev_rect,
        );
        frame.render_widget(
            Paragraph::new(Span::styled(range_txt, theme::muted_style()))
                .style(theme::card_style()),
            Rect::new(range_x, inner.y, range_w, 1),
        );
        frame.render_widget(
            Paragraph::new(Span::styled(next_lbl, theme::pill_subtle_style())),
            next_rect,
        );
        hit_map.register(prev_rect, MouseTarget::OverviewGroupsScrollPrev);
        hit_map.register(next_rect, MouseTarget::OverviewGroupsScrollNext);
    } else {
        frame.render_widget(
            Paragraph::new(Span::styled(header_left, theme::heading_style()))
                .style(theme::card_style()),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
    }

    let start_idx = row_scroll * cols;
    let max_cards = rows_fit * cols;

    for (slot, group) in state
        .proxies
        .catalog
        .groups
        .iter()
        .skip(start_idx)
        .take(max_cards)
        .enumerate()
    {
        let r = slot / cols;
        let c = slot % cols;
        let y = grid_area.y + (r as u16) * stride;
        if y >= grid_area.y + grid_area.height {
            break;
        }
        let col_w = if cols == 2 {
            grid_area.width.saturating_sub(1) / 2
        } else {
            grid_area.width
        };
        let x = grid_area.x + (c as u16) * (col_w + 1);
        if col_w < 4 {
            continue;
        }
        let card_rect = Rect::new(x, y, col_w, card_h.min(grid_area.y + grid_area.height - y));
        frame.render_widget(Block::default().style(theme::inner_card_style()), card_rect);

        // 徽章优先取首个字母/数字/汉字作为单字首标，避免 Emoji 开头分组出现重复图标与宽字符错位。
        let initial = group
            .name
            .chars()
            .find(|c| c.is_alphanumeric())
            .unwrap_or('G')
            .to_uppercase()
            .to_string();
        let badge = format!(" {initial} ");
        let now_name = group.now.as_deref().unwrap_or("-");
        let node_opt = state.proxies.catalog.node(now_name);
        let is_timeout = node_opt.is_some_and(|n| !n.alive || n.delay_ms == Some(0));
        let delay_opt = node_opt.and_then(|n| n.delay_ms);

        let warn_tag = if is_timeout {
            format!(" {}", t(lang, "超时", "TO"))
        } else {
            String::new()
        };
        let warn_w = theme::display_width(&warn_tag);
        let name_budget =
            usize::from(col_w).saturating_sub(theme::display_width(&badge) + warn_w + 1);
        let mut line1_spans = vec![
            Span::styled(badge, theme::pill_soft_accent_style()),
            Span::styled(" ", theme::inner_card_style()),
            Span::styled(
                theme::truncate_display(&group.name, name_budget),
                Style::default()
                    .fg(theme::TEXT_PRIMARY)
                    .bg(theme::BG_CARD_INNER)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if is_timeout {
            line1_spans.push(Span::styled(
                warn_tag,
                Style::default()
                    .fg(theme::DANGER)
                    .bg(theme::BG_CARD_INNER)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(line1_spans)).style(theme::inner_card_style()),
            Rect::new(card_rect.x, card_rect.y, card_rect.width, 1),
        );

        if card_rect.height >= 2 {
            let (delay_str, delay_color) = if is_timeout {
                (format!(" {}", t(lang, "超时", "TO")), theme::DANGER)
            } else if let Some(ms) = delay_opt {
                let col = if ms < 150 {
                    theme::SUCCESS
                } else if ms <= 400 {
                    theme::WARNING
                } else {
                    theme::DANGER
                };
                (format!(" {ms}ms"), col)
            } else {
                (String::new(), theme::SUCCESS)
            };
            let now_budget =
                usize::from(col_w).saturating_sub(theme::display_width(&delay_str) + 2);
            let line2 = Line::from(vec![
                Span::styled(
                    format!(" {}", theme::truncate_display(now_name, now_budget)),
                    Style::default()
                        .fg(theme::TEXT_SECONDARY)
                        .bg(theme::BG_CARD_INNER),
                ),
                Span::styled(
                    delay_str,
                    Style::default().fg(delay_color).bg(theme::BG_CARD_INNER),
                ),
            ]);
            frame.render_widget(
                Paragraph::new(line2).style(theme::inner_card_style()),
                Rect::new(card_rect.x, card_rect.y + 1, card_rect.width, 1),
            );
        }

        hit_map.register(
            card_rect,
            MouseTarget::OverviewProxyGroupCard(group.name.clone()),
        );
    }
}
