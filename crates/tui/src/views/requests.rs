//! 请求分析。活动列表与详情并排，窄屏改为上下布局。

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::action::RequestsLeftTab;
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, icons};
use crate::views::{compute_scroll_offset, overview};

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 4 || area.width < 16 {
        return;
    }

    if area.width < 76 {
        let split = Layout::default()
            .direction(Direction::Vertical)
            .spacing(1)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(area);
        render_left_pane(frame, split[0], state, hit_map);
        render_right_pane(frame, split[1], state, hit_map);
        return;
    }

    let pane_gap = if area.width >= 110 {
        state.preferences.density.columns().min(2)
    } else {
        1
    };
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(pane_gap)
        .constraints([Constraint::Percentage(44), Constraint::Percentage(56)])
        .split(area);

    render_left_pane(frame, cols[0], state, hit_map);
    render_right_pane(frame, cols[1], state, hit_map);
}

fn render_left_pane(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 2 || inner.width < 8 {
        return;
    }

    // 顶部三段大胶囊：[ 连接 ] [ HTTP ] [ DNS ]
    let tab_row = Rect::new(inner.x, inner.y, inner.width, 1);
    let tabs = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .split(tab_row);

    let conn_label = format!(
        "{} {}",
        t(lang, "连接", "Conn"),
        state.connections.snapshot.connections.len()
    );
    let http_count = state
        .mitm_status
        .as_ref()
        .map_or(0, |s| s.recent_exchanges.len());
    let http_label = format!("HTTP {http_count}");
    let dns_label = format!("DNS {}", state.dns_records.len());

    for (rect, tab, label) in [
        (tabs[0], RequestsLeftTab::Connections, conn_label),
        (tabs[1], RequestsLeftTab::Http, http_label),
        (tabs[2], RequestsLeftTab::Dns, dns_label),
    ] {
        let style = if state.requests.left_tab == tab {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&label, usize::from(rect.width)),
                style,
            ))
            .centered()
            .style(style),
            rect,
        );
        hit_map.register(rect, MouseTarget::RequestsLeftTab(tab));
    }

    let tab_gap = u16::from(inner.height >= 6 && !state.preferences.density.compact());
    let body_y = inner.y.saturating_add(1 + tab_gap);
    let body = Rect::new(
        inner.x,
        body_y,
        inner.width,
        inner.y.saturating_add(inner.height).saturating_sub(body_y),
    );
    match state.requests.left_tab {
        RequestsLeftTab::Connections => render_left_connections(frame, body, state, hit_map),
        RequestsLeftTab::Http => render_left_http(frame, body, state, hit_map),
        RequestsLeftTab::Dns => render_left_dns(frame, body, state, hit_map),
    }
}

