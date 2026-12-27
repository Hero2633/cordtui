//! 仪表盘按出口、控制、流量、服务及最近活动组织。
use cordtui_domain::TunnelMode;
use ratatui::Frame;
use ratatui::layout::Rect;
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

use super::{row, section};
use crate::action::Tab;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hits: &mut HitMap) {
    if area.width < 48 || area.height < 13 {
        frame.render_widget(
            Paragraph::new(t(state.language, "请放大至 60x20", "Resize to 60x20"))
                .style(theme::muted_style()),
            area,
        );
        return;
    }
    let density = state.preferences.density;
    let gap = if area.width >= 90 {
        density.columns()
    } else {
        1
    };
    let controls_w = (area.width / 3).clamp(24, 48);
    let left_w = area.width - controls_w - gap;
    let tall = area.height >= 24 && !density.compact();
    let spacious = area.height >= 30 && density.comfortable();
    let top_h = if spacious {
        9
    } else if tall {
        7
    } else {
        5
    };
    let bottom_h = if density.compact() {
        (area.height / 3).clamp(3, 16)
    } else {
        (area.height / 4).clamp(3, if density.comfortable() { 11 } else { 13 })
    };
    let space = u16::from(area.height >= 19 && !density.compact());
    let chart_h = area.height - top_h - bottom_h - 2 - 2 * space;
    let top = Rect::new(area.x, area.y, area.width, top_h);
    let middle = Rect::new(area.x, top.bottom() + space, area.width, chart_h);
    let bottom = Rect::new(area.x, area.bottom() - bottom_h, area.width, bottom_h);
    let left = |r| section(r, 0, left_w);
    let right = |r| section(r, left_w + gap, controls_w);
    render_exit(frame, left(top), state, hits);
    render_controls(frame, right(top), state, hits);
    render_trends(frame, left(middle), state);
    render_probes(frame, right(middle), state, hits);
    render_summary(
        frame,
        row(area, middle.bottom() - area.y + space),
        state,
        hits,
    );
    render_activity_preview_card(frame, left(bottom), state, hits);
    render_groups_shortcut_card(frame, right(bottom), state, hits);
}

fn panel(frame: &mut Frame<'_>, r: Rect) -> Rect {
    let pad = if r.width >= 50 { 2 } else { 1 };
    frame.render_widget(Block::default().style(theme::card_style()), r);
    section(r, pad, r.width - 2 * pad)
}
fn pair(frame: &mut Frame<'_>, r: Rect, title: &str, value: &str, style: Style) {
    let n = theme::display_width(value).min(r.width as usize) as u16;
    frame.render_widget(
        Paragraph::new(theme::truncate_display(
            title,
            usize::from(r.width.saturating_sub(n + 1)),
        ))
        .style(theme::secondary_text_style()),
        r,
    );
    frame.render_widget(
        Paragraph::new(value).right_aligned().style(style),
        section(r, r.width - n, n),
    );
}

