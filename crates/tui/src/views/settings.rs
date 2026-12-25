//! 页面 6：工具与设置（Tools — 常规设置 / 规则列表 / 资源管理）。
//! 顶部子视图切换胶囊，常规设置顶部内置「简体中文 / English」运行期即时热切换分段胶囊。

use cordtui_domain::{TunnelMode, UiLanguage};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::action::SettingsSection;
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::{AppState, GENERAL_SETTING_COUNT, ProviderKind};
use crate::theme;
use crate::views::compute_scroll_offset;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 10 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(2)])
        .split(area);

    render_section_bar(frame, chunks[0], state, hit_map);

    match state.settings.section {
        SettingsSection::General => render_general(frame, chunks[1], state, hit_map),
        SettingsSection::Rules => render_rules(frame, chunks[1], state, hit_map),
        SettingsSection::Providers => render_providers(frame, chunks[1], state, hit_map),
    }
}

fn render_section_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let mut x = area.x;
    let right_edge = area.x.saturating_add(area.width);

    let counts = [
        GENERAL_SETTING_COUNT,
        state.settings.rules.len(),
        state.settings.providers.proxies.len() + state.settings.providers.rules.len(),
    ];

    for (idx, section) in SettingsSection::ALL.into_iter().enumerate() {
        let name = i18n::settings_section_label(section, lang);
        let label = if section == SettingsSection::General {
            format!(" {name} ")
        } else {
            format!(" {name} ({}) ", counts[idx])
        };
        let w = (theme::display_width(&label) as u16).min(right_edge.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, area.y, w, 1);
        let style = if state.settings.section == section {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        hit_map.register(rect, MouseTarget::SettingsSectionTab(section));
        x = x.saturating_add(w).saturating_add(1);
    }
}

