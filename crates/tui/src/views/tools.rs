//! 页面 6：工具（Tools — 1:1 复刻 FlClash 分组纯色块菜单 + 二级子页架构）。
//! - 分组标题（`核心`、`MITM`、`设置`）独立写在纯色块卡片外上方；
//! - 单击菜单行或按 `Enter` 进入对应二级子页，`Esc` 或点击顶部 `[ ‹ 返回工具 ]` 返回主菜单；
//! - `核心 -> 运行日志` 严格按需订阅 `/logs`，进入开启、返回菜单或切离页面立即取消释放。

use cordtui_domain::{LogLevel, TailnetState, TunnelMode, UiLanguage};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use crate::action::{ResourcesTab, ToolsSubpage};
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::{AppState, NETWORK_SETTING_COUNT, ProviderKind};
use crate::theme::{self, icons};
use crate::views::compute_scroll_offset;

const LOG_FILTER_LEVELS: [LogLevel; 4] = [
    LogLevel::Debug,
    LogLevel::Info,
    LogLevel::Warning,
    LogLevel::Error,
];

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    if area.height < 3 || area.width < 10 {
        return;
    }

    match state.tools.subpage {
        ToolsSubpage::Menu => render_menu(frame, area, state, hit_map),
        ToolsSubpage::Resources => render_resources(frame, area, state, hit_map),
        ToolsSubpage::Network => render_network(frame, area, state, hit_map),
        ToolsSubpage::Dns => render_dns(frame, area, state, hit_map),
        ToolsSubpage::Logs => render_logs(frame, area, state, hit_map),
        ToolsSubpage::Tailscale => render_tailscale(frame, area, state, hit_map),
        ToolsSubpage::Mitm => render_mitm(frame, area, state, hit_map),
        ToolsSubpage::Theme => render_theme_info(frame, area, state),
        ToolsSubpage::Keybindings => render_keybindings(frame, area, state, hit_map),
        ToolsSubpage::Backup => render_backup(frame, area, state, hit_map),
    }
}

enum MenuVisualLine {
    GroupHeader(&'static str),
    Spacer,
    Divider,
    MenuItem {
        index: usize,
        title: &'static str,
        subtitle: &'static str,
    },
}

/// FlClash 1:1 分组主菜单（顶组资源 + 核心 + MITM + 设置），分组标题写在卡片外上方。
/// 高度 >= 33 时自动在同组相邻行之间插入 `BG_DIVIDER` 微暗色分隔带，矮屏切回紧凑模式。
fn render_menu(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    hit_map.register(area, MouseTarget::ScrollArea(ScrollRegion::ToolsMenu));
    let expanded = area.height >= 33;

    let mut lines_spec: Vec<MenuVisualLine> = Vec::with_capacity(32);
    let push_group = |out: &mut Vec<MenuVisualLine>,
                      header: &'static str,
                      items: &[(usize, &'static str, &'static str)]| {
        out.push(MenuVisualLine::Spacer);
        out.push(MenuVisualLine::GroupHeader(header));
        for (pos, &(index, title, subtitle)) in items.iter().enumerate() {
            if expanded && pos > 0 {
                out.push(MenuVisualLine::Divider);
            }
            out.push(MenuVisualLine::MenuItem {
                index,
                title,
                subtitle,
            });
        }
    };

    // 顶组卡片：资源
    lines_spec.push(MenuVisualLine::MenuItem {
        index: 0,
        title: t(lang, "资源", "Resources"),
        subtitle: t(
            lang,
            "代理集 / 规则集 / 规则管理与 Geo 更新",
            "Proxy & rule providers, rules, Geo update",
        ),
    });

    // 核心组
    push_group(
        &mut lines_spec,
        t(lang, "核心", "Core"),
        &[
            (
                1,
                t(lang, "网络", "Network"),
                t(
                    lang,
                    "端口、系统代理、Allow LAN、IPv6、TCP 并发、TUN",
                    "Ports, System Proxy, Allow LAN, IPv6, TUN",
                ),
            ),
            (
                2,
                "DNS",
                t(
                    lang,
                    "清空 DNS / Fake-IP 缓存 + 快捷实时 DNS 查询",
                    "Flush DNS / Fake-IP cache & live DNS lookup",
                ),
            ),
            (
                3,
                t(lang, "运行日志", "Logs"),
                t(
                    lang,
                    "实时彩色日志流（按需订阅，离开自动释放）",
                    "Live colored log stream (on-demand subscription)",
                ),
            ),
            (
                4,
                "Tailscale",
                t(
                    lang,
                    "虚拟组网状态与对端节点（取决于内核能力）",
                    "Mesh network status (depends on core support)",
                ),
            ),
        ],
    );

    // MITM 组（严格 5 项）
    push_group(
        &mut lines_spec,
        "MITM",
        &[
            (
                5,
                t(lang, "HTTPS 解密", "HTTPS Decrypt"),
                t(
                    lang,
                    "应用层 HTTPS 抓包与报文解密",
                    "Application-layer HTTPS inspection",
                ),
            ),
            (
                6,
                t(lang, "证书", "Certificate"),
                t(
                    lang,
                    "根 CA 证书状态与信任指引",
                    "Root CA certificate status",
                ),
            ),
            (
                7,
                t(lang, "模块", "Modules"),
                t(lang, "抓包脚本与重写模块", "Capture rewrite modules"),
            ),
            (
                8,
                t(lang, "主机名", "Hostnames"),
                t(lang, "MITM 目标主机名白名单", "MITM target hostnames"),
            ),
            (
                9,
                t(lang, "选项", "Options"),
                t(
                    lang,
                    "抓包缓存与过滤策略",
                    "Capture buffer and filter options",
                ),
            ),
        ],
    );

    // 设置组
    push_group(
        &mut lines_spec,
        t(lang, "设置", "Settings"),
        &[
            (
                10,
                t(lang, "语言", "Language"),
                t(
                    lang,
                    "即时热切换简体中文 / English",
                    "Switch Chinese / English live",
                ),
            ),
            (
                11,
                t(lang, "主题", "Theme"),
                t(
                    lang,
                    "暖碳黑 + 琥珀橙无边框纯色块视觉规范",
                    "Warm Carbon + Amber borderless theme",
                ),
            ),
            (
                12,
                t(lang, "快捷键管理", "Keybindings"),
                t(
                    lang,
                    "查看全局快捷键与鼠标交互说明",
                    "Global shortcuts and mouse interactions",
                ),
            ),
            (
                13,
                t(lang, "备份与恢复", "Backup & Restore"),
                t(
                    lang,
                    "订阅自动更新间隔、配置重载与批量更新",
                    "Auto-update interval, reload & batch update",
                ),
            ),
        ],
    );

    // 定位当前选中菜单项对应的可视化行号，保证矮屏滚动时选中项始终在视口内。
    let selected_visual_row = lines_spec
        .iter()
        .position(|item| matches!(item, MenuVisualLine::MenuItem { index, .. } if *index == state.tools.menu_selected))
        .unwrap_or(0);
    let viewport_h = usize::from(area.height);
    let scroll = compute_scroll_offset(
        selected_visual_row,
        state.tools.menu_scroll,
        viewport_h,
        lines_spec.len(),
    );
    state.tools.menu_scroll = scroll;

    for (vis_idx, entry) in lines_spec.iter().skip(scroll).take(viewport_h).enumerate() {
        let row_rect = Rect::new(area.x, area.y + vis_idx as u16, area.width, 1);
        match entry {
            MenuVisualLine::Spacer => {
                frame.render_widget(Block::default().style(theme::canvas_style()), row_rect);
            }
            MenuVisualLine::Divider => {
                frame.render_widget(Block::default().style(theme::divider_style()), row_rect);
            }
            MenuVisualLine::GroupHeader(title) => {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        format!(" {title}"),
                        Style::default()
                            .fg(theme::TEXT_SECONDARY)
                            .bg(theme::BG_CANVAS)
                            .add_modifier(Modifier::BOLD),
                    ))
                    .style(theme::canvas_style()),
                    row_rect,
                );
            }
            MenuVisualLine::MenuItem {
                index,
                title,
                subtitle,
            } => {
                render_menu_item_row(frame, row_rect, state, *index, title, subtitle, hit_map);
            }
        }
    }
}