fn render_left_http(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if area.height == 0 || area.width == 0 {
        return;
    }

    let sub_bar = Rect::new(area.x, area.y, area.width, 1);
    let capturing = state
        .mitm_status
        .as_ref()
        .is_some_and(|st| st.capture_enabled);
    let cap_label = if !state.capabilities.supports_mitm {
        format!(" {} ", t(lang, "MITM 未启用", "MITM Off"))
    } else if capturing {
        format!(" {} ", t(lang, "抓包: 开", "Capture: ON"))
    } else {
        format!(" {} ", t(lang, "抓包: 关", "Capture: OFF"))
    };
    let cap_w = (theme::display_width(&cap_label) as u16).min(sub_bar.width);
    if cap_w > 0 {
        let cap_rect = Rect::new(sub_bar.x, sub_bar.y, cap_w, 1);
        let style = if capturing {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(cap_label, style)), cap_rect);
        if state.capabilities.supports_mitm {
            hit_map.register(cap_rect, MouseTarget::ToolsMitmToggleCaptureButton);
        }
    }

    let mut right_x = sub_bar.x.saturating_add(sub_bar.width);
    if !state.connections.search_query.is_empty() {
        let clr = format!(" {} ", t(lang, "清筛选", "Clear"));
        let cw = theme::display_width(&clr) as u16;
        if right_x > sub_bar.x + cap_w + cw + 1 {
            let rect = Rect::new(right_x - cw, sub_bar.y, cw, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(clr, theme::pill_subtle_style())),
                rect,
            );
            hit_map.register(rect, MouseTarget::RequestsClearFilterButton);
            right_x = rect.x.saturating_sub(1);
        }
    }
    let info_x = sub_bar.x + cap_w + 1;
    if right_x > info_x {
        let held = state.mitm_status.as_ref().map_or(0, |s| s.total_exchanges);
        let info = if !state.connections.search_query.is_empty() {
            format!("/{} ({held})", state.connections.search_query)
        } else {
            match lang {
                crate::UiLanguage::ZhCn => format!("保留 {held} 条"),
                crate::UiLanguage::EnUs => format!("Held {held}"),
            }
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&info, usize::from(right_x - info_x)),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(info_x, sub_bar.y, right_x - info_x, 1),
        );
    }

    if area.height < 2 {
        return;
    }
    let list_gap = u16::from(area.height >= 7 && state.preferences.density.comfortable());
    let list_y = area.y.saturating_add(1 + list_gap);
    let list_area = Rect::new(
        area.x,
        list_y,
        area.width,
        area.y.saturating_add(area.height).saturating_sub(list_y),
    );
    hit_map.register(
        list_area,
        MouseTarget::ScrollArea(ScrollRegion::RequestsHttp),
    );

    let rows: Vec<cordtui_domain::MitmExchangeSummary> = state
        .filtered_http_exchanges()
        .into_iter()
        .cloned()
        .collect();
    let total = rows.len();
    if total == 0 {
        let hint = if !state.capabilities.supports_mitm {
            t(
                lang,
                "当前内核未启用 MITM 抓包能力",
                "MITM capture is not enabled in the current core",
            )
        } else if !state.connections.search_query.is_empty() {
            t(lang, "无匹配的 HTTP 交换记录", "No matching HTTP exchanges")
        } else {
            t(
                lang,
                "暂无 HTTP 抓包记录（点击上方开关或到 Tools -> MITM 开启）",
                "No HTTP exchanges yet (toggle capture above)",
            )
        };
        frame.render_widget(
            Paragraph::new(Span::styled(hint, theme::muted_style())).style(theme::card_style()),
            Rect::new(list_area.x, list_area.y, list_area.width, 1),
        );
        return;
    }

    let item_h: u16 = if list_area.height >= 4 && !state.preferences.density.compact() {
        2
    } else {
        1
    };
    let visible = usize::from(list_area.height / item_h).max(1);
    let selected = state.requests.http_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.requests.http_scroll, visible, total);
    state.requests.http_selected = selected;
    state.requests.http_scroll = scroll;

    for (idx, ex) in rows.iter().enumerate().skip(scroll).take(visible) {
        let y = list_area.y.saturating_add(((idx - scroll) as u16) * item_h);
        if y >= list_area.y.saturating_add(list_area.height) {
            break;
        }
        let actual_h = item_h.min(list_area.y + list_area.height - y);
        let item_rect = Rect::new(list_area.x, y, list_area.width, actual_h);
        let is_sel = idx == selected;
        let bg = if is_sel {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card_inner
        };
        let bg_style = Style::default().fg(theme::colors().text_primary).bg(bg);
        frame.render_widget(Block::default().style(bg_style), item_rect);
        hit_map.register(item_rect, MouseTarget::RequestsHttpRow(idx));
        if is_sel {
            frame.render_widget(
                Block::default().style(Style::default().bg(theme::colors().accent)),
                Rect::new(item_rect.x, item_rect.y, 1, actual_h),
            );
        }

        let cx = item_rect.x + 2;
        let cw = item_rect.width.saturating_sub(3);
        if cw == 0 {
            continue;
        }
        let w = usize::from(cw);
        let (st_str, st_color) = match (ex.status, ex.error.as_deref()) {
            (Some(c), _) if c < 400 => (format!("{c}"), theme::colors().success),
            (Some(c), _) if c < 500 => (format!("{c}"), theme::colors().warning),
            (Some(c), _) => (format!("{c}"), theme::colors().danger),
            (None, Some(_)) => ("ERR".into(), theme::colors().danger),
            (None, None) => ("...".into(), theme::colors().text_muted),
        };
        let rw_tag = if ex.rewritten { " RW" } else { "" };
        let ms = ex
            .duration_ms
            .map_or_else(|| "-".into(), |m| format!("{m}ms"));
        let right = format!("{st_str}{rw_tag} {ms}");
        let left_budget = w.saturating_sub(theme::display_width(&right) + 1);
        let left = theme::truncate_display(&format!("{} {}", ex.method, ex.host), left_budget);
        let gap = w.saturating_sub(theme::display_width(&left) + theme::display_width(&right));
        let line1 = Line::from(vec![
            Span::styled(
                left,
                Style::default()
                    .fg(theme::colors().text_primary)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ".repeat(gap), bg_style),
            Span::styled(right, Style::default().fg(st_color).bg(bg)),
        ]);
        frame.render_widget(
            Paragraph::new(line1).style(bg_style),
            Rect::new(cx, item_rect.y, cw, 1),
        );
        if actual_h >= 2 {
            let sub = ex
                .error
                .as_deref()
                .map(|e| format!("ERR: {e}"))
                .unwrap_or_else(|| ex.path.clone());
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&sub, w),
                    Style::default().fg(theme::colors().text_secondary).bg(bg),
                ))
                .style(bg_style),
                Rect::new(cx, item_rect.y + 1, cw, 1),
            );
        }
    }
}