fn render_exit(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let r = panel(frame, area);
    let lang = state.language;
    let view = &state.overview;
    let top = u16::from(r.height >= 7);
    let (status, style) = if !state.connected {
        (t(lang, "已断开", "Offline"), theme::status_error_style())
    } else if state.is_engine_running() {
        (
            t(lang, "运行中  ON", "Running  ON"),
            theme::status_ok_style(),
        )
    } else {
        (
            t(lang, "已停止  OFF", "Stopped  OFF"),
            theme::status_warn_style(),
        )
    };
    let title = row(r, top);
    frame.render_widget(
        Paragraph::new(t(lang, "当前出口", "Current exit")).style(theme::title_style()),
        title,
    );
    let engine = section(title, r.width - 13, 13);
    frame.render_widget(Paragraph::new(status).style(style).right_aligned(), engine);
    hits.register(engine, MouseTarget::OverviewToggleEngine);
    let y = if r.height >= 7 { 3 } else { 1 };
    let ip_row = row(r, y);
    let exit = view.exit_ip.as_ref().filter(|_| !view.exit_ip_probing);
    let addr = exit.map_or_else(
        || {
            if view.exit_ip_probing {
                t(lang, "探测中...", "Probing...")
            } else {
                t(lang, "探测出口 IP", "Probe exit IP")
            }
        },
        |e| e.ip.as_str(),
    );
    let address = theme::truncate_display(addr, usize::from(r.width - 6));
    let prefix = if exit.is_some() {
        format!("{address}  / ")
    } else {
        address
    };
    let n = theme::display_width(&prefix) as u16;
    frame.render_widget(Paragraph::new(prefix).style(theme::heading_style()), ip_row);
    hits.register(section(ip_row, 0, n), MouseTarget::OverviewRefreshExitIp);
    if let Some(info) = exit {
        let region = section(ip_row, n, 2);
        let flag = if view.show_region_code {
            info.country_code.clone()
        } else {
            info.flag_emoji()
        };
        frame.render_widget(
            Paragraph::new(flag.unwrap_or_else(|| "--".into())).style(theme::heading_style()),
            region,
        );
        hits.register(region, MouseTarget::ToggleExitFlag);
    }
    if r.width >= n + 14 {
        let uptime = state
            .core_uptime_secs()
            .map(theme::format_duration_hms)
            .unwrap_or_default();
        frame.render_widget(
            Paragraph::new(uptime)
                .right_aligned()
                .style(theme::muted_style()),
            section(ip_row, n + 3, r.width),
        );
    }
    let note = state
        .runtime_info
        .as_ref()
        .and_then(|i| i.faults.first())
        .or(view.exit_ip_error.as_ref());
    let org = exit
        .and_then(|e| e.org.as_deref().or(e.country.as_deref()))
        .unwrap_or("--");
    let info = if let Some(msg) = note {
        let count = state.runtime_info.as_ref().map_or(0, |i| i.faults.len());
        if count > 0 {
            format!("! {count} {}  {msg}", t(lang, "异常", "faults"))
        } else {
            format!("! {msg}")
        }
    } else if let Some(asn) = exit.and_then(|e| e.asn.as_ref()) {
        format!("{org}   {asn}")
    } else {
        org.into()
    };
    let port = if state.general.mixed_port > 0 {
        format!(":{}", state.general.mixed_port)
    } else {
        t(lang, "混合端口已禁用", "Mixed port disabled").into()
    };
    pair(
        frame,
        row(r, y + 1 + u16::from(r.height >= 9)),
        &info,
        &port,
        if note.is_some() {
            theme::status_warn_style()
        } else {
            theme::muted_style()
        },
    );
    let proxy = row(r, r.height - top - 1);
    let default_target = state.general.mode.default_target(&state.tools.rules);
    let group = state
        .proxies
        .catalog
        .groups
        .iter()
        .find(|g| Some(g.name.as_str()) == default_target);
    let prefix = if state.general.mode == TunnelMode::Rule {
        t(lang, "兜底 ", "Default ")
    } else {
        ""
    };
    let (route, target) = if let Some(group) = group {
        (
            format!(
                "{prefix}{}  ›  {}",
                group.name,
                group.now.as_deref().unwrap_or("--")
            ),
            MouseTarget::OverviewProxyGroupCard(group.name.clone()),
        )
    } else {
        (
            default_target.map_or_else(
                || t(lang, "按规则分流 ›", "Rule routing ›").into(),
                |name| format!("{prefix}{name}"),
            ),
            MouseTarget::Tab(Tab::Proxies),
        )
    };
    let counts = format!(
        "{} {}   {} {}",
        state.tools.rules.len(),
        t(lang, "规则", "rules"),
        state.proxies.catalog.nodes.len(),
        t(lang, "节点", "nodes")
    );
    let budget = if r.width >= 48 {
        r.width
            .saturating_sub(theme::display_width(&counts) as u16 + 2)
    } else {
        r.width
    };
    frame.render_widget(
        Paragraph::new(theme::truncate_display(&route, budget.into())).style(theme::title_style()),
        proxy,
    );
    if r.width >= 48 {
        frame.render_widget(
            Paragraph::new(counts)
                .style(theme::muted_style())
                .right_aligned(),
            section(proxy, budget, r.width),
        );
    }
    hits.register(proxy, target);
}
fn render_controls(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let r = panel(frame, area);
    let lang = state.language;
    let tall = r.height >= 7;
    frame.render_widget(
        Paragraph::new(t(lang, "快速控制", "Outbound")).style(theme::title_style()),
        row(r, u16::from(tall)),
    );
    let modes = row(
        r,
        if tall {
            2 + u16::from(r.height >= 9)
        } else {
            1
        },
    );
    for (i, mode) in [TunnelMode::Rule, TunnelMode::Global, TunnelMode::Direct]
        .into_iter()
        .enumerate()
    {
        let x = i as u16 * r.width / 3;
        let target = section(modes, x, (i as u16 + 1) * r.width / 3 - x);
        let style = if mode == state.general.mode {
            theme::pill_active_tint_style()
        } else {
            theme::muted_style()
        };
        let name = i18n::tunnel_mode_label(mode, lang);
        let label =
            if state.general.mode == mode && theme::display_width(name) < target.width.into() {
                format!("✓{name}")
            } else {
                name.into()
            };
        frame.render_widget(Paragraph::new(label).style(style).centered(), target);
        hits.register(target, MouseTarget::ModeOption(mode));
    }
    let sys = if state.sysproxy.enabled && state.sysproxy.port != 0 {
        state.sysproxy.port
    } else {
        state.general.mixed_port
    };
    let mut label = t(lang, "系统代理", "System Proxy").to_string();
    if r.width >= 26 && sys != 0 {
        label.push_str(&format!(" :{sys}"));
    }
    for (i, (name, active, target)) in [
        (
            label.as_str(),
            state.sysproxy.enabled,
            MouseTarget::SystemProxyToggle,
        ),
        (
            t(lang, "虚拟网卡 TUN", "TUN"),
            state.general.tun.enable,
            MouseTarget::OverviewTunToggle,
        ),
        (
            t(lang, "局域网代理", "Allow LAN"),
            state.general.allow_lan,
            MouseTarget::OverviewAllowLanToggle,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let line = row(r, r.height - 3 - u16::from(tall) + i as u16);
        let (value, style) = if i == 0 && !state.sysproxy_available {
            ("--", theme::muted_style())
        } else if active {
            (t(lang, "开启 ›", "On ›"), theme::status_ok_style())
        } else {
            (t(lang, "关闭 ›", "Off ›"), theme::muted_style())
        };
        pair(frame, line, name, value, style);
        hits.register(line, target);
    }
}
fn render_trends(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let r = panel(frame, area);
    let view = &state.overview;
    let tall = r.height >= 9;
    let lang = state.language;
    let colors = theme::colors();
    let base = if tall { 2 } else { 0 };
    if tall {
        frame.render_widget(
            Paragraph::new(t(lang, "流量趋势", "Throughput")).style(theme::title_style()),
            row(r, 0),
        );
    }
    let h = (r.height - base) / 2;
    let snap = &state.connections.snapshot;
    for (i, (name, rate, total, peak, series, color)) in [
        (
            t(lang, "下载", "Down"),
            view.current_traffic.down_bytes_per_sec,
            snap.download_total.max(view.session_download_total),
            view.peak_down,
            view.down_series(),
            colors.download,
        ),
        (
            t(lang, "上传", "Up"),
            view.current_traffic.up_bytes_per_sec,
            snap.upload_total.max(view.session_upload_total),
            view.peak_up,
            view.up_series(),
            colors.upload,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = base + i as u16 * h;
        let head = row(r, y);
        let label = format!("{name}  {}", theme::format_rate(rate));
        frame.render_widget(
            Paragraph::new(&*label).style(Style::default().fg(color)),
            head,
        );
        let mut meta = theme::format_bytes(total);
        if r.width >= 56 {
            meta = format!(
                "{} {}    {meta}",
                t(lang, "峰值", "Peak"),
                theme::format_rate_compact(peak)
            );
        }
        let n = theme::display_width(&label) as u16;
        if r.width > n + theme::display_width(&meta) as u16 {
            frame.render_widget(
                Paragraph::new(meta)
                    .style(theme::muted_style())
                    .right_aligned(),
                section(head, n + 1, r.width),
            );
        }
        if h > 1 {
            render_braille_wave(
                frame,
                Rect::new(r.x, head.bottom(), r.width, h - 1),
                &series,
                color,
            );
        }
    }
}
fn render_probes(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let r = panel(frame, area);
    let lang = state.language;
    hits.register(area, MouseTarget::OverviewServicesCard);
    let title = row(r, 0);
    frame.render_widget(
        Paragraph::new(t(lang, "服务延迟", "Services")).style(theme::title_style()),
        title,
    );
    let test = section(title, r.width - 9, 9);
    frame.render_widget(
        Paragraph::new(if state.overview.service_probing {
            format!(
                "{} {}",
                service_spinner(state.overview.service_spinner_frame),
                t(lang, "测速", "Test")
            )
        } else {
            t(lang, "测速 ›", "Test ›").to_owned()
        })
        .style(theme::secondary_text_style())
        .right_aligned(),
        test,
    );
    hits.register(test, MouseTarget::OverviewRefreshProbes);
    let step = if r.height >= 9 { 2 } else { 1 };
    for (i, p) in state.overview.service_probes.iter().take(4).enumerate() {
        let line = row(r, (i as u16 + 1) * step);
        if line.is_empty() {
            break;
        }
        let (value, style) = if let Some(ms) = p.delay_ms {
            (format!("{ms} ms"), theme::delay_style(Some(ms), p.ok))
        } else if state.overview.service_probing || !state.probe_exit_ip_enabled {
            ("--".into(), theme::muted_style())
        } else {
            (
                t(lang, "失败", "Failed").into(),
                theme::status_error_style(),
            )
        };
        pair(frame, line, &p.name, &value, style);
    }
}
fn render_summary(frame: &mut Frame<'_>, r: Rect, state: &AppState, hits: &mut HitMap) {
    let lang = state.language;
    let o = &state.overview;
    let mem = if r.width >= 84 {
        format!(
            "{} {}   {} {}",
            t(lang, "内核", "Core"),
            theme::format_bytes_compact(o.current_memory.in_use_bytes),
            t(lang, "应用", "App"),
            theme::format_bytes_compact(o.app_memory_bytes)
        )
    } else {
        format!(
            "RSS {}",
            theme::format_bytes_compact(
                o.current_memory
                    .in_use_bytes
                    .saturating_add(o.app_memory_bytes)
            )
        )
    };
    let local = if state.preferences.today {
        format!(
            "{} {}",
            t(lang, "今日", "Today"),
            state
                .today_bytes
                .map(theme::format_bytes_compact)
                .unwrap_or_else(|| "--".into())
        )
    } else {
        let ip = o.intranet_ip.as_deref().unwrap_or("--");
        if r.width >= 84 {
            format!("{}  {ip}", t(lang, "内网 IP", "LAN IP"))
        } else {
            ip.into()
        }
    };
    let memory = section(
        r,
        r.width.saturating_sub(theme::display_width(&mem) as u16),
        r.width,
    );
    frame.render_widget(
        Paragraph::new(mem).style(theme::secondary_text_style()),
        memory,
    );
    hits.register(memory, MouseTarget::OverviewMemoryCard);
    let net = section(r, 0, if r.width >= 84 { 25 } else { 16 });
    frame.render_widget(
        Paragraph::new(theme::truncate_display(&local, net.width.into()))
            .style(theme::secondary_text_style()),
        net,
    );
    if state.preferences.today {
        hits.register(net, MouseTarget::Tab(Tab::Traffic));
    }
    let center = section(
        r,
        net.width + 1,
        memory.x.saturating_sub(r.x + net.width + 2),
    );
    if state.has_no_profiles() {
        frame.render_widget(
            Paragraph::new(t(lang, "尚未导入配置", "No Profile Imported"))
                .style(theme::status_warn_style()),
            center,
        );
        hits.register(center, MouseTarget::Tab(Tab::Profiles));
    } else {
        let detail = section(center, 0, if r.width >= 80 { 17 } else { 10 });
        let update = section(center, detail.width + 1, 10);
        frame.render_widget(
            Paragraph::new(if r.width >= 80 {
                t(lang, "配置详情 ›", "Profile info ›")
            } else {
                t(lang, "配置 ›", "Info ›")
            })
            .style(theme::secondary_text_style()),
            detail,
        );
        hits.register(detail, MouseTarget::OverviewProfileCard);
        frame.render_widget(
            Paragraph::new(t(lang, "更新 ›", "Update ›")).style(theme::secondary_text_style()),
            update,
        );
        hits.register(update, MouseTarget::OverviewUpdateActiveProfile);
    }
}
pub(crate) fn render_braille_wave(frame: &mut Frame<'_>, area: Rect, data: &[u64], color: Color) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let max_val = data.iter().copied().max().unwrap_or(0).max(1024) as f64;
    let count = data.len();

    let canvas = Canvas::default()
        .background_color(theme::colors().bg_card)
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
                    color: theme::colors().border_subtle,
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
    let recent_count = state.connections.recent_requests().count();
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

    let tabs = if inner.width < 48 {
        [
            (
                DashboardActivityTab::LiveConnections,
                t(lang, "连接", "Live").into(),
            ),
            (
                DashboardActivityTab::RecentRequests,
                t(lang, "请求", "Recent").into(),
            ),
            (DashboardActivityTab::DnsQueries, "DNS".into()),
        ]
    } else {
        tabs
    };
    let stats = format!("TCP {tcp_count}  UDP {udp_count}");
    let stats_w = theme::display_width(&stats) as u16;
    let right_limit = if inner.width > stats_w + 46 {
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
        DashboardActivityTab::LiveConnections | DashboardActivityTab::RecentRequests => {
            let live = state.overview.activity_tab == DashboardActivityTab::LiveConnections;
            let offset = usize::from(live && conns.is_empty());
            if recent_count == 0 || offset != 0 {
                let msg = if recent_count == 0 {
                    t(
                        lang,
                        "等待流量 · 通过代理访问网站后显示记录",
                        "Waiting for traffic through the proxy",
                    )
                } else {
                    t(
                        lang,
                        "暂无活跃连接 · 最近已关闭",
                        "No active connections · Recently closed",
                    )
                };
                frame.render_widget(
                    Paragraph::new(msg).style(theme::muted_style()),
                    row(body_rect, 0),
                );
            }
            if live && !conns.is_empty() {
                for (idx, conn) in conns.iter().take(avail_rows).enumerate() {
                    render_compact_conn_row(frame, row(body_rect, idx as u16), conn, w);
                }
            } else {
                for (idx, conn) in state
                    .connections
                    .recent_requests()
                    .take(avail_rows.saturating_sub(offset))
                    .enumerate()
                {
                    render_compact_conn_row(frame, row(body_rect, (idx + offset) as u16), conn, w);
                }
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
    let right_info = if theme::display_width(&right_info) + 16 > w {
        format!(" {net} {down}")
    } else {
        right_info
    };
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
                    .fg(theme::colors().text_primary)
                    .bg(theme::colors().bg_card_inner)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if is_timeout {
            line1_spans.push(Span::styled(
                warn_tag,
                Style::default()
                    .fg(theme::colors().danger)
                    .bg(theme::colors().bg_card_inner)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(line1_spans)).style(theme::inner_card_style()),
            Rect::new(card_rect.x, card_rect.y, card_rect.width, 1),
        );

        if card_rect.height >= 2 {
            let delay_str = if is_timeout {
                format!(" {}", t(lang, "超时", "TO"))
            } else {
                delay_opt.map_or_else(String::new, |ms| format!(" {ms}ms"))
            };
            let now_budget =
                usize::from(col_w).saturating_sub(theme::display_width(&delay_str) + 2);
            let line2 = Line::from(vec![
                Span::styled(
                    format!(" {}", theme::truncate_display(now_name, now_budget)),
                    Style::default()
                        .fg(theme::colors().text_secondary)
                        .bg(theme::colors().bg_card_inner),
                ),
                Span::styled(
                    delay_str,
                    theme::delay_style(delay_opt, !is_timeout).bg(theme::colors().bg_card_inner),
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

fn service_spinner(frame: u8) -> &'static str {
    ["◴", "◷", "◶", "◵"][usize::from(frame % 4)]
}

#[cfg(test)]
mod probe_tests {
    use super::service_spinner;
    use crate::theme;

    #[test]
    fn service_spinner_rotates_through_single_column_circle_glyphs() {
        let frames = (0..4).map(service_spinner).collect::<Vec<_>>();
        assert_eq!(frames, ["◴", "◷", "◶", "◵"]);
        assert!(frames.iter().all(|glyph| theme::display_width(glyph) == 1));
        assert_eq!(service_spinner(4), frames[0]);
    }
}