fn render_menu_item_row(
    frame: &mut Frame<'_>,
    row_rect: Rect,
    state: &AppState,
    index: usize,
    title: &str,
    subtitle: &str,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let is_sel = index == state.tools.menu_selected;
    let bg = if is_sel {
        theme::BG_ACTIVE_TINT
    } else {
        theme::BG_CARD
    };
    let row_style = Style::default().fg(theme::TEXT_PRIMARY).bg(bg);
    frame.render_widget(Block::default().style(row_style), row_rect);
    hit_map.register(row_rect, MouseTarget::ToolsMenuRow(index));

    // 左侧指示条 + 标题 + 次要说明（选中/未选中严格对齐在 4 列之后）
    let mut left_spans = Vec::new();
    if is_sel {
        left_spans.push(theme::accent_bar_span());
        left_spans.push(Span::styled(
            format!(" {} ", icons::ARROW_RIGHT),
            Style::default().fg(theme::ACCENT).bg(bg),
        ));
    } else {
        left_spans.push(Span::styled("    ", row_style));
    }
    // 留足英文菜单标题宽度（如 "Backup & Restore" / "HTTPS Decryption" 均为 16 列），避免截断。
    let title_w = 18usize;
    let short_title = theme::truncate_display(title, title_w);
    let pad_t = title_w.saturating_sub(theme::display_width(&short_title));
    left_spans.push(Span::styled(
        short_title,
        Style::default()
            .fg(if is_sel {
                theme::ACCENT
            } else {
                theme::TEXT_PRIMARY
            })
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    ));
    left_spans.push(Span::styled(" ".repeat(pad_t + 1), row_style));

    let desc_budget = usize::from(row_rect.width).saturating_sub(title_w + 30);
    if desc_budget >= 6 {
        left_spans.push(Span::styled(
            theme::truncate_display(subtitle, desc_budget),
            Style::default().fg(theme::TEXT_MUTED).bg(bg),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(left_spans)).style(row_style),
        row_rect,
    );

    // 右侧直接交互控件或状态标签 + ›（预留 2 列右边距，不贴卡片边缘）
    let right_edge = row_rect.x.saturating_add(row_rect.width).saturating_sub(2);
    match index {
        4 => {
            // Tailscale 状态
            let (txt, style) = if state.capabilities.supports_tailnet {
                if let Some(status) = &state.tailnet_status {
                    let st_label = tailnet_state_label(&status.state, lang);
                    let peers = status.peers.len();
                    let label = format!("{st_label} ({peers}) {}", icons::CHEVRON_RIGHT);
                    let color = match status.state {
                        TailnetState::Running => theme::SUCCESS,
                        TailnetState::NeedsLogin | TailnetState::NeedsApproval => theme::WARNING,
                        TailnetState::Failed => theme::DANGER,
                        _ => theme::TEXT_SECONDARY,
                    };
                    (label, Style::default().fg(color).bg(bg))
                } else {
                    (
                        format!("{} {}", t(lang, "已就绪", "Ready"), icons::CHEVRON_RIGHT),
                        Style::default().fg(theme::SUCCESS).bg(bg),
                    )
                }
            } else {
                (
                    format!("{} {}", t(lang, "未启用", "Disabled"), icons::CHEVRON_RIGHT),
                    Style::default().fg(theme::TEXT_MUTED).bg(bg),
                )
            };
            render_right_text(frame, row_rect, right_edge, &txt, style);
        }
        5 => {
            if state.capabilities.supports_mitm {
                let enabled = state
                    .mitm_status
                    .as_ref()
                    .is_some_and(|st| st.capture_enabled);
                let pill = theme::toggle_pill_span(enabled);
                let pw = theme::display_width(pill.content.as_ref()) as u16;
                if right_edge >= row_rect.x + pw {
                    frame.render_widget(
                        Paragraph::new(pill),
                        Rect::new(right_edge - pw, row_rect.y, pw, 1),
                    );
                }
            } else {
                let txt = format!("{} {}", t(lang, "未启用", "Disabled"), icons::CHEVRON_RIGHT);
                render_right_text(
                    frame,
                    row_rect,
                    right_edge,
                    &txt,
                    Style::default().fg(theme::TEXT_MUTED).bg(bg),
                );
            }
        }
        6 => {
            let (txt, color) = if state.capabilities.supports_mitm {
                let installed = state
                    .mitm_status
                    .as_ref()
                    .and_then(|st| st.ca.as_ref())
                    .is_some_and(|ca| ca.installed);
                if installed {
                    (
                        format!(
                            "{} {}",
                            t(lang, "已安装", "Installed"),
                            icons::CHEVRON_RIGHT
                        ),
                        theme::SUCCESS,
                    )
                } else {
                    (
                        format!(
                            "{} {}",
                            t(lang, "未生成", "Not Generated"),
                            icons::CHEVRON_RIGHT
                        ),
                        theme::WARNING,
                    )
                }
            } else {
                (
                    format!("{} {}", t(lang, "未启用", "Disabled"), icons::CHEVRON_RIGHT),
                    theme::TEXT_MUTED,
                )
            };
            render_right_text(
                frame,
                row_rect,
                right_edge,
                &txt,
                Style::default().fg(color).bg(bg),
            );
        }
        7..=9 => {
            let txt = if state.capabilities.supports_mitm {
                format!("{} {}", t(lang, "已就绪", "Ready"), icons::CHEVRON_RIGHT)
            } else {
                format!("{} {}", t(lang, "未启用", "Disabled"), icons::CHEVRON_RIGHT)
            };
            render_right_text(
                frame,
                row_rect,
                right_edge,
                &txt,
                Style::default().fg(theme::TEXT_MUTED).bg(bg),
            );
        }
        10 => {
            // 语言行右侧直接可点击切换 [ 简体中文 ] [ English ]
            let en_txt = "[ English ]";
            let zh_txt = "[ 简体中文 ]";
            let en_w = theme::display_width(en_txt) as u16;
            let zh_w = theme::display_width(zh_txt) as u16;
            if right_edge > row_rect.x + en_w + zh_w + 1 {
                let en_rect = Rect::new(right_edge - en_w, row_rect.y, en_w, 1);
                let zh_rect = Rect::new(en_rect.x - zh_w - 1, row_rect.y, zh_w, 1);
                let zh_st = if state.language == UiLanguage::ZhCn {
                    theme::pill_accent_style()
                } else {
                    theme::pill_subtle_style()
                };
                let en_st = if state.language == UiLanguage::EnUs {
                    theme::pill_accent_style()
                } else {
                    theme::pill_subtle_style()
                };
                frame.render_widget(Paragraph::new(Span::styled(zh_txt, zh_st)), zh_rect);
                frame.render_widget(Paragraph::new(Span::styled(en_txt, en_st)), en_rect);
                hit_map.register(zh_rect, MouseTarget::ToolsLanguageOption(UiLanguage::ZhCn));
                hit_map.register(en_rect, MouseTarget::ToolsLanguageOption(UiLanguage::EnUs));
            }
        }
        11 => {
            let txt = format!(
                "{} {}",
                t(lang, "暖碳琥珀", "Warm Carbon"),
                icons::CHEVRON_RIGHT
            );
            render_right_text(
                frame,
                row_rect,
                right_edge,
                &txt,
                Style::default().fg(theme::ACCENT).bg(bg),
            );
        }
        _ => {
            render_right_text(
                frame,
                row_rect,
                right_edge,
                icons::CHEVRON_RIGHT,
                Style::default().fg(theme::TEXT_SECONDARY).bg(bg),
            );
        }
    }
}

fn render_right_text(
    frame: &mut Frame<'_>,
    row_rect: Rect,
    right_edge: u16,
    text: &str,
    style: Style,
) {
    let w = theme::display_width(text) as u16;
    if w == 0 || right_edge < row_rect.x + w {
        return;
    }
    frame.render_widget(
        Paragraph::new(Span::styled(text, style)),
        Rect::new(right_edge - w, row_rect.y, w, 1),
    );
}

/// 二级子页 1：资源（规则列表 + 代理集 & 规则集）
fn render_resources(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(1), Constraint::Min(2)])
        .split(area);

    // 顶部子切换：[ 规则列表 (N) ] [ 代理集 & 规则集 (N) ]
    let rules_lbl = format!(
        "[ {} ({}) ]",
        t(lang, "规则列表", "Rules"),
        state.tools.rules.len()
    );
    let prov_count = state.tools.providers.proxies.len() + state.tools.providers.rules.len();
    let prov_lbl = format!(
        "[ {} ({}) ]",
        t(lang, "代理集 & 规则集", "Providers"),
        prov_count
    );

    let mut x = chunks[0].x;
    let max_x = chunks[0].x + chunks[0].width;
    for (tab, lbl) in [
        (ResourcesTab::Rules, rules_lbl),
        (ResourcesTab::Providers, prov_lbl),
    ] {
        let w = (theme::display_width(&lbl) as u16).min(max_x.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, chunks[0].y, w, 1);
        let style = if state.tools.resources_tab == tab {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(lbl, style)), rect);
        hit_map.register(rect, MouseTarget::ToolsResourcesTab(tab));
        x = x.saturating_add(w).saturating_add(1);
    }

    match state.tools.resources_tab {
        ResourcesTab::Rules => render_rules_list(frame, chunks[1], state, hit_map),
        ResourcesTab::Providers => render_providers_list(frame, chunks[1], state, hit_map),
    }
}

