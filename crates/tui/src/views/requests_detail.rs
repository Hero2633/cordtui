//! Requests 页面右侧单条详情面板（支持连接 / HTTP 交换 / DNS 查询三类结构化详情）。
//! - 严格使用单宽安全图标（`theme::icons`）与纯色块卡片美学；
//! - 所有交互按钮（返回概览、筛选主机、关联连接、请求体/响应体预览）均注册 `HitMap`。

use cordtui_domain::UiLanguage;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::action::RequestsLeftTab;
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};

fn render_btn_right(
    frame: &mut Frame<'_>,
    row: Rect,
    right_edge: u16,
    label: &str,
    style: Style,
    target: MouseTarget,
    hit_map: &mut HitMap,
) -> u16 {
    let w = theme::display_width(label) as u16;
    if right_edge < row.x.saturating_add(w) || w == 0 {
        return right_edge;
    }
    let rect = Rect::new(right_edge - w, row.y, w, 1);
    frame.render_widget(Paragraph::new(Span::styled(label.to_owned(), style)), rect);
    hit_map.register(rect, target);
    rect.x.saturating_sub(1)
}

fn render_btn_left(
    frame: &mut Frame<'_>,
    row: Rect,
    x: u16,
    label: &str,
    style: Style,
    target: MouseTarget,
    hit_map: &mut HitMap,
) -> u16 {
    let w = theme::display_width(label) as u16;
    if x.saturating_add(w) > row.x.saturating_add(row.width) || w == 0 {
        return x;
    }
    let rect = Rect::new(x, row.y, w, 1);
    frame.render_widget(Paragraph::new(Span::styled(label.to_owned(), style)), rect);
    hit_map.register(rect, target);
    x.saturating_add(w).saturating_add(1)
}

