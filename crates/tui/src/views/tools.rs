//! 页面 6：工具（Tools — 1:1 复刻 FlClash 分组纯色块菜单 + 二级子页架构）。
//! - 分组标题（`核心`、`MITM`、`设置`）独立写在纯色块卡片外上方；
//! - 单击菜单行或按 `Enter` 进入对应二级子页，`Esc` 或点击顶部 `[ ‹ 返回工具 ]` 返回主菜单；
//! - `核心 -> 运行日志` 严格按需订阅 `/logs`，进入开启、返回菜单或切离页面立即取消释放。

use cordtui_domain::{LogLevel, TailnetState, TunnelMode, UiLanguage};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::action::{DnsTab, ResourcesTab, ToolsSubpage};
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::{self, t};
use crate::state::{AppState, NETWORK_RUNTIME_SETTING_COUNT, NETWORK_SETTING_COUNT, ProviderKind};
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
        ToolsSubpage::Tailscale => super::tailnet::render(frame, area, state, hit_map),
        ToolsSubpage::MitmCapture => {
            crate::views::mitm::render_capture(frame, area, state, hit_map);
        }
        ToolsSubpage::MitmCertificate => {
            crate::views::mitm::render_certificate(frame, area, state, hit_map);
        }
        ToolsSubpage::MitmModules => {
            crate::views::mitm::render_modules(frame, area, state, hit_map);
        }
        ToolsSubpage::MitmHostnames => {
            crate::views::mitm::render_hostnames(frame, area, state, hit_map);
        }
        ToolsSubpage::MitmOptions => {
            crate::views::mitm::render_options(frame, area, state, hit_map);
        }
        ToolsSubpage::Theme => render_theme_info(frame, area, state, hit_map),
        ToolsSubpage::About => render_about(frame, area, state, hit_map),
        ToolsSubpage::Keybindings => render_keybindings(frame, area, state, hit_map),
        ToolsSubpage::Backup => render_backup(frame, area, state, hit_map),
        ToolsSubpage::General | ToolsSubpage::Tun | ToolsSubpage::Sniffer | ToolsSubpage::Ntp => {
            super::config_overrides::render_subpage(frame, area, state, hit_map)
        }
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
                    "切换色板、OLED 纯黑与今日流量卡片",
                    "Palette, OLED and daily usage card",
                ),
            ),
            (
                12,
                t(lang, "快捷键管理", "Keybindings"),
                t(
                    lang,
                    "设置功能键与 Alt 快捷键",
                    "Configure function keys and Alt shortcuts",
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
            (
                14,
                t(lang, "常规", "General"),
                t(
                    lang,
                    "多端口、统一延迟、鉴权、Hosts、UA 与测速参数",
                    "Ports, unified-delay, auth, hosts, UA & test",
                ),
            ),
        ],
    );

    // 核心覆写组（索引 15..=17，保持 0..=13 原有菜单索引不变）
    push_group(
        &mut lines_spec,
        t(lang, "配置覆写", "Overrides"),
        &[
            (
                15,
                "TUN",
                t(
                    lang,
                    "MTU、拥塞控制、严格路由、UID/网卡/端口排除（14 项）",
                    "MTU, congestion, strict route, UID/NIC/port filters",
                ),
            ),
            (
                16,
                "Sniffer",
                t(
                    lang,
                    "域名嗅探、目标覆写、HTTP/TLS/QUIC 端口（11 项）",
                    "Domain sniffer, override-dest, HTTP/TLS/QUIC ports",
                ),
            ),
            (
                17,
                "NTP",
                t(
                    lang,
                    "NTP 服务器、端口、同步间隔与系统时钟写入（6 项）",
                    "NTP server, port, interval & system clock sync",
                ),
            ),
        ],
    );

    push_group(
        &mut lines_spec,
        t(lang, "信息", "Info"),
        &[(
            18,
            t(lang, "关于", "About"),
            t(
                lang,
                "版本、检查更新与环境变量",
                "Versions, updates and copyEnv",
            ),
        )],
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
                    let st_label = super::tailnet::tailnet_state_label(&status.state, lang);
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
        7 => {
            let txt = if state.capabilities.supports_mitm {
                format!("{} {}", state.mitm_modules.len(), icons::CHEVRON_RIGHT)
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
        8 => {
            let txt = if state.capabilities.supports_mitm {
                format!(
                    "{} {}",
                    state.mitm_config.hostname.len(),
                    icons::CHEVRON_RIGHT
                )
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
        9 => {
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
                state.preferences.palette.label(),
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
fn button(
    frame: &mut Frame<'_>,
    hits: &mut HitMap,
    x: &mut u16,
    row: Rect,
    label: &str,
    target: MouseTarget,
    active: bool,
) {
    let width = (theme::display_width(label) as u16).min(row.right().saturating_sub(*x));
    if width == 0 || row.height == 0 {
        return;
    }
    let rect = Rect::new(*x, row.y, width, 1);
    frame.render_widget(
        Paragraph::new(label).style(if active {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        }),
        rect,
    );
    hits.register(rect, target);
    *x = x.saturating_add(width + 1);
}
fn render_geo(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let lang = state.language;
    let status = &state.tools.geo_status;
    let mut x = area.x;
    button(
        frame,
        hits,
        &mut x,
        area,
        &format!(
            "[a {} {}]",
            t(lang, "自动更新", "Auto"),
            if status.auto_update { "ON" } else { "OFF" }
        ),
        MouseTarget::ToolsGeoToggleAutoUpdate,
        status.auto_update,
    );
    button(
        frame,
        hits,
        &mut x,
        area,
        &format!("[i {}h]", status.update_interval_hours),
        MouseTarget::ToolsGeoCycleInterval,
        false,
    );
    hits.register(area, MouseTarget::ScrollArea(ScrollRegion::ToolsGeo));
    for (i, k) in cordtui_domain::GeoAssetKind::ALL.into_iter().enumerate() {
        let y = area.y + 2 + 3 * i as u16;
        if y >= area.bottom() {
            break;
        }
        let row = Rect::new(area.x, y, area.width, 1);
        hits.register(row, MouseTarget::ToolsGeoRow(i));
        let mut x = row.x;
        button(
            frame,
            hits,
            &mut x,
            row,
            &format!(" {:8}", k.as_ipc_type()),
            MouseTarget::ToolsGeoRow(i),
            i == state.tools.geo_selected,
        );
        button(
            frame,
            hits,
            &mut x,
            row,
            t(lang, "[更新]", "[Update]"),
            MouseTarget::ToolsGeoUpdate(k),
            false,
        );
        button(
            frame,
            hits,
            &mut x,
            row,
            "[e URL]",
            MouseTarget::ToolsGeoEditUrl(k),
            false,
        );
        button(
            frame,
            hits,
            &mut x,
            row,
            t(lang, "[重置]", "[Reset]"),
            MouseTarget::ToolsGeoResetUrl(k),
            false,
        );
        if y + 1 < area.bottom()
            && let Some(a) = status.assets.iter().find(|a| a.kind == k)
        {
            let text = format!(
                " {}  {}  {}  {}",
                a.file_name.as_deref().unwrap_or("-"),
                a.size_bytes.map(theme::format_bytes).unwrap_or_default(),
                a.updated_at_rfc3339.as_deref().unwrap_or("-"),
                if a.custom_url.is_some() {
                    t(lang, "自定义 URL", "Custom URL")
                } else {
                    t(lang, "默认 URL", "Default URL")
                }
            );
            frame.render_widget(
                Paragraph::new(text).style(theme::secondary_text_style()),
                Rect::new(row.x, y + 1, row.width, 1),
            );
        }
    }
}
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
        (ResourcesTab::Geo, "[ Geo ]".into()),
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

    button(
        frame,
        hit_map,
        &mut x,
        chunks[0],
        t(lang, "[U 全部更新]", "[U Update all]"),
        MouseTarget::ToolsUpdateAllResourcesButton,
        false,
    );
    match state.tools.resources_tab {
        ResourcesTab::Geo => render_geo(frame, chunks[1], state, hit_map),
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
    let mut x = area.x;
    button(
        frame,
        hit_map,
        &mut x,
        area,
        t(lang, "[a 新建]", "[a New]"),
        MouseTarget::ToolsProviderEditor(true),
        false,
    );
    button(
        frame,
        hit_map,
        &mut x,
        area,
        t(lang, "[i 导入 YAML]", "[i Import YAML]"),
        MouseTarget::ToolsProviderEditor(false),
        false,
    );
    let area = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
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
        let chk_lbl = format!(
            "[ {} ]",
            if kind == ProviderKind::Proxy {
                t(lang, "检查", "Check")
            } else {
                t(lang, "预览", "Preview")
            }
        );
        let uw = theme::display_width(&upd_lbl) as u16;
        let cw = theme::display_width(&chk_lbl) as u16;
        let btns_w = uw + cw + 1;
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
            {
                rx = rx.saturating_sub(cw);
                let chk_rect = Rect::new(rx, row_rect.y, cw, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(chk_lbl, theme::pill_subtle_style())),
                    chk_rect,
                );
                hit_map.register(
                    chk_rect,
                    if kind == ProviderKind::Proxy {
                        MouseTarget::ToolsProviderHealthcheck(abs_idx)
                    } else {
                        MouseTarget::ToolsProviderPreview(abs_idx)
                    },
                );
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

/// 二级子页 2：核心 -> 网络（运行态快捷开关 0..9 + 网络覆写增强 9..15）
fn render_network(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if area.height < 5 || area.width < 12 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(3), Constraint::Min(4)])
        .split(area);
    super::config_overrides::render_toolbar(frame, chunks[0], state, hit_map);

    let block = theme::card_block();
    let inner = block.inner(chunks[1]);
    frame.render_widget(block, chunks[1]);
    hit_map.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsNetwork));

    if inner.height == 0 || inner.width < 12 {
        return;
    }

    let rows_meta: [(&str, &str); NETWORK_RUNTIME_SETTING_COUNT] = [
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

    let total = NETWORK_SETTING_COUNT;
    let selected = state.tools.network_selected.min(total - 1);
    state.tools.network_selected = selected;
    let avail = usize::from(inner.height);
    let scroll = compute_scroll_offset(selected, state.tools.network_scroll, avail, total);
    state.tools.network_scroll = scroll;

    for (vis_idx, idx) in (scroll..total).take(avail).enumerate() {
        let row_rect = Rect::new(inner.x, inner.y + vis_idx as u16, inner.width, 1);
        let is_selected = idx == selected;

        if idx >= NETWORK_RUNTIME_SETTING_COUNT {
            let ov_idx = idx - NETWORK_RUNTIME_SETTING_COUNT;
            if let Some(&field) = super::config_overrides::NETWORK_OVERRIDE_FIELDS.get(ov_idx) {
                super::config_overrides::render_override_field_row(
                    frame,
                    row_rect,
                    &state.tools.config_overrides,
                    field,
                    is_selected,
                    lang,
                    MouseTarget::ToolsNetworkRow(idx),
                    hit_map,
                );
            }
            continue;
        }

        let (label, desc) = rows_meta[idx];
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

/// 二级子页 3：核心 -> DNS（清理 DNS / Fake-IP 缓存 + 快捷实时 DNS 查询 + 4 组 31 项覆写配置）
fn render_dns(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let body_area = super::config_overrides::render_dns_tabs_header(frame, area, state, hit_map);
    if state.tools.dns_tab != DnsTab::Live {
        super::config_overrides::render_subpage(frame, body_area, state, hit_map);
        return;
    }

    let lang = state.language;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(3), Constraint::Min(3)])
        .split(body_area);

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
        .spacing(0)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(2),
        ])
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

    let mut x = chunks[1].x;
    for level in std::iter::once(None).chain(LOG_FILTER_LEVELS.map(Some)) {
        let label = level
            .map(i18n::log_level_label)
            .unwrap_or(t(lang, "全部", "All"));
        button(
            frame,
            hit_map,
            &mut x,
            chunks[1],
            &format!("[={label}]"),
            MouseTarget::LogExactLevelFilter(level),
            state.logs.exact_level == level,
        );
    }
    button(
        frame,
        hit_map,
        &mut x,
        chunks[1],
        &format!(
            "[L {} {}]",
            t(lang, "内核", "Core"),
            i18n::log_level_label(state.general.log_level)
        ),
        MouseTarget::LogsCoreLevelButton,
        false,
    );
    button(
        frame,
        hit_map,
        &mut x,
        chunks[1],
        t(lang, "[e 导出]", "[e Export]"),
        MouseTarget::LogsExportButton,
        false,
    );
    let filtered = state.logs.filtered_entries();
    let total = filtered.len();

    let block = theme::card_block();
    let inner = block.inner(chunks[2]);
    frame.render_widget(block, chunks[2]);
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
    let selected = if state.logs.follow_tail && !state.logs.paused {
        total - 1
    } else {
        state.logs.selected.min(total - 1)
    };
    let start = compute_scroll_offset(selected, state.logs.scroll, height, total).min(max_scroll);
    let lines: Vec<Line<'static>> = filtered
        .into_iter()
        .skip(start)
        .take(height)
        .enumerate()
        .map(|(i, entry)| {
            hit_map.register(
                Rect::new(inner.x, inner.y + i as u16, inner.width, 1),
                MouseTarget::LogEntryRow(start + i),
            );
            let mut spans = vec![Span::styled(
                if start + i == selected { "> " } else { "  " },
                Style::default().fg(theme::ACCENT),
            )];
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
                if entry.is_route_log() {
                    Style::default().fg(theme::INFO)
                } else {
                    theme::primary_text_style()
                },
            ));
            Line::from(spans)
        })
        .collect();
    state.logs.selected = selected;
    state.logs.scroll = start;

    frame.render_widget(Paragraph::new(lines).style(theme::card_style()), inner);
}