fn render_left_connections(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    if area.height == 0 || area.width == 0 {
        return;
    }

    // 子状态条：排序 + [ 断开 ] 单条断开按钮 + 暂停/过滤提示
    let sub_bar = Rect::new(area.x, area.y, area.width, 1);
    let sort_label = format!(
        " {}  {} ",
        t(lang, "排序", "Sort"),
        i18n::conn_sort_label(state.connections.sort, lang)
    );
    let close_label = format!(" {} ", t(lang, "断开", "Close"));
    let sort_w = (theme::display_width(&sort_label) as u16).min(sub_bar.width);
    if sort_w > 0 {
        let sort_rect = Rect::new(sub_bar.x, sub_bar.y, sort_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(sort_label, theme::pill_subtle_style())),
            sort_rect,
        );
        hit_map.register(sort_rect, MouseTarget::ConnectionsSortButton);
    }
    let close_w = theme::display_width(&close_label) as u16;
    let has_selected =
        !state.connections.showing_closed() && state.connections.selected_connection().is_some();
    let right_limit = if has_selected && sub_bar.width > sort_w + close_w + 1 {
        let cx = sub_bar.x + sub_bar.width - close_w;
        let close_rect = Rect::new(cx, sub_bar.y, close_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                close_label,
                theme::pill_badge_style(theme::colors().danger, theme::colors().bg_card_inner),
            )),
            close_rect,
        );
        hit_map.register(close_rect, MouseTarget::ConnectionCloseSelectedButton);
        cx.saturating_sub(1)
    } else {
        sub_bar.x.saturating_add(sub_bar.width)
    };
    let status_x = sub_bar.x + sort_w + 1;
    if right_limit > status_x {
        let mut status_spans = Vec::new();
        if !state.connections.closed.connections.is_empty() {
            let label = if state.connections.showing_closed() {
                t(lang, "已关闭", "Closed")
            } else {
                t(lang, "历史", "History")
            };
            let text = format!(" {label} {} b ", state.connections.closed.connections.len());
            let style = if state.connections.history_pinned {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            };
            let width = (theme::display_width(&text) as u16).min(right_limit - status_x);
            hit_map.register(
                Rect::new(status_x, sub_bar.y, width, 1),
                MouseTarget::ConnectionHistoryButton,
            );
            status_spans.push(Span::styled(text, style));
        }
        if state.connections.paused {
            status_spans.push(Span::styled(
                format!(" [{}]", t(lang, "暂停", "PAUSED")),
                theme::status_warn_style(),
            ));
        }
        if state.connections.searching {
            status_spans.push(Span::styled(
                format!(" /{}_", state.connections.search_query),
                Style::default()
                    .fg(theme::colors().accent)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if !state.connections.search_query.is_empty() {
            status_spans.push(Span::styled(
                format!(" /{}", state.connections.search_query),
                Style::default().fg(theme::colors().warning),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(status_spans)).style(theme::card_style()),
            Rect::new(status_x, sub_bar.y, right_limit - status_x, 1),
        );
    }

    if area.height < 2 {
        return;
    }
    let list_gap = u16::from(area.height >= 7 && state.preferences.density.comfortable());
    let list_y = area.y.saturating_add(1 + list_gap);
    let list_area = Rect::new(
        area.x,
        list_y,
        area.width,
        area.y.saturating_add(area.height).saturating_sub(list_y),
    );
    hit_map.register(
        list_area,
        MouseTarget::ScrollArea(ScrollRegion::RequestsConnections),
    );

    let rows = state.connections.visible_rows();
    let total = rows.len();
    if total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                if state.connections.search_query.is_empty() {
                    t(lang, "等待代理流量", "Waiting for proxy traffic")
                } else {
                    t(lang, "无匹配连接", "No matching connections")
                },
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            list_area,
        );
        return;
    }

    let item_h: u16 = if list_area.height >= 4 && !state.preferences.density.compact() {
        2
    } else {
        1
    };
    let stride: u16 =
        if item_h == 2 && list_area.height >= 8 && state.preferences.density.comfortable() {
            3
        } else {
            item_h
        };
    let visible = usize::from((list_area.height + stride - item_h) / stride).max(1);
    let selected = state.connections.selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.connections.scroll, visible, total);

    let rendered: Vec<(usize, String, String, String, String)> = rows
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(visible)
        .map(|(abs_idx, conn)| {
            let target = if conn.host.is_empty() {
                format!("{}:{}", conn.destination_ip, conn.destination_port)
            } else if conn.destination_port.is_empty() {
                conn.host.clone()
            } else {
                format!("{}:{}", conn.host, conn.destination_port)
            };
            let net = conn.network.to_ascii_uppercase();
            let exit = conn.chains.first().map(String::as_str).unwrap_or("-");
            let rule_exit = if conn.rule.is_empty() {
                exit.to_owned()
            } else {
                format!("{} {} {exit}", conn.rule, icons::CHEVRON_RIGHT)
            };
            let bytes = format!(
                "DN {} UP {}",
                theme::format_bytes_compact(conn.download_bytes),
                theme::format_bytes_compact(conn.upload_bytes)
            );
            (abs_idx, net, target, rule_exit, bytes)
        })
        .collect();
    state.connections.scroll = scroll;

    for (idx, (abs_idx, net, target, rule_exit, bytes)) in rendered.into_iter().enumerate() {
        let y = list_area.y.saturating_add((idx as u16) * stride);
        if y >= list_area.y.saturating_add(list_area.height) {
            break;
        }
        let actual_h = item_h.min(list_area.y + list_area.height - y);
        let item_rect = Rect::new(list_area.x, y, list_area.width, actual_h);
        let is_sel = abs_idx == selected;
        let bg = if is_sel {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card_inner
        };
        let bg_style = Style::default().fg(theme::colors().text_primary).bg(bg);
        frame.render_widget(Block::default().style(bg_style), item_rect);
        hit_map.register(item_rect, MouseTarget::ConnectionRow(abs_idx));

        if is_sel {
            frame.render_widget(
                Block::default().style(Style::default().bg(theme::colors().accent)),
                Rect::new(item_rect.x, item_rect.y, 1, item_rect.height),
            );
        }

        let content_x = item_rect.x + 2;
        let content_w = item_rect.width.saturating_sub(3);
        if content_w == 0 {
            continue;
        }
        let w = usize::from(content_w);

        let net_badge = format!("[{net}] ");
        let host_txt =
            theme::truncate_display(&target, w.saturating_sub(theme::display_width(&net_badge)));
        let line1 = Line::from(vec![
            Span::styled(
                net_badge,
                Style::default()
                    .fg(if net == "UDP" {
                        theme::colors().info
                    } else {
                        theme::colors().accent
                    })
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                host_txt,
                Style::default()
                    .fg(theme::colors().text_primary)
                    .bg(bg)
                    .add_modifier(if is_sel {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line1).style(bg_style),
            Rect::new(content_x, item_rect.y, content_w, 1),
        );

        if actual_h >= 2 {
            let bw = theme::display_width(&bytes);
            let left_budget = w.saturating_sub(bw + 1);
            let left_txt = theme::truncate_display(&rule_exit, left_budget);
            let gap = w.saturating_sub(theme::display_width(&left_txt) + bw);
            let line2 = Line::from(vec![
                Span::styled(
                    left_txt,
                    Style::default().fg(theme::colors().text_secondary).bg(bg),
                ),
                Span::styled(" ".repeat(gap), bg_style),
                Span::styled(
                    bytes,
                    Style::default().fg(theme::colors().text_muted).bg(bg),
                ),
            ]);
            frame.render_widget(
                Paragraph::new(line2).style(bg_style),
                Rect::new(content_x, item_rect.y + 1, content_w, 1),
            );
        }
    }
}

fn render_left_dns(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if area.height == 0 || area.width == 0 {
        return;
    }

    // 顶部计数 + [ + 查询 ] 按钮
    let top_row = Rect::new(area.x, area.y, area.width, 1);
    let btn_label = format!(" + {} ", t(lang, "查询", "Query"));
    let btn_w = (theme::display_width(&btn_label) as u16).min(top_row.width);
    if top_row.width > btn_w + 2 {
        let btn_rect = Rect::new(top_row.x + top_row.width - btn_w, top_row.y, btn_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(btn_label, theme::pill_accent_style())),
            btn_rect,
        );
        hit_map.register(btn_rect, MouseTarget::RequestsNewDnsQueryButton);
    }
    let records_count = state.dns_records.len();
    let count_line = if state.capabilities.supports_dns_watch {
        Line::from(vec![
            Span::styled(
                match lang {
                    crate::UiLanguage::ZhCn => format!("已记录 {records_count} 条 "),
                    crate::UiLanguage::EnUs => format!("{records_count} record(s) "),
                },
                theme::muted_style(),
            ),
            Span::styled(
                format!(
                    " {} {} ",
                    icons::DOT_SOLID,
                    t(lang, "实时流", "Live Stream")
                ),
                Style::default()
                    .fg(theme::colors().success)
                    .bg(theme::colors().bg_card_inner),
            ),
        ])
    } else {
        Line::from(Span::styled(
            match lang {
                crate::UiLanguage::ZhCn => format!("已记录 {records_count} 条"),
                crate::UiLanguage::EnUs => format!("{records_count} record(s)"),
            },
            theme::muted_style(),
        ))
    };
    frame.render_widget(
        Paragraph::new(count_line).style(theme::card_style()),
        Rect::new(
            top_row.x,
            top_row.y,
            top_row.width.saturating_sub(btn_w + 1),
            1,
        ),
    );

    if area.height < 2 {
        return;
    }
    let list_gap = u16::from(area.height >= 7 && state.preferences.density.comfortable());
    let list_y = area.y.saturating_add(1 + list_gap);
    let list_area = Rect::new(
        area.x,
        list_y,
        area.width,
        area.y.saturating_add(area.height).saturating_sub(list_y),
    );
    hit_map.register(
        list_area,
        MouseTarget::ScrollArea(ScrollRegion::RequestsDns),
    );

    let records = state.filtered_dns_records();
    let total = records.len();
    if total == 0 {
        let hint = vec![
            Line::from(Span::styled(
                t(lang, "暂无 DNS 查询记录", "No DNS records yet"),
                theme::muted_style(),
            )),
            Line::from(Span::styled(
                if state.capabilities.supports_dns_watch {
                    t(
                        lang,
                        "等待实时 DNS 流，或按 n / [ + 查询 ] 主动解析",
                        "Waiting for live DNS stream, or press n / [ + Query ]",
                    )
                } else {
                    t(
                        lang,
                        "按 n 或点击 [ + 查询 ] 发起实时解析（当前内核未启用实时 DNS 流）",
                        "Press n or [ + Query ] to lookup (live DNS stream not enabled in core)",
                    )
                },
                theme::muted_style(),
            )),
        ];
        frame.render_widget(Paragraph::new(hint).style(theme::card_style()), list_area);
        return;
    }

    let item_h: u16 = if list_area.height >= 4 && !state.preferences.density.compact() {
        2
    } else {
        1
    };
    let stride: u16 =
        if item_h == 2 && list_area.height >= 8 && state.preferences.density.comfortable() {
            3
        } else {
            item_h
        };
    let visible = usize::from((list_area.height + stride - item_h) / stride).max(1);
    let selected = state.requests.dns_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.requests.dns_scroll, visible, total);

    let rendered: Vec<(usize, String, String, String, u32)> = records
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(visible)
        .map(|(abs_idx, rec)| {
            let ans = if rec.answers.is_empty() {
                t(lang, "无解析结果", "no answers").to_owned()
            } else {
                rec.answers.join(", ")
            };
            (
                abs_idx,
                rec.record_type.clone(),
                rec.domain.clone(),
                ans,
                rec.delay_ms,
            )
        })
        .collect();
    state.requests.dns_scroll = scroll;

    for (idx, (abs_idx, rtype, domain, answers, delay_ms)) in rendered.into_iter().enumerate() {
        let y = list_area.y.saturating_add((idx as u16) * stride);
        if y >= list_area.y.saturating_add(list_area.height) {
            break;
        }
        let actual_h = item_h.min(list_area.y + list_area.height - y);
        let item_rect = Rect::new(list_area.x, y, list_area.width, actual_h);
        let is_sel = abs_idx == selected;
        let bg = if is_sel {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card_inner
        };
        let bg_style = Style::default().fg(theme::colors().text_primary).bg(bg);
        frame.render_widget(Block::default().style(bg_style), item_rect);
        hit_map.register(item_rect, MouseTarget::DnsRecordRow(abs_idx));

        if is_sel {
            frame.render_widget(
                Block::default().style(Style::default().bg(theme::colors().accent)),
                Rect::new(item_rect.x, item_rect.y, 1, item_rect.height),
            );
        }

        let cx = item_rect.x + 2;
        let cw = item_rect.width.saturating_sub(3);
        if cw == 0 {
            continue;
        }
        let w = usize::from(cw);

        let badge = format!(" {rtype} ");
        let ms_str = format!("{delay_ms}ms");
        let dom_budget =
            w.saturating_sub(theme::display_width(&badge) + theme::display_width(&ms_str) + 2);
        let dom = theme::truncate_display(&domain, dom_budget);
        let gap = w.saturating_sub(
            theme::display_width(&badge)
                + 1
                + theme::display_width(&dom)
                + theme::display_width(&ms_str),
        );
        let line1 = Line::from(vec![
            Span::styled(badge, theme::pill_soft_accent_style()),
            Span::styled(" ", bg_style),
            Span::styled(
                dom,
                Style::default()
                    .fg(theme::colors().text_primary)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ".repeat(gap), bg_style),
            Span::styled(ms_str, Style::default().fg(theme::colors().success).bg(bg)),
        ]);
        frame.render_widget(
            Paragraph::new(line1).style(bg_style),
            Rect::new(cx, item_rect.y, cw, 1),
        );

        if actual_h >= 2 {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&answers, w),
                    Style::default().fg(theme::colors().text_secondary).bg(bg),
                ))
                .style(bg_style),
                Rect::new(cx, item_rect.y + 1, cw, 1),
            );
        }
    }
}