/// 渲染右栏结构化详情面板，顶栏保留完整标题与 `[ ‹ 概览 ]`，次行放置关联跳转与正文预览按钮。
pub fn render(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 4 || inner.width < 12 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);

    let header_row = chunks[0];
    let action_row = chunks[1];
    let body_area = chunks[3];
    hit_map.register(
        body_area,
        MouseTarget::ScrollArea(ScrollRegion::RequestsDetail),
    );

    let title_right = render_btn_right(
        frame,
        header_row,
        header_row.x + header_row.width,
        &format!(
            "[ {} {} ]",
            icons::CHEVRON_LEFT,
            t(lang, "概览", "Overview")
        ),
        theme::pill_subtle_style(),
        MouseTarget::RequestsToggleDetailButton,
        hit_map,
    );

    let mut ax = action_row.x;
    let (title, lines) = match state.requests.left_tab {
        RequestsLeftTab::Connections => {
            if let Some(conn) = state.connections.selected_connection() {
                let host = if !conn.host.is_empty() {
                    conn.host.as_str()
                } else {
                    conn.destination_ip.as_str()
                };
                if !host.is_empty() {
                    let _ = render_btn_left(
                        frame,
                        action_row,
                        ax,
                        &format!("[ {} ]", t(lang, "筛选主机", "Filter Host")),
                        theme::pill_subtle_style(),
                        MouseTarget::RequestsFilterByHost(host.to_owned()),
                        hit_map,
                    );
                }
                (
                    if state.connections.showing_closed() {
                        t(lang, "已关闭连接详情", "Closed Connection")
                    } else {
                        t(lang, "连接详情", "Connection Detail")
                    },
                    build_connection_lines(conn, lang),
                )
            } else {
                (
                    t(lang, "连接详情", "Connection Detail"),
                    vec![Line::from(Span::styled(
                        t(lang, "未选中任何活跃连接", "No active connection selected"),
                        theme::muted_style(),
                    ))],
                )
            }
        }
        RequestsLeftTab::Http => {
            if let Some(ex) = state.selected_http_exchange() {
                if !ex.host.is_empty() {
                    ax = render_btn_left(
                        frame,
                        action_row,
                        ax,
                        &format!("[ {} ]", t(lang, "筛选主机", "Filter Host")),
                        theme::pill_subtle_style(),
                        MouseTarget::RequestsFilterByHost(ex.host.clone()),
                        hit_map,
                    );
                }
                ax = render_btn_left(
                    frame,
                    action_row,
                    ax,
                    &format!("[ {} ]", t(lang, "关联连接", "Link Conn")),
                    theme::pill_accent_style(),
                    MouseTarget::RequestsJumpRelatedConnection {
                        connection_id: ex.connection_id,
                        host: ex.host.clone(),
                    },
                    hit_map,
                );
                if let Ok(id) = ex.id.parse::<i64>() {
                    ax = render_btn_left(
                        frame,
                        action_row,
                        ax,
                        &format!("[ {} ]", t(lang, "请求体", "Req Body")),
                        theme::pill_subtle_style(),
                        MouseTarget::RequestsLoadHttpBody {
                            id,
                            response: false,
                        },
                        hit_map,
                    );
                    let _ = render_btn_left(
                        frame,
                        action_row,
                        ax,
                        &format!("[ {} ]", t(lang, "响应体", "Resp Body")),
                        theme::pill_subtle_style(),
                        MouseTarget::RequestsLoadHttpBody { id, response: true },
                        hit_map,
                    );
                }
                (
                    t(lang, "HTTP 交换详情", "HTTP Exchange Detail"),
                    build_http_lines(state, ex, lang),
                )
            } else {
                (
                    t(lang, "HTTP 交换详情", "HTTP Exchange Detail"),
                    vec![Line::from(Span::styled(
                        t(
                            lang,
                            "未选中任何 HTTP 交换记录",
                            "No HTTP exchange selected",
                        ),
                        theme::muted_style(),
                    ))],
                )
            }
        }
        RequestsLeftTab::Dns => {
            if let Some(rec) = state.selected_dns_record() {
                ax = render_btn_left(
                    frame,
                    action_row,
                    ax,
                    &format!("[ {} ]", t(lang, "筛选主机", "Filter Host")),
                    theme::pill_subtle_style(),
                    MouseTarget::RequestsFilterByHost(rec.domain.clone()),
                    hit_map,
                );
                let _ = render_btn_left(
                    frame,
                    action_row,
                    ax,
                    &format!("[ {} ]", t(lang, "关联连接", "Link Conn")),
                    theme::pill_accent_style(),
                    MouseTarget::RequestsJumpRelatedConnection {
                        connection_id: None,
                        host: rec.domain.clone(),
                    },
                    hit_map,
                );
                (
                    t(lang, "DNS 查询详情", "DNS Query Detail"),
                    build_dns_lines(rec, lang),
                )
            } else {
                (
                    t(lang, "DNS 查询详情", "DNS Query Detail"),
                    vec![Line::from(Span::styled(
                        t(lang, "未选中任何 DNS 查询记录", "No DNS record selected"),
                        theme::muted_style(),
                    ))],
                )
            }
        }
    };

    let title_w = title_right.saturating_sub(header_row.x);
    if title_w > 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(title, usize::from(title_w)),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(header_row.x, header_row.y, title_w, 1),
        );
    }

    let scroll = state.requests.detail_scroll.min(u16::MAX as usize) as u16;
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::card_style())
            .wrap(Wrap { trim: false })
            .scroll((scroll, 0)),
        body_area,
    );
}

fn kv_line(key: &str, value: impl Into<String>) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{key}: "), theme::muted_style()),
        Span::styled(value.into(), theme::secondary_text_style()),
    ])
}

fn section_header(title: &str) -> Line<'static> {
    Line::from(Span::styled(
        title.to_owned(),
        Style::default()
            .fg(theme::colors().accent)
            .bg(theme::colors().bg_card)
            .add_modifier(Modifier::BOLD),
    ))
}