fn render_rules_list(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let show_search = state.tools.rule_searching || !state.tools.rule_search.is_empty();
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
        let text = if state.tools.rule_searching {
            format!(" / {}_", state.tools.rule_search)
        } else {
            format!(" / {}", state.tools.rule_search)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(text, Style::default().fg(theme::ACCENT))),
            bar,
        );
    }

    let rules = state.tools.filtered_rules();
    let total = rules.len();
    let block = theme::card_block();
    let inner = block.inner(list_area);
    frame.render_widget(block, list_area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsRules));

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

    let selected = state.tools.rule_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.tools.rule_scroll, height, total);
    let rows: Vec<(usize, bool, String)> = rules
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .map(|(abs_idx, rule)| {
            let status = if rule.disabled {
                format!("{} OFF", icons::DOT_HOLLOW)
            } else {
                format!("{} ON ", icons::DOT_SOLID)
            };
            let line = format!(
                "#{:<4} {status}  {} {} {} {}",
                rule.index,
                theme::pad_left_display(&rule.rule_type, 15),
                theme::pad_left_display(&rule.payload, 28),
                icons::CHEVRON_RIGHT,
                rule.proxy
            );
            (abs_idx, rule.disabled, line)
        })
        .collect();
    state.tools.rule_scroll = scroll;

    for (row_idx, (abs_idx, disabled, text)) in rows.into_iter().enumerate() {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let is_sel = abs_idx == selected;
        let truncated = theme::truncate_display(&text, usize::from(inner.width.saturating_sub(3)));
        let (line, bg) = if is_sel {
            (
                Line::from(vec![
                    theme::accent_bar_span(),
                    Span::styled(format!(" {truncated}"), theme::selected_row_style(true)),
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
        hit_map.register(row_rect, MouseTarget::ToolsRuleRow(abs_idx));
    }
}

fn render_providers_list(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut AppState,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let rows = state.tools.provider_rows();
    let total = rows.len();
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsProviders));

    let height = usize::from(inner.height);
    if height == 0 || total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "暂无代理集或规则集（Enter/u 更新，t 健康检查）",
                    "No proxy or rule providers configured",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            inner,
        );
        return;
    }

    let selected = state.tools.provider_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.tools.provider_scroll, height, total);
    let rendered: Vec<(usize, ProviderKind, String)> = rows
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
            (abs_idx, row.kind, text)
        })
        .collect();
    state.tools.provider_scroll = scroll;

    for (row_idx, (abs_idx, kind, text)) in rendered.into_iter().enumerate() {
        let row_rect = Rect::new(inner.x, inner.y + row_idx as u16, inner.width, 1);
        let is_sel = abs_idx == selected;
        let upd_lbl = format!("[ {} ]", t(lang, "更新", "Upd"));
        let chk_lbl = format!("[ {} ]", t(lang, "检查", "Check"));
        let uw = theme::display_width(&upd_lbl) as u16;
        let cw = theme::display_width(&chk_lbl) as u16;
        let has_chk = kind == ProviderKind::Proxy;
        let btns_w = if has_chk { uw + cw + 1 } else { uw };
        let show_btns = inner.width > btns_w + 10;
        let text_budget = if show_btns {
            usize::from(inner.width.saturating_sub(btns_w + 4))
        } else {
            usize::from(inner.width.saturating_sub(3))
        };

        let truncated = theme::truncate_display(&text, text_budget);
        let (line, bg) = if is_sel {
            (
                Line::from(vec![
                    theme::accent_bar_span(),
                    Span::styled(format!(" {truncated}"), theme::selected_row_style(true)),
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
        hit_map.register(row_rect, MouseTarget::ToolsProviderRow(abs_idx));

        if show_btns {
            let mut rx = row_rect.x + row_rect.width;
            if has_chk {
                rx = rx.saturating_sub(cw);
                let chk_rect = Rect::new(rx, row_rect.y, cw, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(chk_lbl, theme::pill_subtle_style())),
                    chk_rect,
                );
                hit_map.register(chk_rect, MouseTarget::ToolsProviderHealthcheck(abs_idx));
                rx = rx.saturating_sub(1);
            }
            rx = rx.saturating_sub(uw);
            let upd_rect = Rect::new(rx, row_rect.y, uw, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(upd_lbl, theme::pill_active_tint_style())),
                upd_rect,
            );
            hit_map.register(upd_rect, MouseTarget::ToolsProviderUpdate(abs_idx));
        }
    }
}

/// 二级子页 2：核心 -> 网络（出站模式、TUN、系统代理、Allow LAN、IPv6、日志级别、Mixed Port、TCP 并发、进程模式）
fn render_network(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsNetwork));

    if inner.height == 0 || inner.width < 12 {
        return;
    }

    let rows_meta: [(&str, &str); NETWORK_SETTING_COUNT] = [
        (
            t(lang, "出站模式", "Outbound Mode"),
            t(lang, "规则 / 全局 / 直连", "Rule / Global / Direct"),
        ),
        (
            t(lang, "虚拟网卡 TUN", "TUN Interface"),
            t(lang, "透明接管本机系统流量", "Virtual network tunnel"),
        ),
        (
            t(lang, "系统代理", "System Proxy"),
            t(
                lang,
                "新会话 / 已装钩子空闲 Shell / APT 生效；运行中非 Shell 进程请开 TUN",
                "New shells, hooked bash, APT; use TUN for running daemons",
            ),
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
        (
            t(lang, "进程模式", "Process Mode"),
            t(lang, "strict / always / off", "strict / always / off"),
        ),
    ];

    let step: u16 = if usize::from(inner.height) >= NETWORK_SETTING_COUNT * 2 {
        2
    } else {
        1
    };

    for (idx, (label, desc)) in rows_meta.iter().enumerate() {
        let y = inner.y.saturating_add((idx as u16).saturating_mul(step));
        if y >= inner.y.saturating_add(inner.height) {
            break;
        }
        // 双倍行距时在相邻两行间渲染 `BG_DIVIDER` 微暗色分隔带。
        if step == 2 && idx > 0 {
            let div_rect = Rect::new(inner.x, y.saturating_sub(1), inner.width, 1);
            frame.render_widget(Block::default().style(theme::divider_style()), div_rect);
        }
        let row_rect = Rect::new(inner.x, y, inner.width, 1);
        let is_selected = idx == state.tools.network_selected;
        let row_bg = if is_selected {
            theme::BG_ACTIVE_TINT
        } else {
            theme::BG_CARD
        };
        let row_style = Style::default().fg(theme::TEXT_PRIMARY).bg(row_bg);
        frame.render_widget(Block::default().style(row_style), row_rect);
        hit_map.register(row_rect, MouseTarget::ToolsNetworkRow(idx));

        let label_w: usize = 16;
        let short_label = theme::truncate_display(label, label_w);
        let pad_label = label_w.saturating_sub(theme::display_width(&short_label));
        let mut left_spans = Vec::new();
        if is_selected {
            left_spans.push(theme::accent_bar_span());
            left_spans.push(Span::styled(
                format!(" {} ", icons::ARROW_RIGHT),
                Style::default().fg(theme::ACCENT).bg(row_bg),
            ));
        } else {
            left_spans.push(Span::styled("   ", row_style));
        }
        left_spans.push(Span::styled(
            short_label,
            Style::default()
                .fg(if is_selected {
                    theme::ACCENT
                } else {
                    theme::TEXT_PRIMARY
                })
                .bg(row_bg)
                .add_modifier(Modifier::BOLD),
        ));
        left_spans.push(Span::styled(" ".repeat(pad_label + 1), row_style));
        left_spans.push(Span::styled(
            theme::truncate_display(desc, usize::from(inner.width).saturating_sub(label_w + 30)),
            Style::default().fg(theme::TEXT_MUTED).bg(row_bg),
        ));
        frame.render_widget(
            Paragraph::new(Line::from(left_spans)).style(row_style),
            row_rect,
        );

        let right_edge = row_rect.x.saturating_add(row_rect.width).saturating_sub(1);
        match idx {
            0 => {
                let modes = [TunnelMode::Rule, TunnelMode::Global, TunnelMode::Direct];
                let mut rx = right_edge;
                for mode in modes.into_iter().rev() {
                    let txt = format!("[ {} ]", i18n::tunnel_mode_label(mode, lang));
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
                    hit_map.register(rect, MouseTarget::ToolsModeOption(mode));
                    rx = rx.saturating_sub(1);
                }
            }
            1 => render_right_pill(
                frame,
                row_rect,
                theme::toggle_pill_span(state.general.tun.enable),
            ),
            2 => render_right_pill(
                frame,
                row_rect,
                if state.sysproxy_available {
                    theme::toggle_pill_span(state.sysproxy.enabled)
                } else {
                    Span::styled(
                        format!("[ {} ]", t(lang, "未挂载", "N/A")),
                        theme::pill_subtle_style(),
                    )
                },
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
                    format!("[ {} ]", state.general.log_level.as_str().to_uppercase()),
                    theme::pill_active_tint_style(),
                ),
            ),
            6 => render_right_pill(
                frame,
                row_rect,
                Span::styled(
                    format!("[ :{} ]", state.general.mixed_port),
                    theme::pill_active_tint_style(),
                ),
            ),
            7 => render_right_pill(
                frame,
                row_rect,
                theme::toggle_pill_span(state.general.tcp_concurrent),
            ),
            8 => {
                let pm = if state.general.find_process_mode.is_empty() {
                    "strict"
                } else {
                    state.general.find_process_mode.as_str()
                };
                render_right_pill(
                    frame,
                    row_rect,
                    Span::styled(format!("[ {pm} ]"), theme::pill_subtle_style()),
                );
            }
            _ => {}
        }
    }
}