fn render_right_pane(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    if area.height < 6 || area.width < 12 {
        return;
    }
    if state.requests.detail_open {
        crate::views::requests_detail::render(frame, area, state, hit_map);
        return;
    }
    if area.height < 12 {
        // 短窗口仍须显示实际数值。仅保留标题的图表会让用户误判为断流。
        let stats_h = if area.height >= 7 { 3 } else { 2 };
        let gap = u16::from(area.height >= 9);
        let cards = Layout::vertical([
            Constraint::Length(stats_h),
            Constraint::Length(1),
            Constraint::Min(2),
        ])
        .spacing(gap)
        .split(area);
        render_capture_overview(frame, cards[0], state, hit_map);
        let speed = state.overview.current_traffic;
        let split = state.connections.displayed_snapshot().split_summary();
        let route = format!(
            "{} {}  {} {}",
            t(state.language, "代理", "Proxy"),
            split.proxy_count,
            t(state.language, "直连", "Direct"),
            split.direct_count
        );
        let rates = Line::from(vec![
            Span::styled(
                format!(
                    " DN {}  ",
                    theme::format_rate_compact(speed.down_bytes_per_sec)
                ),
                Style::default().fg(theme::colors().download),
            ),
            Span::styled(
                format!(
                    "UP {}  ",
                    theme::format_rate_compact(speed.up_bytes_per_sec)
                ),
                Style::default().fg(theme::colors().upload),
            ),
            Span::styled(route, theme::secondary_text_style()),
        ]);
        frame.render_widget(Paragraph::new(rates).style(theme::card_style()), cards[1]);
        render_hot_hosts_card(frame, cards[2], state, hit_map);
        return;
    }
    let (r1, r2) = if area.height >= 28 {
        (6, 7)
    } else if area.height >= 24 {
        (5, 7)
    } else if area.height >= 16 {
        (4, 5)
    } else {
        (3, 4)
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(r1),
            Constraint::Length(r2),
            Constraint::Min(3),
        ])
        .split(area);

    render_capture_overview(frame, rows[0], state, hit_map);
    render_throughput_and_split(frame, rows[1], state);
    render_hot_hosts_card(frame, rows[2], state, hit_map);
}