fn build_connection_lines(
    conn: &cordtui_domain::ConnectionItem,
    lang: UiLanguage,
) -> Vec<Line<'static>> {
    let target_host = if !conn.host.is_empty() {
        conn.host.as_str()
    } else {
        conn.destination_ip.as_str()
    };
    let target = if conn.destination_port.is_empty() {
        target_host.to_owned()
    } else {
        format!("{target_host}:{}", conn.destination_port)
    };
    let mut lines = vec![
        section_header(t(lang, "基本信息", "Metadata")),
        kv_line("ID", conn.id.clone()),
        kv_line(t(lang, "目标", "Target"), target),
        kv_line(
            t(lang, "网络 / 类型", "Network / Type"),
            format!("{} / {}", conn.network, conn.connection_type),
        ),
        kv_line(
            t(lang, "源地址", "Source"),
            format!("{}:{}", conn.source_ip, conn.source_port),
        ),
    ];
    if let Some(proc_name) = conn.process.as_deref().filter(|s| !s.is_empty()) {
        lines.push(kv_line(t(lang, "进程", "Process"), proc_name));
    }
    lines.push(Line::from(""));
    lines.push(section_header(t(lang, "路由与流量", "Routing & Traffic")));
    let rule_text = if conn.rule_payload.is_empty() {
        conn.rule.clone()
    } else {
        format!("{} ({})", conn.rule, conn.rule_payload)
    };
    lines.push(kv_line(t(lang, "匹配规则", "Rule"), rule_text));
    lines.push(kv_line(
        t(lang, "代理链", "Chains"),
        if conn.chains.is_empty() {
            "--".into()
        } else {
            conn.chains.join(" -> ")
        },
    ));
    lines.push(kv_line(
        t(lang, "上传 / 下载", "Upload / Download"),
        format!(
            "{} / {}",
            theme::format_bytes_compact(conn.upload_bytes),
            theme::format_bytes_compact(conn.download_bytes)
        ),
    ));
    if !conn.start_rfc3339.is_empty() {
        lines.push(kv_line(
            t(lang, "建立时间", "Started"),
            conn.start_rfc3339.clone(),
        ));
    }
    lines
}