fn render_right_pill(frame: &mut Frame<'_>, row_rect: Rect, span: Span<'static>) {
    let w = (theme::display_width(span.content.as_ref()) as u16).min(row_rect.width);
    if w == 0 {
        return;
    }
    let right_pad = u16::from(row_rect.width > w + 1);
    let rect = Rect::new(
        row_rect.x + row_rect.width - w - right_pad,
        row_rect.y,
        w,
        1,
    );
    frame.render_widget(Paragraph::new(span), rect);
}

/// 二级子页 3：核心 -> DNS（清理 DNS / Fake-IP 缓存 + 快捷实时 DNS 查询）
fn render_dns(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(3), Constraint::Min(3)])
        .split(area);

    // 顶部操作卡
    let ops_block = theme::card_block();
    let ops_inner = ops_block.inner(chunks[0]);
    frame.render_widget(ops_block, chunks[0]);
    if ops_inner.height > 0 && ops_inner.width >= 12 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "缓存维护与实时解析", "DNS Cache & Live Lookup"),
                theme::secondary_text_style(),
            ))
            .style(theme::card_style()),
            Rect::new(ops_inner.x, ops_inner.y, ops_inner.width, 1),
        );
        if ops_inner.height >= 2 {
            let btn_y = ops_inner.y + 1;
            let btns = [
                (
                    format!("[ {} ]", t(lang, "清理 DNS 缓存", "Flush DNS")),
                    theme::pill_subtle_style(),
                    MouseTarget::ToolsFlushDnsButton,
                ),
                (
                    format!("[ {} ]", t(lang, "清理 Fake-IP 缓存", "Flush Fake-IP")),
                    theme::pill_subtle_style(),
                    MouseTarget::ToolsFlushFakeipButton,
                ),
                (
                    format!("[ + {} ]", t(lang, "发起 DNS 查询", "New DNS Query")),
                    theme::pill_accent_style(),
                    MouseTarget::RequestsNewDnsQueryButton,
                ),
            ];
            let mut x = ops_inner.x;
            let right_edge = ops_inner.x + ops_inner.width;
            for (lbl, st, target) in btns {
                let w = (theme::display_width(&lbl) as u16).min(right_edge.saturating_sub(x));
                if w == 0 {
                    break;
                }
                let rect = Rect::new(x, btn_y, w, 1);
                frame.render_widget(Paragraph::new(Span::styled(lbl, st)), rect);
                hit_map.register(rect, target);
                x = x.saturating_add(w).saturating_add(2);
            }
        }
    }

    // 下方最近 DNS 查询结果列表
    let list_block = theme::card_block();
    let inner = list_block.inner(chunks[1]);
    frame.render_widget(list_block, chunks[1]);
    if inner.height == 0 || inner.width < 8 {
        return;
    }

    let w = usize::from(inner.width);
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(
                "{} ({})",
                t(lang, "最近查询记录", "Recent DNS Lookups"),
                state.dns_records.len()
            ),
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    if inner.height < 2 {
        return;
    }
    let body_y = inner.y + 1;
    let avail = usize::from(inner.height - 1);
    if state.dns_records.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "暂无记录：按 n 或点击 [ + 发起 DNS 查询 ] 测试内核解析。",
                    "No records yet: press n or click [ + New DNS Query ].",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, body_y, inner.width, 1),
        );
        return;
    }

    let list_area = Rect::new(inner.x, body_y, inner.width, inner.height - 1);
    hit_map.register(
        list_area,
        MouseTarget::ScrollArea(ScrollRegion::RequestsDns),
    );
    let total = state.dns_records.len();
    let selected = state.requests.dns_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.requests.dns_scroll, avail, total);
    state.requests.dns_scroll = scroll;

    let visible: Vec<(usize, String, String, String, u32)> = state
        .dns_records
        .iter()
        .enumerate()
        .skip(scroll)
        .take(avail)
        .map(|(abs_idx, rec)| {
            let ans = if rec.answers.is_empty() {
                "--".to_owned()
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

    for (row_idx, (abs_idx, rtype, domain, ans, delay_ms)) in visible.into_iter().enumerate() {
        let row_rect = Rect::new(
            list_area.x,
            list_area.y + row_idx as u16,
            list_area.width,
            1,
        );
        let is_sel = abs_idx == selected;
        let row_bg = if is_sel {
            theme::BG_ACTIVE_TINT
        } else {
            theme::BG_CARD
        };
        let row_style = Style::default().fg(theme::TEXT_PRIMARY).bg(row_bg);
        let row = format!(
            "[ {:<4} ] {}  {}  {}  {}ms",
            rtype,
            theme::pad_left_display(&domain, 26),
            icons::CHEVRON_RIGHT,
            theme::truncate_display(&ans, w.saturating_sub(50).max(12)),
            delay_ms
        );
        let truncated = theme::truncate_display(&row, w.saturating_sub(3));
        let line = if is_sel {
            Line::from(vec![
                theme::accent_bar_span(),
                Span::styled(format!(" {truncated}"), theme::selected_row_style(true)),
            ])
        } else {
            Line::from(Span::styled(format!("  {truncated}"), row_style))
        };
        frame.render_widget(Paragraph::new(line).style(row_style), row_rect);
        hit_map.register(row_rect, MouseTarget::DnsRecordRow(abs_idx));
    }
}

/// 二级子页 4：核心 -> 运行日志（严格按需订阅 `/logs`，2000 条环形缓冲）
fn render_logs(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(1), Constraint::Min(2)])
        .split(area);

    // 级别过滤胶囊
    let mut x = chunks[0].x;
    let right_edge = chunks[0].x + chunks[0].width;
    for level in LOG_FILTER_LEVELS {
        let label = format!("[ {} ]", i18n::log_level_label(level));
        let w = (theme::display_width(&label) as u16).min(right_edge.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, chunks[0].y, w, 1);
        let style = if state.logs.min_level == level {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        hit_map.register(rect, MouseTarget::LogLevelFilter(level));
        x = x.saturating_add(w).saturating_add(1);
    }

    if x < right_edge {
        let mut info_spans = vec![Span::styled(
            format!(
                "  {}: {}/{}",
                t(lang, "缓冲", "Buffer"),
                state.logs.buffer.len(),
                state.logs.capacity
            ),
            theme::muted_style(),
        )];
        if state.logs.paused {
            info_spans.push(Span::styled(
                format!("  [{}]", t(lang, "已暂停", "PAUSED")),
                theme::status_warn_style(),
            ));
        }
        if state.logs.searching {
            info_spans.push(Span::styled(
                format!("  /{}_", state.logs.search_query),
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if !state.logs.search_query.is_empty() {
            info_spans.push(Span::styled(
                format!("  /{}", state.logs.search_query),
                Style::default().fg(theme::WARNING),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(info_spans)),
            Rect::new(x, chunks[0].y, right_edge - x, 1),
        );
    }

    let filtered = state.logs.filtered_entries();
    let total = filtered.len();

    let block = theme::card_block();
    let inner = block.inner(chunks[1]);
    frame.render_widget(block, chunks[1]);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsLogs));

    let height = usize::from(inner.height);
    if height == 0 || inner.width == 0 {
        return;
    }
    if total == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "等待内核日志事件...", "Waiting for log entries..."),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            inner,
        );
        return;
    }

    let max_scroll = total.saturating_sub(height);
    let start = if state.logs.follow_tail && !state.logs.paused {
        max_scroll
    } else {
        state.logs.scroll.min(max_scroll)
    };
    let lines: Vec<Line<'static>> = filtered
        .into_iter()
        .skip(start)
        .take(height)
        .map(|entry| {
            let mut spans = Vec::with_capacity(4);
            if let Some(ts) = &entry.timestamp_rfc3339 {
                let short_ts = ts.chars().take(19).collect::<String>();
                spans.push(Span::styled(format!("{short_ts} "), theme::muted_style()));
            }
            let lvl_style = theme::log_level_style(entry.level).bg(theme::BG_CARD_INNER);
            spans.push(Span::styled(
                format!(" {:>5} ", i18n::log_level_label(entry.level)),
                lvl_style,
            ));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                entry.message.clone(),
                theme::primary_text_style(),
            ));
            Line::from(spans)
        })
        .collect();
    state.logs.scroll = start;

    frame.render_widget(Paragraph::new(lines).style(theme::card_style()), inner);
}