/// 右栏行 1：抓包概览（4 等分微卡 + MITM 状态胶囊 + [ 详情 ] 切换按钮）
fn render_capture_overview(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 12 {
        return;
    }

    let mitm_active = state.capture_overview.is_some_and(|ov| ov.mitm_enabled)
        || state
            .mitm_status
            .as_ref()
            .is_some_and(|st| st.capture_enabled);
    let (badge_text, badge_color) = if state.capabilities.supports_mitm && mitm_active {
        (
            format!(
                " {} {} ",
                icons::DOT_SOLID,
                t(lang, "抓包运行中", "Capture Active")
            ),
            theme::colors().success,
        )
    } else if state.capabilities.supports_mitm {
        (
            format!(
                " {} {} ",
                icons::DOT_SOLID,
                t(lang, "抓包就绪", "Capture Ready")
            ),
            theme::colors().info,
        )
    } else {
        (
            format!(
                " {} {} ",
                icons::DOT_SOLID,
                t(lang, "未启用 MITM", "MITM Disabled")
            ),
            theme::colors().text_muted,
        )
    };
    let detail_btn = format!(" {} ", t(lang, "详情", "Detail"));
    let detail_w = theme::display_width(&detail_btn) as u16;
    let mut header_w = inner.width;
    if header_w > detail_w + 14 {
        let btn_rect = Rect::new(inner.x + inner.width - detail_w, inner.y, detail_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(detail_btn, theme::pill_subtle_style())),
            btn_rect,
        );
        hit_map.register(btn_rect, MouseTarget::RequestsToggleDetailButton);
        header_w = header_w.saturating_sub(detail_w + 1);
    }

    let title = t(lang, "抓包概览", "Capture Overview");
    let w = usize::from(header_w);
    let bw = theme::display_width(&badge_text);
    let tw = theme::display_width(title);
    let header_line = if tw + bw < w {
        Line::from(vec![
            Span::styled(title, theme::heading_style()),
            Span::raw(" ".repeat(w.saturating_sub(tw + bw))),
            Span::styled(
                badge_text,
                Style::default()
                    .fg(badge_color)
                    .bg(theme::colors().bg_card_inner),
            ),
        ])
    } else {
        Line::from(Span::styled(
            theme::truncate_display(title, w),
            theme::heading_style(),
        ))
    };
    frame.render_widget(
        Paragraph::new(header_line).style(theme::card_style()),
        Rect::new(inner.x, inner.y, header_w, 1),
    );

    if inner.height < 2 {
        return;
    }
    let header_gap = u16::from(inner.height >= 5);
    let grid_y = inner.y + 1 + header_gap;
    let grid_h = inner.y + inner.height - grid_y;
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([
            Constraint::Ratio(1, 4),
            Constraint::Ratio(1, 4),
            Constraint::Ratio(1, 4),
            Constraint::Ratio(1, 4),
        ])
        .split(Rect::new(inner.x, grid_y, inner.width, grid_h));

    let active_count = state.connections.snapshot.connections.len();
    let total_seen = active_count as u64
        + state
            .capture_overview
            .map_or(0, |ov| ov.total_closed_connections);
    let closed_count = state
        .capture_overview
        .map_or(0, |ov| ov.total_closed_connections);

    let (http_val, http_sub, http_color) = if (state.capabilities.supports_mitm
        || state.capabilities.supports_incremental_streams)
        && state.capture_overview.is_some()
    {
        let ov = state.capture_overview.unwrap_or_default();
        let sub = match lang {
            crate::UiLanguage::ZhCn => format!("失败 {}", ov.failed_requests),
            crate::UiLanguage::EnUs => format!("Failed {}", ov.failed_requests),
        };
        let color = if ov.failed_requests > 0 {
            theme::colors().warning
        } else {
            theme::colors().accent
        };
        (ov.http_requests.to_string(), sub, color)
    } else {
        (
            "--".to_owned(),
            t(lang, "内核未启用", "Not enabled").to_owned(),
            theme::colors().text_muted,
        )
    };

    let dns_sub = match state.dns_cache_hit_rate_pct() {
        Some(pct) => match lang {
            crate::UiLanguage::ZhCn => format!("缓存 {pct}%"),
            crate::UiLanguage::EnUs => format!("Cache {pct}%"),
        },
        None if state.capabilities.supports_dns_watch => {
            t(lang, "实时流", "Live Stream").to_owned()
        }
        None => t(lang, "交互查询", "Manual").to_owned(),
    };
    let closed_sub = if state.capabilities.supports_incremental_streams {
        t(lang, "累计", "Total")
    } else {
        t(lang, "当前快照", "Snapshot")
    };

    let cards = [
        (
            t(lang, "活跃连接", "Active Conns"),
            active_count.to_string(),
            match lang {
                crate::UiLanguage::ZhCn => format!("累计 {total_seen}"),
                crate::UiLanguage::EnUs => format!("Seen {total_seen}"),
            },
            theme::colors().accent,
        ),
        (
            t(lang, "域名连接", "Host conns"),
            http_val,
            http_sub,
            http_color,
        ),
        (
            t(lang, "DNS 查询", "DNS Queries"),
            state.dns_records.len().to_string(),
            dns_sub.to_owned(),
            theme::colors().info,
        ),
        (
            t(lang, "已关闭连接", "Closed Conns"),
            closed_count.to_string(),
            closed_sub.to_owned(),
            theme::colors().success,
        ),
    ];

    for ((rect, (label, val, sub, color)), short) in cols.iter().zip(cards).zip([
        t(lang, "活跃", "Live"),
        t(lang, "域名", "Hosts"),
        "DNS",
        t(lang, "关闭", "Closed"),
    ]) {
        frame.render_widget(Block::default().style(theme::inner_card_style()), *rect);
        let pad_rect = Rect::new(
            rect.x + 1,
            rect.y,
            rect.width.saturating_sub(2),
            rect.height,
        );
        if pad_rect.width == 0 || pad_rect.height == 0 {
            continue;
        }
        let cw = usize::from(pad_rect.width);
        if pad_rect.height == 1 {
            let gap = cw.saturating_sub(theme::display_width(&val) + 1);
            let line = Line::from(vec![
                Span::styled(
                    theme::pad_left_display(short, gap),
                    theme::secondary_text_style(),
                ),
                Span::styled(
                    format!(" {val}"),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
            ]);
            frame.render_widget(
                Paragraph::new(line).style(theme::inner_card_style()),
                pad_rect,
            );
            continue;
        }
        let label = if theme::display_width(label) > cw {
            short
        } else {
            label
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(label, cw),
                Style::default()
                    .fg(theme::colors().text_secondary)
                    .bg(theme::colors().bg_card_inner),
            ))
            .style(theme::inner_card_style()),
            Rect::new(pad_rect.x, pad_rect.y, pad_rect.width, 1),
        );
        if pad_rect.height >= 2 {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&val, cw),
                    Style::default()
                        .fg(color)
                        .bg(theme::colors().bg_card_inner)
                        .add_modifier(Modifier::BOLD),
                ))
                .style(theme::inner_card_style()),
                Rect::new(pad_rect.x, pad_rect.y + 1, pad_rect.width, 1),
            );
        }
        if pad_rect.height >= 3 {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&sub, cw),
                    Style::default()
                        .fg(theme::colors().text_muted)
                        .bg(theme::colors().bg_card_inner),
                ))
                .style(theme::inner_card_style()),
                Rect::new(pad_rect.x, pad_rect.y + 2, pad_rect.width, 1),
            );
        }
    }
}