fn build_http_lines(
    state: &AppState,
    summary: &cordtui_domain::MitmExchangeSummary,
    lang: UiLanguage,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let detail = state
        .requests
        .exchange_detail
        .as_ref()
        .filter(|d| d.id.to_string() == summary.id);

    lines.push(section_header(t(lang, "请求概览", "HTTP Summary")));
    let status_text = match (summary.status, summary.error.as_deref()) {
        (Some(code), _) => {
            if let Some(reason) = detail.and_then(|d| d.reason.as_deref()) {
                format!("{code} {reason}")
            } else {
                code.to_string()
            }
        }
        (None, Some(err)) => format!("ERR ({err})"),
        (None, None) => "PENDING".into(),
    };
    lines.push(kv_line(
        t(lang, "方法 / 状态", "Method / Status"),
        format!("{}  {}  {status_text}", summary.method, icons::PIPE),
    ));
    lines.push(kv_line(
        "URL",
        detail
            .map(|d| d.url.clone())
            .unwrap_or_else(|| format!("https://{}{}", summary.host, summary.path)),
    ));
    if let Some(orig) = detail.and_then(|d| d.original_url.as_deref()) {
        lines.push(kv_line(t(lang, "原始 URL", "Original URL"), orig));
    }
    let proto = detail
        .map(|d| d.proto.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("--");
    let dur = summary
        .duration_ms
        .map_or_else(|| "--".into(), |ms| format!("{ms} ms"));
    let ttfb = detail
        .and_then(|d| d.ttfb_ms)
        .map_or_else(|| "--".into(), |ms| format!("{ms} ms"));
    lines.push(kv_line(
        t(lang, "协议 / TTFB / 总耗时", "Proto / TTFB / Duration"),
        format!("{proto}  {}  {ttfb}  {}  {dur}", icons::PIPE, icons::PIPE),
    ));
    lines.push(kv_line(
        t(lang, "请求 / 响应大小", "Req / Resp Size"),
        format!(
            "{} / {}",
            theme::format_bytes_compact(summary.request_size),
            theme::format_bytes_compact(summary.response_size)
        ),
    ));
    if let Some(ct) = summary.content_type.as_deref() {
        lines.push(kv_line("Content-Type", ct));
    }
    if let Some(cid) = summary.connection_id {
        lines.push(kv_line(
            t(lang, "关联连接 ID", "Connection ID"),
            cid.to_string(),
        ));
    }

    if let Some(d) = detail {
        if let Some(route) = &d.route {
            let rule = route.rule.as_deref().unwrap_or("--");
            let payload = route.rule_payload.as_deref().unwrap_or("");
            let chain = if route.chains.is_empty() {
                "--".into()
            } else {
                route.chains.join(" -> ")
            };
            lines.push(kv_line(
                t(lang, "路由命中", "Route"),
                format!("{rule} {payload} -> {chain}"),
            ));
        }
        if !d.actions.is_empty() {
            lines.push(Line::from(""));
            lines.push(section_header(t(lang, "改写 / 脚本动作", "Actions")));
            for act in &d.actions {
                let phase = act.phase.as_deref().unwrap_or("-");
                let detail_str = act.detail.as_deref().unwrap_or("");
                lines.push(Line::from(format!(
                    "  {} [{}] {} {detail_str}",
                    icons::DOT_SOLID,
                    phase,
                    act.kind
                )));
            }
        }
        lines.push(Line::from(""));
        lines.push(section_header(t(lang, "请求头", "Request Headers")));
        if d.request_headers.is_empty() {
            lines.push(Line::from(Span::styled("--", theme::muted_style())));
        } else {
            for (k, v) in &d.request_headers {
                lines.push(kv_line(k, v.clone()));
            }
        }
        lines.push(Line::from(""));
        lines.push(section_header(t(lang, "响应头", "Response Headers")));
        if d.response_headers.is_empty() {
            lines.push(Line::from(Span::styled("--", theme::muted_style())));
        } else {
            for (k, v) in &d.response_headers {
                lines.push(kv_line(k, v.clone()));
            }
        }
    } else if state.requests.exchange_detail_loading {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            t(
                lang,
                "正在加载完整请求/响应头...",
                "Loading exchange headers...",
            ),
            theme::muted_style(),
        )));
    }

    if let Some((is_resp, body)) = &state.requests.exchange_body {
        lines.push(Line::from(""));
        let label = if *is_resp {
            t(lang, "响应体预览", "Response Body Preview")
        } else {
            t(lang, "请求体预览", "Request Body Preview")
        };
        let trunc = if body.truncated {
            t(lang, " [已截断]", " [truncated]")
        } else {
            ""
        };
        lines.push(section_header(&format!(
            "{label} ({} B){trunc}",
            body.size_bytes
        )));
        for line in body.text_preview.lines().take(24) {
            lines.push(Line::from(line.to_owned()));
        }
    }

    lines
}

fn build_dns_lines(rec: &cordtui_domain::DnsQueryRecord, lang: UiLanguage) -> Vec<Line<'static>> {
    let mut lines = vec![
        section_header(t(lang, "DNS 查询信息", "DNS Query Info")),
        kv_line(t(lang, "域名", "Domain"), rec.domain.clone()),
        kv_line(t(lang, "记录类型", "Record Type"), rec.record_type.clone()),
        kv_line(t(lang, "耗时", "Latency"), format!("{} ms", rec.delay_ms)),
        kv_line(
            t(lang, "缓存命中", "Cache"),
            if rec.cached {
                t(lang, "命中缓存", "Cache HIT")
            } else {
                t(lang, "上游解析", "Upstream MISS")
            },
        ),
    ];
    if !rec.route_tag.is_empty() {
        lines.push(kv_line(
            t(lang, "路由标记", "Route Tag"),
            rec.route_tag.clone(),
        ));
    }
    if !rec.timestamp_rfc3339.is_empty() {
        lines.push(kv_line(
            t(lang, "时间", "Timestamp"),
            rec.timestamp_rfc3339.clone(),
        ));
    }
    lines.push(Line::from(""));
    lines.push(section_header(t(lang, "解析结果", "Answers")));
    if rec.answers.is_empty() {
        lines.push(Line::from(Span::styled(
            t(lang, "无解析记录 (NXDOMAIN / 空)", "No answers"),
            theme::muted_style(),
        )));
    } else {
        for ans in &rec.answers {
            lines.push(Line::from(format!("  {} {ans}", icons::DOT_SOLID)));
        }
    }
    lines
}