/// 二级子页 7：设置 -> 主题
fn render_theme_info(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    for (i, p) in crate::preferences::Palette::ALL.into_iter().enumerate() {
        if i >= usize::from(inner.height) {
            return;
        }
        let mut x = inner.x;
        button(
            frame,
            hits,
            &mut x,
            Rect::new(inner.x, inner.y + i as u16, inner.width, 1),
            &format!(
                " {} {:<12} ",
                if p == state.preferences.palette {
                    "*"
                } else {
                    " "
                },
                p.label()
            ),
            MouseTarget::Palette(p),
            p == state.preferences.palette,
        );
    }
    if inner.height >= 7 {
        let mut x = inner.x;
        button(
            frame,
            hits,
            &mut x,
            Rect::new(inner.x, inner.y + 6, inner.width, 1),
            &format!(
                "[d] {}  {}",
                t(
                    lang,
                    "仪表盘显示今日流量",
                    "Show today's usage on dashboard"
                ),
                if state.preferences.today { "ON" } else { "OFF" }
            ),
            MouseTarget::ToggleToday,
            state.preferences.today,
        );
    }
    if inner.height >= 9 {
        frame.render_widget(
            Paragraph::new(t(
                lang,
                "Enter 切换色板，d 切换今日流量与内网地址",
                "Enter cycles themes. Press d to swap daily usage and local IP.",
            ))
            .style(theme::muted_style()),
            Rect::new(inner.x, inner.y + 8, inner.width, 1),
        );
    }
}