/// 右栏行 2：实时吞吐与分流质量，优先保证延迟数值完整（三色比例条）
fn render_throughput_and_split(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let gap = if area.width >= 80 { 2 } else { 1 };
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(gap)
        .constraints([Constraint::Percentage(44), Constraint::Percentage(56)])
        .split(area);

    render_throughput_card(frame, cols[0], state);
    render_split_quality_card(frame, cols[1], state);
}

fn render_throughput_card(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 8 {
        return;
    }

    let w = usize::from(inner.width);
    let title = t(lang, "实时吞吐", "Throughput");
    let peak = format!(
        "{} {}",
        t(lang, "峰值", "Peak"),
        theme::format_rate_compact(state.overview.peak_down.max(state.overview.peak_up))
    );
    let peak = if theme::display_width(title) + theme::display_width(&peak) + 1 > w {
        String::new()
    } else {
        peak
    };
    let gap = w.saturating_sub(theme::display_width(title) + theme::display_width(&peak));
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(title, theme::heading_style()),
            Span::raw(" ".repeat(gap)),
            Span::styled(peak, theme::muted_style()),
        ]))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    let traffic = &state.overview.current_traffic;
    for (i, (label, rate, total, color)) in [
        (
            "DN",
            traffic.down_bytes_per_sec,
            state
                .connections
                .snapshot
                .download_total
                .max(state.overview.session_download_total),
            theme::colors().download,
        ),
        (
            "UP",
            traffic.up_bytes_per_sec,
            state
                .connections
                .snapshot
                .upload_total
                .max(state.overview.session_upload_total),
            theme::colors().upload,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let speed = format!("{label} {}", theme::format_rate_compact(rate));
        let total = theme::format_bytes_compact(total);
        let gap = w.saturating_sub(theme::display_width(&speed) + theme::display_width(&total));
        let mut spans = vec![Span::styled(speed, Style::default().fg(color))];
        if gap > 0 {
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(total, theme::muted_style()));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            super::row(inner, i as u16 + 1),
        );
    }
    if inner.height >= 4 {
        let wave_rect = Rect::new(inner.x, inner.y + 3, inner.width, inner.height - 3);
        overview::render_braille_wave(
            frame,
            wave_rect,
            &state.overview.down_series(),
            theme::colors().success,
        );
    }
}