fn render_general(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let show_ops_card = area.height >= 15;
    let (main_area, ops_area) = if show_ops_card {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .spacing(1)
            .constraints([Constraint::Min(10), Constraint::Length(4)])
            .split(area);
        (chunks[0], Some(chunks[1]))
    } else {
        (area, None)
    };

    let block = theme::titled_card_block(
        t(
            lang,
            "常规设置（Enter/Space 或鼠标点击切换）",
            "General Settings (Enter/Space or Click)",
        ),
        true,
    );
    let inner = block.inner(main_area);
    frame.render_widget(block, main_area);
    hit_map.register(
        inner,
        MouseTarget::ScrollArea(ScrollRegion::SettingsGeneral),
    );

    if inner.height == 0 || inner.width < 12 {
        return;
    }

    // 8 项常规设置（Row 0 置顶界面语言，直接可点击分段胶囊实时热切换！）
    let rows_meta: [(&str, &str); GENERAL_SETTING_COUNT] = [
        (
            t(lang, "界面语言", "Language"),
            t(
                lang,
                "即时热切换简体中文 / English",
                "Switch Chinese / English live",
            ),
        ),
        (
            t(lang, "出站模式", "Outbound Mode"),
            t(lang, "规则 / 全局 / 直连", "Rule / Global / Direct"),
        ),
        (
            t(lang, "虚拟网卡 TUN", "TUN Interface"),
            t(lang, "透明接管本机系统流量", "Virtual network tunnel"),
        ),
        (
            t(lang, "局域网代理", "Allow LAN"),
            t(
                lang,
                "允许局域网设备通过混合端口连接",
                "Accept LAN proxy traffic",
            ),
        ),
        (
            "IPv6",
            t(
                lang,
                "启用 IPv6 路由与 DNS 解析",
                "Enable IPv6 routing & DNS",
            ),
        ),
        (
            t(lang, "内核日志级别", "Core Log Level"),
            t(lang, "循环切换内核日志输出粒度", "Cycle core log verbosity"),
        ),
        (
            t(lang, "混合端口", "Mixed Port"),
            t(
                lang,
                "点击或回车编辑 HTTP/SOCKS 端口",
                "Click or Enter to edit port",
            ),
        ),
        (
            t(lang, "TCP 并发", "TCP Concurrent"),
            t(lang, "并发连接多 IP 择优建连", "Concurrent TCP dialing"),
        ),
    ];

    let step: u16 = if usize::from(inner.height) >= GENERAL_SETTING_COUNT * 2 {
        2
    } else {
        1
    };

    for (idx, (label, desc)) in rows_meta.iter().enumerate() {
        let y = inner.y.saturating_add((idx as u16).saturating_mul(step));
        if y >= inner.y.saturating_add(inner.height) {
            break;
        }
        let row_rect = Rect::new(inner.x, y, inner.width, 1);
        let is_selected = idx == state.settings.general_selected;
        let row_bg = if is_selected {
            theme::BG_ACTIVE_TINT
        } else {
            theme::BG_CARD
        };
        let row_style = Style::default().fg(theme::TEXT_PRIMARY).bg(row_bg);

        // 先注册整行命中（用于默认行点击），分段胶囊在其后注册以实现优先精准点击
        hit_map.register(row_rect, MouseTarget::SettingsGeneralRow(idx));

        let prefix = if is_selected { "▌ " } else { "  " };
        let label_w: usize = 16;
        let short_label = theme::truncate_display(label, label_w);
        let pad_label = label_w.saturating_sub(theme::display_width(&short_label));

        // 左侧标题 + 描述
        let left_spans = vec![
            Span::styled(
                prefix,
                Style::default()
                    .fg(if is_selected {
                        theme::ACCENT
                    } else {
                        theme::TEXT_MUTED
                    })
                    .bg(row_bg),
            ),
            Span::styled(
                short_label,
                Style::default()
                    .fg(if is_selected {
                        theme::ACCENT
                    } else {
                        theme::TEXT_PRIMARY
                    })
                    .bg(row_bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ".repeat(pad_label + 1), row_style),
            Span::styled(
                theme::truncate_display(
                    desc,
                    usize::from(inner.width).saturating_sub(label_w + 26),
                ),
                Style::default().fg(theme::TEXT_MUTED).bg(row_bg),
            ),
        ];
        frame.render_widget(
            Paragraph::new(Line::from(left_spans)).style(row_style),
            row_rect,
        );

        // 右侧交互控件（语言分段胶囊 / 模式分段胶囊 / Toggle 开关 / 数值徽章）
        let right_edge = row_rect.x.saturating_add(row_rect.width);
        match idx {
            0 => {
                // 界面语言双段胶囊：[ 简体中文 ] [ English ]
                let en_txt = " English ";
                let zh_txt = " 简体中文 ";
                let en_w = theme::display_width(en_txt) as u16;
                let zh_w = theme::display_width(zh_txt) as u16;
                if right_edge > row_rect.x + en_w + zh_w {
                    let en_rect = Rect::new(right_edge - en_w, row_rect.y, en_w, 1);
                    let zh_rect = Rect::new(en_rect.x - zh_w - 1, row_rect.y, zh_w, 1);
                    let zh_style = if state.language == UiLanguage::ZhCn {
                        theme::pill_accent_style()
                    } else {
                        theme::pill_subtle_style()
                    };
                    let en_style = if state.language == UiLanguage::EnUs {
                        theme::pill_accent_style()
                    } else {
                        theme::pill_subtle_style()
                    };
                    frame.render_widget(Paragraph::new(Span::styled(zh_txt, zh_style)), zh_rect);
                    frame.render_widget(Paragraph::new(Span::styled(en_txt, en_style)), en_rect);
                    hit_map.register(
                        zh_rect,
                        MouseTarget::SettingsLanguageOption(UiLanguage::ZhCn),
                    );
                    hit_map.register(
                        en_rect,
                        MouseTarget::SettingsLanguageOption(UiLanguage::EnUs),
                    );
                }
            }
            1 => {
                // 出站模式三段胶囊
                let modes = [TunnelMode::Rule, TunnelMode::Global, TunnelMode::Direct];
                let mut rx = right_edge;
                for mode in modes.into_iter().rev() {
                    let txt = format!(" {} ", i18n::tunnel_mode_label(mode, lang));
                    let w = theme::display_width(&txt) as u16;
                    if rx < row_rect.x + w {
                        break;
                    }
                    rx -= w;
                    let rect = Rect::new(rx, row_rect.y, w, 1);
                    let st = if state.general.mode == mode {
                        theme::pill_accent_style()
                    } else {
                        theme::pill_subtle_style()
                    };
                    frame.render_widget(Paragraph::new(Span::styled(txt, st)), rect);
                    hit_map.register(rect, MouseTarget::SettingsModeOption(mode));
                    rx = rx.saturating_sub(1);
                }
            }
            2 => render_right_pill(
                frame,
                row_rect,
                theme::toggle_pill_span(state.general.tun.enable),
            ),
            3 => render_right_pill(
                frame,
                row_rect,
                theme::toggle_pill_span(state.general.allow_lan),
            ),
            4 => render_right_pill(frame, row_rect, theme::toggle_pill_span(state.general.ipv6)),
            5 => render_right_pill(
                frame,
                row_rect,
                Span::styled(
                    format!(" {} ", state.general.log_level.as_str().to_uppercase()),
                    theme::pill_active_tint_style(),
                ),
            ),
            6 => render_right_pill(
                frame,
                row_rect,
                Span::styled(
                    format!(" :{} ", state.general.mixed_port),
                    theme::pill_active_tint_style(),
                ),
            ),
            7 => render_right_pill(
                frame,
                row_rect,
                theme::toggle_pill_span(state.general.tcp_concurrent),
            ),
            _ => {}
        }
    }

    // 底部快捷维护操作卡：清理 DNS / 清理 Fake-IP / 更新 Geo
    if let Some(ops) = ops_area {
        let block = theme::titled_card_block(t(lang, "维护操作", "Maintenance"), false);
        let inner_ops = block.inner(ops);
        frame.render_widget(block, ops);
        if inner_ops.height > 0 && inner_ops.width >= 12 {
            let btns = [
                (
                    format!(" ⌫ {} ", t(lang, "清理 DNS 缓存", "Flush DNS")),
                    theme::pill_subtle_style(),
                    MouseTarget::SettingsFlushDnsButton,
                ),
                (
                    format!(" ⌫ {} ", t(lang, "清理 Fake-IP 缓存", "Flush Fake-IP")),
                    theme::pill_subtle_style(),
                    MouseTarget::SettingsFlushFakeipButton,
                ),
                (
                    format!(" ↻ {} ", t(lang, "更新 Geo 数据库", "Update Geo")),
                    theme::pill_active_tint_style(),
                    MouseTarget::SettingsUpdateGeoButton,
                ),
            ];
            let mut x = inner_ops.x;
            let right_edge = inner_ops.x.saturating_add(inner_ops.width);
            for (label, style, target) in btns {
                let w = (theme::display_width(&label) as u16).min(right_edge.saturating_sub(x));
                if w == 0 {
                    break;
                }
                let rect = Rect::new(x, inner_ops.y, w, 1);
                frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
                hit_map.register(rect, target);
                x = x.saturating_add(w).saturating_add(2);
            }
        }
    }
}

fn render_right_pill(frame: &mut Frame<'_>, row_rect: Rect, span: Span<'static>) {
    let w = (theme::display_width(span.content.as_ref()) as u16).min(row_rect.width);
    if w == 0 {
        return;
    }
    let rect = Rect::new(row_rect.x + row_rect.width - w, row_rect.y, w, 1);
    frame.render_widget(Paragraph::new(span), rect);
}

fn render_rules(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let show_search = state.settings.rule_searching || !state.settings.rule_search.is_empty();
    let (search_area, list_area) = if show_search {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(2)])
            .split(area);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, area)
    };

    if let Some(bar) = search_area {
        let text = if state.settings.rule_searching {
            format!(" / {}_", state.settings.rule_search)
        } else {
            format!(" / {}", state.settings.rule_search)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(text, Style::default().fg(theme::ACCENT))),
            bar,
        );
    }

    let rules = state.settings.filtered_rules();
    let total = rules.len();
    let block = theme::titled_card_block(
        format!(
            "{} ({total}) · {}",
            t(lang, "规则列表", "Rules"),
            t(
                lang,
                "点击或回车启用/禁用，/ 搜索",
                "Click/Enter Toggle, / Filter"
            )
        ),
        true,
    );
    let inner = block.inner(list_area);
    frame.render_widget(block, list_area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::SettingsRules));

    let height = usize::from(inner.height);
    if height == 0 || total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "没有匹配的规则", "No matching rules"),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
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
            let status = if rule.disabled { "○ OFF" } else { "● ON " };
            let line = format!(
                "#{:<4} {status}  {} {} → {}",
                rule.index,
                theme::pad_left_display(&rule.rule_type, 15),
                theme::pad_left_display(&rule.payload, 28),
                rule.proxy
            );
            (abs_idx, rule.disabled, line)
        })
        .collect();
    state.settings.rule_scroll = scroll;

    for (row_idx, (abs_idx, disabled, text)) in rows.into_iter().enumerate() {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let is_sel = abs_idx == selected;
        let truncated = theme::truncate_display(&text, usize::from(inner.width.saturating_sub(2)));
        let (line, bg) = if is_sel {
            (
                Line::from(vec![
                    Span::styled(
                        "▌ ",
                        Style::default().fg(theme::ACCENT).bg(theme::BG_ACTIVE_TINT),
                    ),
                    Span::styled(truncated, theme::selected_row_style(true)),
                ]),
                theme::active_tint_style(),
            )
        } else {
            let fg = if disabled {
                theme::muted_style()
            } else {
                theme::primary_text_style()
            };
            (
                Line::from(Span::styled(format!("  {truncated}"), fg)),
                theme::card_style(),
            )
        };
        frame.render_widget(Paragraph::new(line).style(bg), row_rect);
        hit_map.register(row_rect, MouseTarget::SettingsRuleRow(abs_idx));
    }
}