fn tailnet_state_label(state: &TailnetState, lang: UiLanguage) -> &'static str {
    match (state, lang) {
        (TailnetState::Running, UiLanguage::ZhCn) => "运行中",
        (TailnetState::Stopped, UiLanguage::ZhCn) => "已停止",
        (TailnetState::Starting, UiLanguage::ZhCn) => "启动中",
        (TailnetState::NeedsLogin, UiLanguage::ZhCn) => "需登录",
        (TailnetState::NeedsApproval, UiLanguage::ZhCn) => "待审批",
        (TailnetState::Failed, UiLanguage::ZhCn) => "异常",
        (TailnetState::Unknown(_), UiLanguage::ZhCn) => "未知",
        (TailnetState::Running, UiLanguage::EnUs) => "Running",
        (TailnetState::Stopped, UiLanguage::EnUs) => "Stopped",
        (TailnetState::Starting, UiLanguage::EnUs) => "Starting",
        (TailnetState::NeedsLogin, UiLanguage::EnUs) => "Needs Login",
        (TailnetState::NeedsApproval, UiLanguage::EnUs) => "Needs Approval",
        (TailnetState::Failed, UiLanguage::EnUs) => "Failed",
        (TailnetState::Unknown(_), UiLanguage::EnUs) => "Unknown",
    }
}

/// 二级子页 5：核心 -> Tailscale（若当前内核未启用此功能则展示中性说明）
fn render_tailscale(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if !state.capabilities.supports_tailnet {
        let block = theme::card_block();
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let lines = vec![
            Line::from(Span::styled(
                format!(
                    "{} {}",
                    icons::DOT_SOLID,
                    t(
                        lang,
                        "当前内核未启用此功能",
                        "This feature is not enabled in the current core"
                    )
                ),
                theme::status_warn_style(),
            )),
            Line::from(""),
            Line::from(t(
                lang,
                "当前连接的 Concord 内核未报告 Tailnet 虚拟组网能力。",
                "The connected Concord core does not advertise Tailnet mesh support.",
            )),
            Line::from(t(
                lang,
                "如需使用 Tailnet 在线状态、Peer 列表与出口节点切换，请升级或启用支持 mesh.watch 的内核构建。",
                "Use a Concord build with mesh.watch enabled to unlock peer status and exit nodes.",
            )),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .style(theme::card_style())
                .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    }

    let summary_h = if area.height >= 14 { 6 } else { 4 };
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(summary_h), Constraint::Min(3)])
        .split(area);

    // 上半区：网络状态、本机节点名/IP、当前 Exit Node、登录 URL/Error
    let top_block = theme::card_block();
    let top_inner = top_block.inner(sections[0]);
    frame.render_widget(top_block, sections[0]);

    let Some(status) = state.tailnet_status.clone() else {
        if top_inner.height > 0 && top_inner.width > 0 {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    t(
                        lang,
                        "正在加载 Tailscale 组网状态...",
                        "Loading Tailscale status...",
                    ),
                    theme::muted_style(),
                ))
                .style(theme::card_style()),
                top_inner,
            );
        }
        return;
    };

    if top_inner.height > 0 && top_inner.width > 0 {
        let w = usize::from(top_inner.width);
        let state_text = tailnet_state_label(&status.state, lang);
        let (st_fg, st_bg) = match status.state {
            TailnetState::Running => (theme::TEXT_ON_ACCENT, theme::SUCCESS),
            TailnetState::NeedsLogin | TailnetState::NeedsApproval | TailnetState::Starting => {
                (theme::TEXT_ON_ACCENT, theme::WARNING)
            }
            TailnetState::Failed => (theme::TEXT_ON_ACCENT, theme::DANGER),
            _ => (theme::TEXT_SECONDARY, theme::BG_CARD_INNER),
        };
        let net_name = if status.network.is_empty() {
            "tailscale"
        } else {
            status.network.as_str()
        };
        let clear_label = format!("[ {} ]", t(lang, "清除出口", "Clear Exit"));
        let clear_w = (theme::display_width(&clear_label) as u16).min(top_inner.width);
        let show_clear = status.exit_node.is_some() && top_inner.width > clear_w + 12;
        if show_clear {
            let btn_rect = Rect::new(
                top_inner.x + top_inner.width - clear_w,
                top_inner.y,
                clear_w,
                1,
            );
            frame.render_widget(
                Paragraph::new(Span::styled(clear_label, theme::pill_subtle_style())),
                btn_rect,
            );
            hit_map.register(btn_rect, MouseTarget::ToolsTailnetClearExitButton);
        }
        let header_line = Line::from(vec![
            Span::styled(format!("{} ", net_name), theme::heading_style()),
            Span::styled(
                format!(" {} ", state_text),
                theme::pill_badge_style(st_fg, st_bg),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(header_line).style(theme::card_style()),
            Rect::new(
                top_inner.x,
                top_inner.y,
                top_inner
                    .width
                    .saturating_sub(if show_clear { clear_w + 1 } else { 0 }),
                1,
            ),
        );

        if top_inner.height >= 2 {
            let node_name = status.name.as_deref().unwrap_or("--");
            let own_ips = if status.own_ips.is_empty() {
                "--".to_owned()
            } else {
                status.own_ips.join(", ")
            };
            let line2 = format!(
                "{}: {}  {}  IP: {}",
                t(lang, "本机节点", "Node"),
                node_name,
                icons::PIPE,
                own_ips
            );
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&line2, w),
                    theme::secondary_text_style(),
                ))
                .style(theme::card_style()),
                Rect::new(top_inner.x, top_inner.y + 1, top_inner.width, 1),
            );
        }

        if top_inner.height >= 3 {
            let exit_display = status
                .exit_node
                .as_deref()
                .unwrap_or_else(|| t(lang, "未使用", "None"));
            let line3 = format!(
                "Exit Node: {}  {}  Peers: {}",
                exit_display,
                icons::PIPE,
                status.peers.len()
            );
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&line3, w),
                    Style::default()
                        .fg(if status.exit_node.is_some() {
                            theme::ACCENT
                        } else {
                            theme::TEXT_SECONDARY
                        })
                        .bg(theme::BG_CARD),
                ))
                .style(theme::card_style()),
                Rect::new(top_inner.x, top_inner.y + 2, top_inner.width, 1),
            );
        }

        if top_inner.height >= 4 {
            if let Some(err) = status.error.as_deref().filter(|s| !s.is_empty()) {
                let err_line = format!("{}: {err}", t(lang, "错误", "Error"));
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&err_line, w),
                        theme::status_error_style(),
                    ))
                    .style(theme::card_style()),
                    Rect::new(top_inner.x, top_inner.y + 3, top_inner.width, 1),
                );
            } else if let Some(url) = status.login_url.as_deref().filter(|s| !s.is_empty()) {
                let login_line = format!("{}: {url}", t(lang, "登录链接", "Login URL"));
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&login_line, w),
                        theme::status_warn_style(),
                    ))
                    .style(theme::card_style()),
                    Rect::new(top_inner.x, top_inner.y + 3, top_inner.width, 1),
                );
            }
        }
    }

    // 下半区：Peer 列表（支持键盘 j/k + Enter/Space 或鼠标单击切换 Exit Node）
    let peer_block = theme::card_block();
    let peer_inner = peer_block.inner(sections[1]);
    frame.render_widget(peer_block, sections[1]);
    if peer_inner.height == 0 || peer_inner.width == 0 {
        return;
    }
    hit_map.register(
        peer_inner,
        MouseTarget::ScrollArea(ScrollRegion::ToolsTailnetPeers),
    );

    let title = format!(
        "{} ({})  {}  {}",
        t(lang, "对端节点", "Peers"),
        status.peers.len(),
        icons::PIPE,
        t(
            lang,
            "单击/Enter 切换 Exit Node",
            "Click/Enter toggle Exit Node"
        )
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&title, usize::from(peer_inner.width)),
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(peer_inner.x, peer_inner.y, peer_inner.width, 1),
    );

    if peer_inner.height < 2 {
        return;
    }
    let list_area = Rect::new(
        peer_inner.x,
        peer_inner.y + 1,
        peer_inner.width,
        peer_inner.height - 1,
    );
    if status.peers.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(lang, "当前无可用 Peer 节点", "No peers discovered yet"),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(list_area.x, list_area.y, list_area.width, 1),
        );
        return;
    }

    let total = status.peers.len();
    let row_h: u16 = if list_area.height >= 6 { 2 } else { 1 };
    let visible = usize::from(list_area.height / row_h.max(1)).max(1);
    let selected = state.tools.tailnet_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.tools.tailnet_scroll, visible, total);
    state.tools.tailnet_selected = selected;
    state.tools.tailnet_scroll = scroll;

    for (idx, peer) in status.peers.iter().enumerate().skip(scroll).take(visible) {
        let y = list_area.y.saturating_add(((idx - scroll) as u16) * row_h);
        if y >= list_area.y.saturating_add(list_area.height) {
            break;
        }
        let actual_h = row_h.min(list_area.y + list_area.height - y);
        let row_rect = Rect::new(list_area.x, y, list_area.width, actual_h);
        let is_sel = idx == selected;
        let bg = if is_sel {
            theme::BG_ACTIVE_TINT
        } else {
            theme::BG_CARD_INNER
        };
        let bg_style = Style::default().fg(theme::TEXT_PRIMARY).bg(bg);
        frame.render_widget(Block::default().style(bg_style), row_rect);
        hit_map.register(row_rect, MouseTarget::ToolsTailnetPeerRow(idx));

        if is_sel {
            frame.render_widget(
                Block::default().style(Style::default().bg(theme::ACCENT)),
                Rect::new(row_rect.x, row_rect.y, 1, row_rect.height),
            );
        }

        let cx = row_rect.x + 2;
        let cw = row_rect.width.saturating_sub(3);
        if cw == 0 {
            continue;
        }
        let w = usize::from(cw);
        let dot_color = if peer.online {
            theme::SUCCESS
        } else {
            theme::TEXT_MUTED
        };
        let path_tag = if peer.direct {
            t(lang, "直连", "Direct").to_owned()
        } else if let Some(relay) = peer.relay.as_deref().filter(|s| !s.is_empty()) {
            format!("Relay:{relay}")
        } else {
            t(lang, "离线", "Offline").to_owned()
        };
        let exit_badge = if peer.exit_node {
            " [EXIT] "
        } else if peer.exit_node_option {
            t(lang, " [可选Exit] ", " [ExitOpt] ")
        } else {
            ""
        };
        let right_info = format!(
            " {path_tag}  RX {} TX {}",
            theme::format_bytes_compact(peer.rx_bytes),
            theme::format_bytes_compact(peer.tx_bytes)
        );
        let name_budget = w.saturating_sub(
            2 + theme::display_width(exit_badge) + theme::display_width(&right_info) + 1,
        );
        let display_name = if peer.name.is_empty() {
            peer.id.as_str()
        } else {
            peer.name.as_str()
        };
        let name_str = theme::truncate_display(display_name, name_budget);
        let used = 2
            + theme::display_width(&name_str)
            + theme::display_width(exit_badge)
            + theme::display_width(&right_info);
        let gap = w.saturating_sub(used);

        let mut spans = vec![
            Span::styled(
                format!("{} ", icons::DOT_SOLID),
                Style::default().fg(dot_color).bg(bg),
            ),
            Span::styled(
                name_str,
                Style::default()
                    .fg(theme::TEXT_PRIMARY)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if !exit_badge.is_empty() {
            let badge_style = if peer.exit_node {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            };
            spans.push(Span::styled(exit_badge, badge_style));
        }
        spans.push(Span::styled(" ".repeat(gap), bg_style));
        spans.push(Span::styled(
            right_info,
            Style::default().fg(theme::TEXT_SECONDARY).bg(bg),
        ));
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(bg_style),
            Rect::new(cx, row_rect.y, cw, 1),
        );

        if actual_h >= 2 {
            let ip_text = if peer.ips.is_empty() {
                "--".to_owned()
            } else {
                peer.ips.join(", ")
            };
            let sub = if peer.dns_name.is_empty() {
                ip_text
            } else {
                format!("{}  {}  {ip_text}", peer.dns_name, icons::PIPE)
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&sub, w),
                    Style::default().fg(theme::TEXT_MUTED).bg(bg),
                ))
                .style(bg_style),
                Rect::new(cx, row_rect.y + 1, cw, 1),
            );
        }
    }
}