fn render_split_quality_card(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 8 {
        return;
    }

    let w = usize::from(inner.width);
    let split = state.connections.displayed_snapshot().split_summary();

    frame.render_widget(
        Paragraph::new(Span::styled(
            if state.connections.showing_closed() {
                t(lang, "近期分流", "Recent split")
            } else {
                t(lang, "分流与质量", "Split & Quality")
            },
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    if inner.height >= 2 {
        let total = split.total_count.max(1) as f64;
        let bar = if split.total_count == 0 {
            theme::progress_bar_line(0.0, w, theme::colors().accent)
        } else {
            theme::triple_progress_bar_line(
                split.proxy_count as f64 / total,
                split.direct_count as f64 / total,
                split.reject_count as f64 / total,
                w,
                theme::colors().accent,
                theme::colors().info,
                theme::colors().danger,
            )
        };
        frame.render_widget(
            Paragraph::new(bar).style(theme::card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }

    if inner.height >= 3 {
        let counts = [
            (
                t(lang, "代理", "Proxy"),
                t(lang, "代", "P"),
                split.proxy_count,
                theme::colors().accent,
            ),
            (
                t(lang, "直连", "Direct"),
                t(lang, "直", "D"),
                split.direct_count,
                theme::colors().info,
            ),
            (
                t(lang, "拦截", "Reject"),
                t(lang, "拦", "R"),
                split.reject_count,
                theme::colors().danger,
            ),
        ];
        let full_width = counts
            .iter()
            .map(|(name, _, count, _)| theme::display_width(name) + 1 + count.to_string().len())
            .sum::<usize>()
            + 2;
        let mut legend = Line::default();
        for (i, (name, short, count, color)) in counts.into_iter().enumerate() {
            if i > 0 {
                legend.push_span(" ");
            }
            let label = if full_width <= w { name } else { short };
            legend.push_span(Span::styled(
                format!("{label} {count}"),
                Style::default().fg(color),
            ));
        }
        frame.render_widget(
            Paragraph::new(legend).style(theme::card_style()),
            Rect::new(inner.x, inner.y + 2, inner.width, 1),
        );
    }

    if inner.height >= 4 {
        let dns_avg = state
            .average_dns_delay_ms()
            .map_or_else(|| "--".to_owned(), |ms| format!("{ms}ms"));
        let dns_hit = state
            .dns_cache_hit_rate_pct()
            .map_or_else(|| "--".to_owned(), |pct| format!("{pct}%"));
        let http_ok = state
            .http_success_rate_pct()
            .map_or_else(|| "--".to_owned(), |pct| format!("{pct}%"));
        let http_avg = state
            .average_http_duration_ms()
            .map_or_else(|| "--".to_owned(), |ms| format!("{ms}ms"));
        if inner.height >= 5 {
            let dns_line = if w < 23 {
                format!("DNS {dns_avg} {dns_hit}")
            } else {
                match lang {
                    crate::UiLanguage::ZhCn => {
                        format!("DNS 均 {dns_avg} {} 缓存 {dns_hit}", icons::PIPE)
                    }
                    crate::UiLanguage::EnUs => {
                        format!("DNS Avg {dns_avg} {} Hit {dns_hit}", icons::PIPE)
                    }
                }
            };
            let http_line = if w < 23 {
                format!("HTTP {http_ok} {http_avg}")
            } else {
                match lang {
                    crate::UiLanguage::ZhCn => {
                        format!("HTTP 成功 {http_ok} {} 均 {http_avg}", icons::PIPE)
                    }
                    crate::UiLanguage::EnUs => {
                        format!("HTTP OK {http_ok} {} Avg {http_avg}", icons::PIPE)
                    }
                }
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&dns_line, w),
                    theme::muted_style(),
                ))
                .style(theme::card_style()),
                Rect::new(inner.x, inner.y + inner.height - 2, inner.width, 1),
            );
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&http_line, w),
                    theme::muted_style(),
                ))
                .style(theme::card_style()),
                Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1),
            );
        } else {
            let quality_line = format!(
                "D:{dns_avg}/{dns_hit} {} H:{http_ok}/{http_avg}",
                icons::PIPE
            );
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&quality_line, w),
                    theme::muted_style(),
                ))
                .style(theme::card_style()),
                Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1),
            );
        }
    }
}