fn render_about(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = vec![
        Line::from(Span::styled(
            format!(
                "cordtui {}    Concord {}",
                env!("CARGO_PKG_VERSION"),
                state.core_version.version
            ),
            theme::title_style(),
        )),
        Line::from("GPL-3.0-or-later"),
        Line::from("https://github.com/Hero2633/cordtui"),
        Line::from("https://github.com/concord-net/concord"),
        Line::from(""),
        Line::from(""),
        Line::from(state.release_status.clone()),
    ];
    frame.render_widget(
        Paragraph::new(lines).style(theme::primary_text_style()),
        inner,
    );
    if inner.height > 5 {
        let row = Rect::new(inner.x, inner.y + 4, inner.width, 1);
        let mut x = inner.x;
        button(
            frame,
            hits,
            &mut x,
            row,
            t(lang, "[u 检查更新]", "[u Check updates]"),
            MouseTarget::CheckRelease,
            false,
        );
        button(
            frame,
            hits,
            &mut x,
            row,
            "[e copyEnv]",
            MouseTarget::CopyEnv,
            false,
        );
    }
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

    let shortcuts = crate::preferences::SHORTCUTS;
    let selected = state
        .recording
        .unwrap_or(state.tools.info_scroll.min(shortcuts.len() - 1));
    let mut lines: Vec<Line<'static>> = vec![Line::from(t(
        lang,
        "Enter 录制 F1-F12 或 Alt+a-z，Del 清除，Esc 取消",
        "Enter to bind F1-F12 or Alt+a-z, Del clears, Esc cancels",
    ))];
    let height = usize::from(inner.height.saturating_sub(1));
    let start = compute_scroll_offset(selected, 0, height, shortcuts.len());
    for (i, cmd) in shortcuts.iter().enumerate().skip(start).take(height) {
        let key = state
            .preferences
            .shortcuts
            .get(*cmd)
            .map(String::as_str)
            .unwrap_or("-");
        let key = if state.recording == Some(i) {
            "..."
        } else {
            key
        };
        lines.push(Line::from(Span::styled(
            format!(" {:<16} {key}", cmd),
            if i == selected {
                theme::pill_accent_style()
            } else {
                theme::primary_text_style()
            },
        )));
    }
    let help: Vec<Line<'static>> = match lang {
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

    lines.extend(help);
    let max_scroll = lines.len().saturating_sub(usize::from(inner.height));
    let scroll_y = state
        .tools
        .info_scroll
        .saturating_sub(shortcuts.len() - 1)
        .min(max_scroll) as u16;
    for row in 0..height.min(shortcuts.len().saturating_sub(start)) {
        if let Some(y) = (row + 1).checked_sub(usize::from(scroll_y)) {
            hit_map.register(
                Rect::new(inner.x, inner.y + y as u16, inner.width, 1),
                MouseTarget::Shortcut(start + row),
            );
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::card_style())
            .scroll((scroll_y, 0)),
        inner,
    );
}

/// 二级子页 9：设置 -> 备份与恢复（委托至独立模块 `views::backup`）。
fn render_backup(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    crate::views::backup::render_backup(frame, area, state, hit_map);
}