/// 二级子页 6：MITM 抓包控制、CA 证书与近期 HTTP 会话（若当前内核未启用此功能则展示中性说明）
fn render_mitm(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if !state.capabilities.supports_mitm {
        let block = theme::card_block();
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let lines = vec![
            Line::from(Span::styled(
                format!(
                    "{} {}",
                    icons::DOT_SOLID,
                    t(
                        lang,
                        "当前内核未启用此功能",
                        "This feature is not enabled in the current core"
                    )
                ),
                theme::status_warn_style(),
            )),
            Line::from(""),
            Line::from(t(
                lang,
                "保留入口项：HTTPS 解密 / 证书 / 模块 / 主机名 / 选项。",
                "Preserved entries: HTTPS Decrypt / Certificate / Modules / Hostnames / Options.",
            )),
            Line::from(t(
                lang,
                "当前连接的 Concord 内核未启用 MITM 能力；您仍可在「请求」页实时查看连接分流、热点主机与 DNS 解析，或在「运行日志」排障。",
                "MITM is not enabled in the current core. You can still inspect connections, hot hosts, DNS queries, and Logs.",
            )),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .style(theme::card_style())
                .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    }

    let top_h = if area.height >= 14 { 6 } else { 4 };
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(top_h), Constraint::Min(3)])
        .split(area);

    // 上半区：捕获开关 + 统计 + CA 证书状态与生成按钮
    let top_block = theme::card_block();
    let top_inner = top_block.inner(sections[0]);
    frame.render_widget(top_block, sections[0]);

    let status = state.mitm_status.clone().unwrap_or_default();
    if top_inner.height > 0 && top_inner.width > 0 {
        let w = usize::from(top_inner.width);

        // 行 1：抓包开关按钮 + 总/失败统计
        let toggle_pill = theme::toggle_pill_span(status.capture_enabled);
        let toggle_w =
            (theme::display_width(toggle_pill.content.as_ref()) as u16).min(top_inner.width);
        if top_inner.width > toggle_w + 10 {
            let toggle_rect = Rect::new(
                top_inner.x + top_inner.width - toggle_w,
                top_inner.y,
                toggle_w,
                1,
            );
            frame.render_widget(Paragraph::new(toggle_pill), toggle_rect);
            hit_map.register(toggle_rect, MouseTarget::ToolsMitmToggleCaptureButton);
        }
        let stats_str = match lang {
            UiLanguage::ZhCn => format!(
                "MITM 抓包  {}  总计 {}  失败 {}",
                icons::PIPE,
                status.total_exchanges,
                status.failed_exchanges
            ),
            UiLanguage::EnUs => format!(
                "MITM Capture  {}  Total {}  Failed {}",
                icons::PIPE,
                status.total_exchanges,
                status.failed_exchanges
            ),
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&stats_str, w.saturating_sub(usize::from(toggle_w) + 1)),
                theme::heading_style(),
            ))
            .style(theme::card_style()),
            Rect::new(
                top_inner.x,
                top_inner.y,
                top_inner.width.saturating_sub(toggle_w + 1),
                1,
            ),
        );

        // 行 2~4：CA 证书状态 + [ 生成 CA ] 按钮
        if top_inner.height >= 2 {
            let gen_label = format!("[ {} ]", t(lang, "生成 CA", "Generate CA"));
            let gen_w = (theme::display_width(&gen_label) as u16).min(top_inner.width);
            if top_inner.width > gen_w + 10 {
                let gen_rect = Rect::new(
                    top_inner.x + top_inner.width - gen_w,
                    top_inner.y + 1,
                    gen_w,
                    1,
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(gen_label, theme::pill_accent_style())),
                    gen_rect,
                );
                hit_map.register(gen_rect, MouseTarget::ToolsMitmGenerateCaButton);
            }
            let ca_summary = match &status.ca {
                Some(ca) if ca.installed => format!(
                    "CA: {}  {}  {}",
                    t(lang, "已安装", "Installed"),
                    icons::PIPE,
                    ca.subject.as_deref().unwrap_or("--")
                ),
                Some(ca) => format!(
                    "CA: {}  {}  {}",
                    t(lang, "未安装", "Not Installed"),
                    icons::PIPE,
                    ca.subject.as_deref().unwrap_or("--")
                ),
                None => format!("CA: {}", t(lang, "未生成", "Not Generated")),
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    theme::truncate_display(&ca_summary, w.saturating_sub(usize::from(gen_w) + 1)),
                    theme::secondary_text_style(),
                ))
                .style(theme::card_style()),
                Rect::new(
                    top_inner.x,
                    top_inner.y + 1,
                    top_inner.width.saturating_sub(gen_w + 1),
                    1,
                ),
            );
        }

        if top_inner.height >= 3 {
            if let Some(ca) = &status.ca {
                let fp = ca.fingerprint.as_deref().unwrap_or("--");
                let exp = ca.not_after.as_deref().unwrap_or("--");
                let detail = format!(
                    "{}: {fp}  {}  {}: {exp}",
                    t(lang, "指纹", "Fingerprint"),
                    icons::PIPE,
                    t(lang, "到期", "Expires")
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(&detail, w),
                        theme::muted_style(),
                    ))
                    .style(theme::card_style()),
                    Rect::new(top_inner.x, top_inner.y + 2, top_inner.width, 1),
                );
            }
        }
    }

    // 下半区：最近 HTTP 会话列表
    let list_block = theme::card_block();
    let list_inner = list_block.inner(sections[1]);
    frame.render_widget(list_block, sections[1]);
    if list_inner.height == 0 || list_inner.width == 0 {
        return;
    }
    hit_map.register(
        list_inner,
        MouseTarget::ScrollArea(ScrollRegion::ToolsMitmExchanges),
    );

    let list_title = format!(
        "{} ({})",
        t(lang, "最近 HTTP 会话", "Recent HTTP Exchanges"),
        status.recent_exchanges.len()
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&list_title, usize::from(list_inner.width)),
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(list_inner.x, list_inner.y, list_inner.width, 1),
    );

    if list_inner.height < 2 {
        return;
    }
    let body = Rect::new(
        list_inner.x,
        list_inner.y + 1,
        list_inner.width,
        list_inner.height - 1,
    );
    if status.recent_exchanges.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "暂无捕获到的 HTTP 会话（按 Space 或点击右上开关开启抓包）",
                    "No HTTP exchanges captured yet (press Space or click toggle to capture)",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(body.x, body.y, body.width, 1),
        );
        return;
    }

    let total = status.recent_exchanges.len();
    let visible = usize::from(body.height).max(1);
    let selected = state.tools.mitm_selected.min(total - 1);
    let scroll = compute_scroll_offset(selected, state.tools.mitm_scroll, visible, total);
    state.tools.mitm_selected = selected;
    state.tools.mitm_scroll = scroll;

    for (idx, ex) in status
        .recent_exchanges
        .iter()
        .enumerate()
        .skip(scroll)
        .take(visible)
    {
        let y = body.y.saturating_add((idx - scroll) as u16);
        if y >= body.y.saturating_add(body.height) {
            break;
        }
        let row_rect = Rect::new(body.x, y, body.width, 1);
        let is_sel = idx == selected;
        let bg = if is_sel {
            theme::BG_ACTIVE_TINT
        } else {
            theme::BG_CARD_INNER
        };
        let bg_style = Style::default().fg(theme::TEXT_PRIMARY).bg(bg);
        frame.render_widget(Block::default().style(bg_style), row_rect);
        hit_map.register(row_rect, MouseTarget::ToolsMitmExchangeRow(idx));

        if is_sel {
            frame.render_widget(
                Block::default().style(Style::default().bg(theme::ACCENT)),
                Rect::new(row_rect.x, row_rect.y, 1, 1),
            );
        }

        let cx = row_rect.x + 2;
        let cw = row_rect.width.saturating_sub(3);
        if cw == 0 {
            continue;
        }
        let w = usize::from(cw);
        let method = format!(
            "{:<6}",
            if ex.method.is_empty() {
                "HTTP"
            } else {
                &ex.method
            }
        );
        let (status_str, status_color) = match (ex.status, ex.error.as_deref()) {
            (Some(code), _) if code < 400 => (format!(" {code} "), theme::SUCCESS),
            (Some(code), _) if code < 500 => (format!(" {code} "), theme::WARNING),
            (Some(code), _) => (format!(" {code} "), theme::DANGER),
            (None, Some(_)) => (" ERR ".to_owned(), theme::DANGER),
            (None, None) => (" --- ".to_owned(), theme::TEXT_MUTED),
        };
        let right = match (ex.duration_ms, ex.error.as_deref()) {
            (Some(ms), _) => format!(" {ms}ms"),
            (None, Some(err)) => format!(" {}", theme::truncate_display(err, 18)),
            (None, None) => String::new(),
        };
        let target_text = format!("{}{}", ex.host, ex.path);
        let budget = w.saturating_sub(
            theme::display_width(&method)
                + theme::display_width(&status_str)
                + theme::display_width(&right)
                + 2,
        );
        let target_trunc = theme::truncate_display(&target_text, budget);
        let gap = w.saturating_sub(
            theme::display_width(&method)
                + theme::display_width(&status_str)
                + theme::display_width(&target_trunc)
                + theme::display_width(&right)
                + 2,
        );
        let line = Line::from(vec![
            Span::styled(
                method,
                Style::default()
                    .fg(theme::ACCENT)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ", bg_style),
            Span::styled(status_str, Style::default().fg(status_color).bg(bg)),
            Span::styled(" ", bg_style),
            Span::styled(target_trunc, bg_style),
            Span::styled(" ".repeat(gap), bg_style),
            Span::styled(right, Style::default().fg(theme::TEXT_MUTED).bg(bg)),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(bg_style),
            Rect::new(cx, row_rect.y, cw, 1),
        );
    }
}

/// 二级子页 7：设置 -> 主题
fn render_theme_info(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let lines = vec![
        Line::from(Span::styled(
            t(
                lang,
                "当前主题：暖碳琥珀（Warm Carbon + Amber）",
                "Active Theme: Warm Carbon + Amber",
            ),
            theme::title_style(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("  ", Style::default().bg(theme::BG_SIDEBAR)),
            Span::raw(" BG_SIDEBAR #0D0D0E   "),
            Span::styled("  ", Style::default().bg(theme::BG_CANVAS)),
            Span::raw(" BG_CANVAS #131314   "),
            Span::styled("  ", Style::default().bg(theme::BG_DIVIDER)),
            Span::raw(" BG_DIVIDER #1A1918"),
        ]),
        Line::from(vec![
            Span::styled("  ", Style::default().bg(theme::BG_CARD)),
            Span::raw(" BG_CARD #23211F      "),
            Span::styled("  ", Style::default().bg(theme::BG_CARD_INNER)),
            Span::raw(" BG_INNER #322F2B    "),
            Span::styled("  ", Style::default().bg(theme::BG_ACTIVE_TINT)),
            Span::raw(" BG_ACTIVE #402E1B"),
        ]),
        Line::from(vec![
            Span::styled("  ", Style::default().bg(theme::ACCENT)),
            Span::raw(" ACCENT #F09A3E       "),
            Span::styled("  ", Style::default().bg(theme::SUCCESS)),
            Span::raw(" SUCCESS #4ADE80     "),
            Span::styled("  ", Style::default().bg(theme::INFO)),
            Span::raw(" INFO #60A5FA"),
        ]),
        Line::from(""),
        Line::from(t(
            lang,
            "零错位单宽图标规范：全面禁绝 East Asian Ambiguous/Wide 乱码符号，采用无硬边框纯色块浮起卡片与严格 1 列宽单宽图标。",
            "Zero-misalignment icons: all East Asian Ambiguous/Wide glyphs banned; borderless elevated color-block cards with strict 1-col icons.",
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::card_style())
            .wrap(Wrap { trim: false }),
        inner,
    );
}

/// 二级子页 8：设置 -> 快捷键管理
fn render_keybindings(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsInfo));
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let lines: Vec<Line<'static>> = match lang {
        UiLanguage::ZhCn => vec![
            Line::from(Span::styled("全局快捷键", theme::title_style())),
            Line::from("  1~6 / Tab / Shift+Tab   切换 6 大主页面"),
            Line::from(
                "  Ctrl+P / :              打开命令面板（requests / traffic / logs / dns / lang）",
            ),
            Line::from("  ?                       开关帮助浮层"),
            Line::from("  m / r                   循环出站模式 / 刷新当前页面"),
            Line::from("  Esc                     返回工具菜单 / 关闭弹窗 / 清除过滤"),
            Line::from("  q / Ctrl+C              退出 cordtui（后台内核持续运行）"),
            Line::from(""),
            Line::from(Span::styled("各页面常用快捷键", theme::title_style())),
            Line::from("  仪表盘:   T/Space 切 TUN | L 切局域网 | p 刷新探针"),
            Line::from(
                "  代理页:   [/] 切组 | L 定位当前节点 | t/T 测速 | s 排序 | / 搜索 | u 取消固定",
            ),
            Line::from("  配置页:   Enter 激活 | a 导入 | u/U 更新 | v 校验 | d 删除"),
            Line::from(
                "  请求页:   h/l 连接与DNS | n 发起DNS查询 | x/X 断开 | s 排序 | Space 暂停",
            ),
            Line::from("  流量统计: v 切换日/周/月 | [/] 周期翻页 | r 刷新快照"),
            Line::from("  工具日志: Space 暂停 | f 切换级别 | / 搜索 | c 清空"),
        ],
        UiLanguage::EnUs => vec![
            Line::from(Span::styled("Global Shortcuts", theme::title_style())),
            Line::from("  1~6 / Tab / Shift+Tab   Switch between 6 main pages"),
            Line::from(
                "  Ctrl+P / :              Command palette (requests / traffic / logs / dns / lang)",
            ),
            Line::from("  ?                       Toggle help overlay"),
            Line::from("  m / r                   Cycle outbound mode / refresh view"),
            Line::from(
                "  Esc                     Back to Tools menu / dismiss modal / clear filter",
            ),
            Line::from("  q / Ctrl+C              Quit cordtui (core keeps running)"),
            Line::from(""),
            Line::from(Span::styled("Page Shortcuts", theme::title_style())),
            Line::from("  Dashboard: T/Space TUN | L Allow LAN | p Refresh probes"),
            Line::from(
                "  Proxies:   [/] Group | L Locate active | t/T Test | s Sort | / Filter | u Unfix",
            ),
            Line::from(
                "  Profiles:  Enter Activate | a Import | u/U Update | v Validate | d Delete",
            ),
            Line::from(
                "  Requests:  h/l Conn/DNS | n DNS Query | x/X Close | s Sort | Space Pause",
            ),
            Line::from("  Traffic:   v Cycle Day/Week/Month | [/] Period paging | r Refresh"),
            Line::from("  Logs:      Space Pause | f Level | / Filter | c Clear"),
        ],
    };

    let max_scroll = lines.len().saturating_sub(usize::from(inner.height));
    let scroll_y = state.tools.info_scroll.min(max_scroll) as u16;
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::card_style())
            .scroll((scroll_y, 0))
            .wrap(Wrap { trim: false }),
        inner,
    );
}