/// 右栏行 3：热点主机排行（按连接 / 按流量切换）
fn render_hot_hosts_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 2 || inner.width < 12 {
        return;
    }

    // 顶部标题 + 右上切换胶囊 [ 按连接 ] [ 按流量 ]
    let top_row = Rect::new(inner.x, inner.y, inner.width, 1);
    let btn_conn = format!(" {} ", t(lang, "按连接", "By Conns"));
    let btn_traf = format!(" {} ", t(lang, "按流量", "By Traffic"));
    let cw = theme::display_width(&btn_conn) as u16;
    let tw = theme::display_width(&btn_traf) as u16;
    let btns_w = cw + tw + 1;

    if top_row.width > btns_w + 6 {
        let bx = top_row.x + top_row.width - btns_w;
        let r_conn = Rect::new(bx, top_row.y, cw, 1);
        let r_traf = Rect::new(bx + cw + 1, top_row.y, tw, 1);
        let st_conn = if !state.requests.hot_hosts_by_traffic {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        let st_traf = if state.requests.hot_hosts_by_traffic {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(btn_conn, st_conn)), r_conn);
        frame.render_widget(Paragraph::new(Span::styled(btn_traf, st_traf)), r_traf);
        hit_map.register(r_conn, MouseTarget::RequestsHotHostSort(false));
        hit_map.register(r_traf, MouseTarget::RequestsHotHostSort(true));
    }
    frame.render_widget(
        Paragraph::new(Span::styled(
            if state.connections.showing_closed() {
                t(lang, "近期主机", "Recent hosts")
            } else {
                t(lang, "热点主机", "Hot Hosts")
            },
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(
            top_row.x,
            top_row.y,
            top_row.width.saturating_sub(btns_w + 1),
            1,
        ),
    );

    let hosts = state
        .connections
        .displayed_snapshot()
        .hot_hosts(state.requests.hot_hosts_by_traffic);
    let w = usize::from(inner.width);

    // 窄栏优先保留主机、出口和完整流量，额外两列只在有空间时显示。
    let detailed = w >= 49;
    let col_exit = 12usize.min(w / 5);
    let col_bytes = if detailed { 9 } else { 7 };
    let col_host = w.saturating_sub(col_exit + col_bytes + 5 + 3 + if detailed { 13 } else { 0 });
    let format_row = |host: &str, exit: &str, mitm: &str, count: &str, time: &str, bytes: &str| {
        let mut fields = vec![
            theme::pad_left_display(host, col_host),
            theme::pad_left_display(exit, col_exit),
        ];
        if detailed {
            fields.push(theme::pad_left_display(mitm, 4));
        }
        fields.push(theme::pad_right_display(count, 5));
        if detailed {
            fields.push(theme::pad_right_display(time, 7));
        }
        fields.push(theme::pad_right_display(bytes, col_bytes));
        fields.join(" ")
    };
    let header_line = format_row(
        t(lang, "主机", "HOST"),
        t(lang, "出口", "EXIT"),
        "MITM",
        t(lang, "连接", "CONN"),
        t(lang, "耗时", "TIME"),
        t(lang, "流量", "TRAF"),
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&header_line, w),
            theme::muted_style(),
        ))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );

    if inner.height < 3 {
        return;
    }
    let body_y = inner.y + 2;
    let avail = usize::from(inner.height - 2);
    if hosts.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "当前无活跃主机统计", "No hot hosts in snapshot"),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, body_y, inner.width, 1),
        );
        return;
    }

    for (idx, item) in hosts.iter().take(avail).enumerate() {
        let row_rect = Rect::new(inner.x, body_y + idx as u16, inner.width, 1);
        let has_mitm = detailed && state.host_has_mitm_capture(&item.host);
        let mitm_tag = if has_mitm { "MITM" } else { "-" };
        let lat_str = state
            .host_latency_ms(&item.host)
            .map_or_else(|| "-".to_owned(), |ms| format!("{ms}ms"));
        let bytes_str = theme::format_bytes_compact(item.total_bytes);
        let is_filtered = !state.connections.search_query.is_empty()
            && state
                .connections
                .search_query
                .eq_ignore_ascii_case(&item.host);
        let bg = if is_filtered {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card
        };
        let row_text = format_row(
            &item.host,
            &item.exit,
            mitm_tag,
            &item.connection_count.to_string(),
            &lat_str,
            &bytes_str,
        );
        let fg: Color = if idx == 0 || is_filtered {
            theme::colors().accent
        } else {
            theme::colors().text_primary
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&row_text, w),
                Style::default().fg(fg).bg(bg),
            ))
            .style(Style::default().bg(bg)),
            row_rect,
        );
        hit_map.register(row_rect, MouseTarget::RequestsHotHostRow(item.host.clone()));
    }
}