fn render_providers(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let rows = state.settings.provider_rows();
    let total = rows.len();
    let block = theme::titled_card_block(
        format!(
            "{} ({total}) · {}",
            t(lang, "资源管理", "Providers"),
            t(
                lang,
                "Enter/u 更新 · t 健康检查",
                "Enter/u Update · t Healthcheck"
            )
        ),
        true,
    );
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
                t(
                    lang,
                    "暂无代理集或规则集",
                    "No proxy or rule providers configured",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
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
                ProviderKind::Proxy => t(lang, "代理集", "PROXY "),
                ProviderKind::Rule => t(lang, "规则集", "RULE  "),
            };
            let updated = row.item.updated_at_rfc3339.as_deref().unwrap_or("-");
            let behavior = row.item.behavior.as_deref().unwrap_or("-");
            let text = format!(
                "[{}] {} {} {} #{}  {updated}",
                theme::pad_left_display(kind, 6),
                theme::pad_left_display(&row.item.name, 20),
                theme::pad_left_display(&row.item.vehicle_type, 8),
                theme::pad_left_display(behavior, 10),
                row.item.count
            );
            (abs_idx, text)
        })
        .collect();
    state.settings.provider_scroll = scroll;

    for (row_idx, (abs_idx, text)) in rendered.into_iter().enumerate() {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let is_sel = abs_idx == selected;
        let truncated = theme::truncate_display(&text, usize::from(inner.width.saturating_sub(2)));
        let (line, bg) = if is_sel {
            (
                Line::from(vec![
                    Span::styled(
                        "▌ ",
                        Style::default().fg(theme::ACCENT).bg(theme::BG_ACTIVE_TINT),
                    ),
                    Span::styled(truncated, theme::selected_row_style(true)),
                ]),
                theme::active_tint_style(),
            )
        } else {
            (
                Line::from(Span::styled(
                    format!("  {truncated}"),
                    theme::primary_text_style(),
                )),
                theme::card_style(),
            )
        };
        frame.render_widget(Paragraph::new(line).style(bg), row_rect);
        hit_map.register(row_rect, MouseTarget::SettingsProviderRow(abs_idx));
    }
}