/// 二级子页 9：设置 -> 备份与恢复（订阅自动更新间隔、配置重载、批量更新与状态）
fn render_backup(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 12 {
        return;
    }

    let active_name = state
        .profiles
        .entries
        .iter()
        .find(|p| p.active)
        .map(|p| p.name.as_str())
        .unwrap_or(t(lang, "未导入 / 未激活", "None / Not Imported"));

    let interval_secs = state.daemon_settings.subscription_update_interval_secs;
    let interval_desc = if interval_secs == 0 {
        t(lang, "关闭", "Off").to_owned()
    } else if interval_secs % 3600 == 0 {
        match lang {
            UiLanguage::ZhCn => format!("每 {} 小时", interval_secs / 3600),
            UiLanguage::EnUs => format!("Every {}h", interval_secs / 3600),
        }
    } else {
        format!("{interval_secs}s")
    };

    let lines = vec![
        Line::from(Span::styled(
            t(lang, "配置状态与快捷操作", "Profile Status & Quick Actions"),
            theme::heading_style(),
        )),
        Line::from(""),
        Line::from(format!(
            "  {}: {} ({} {})",
            t(lang, "当前激活配置", "Active profile"),
            active_name,
            state.profiles.entries.len(),
            t(lang, "份已存储配置", "stored")
        )),
        Line::from(format!(
            "  {}: /etc/cordtui/",
            t(lang, "配置存储目录", "Config storage"),
        )),
        Line::from(format!(
            "  {}: {}",
            t(lang, "订阅自动更新间隔", "Auto-update interval"),
            interval_desc
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines).style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 5.min(inner.height)),
    );

    // 订阅自动更新间隔预设胶囊（持久化到 cordd，键盘 h/l/Enter 与鼠标均可操作）
    if inner.height >= 7 {
        let interval_y = inner.y + 6;
        let presets: &[(u64, &str)] = &[
            (0, t(lang, "关闭", "Off")),
            (21_600, "6h"),
            (43_200, "12h"),
            (86_400, "24h"),
        ];
        let mut x = inner.x;
        let max_x = inner.x + inner.width;
        let label = format!("  {} ", t(lang, "自动更新:", "Auto-update:"));
        let label_w = (theme::display_width(&label) as u16).min(max_x.saturating_sub(x));
        if label_w > 0 {
            frame.render_widget(
                Paragraph::new(Span::styled(label, theme::secondary_text_style()))
                    .style(theme::card_style()),
                Rect::new(x, interval_y, label_w, 1),
            );
            x = x.saturating_add(label_w);
        }

        let is_preset = presets.iter().any(|(secs, _)| *secs == interval_secs);
        for &(secs, text) in presets {
            let pill = format!("[ {text} ]");
            let w = (theme::display_width(&pill) as u16).min(max_x.saturating_sub(x));
            if w == 0 {
                break;
            }
            let st = if interval_secs == secs {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            };
            let rect = Rect::new(x, interval_y, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(pill, st)), rect);
            hit_map.register(rect, MouseTarget::ToolsUpdateIntervalPreset(secs));
            x = x.saturating_add(w).saturating_add(1);
        }

        let custom_label = format!("[ {} ]", t(lang, "自定义", "Custom"));
        let cw = (theme::display_width(&custom_label) as u16).min(max_x.saturating_sub(x));
        if cw > 0 {
            let st = if !is_preset && interval_secs > 0 {
                theme::pill_accent_style()
            } else {
                theme::pill_subtle_style()
            };
            let rect = Rect::new(x, interval_y, cw, 1);
            frame.render_widget(Paragraph::new(Span::styled(custom_label, st)), rect);
            hit_map.register(rect, MouseTarget::ToolsUpdateIntervalCustom);
        }
    }

    if inner.height >= 9 {
        let btn_y = inner.y + 8;
        let btns = [
            (
                format!("[ {} ]", t(lang, "重载当前配置", "Reload Active")),
                theme::pill_accent_style(),
                MouseTarget::ToolsReloadActiveProfileButton,
            ),
            (
                format!("[ {} ]", t(lang, "更新全部远程订阅", "Update All Remote")),
                theme::pill_subtle_style(),
                MouseTarget::ToolsUpdateAllProfilesButton,
            ),
            (
                format!("[ {} ]", t(lang, "更新 Geo 数据库", "Update Geo")),
                theme::pill_subtle_style(),
                MouseTarget::ToolsUpdateGeoButton,
            ),
        ];
        let mut x = inner.x;
        let max_x = inner.x + inner.width;
        for (lbl, st, target) in btns {
            let w = (theme::display_width(&lbl) as u16).min(max_x.saturating_sub(x));
            if w == 0 {
                break;
            }
            let rect = Rect::new(x, btn_y, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(lbl, st)), rect);
            hit_map.register(rect, target);
            x = x.saturating_add(w).saturating_add(2);
        }
    }
}
