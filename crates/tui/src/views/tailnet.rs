//! 独立 Tailscale 组网视图与弹窗渲染（FC-3）。
//!
//! 职责边界：
//! - 顶部摘要卡：启停开关、运行态徽章、本机节点/IP/Exit Node、登录链接/错误、重试登录与登出按钮；
//! - 子页签 1（状态与节点）：按在线 / 离线分组排序展示 Peers，行内显示最近 `mesh.ping` 结果；
//! - 子页签 2（配置）：覆盖上游 `mesh.tailscale` 与 `tailscaleInbound` 全部已确认键，
//!   `authKey` 全程掩码展示，严禁回显明文；
//! - 弹窗层：Peer 详情 + Ping 测速弹窗、字段编辑弹窗（`authKey` 掩码输入）、完整登录链接弹窗（便于无剪贴板环境手动选取复制）。

use cordtui_domain::{
    TailnetLoginState, TailnetPeer, TailnetPingPath, TailnetPingResult, TailnetState, UiLanguage,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

use crate::action::{TailnetSettingField, TailnetTab};
use crate::hit_map::{HitMap, MouseTarget, ScrollRegion};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, icons};
use crate::views::{HeaderPill, compute_scroll_offset, render_pills_right};

/// Tailscale 配置项总数（与 `state.rs` 中 `TAILNET_SETTING_COUNT` 严格一致）。
pub const TAILNET_SETTING_COUNT: usize = 12;

/// Tailscale 运行状态本地化标签（供 `tools.rs` 主菜单副标题复用）。
pub fn tailnet_state_label(state: &TailnetState, lang: UiLanguage) -> &'static str {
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

/// 将 Peer 按在线优先 + 名称升序排列，返回原始 `status.peers` 下标序列。
pub fn sorted_peer_indices(peers: &[TailnetPeer]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..peers.len()).collect();
    order.sort_by(|&a, &b| {
        let pa = &peers[a];
        let pb = &peers[b];
        pb.online
            .cmp(&pa.online)
            .then_with(|| {
                peer_display_name(pa)
                    .to_lowercase()
                    .cmp(&peer_display_name(pb).to_lowercase())
            })
            .then_with(|| pa.id.cmp(&pb.id))
    });
    order
}

/// 获取 Peer 展示名称（优先 `name`，回退 `dns_name` 去尾点，再回退 `id`）。
pub fn peer_display_name(peer: &TailnetPeer) -> &str {
    if !peer.name.is_empty() {
        peer.name.as_str()
    } else if !peer.dns_name.is_empty() {
        peer.dns_name.trim_end_matches('.')
    } else {
        peer.id.as_str()
    }
}

/// 格式化 `mesh.ping` 结果文本。
pub fn format_ping_result(res: &TailnetPingResult, lang: UiLanguage) -> String {
    let ms = res.latency_us as f64 / 1000.0;
    let ms_text = if ms < 10.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.0} ms")
    };
    match res.path {
        TailnetPingPath::Direct => format!("{} {ms_text}", t(lang, "直连", "Direct")),
        TailnetPingPath::Relay => {
            if res.via.is_empty() {
                format!("Relay {ms_text}")
            } else {
                format!("Relay:{} {ms_text}", res.via)
            }
        }
        TailnetPingPath::Peer => {
            if res.via.is_empty() {
                format!("Peer {ms_text}")
            } else {
                format!("Peer:{} {ms_text}", res.via)
            }
        }
    }
}

/// 格式化 Unix 毫秒时间戳为可读 UTC 字符串（0 返回 `--`）。
fn format_unix_ms(ms: i64) -> String {
    if ms <= 0 {
        return "--".to_owned();
    }
    let secs = (ms as u64) / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// 主渲染入口：`Tools -> 核心 -> Tailscale`。
pub fn render(frame: &mut Frame<'_>, area: Rect, state: &mut AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    if !state.capabilities.supports_tailnet {
        render_unsupported(frame, area, lang);
        return;
    }

    let summary_h = if area.height >= 18 { 6 } else { 5 };
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(summary_h),
            Constraint::Length(1),
            Constraint::Min(3),
        ])
        .split(area);

    render_summary_card(frame, sections[0], state, hit_map);
    render_tab_bar(frame, sections[1], state, hit_map);

    match state.tools.tailnet_tab {
        TailnetTab::Peers => render_peers_panel(frame, sections[2], state, hit_map),
        TailnetTab::Settings => render_settings_panel(frame, sections[2], state, hit_map),
    }
}

fn render_unsupported(frame: &mut Frame<'_>, area: Rect, lang: UiLanguage) {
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
            "如需使用 Tailnet 在线状态、Peer 详情/Ping 与配置，请启用支持 mesh.watch 的内核构建。",
            "Use a Concord build with mesh.watch enabled to unlock Tailnet peers, ping, and settings.",
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::card_style())
            .wrap(Wrap { trim: false }),
        inner,
    );
}

fn render_summary_card(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let status_opt = state.tailnet_status.as_ref();
    let cfg = &state.tailnet_config;
    let cur_state = status_opt.map(|s| &s.state);

    // 顶部右侧操作胶囊：启停、登录/重试、登出、清除 Exit Node
    let mut pills = Vec::new();
    if let Some(status) = status_opt {
        if status.exit_node.is_some() {
            pills.push(HeaderPill {
                label: format!("[ {} ]", t(lang, "清除出口", "Clear Exit")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ToolsTailnetClearExitButton,
            });
        }
        if matches!(status.state, TailnetState::NeedsLogin)
            || status.login_url.as_deref().is_some_and(|u| !u.is_empty())
            || matches!(status.login_state, TailnetLoginState::Failed)
        {
            let lbl = if status.login_url.as_deref().is_some_and(|u| !u.is_empty()) {
                t(lang, "重获取链接", "New Link")
            } else {
                t(lang, "登录", "Sign In")
            };
            pills.push(HeaderPill {
                label: format!("[ {lbl} ]"),
                style: theme::pill_accent_style(),
                target: MouseTarget::ToolsTailnetLoginButton,
            });
        }
        if status.login_url.as_deref().is_some_and(|u| !u.is_empty()) {
            pills.push(HeaderPill {
                label: format!("[ {} ]", t(lang, "查看链接", "View URL")),
                style: theme::pill_subtle_style(),
                target: MouseTarget::ToolsTailnetLoginUrlButton,
            });
        }
        if matches!(status.state, TailnetState::Running) {
            pills.push(HeaderPill {
                label: format!("[ {} ]", t(lang, "登出", "Sign Out")),
                style: theme::pill_badge_style(
                    theme::colors().danger,
                    theme::colors().bg_card_inner,
                ),
                target: MouseTarget::ToolsTailnetLogoutButton,
            });
        }
    }

    let enabled = cfg.enable || matches!(cur_state, Some(TailnetState::Running));
    pills.push(HeaderPill {
        label: if enabled {
            format!("[ {} ]", t(lang, "ON 停用", "ON Disable"))
        } else {
            format!("[ {} ]", t(lang, "OFF 启用", "OFF Enable"))
        },
        style: if enabled {
            theme::pill_badge_style(theme::colors().text_on_accent, theme::colors().success)
        } else {
            theme::pill_subtle_style()
        },
        target: MouseTarget::ToolsTailnetToggleEnableButton,
    });

    let right_used = render_pills_right(frame, inner, &pills, hit_map);
    let left_w = inner.width.saturating_sub(right_used.saturating_add(1));
    let net_name = status_opt
        .map(|s| s.network.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("tailscale");
    let (state_text, st_fg, st_bg) = match cur_state {
        Some(st) => {
            let (fg, bg) = match st {
                TailnetState::Running => (theme::colors().text_on_accent, theme::colors().success),
                TailnetState::NeedsLogin | TailnetState::NeedsApproval | TailnetState::Starting => {
                    (theme::colors().text_on_accent, theme::colors().warning)
                }
                TailnetState::Failed => (theme::colors().text_on_accent, theme::colors().danger),
                _ => (
                    theme::colors().text_secondary,
                    theme::colors().bg_card_inner,
                ),
            };
            (tailnet_state_label(st, lang), fg, bg)
        }
        None => (
            t(lang, "加载中", "Loading"),
            theme::colors().text_secondary,
            theme::colors().bg_card_inner,
        ),
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{net_name} "), theme::heading_style()),
            Span::styled(
                format!(" {state_text} "),
                theme::pill_badge_style(st_fg, st_bg),
            ),
        ]))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, left_w, 1),
    );

    let w = usize::from(inner.width);
    if inner.height >= 2 {
        let node_name = status_opt
            .and_then(|s| s.name.as_deref())
            .filter(|s| !s.is_empty())
            .or((!cfg.hostname.is_empty()).then_some(cfg.hostname.as_str()))
            .unwrap_or("--");
        let own_ips = status_opt
            .map(|s| {
                if s.own_ips.is_empty() {
                    "--".to_owned()
                } else {
                    s.own_ips.join(", ")
                }
            })
            .unwrap_or_else(|| "--".to_owned());
        let exit_display = status_opt
            .and_then(|s| s.exit_node.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| t(lang, "未使用", "None"));
        let line2 = format!(
            "{}: {node_name}  {}  IP: {own_ips}  {}  Exit: {exit_display}",
            t(lang, "本机", "Node"),
            icons::PIPE,
            icons::PIPE
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(&line2, w),
                theme::secondary_text_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }

    if inner.height >= 3 {
        let status = status_opt;
        let online_count = status
            .map(|s| s.peers.iter().filter(|p| p.online).count())
            .unwrap_or(0);
        let offline_count = status
            .map(|s| s.peers.iter().filter(|p| !p.online).count())
            .unwrap_or(0);
        let err_text = status
            .and_then(|s| s.error.as_deref().or(s.login_error.as_deref()))
            .filter(|s| !s.is_empty());
        let login_url = status
            .and_then(|s| s.login_url.as_deref())
            .filter(|s| !s.is_empty());

        let (line3, style3) = if let Some(err) = err_text {
            (
                format!("{}: {err}", t(lang, "错误", "Error")),
                theme::status_error_style(),
            )
        } else if let Some(url) = login_url {
            (
                format!(
                    "{}: {url}",
                    t(lang, "登录链接（按 u 查看完整）", "Login URL (u to view)")
                ),
                theme::status_warn_style(),
            )
        } else if matches!(
            status.map(|s| &s.login_state),
            Some(TailnetLoginState::Fetching)
        ) {
            (
                t(
                    lang,
                    "正在向控制服务器请求登录链接...",
                    "Fetching login URL from control server...",
                )
                .to_owned(),
                theme::status_warn_style(),
            )
        } else if matches!(cur_state, Some(TailnetState::NeedsApproval)) {
            (
                t(
                    lang,
                    "已登录，等待网络管理员审批接入",
                    "Signed in; waiting for admin approval",
                )
                .to_owned(),
                theme::status_warn_style(),
            )
        } else {
            let dialer = if cfg.dialer_proxy.is_empty() {
                "DIRECT"
            } else {
                cfg.dialer_proxy.as_str()
            };
            let auth_mode = if cfg.has_auth_key {
                t(lang, "AuthKey 已配置", "AuthKey Set")
            } else {
                t(lang, "浏览器登录", "Browser Login")
            };
            (
                format!(
                    "{}: {online_count}  {}  {}: {offline_count}  {}  {}: {dialer}  {}  {auth_mode}",
                    t(lang, "在线", "Online"),
                    icons::PIPE,
                    t(lang, "离线", "Offline"),
                    icons::PIPE,
                    t(lang, "拨号", "Dialer"),
                    icons::PIPE,
                ),
                theme::muted_style(),
            )
        };
        frame.render_widget(
            Paragraph::new(Span::styled(theme::truncate_display(&line3, w), style3))
                .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 2, inner.width, 1),
        );
    }

    if inner.height >= 4 {
        let hint = if !state.general.tun.enable && cfg.enable {
            t(
                lang,
                "提示：TUN 未开启，仅匹配 TAILSCALE 的规则流量会经过 Tailnet",
                "Note: TUN is off; only rules targeting TAILSCALE traverse the tailnet",
            )
        } else {
            t(
                lang,
                "快捷键：[v] 切换页签  [e] 启停  [p] Ping  [Enter] 详情  [l] 登录  [o] 登出  [c] 清除出口",
                "Keys: [v] Tab  [e] Toggle  [p] Ping  [Enter] Detail  [l] Login  [o] Logout  [c] Clear Exit",
            )
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(hint, w),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            Rect::new(inner.x, inner.y + 3, inner.width, 1),
        );
    }
}

fn render_tab_bar(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
    let lang = state.language;
    let peers_count = state.tailnet_status.as_ref().map_or(0, |s| s.peers.len());
    let tabs = [
        (
            TailnetTab::Peers,
            format!(
                " {} ({peers_count}) ",
                t(lang, "状态与节点", "Status & Peers")
            ),
        ),
        (
            TailnetTab::Settings,
            format!(
                " {} ({TAILNET_SETTING_COUNT}) ",
                t(lang, "配置项", "Settings")
            ),
        ),
    ];

    let mut x = area.x;
    for (tab, label) in tabs {
        let w = (theme::display_width(&label) as u16).min(area.x + area.width - x);
        if w == 0 {
            break;
        }
        let active = state.tools.tailnet_tab == tab;
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                label,
                if active {
                    theme::pill_accent_style()
                } else {
                    theme::pill_subtle_style()
                },
            )),
            rect,
        );
        hit_map.register(rect, MouseTarget::ToolsTailnetTab(tab));
        x = x.saturating_add(w).saturating_add(1);
    }
}

/// 渲染 Peer 列表（按在线 / 离线分组）。
fn render_peers_panel(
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
    hit_map.register(
        inner,
        MouseTarget::ScrollArea(ScrollRegion::ToolsTailnetPeers),
    );

    let Some(status) = state.tailnet_status.clone() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "正在加载 Tailscale 节点状态...",
                    "Loading Tailscale peers...",
                ),
                theme::muted_style(),
            ))
            .style(theme::card_style()),
            inner,
        );
        return;
    };

    if status.peers.is_empty() {
        let msg = if matches!(status.state, TailnetState::NeedsLogin) {
            t(
                lang,
                "尚未登录 Tailnet：按 [l] 获取登录链接，或在「配置项」填写 AuthKey",
                "Not signed in: press [l] to get a login URL, or set AuthKey in Settings",
            )
        } else if !state.tailnet_config.enable && matches!(status.state, TailnetState::Stopped) {
            t(
                lang,
                "Tailscale 当前已停用：按 [e] 或点击右上角按钮启用",
                "Tailscale is disabled: press [e] or click Enable above",
            )
        } else {
            t(lang, "当前无可用 Peer 节点", "No peers discovered yet")
        };
        frame.render_widget(
            Paragraph::new(Span::styled(msg, theme::muted_style()))
                .style(theme::card_style())
                .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    }

    let order = sorted_peer_indices(&status.peers);
    let online_cnt = order.iter().filter(|&&i| status.peers[i].online).count();
    let offline_cnt = order.len().saturating_sub(online_cnt);

    let title = format!(
        "{} {}  {}  {} {}  {}  {}",
        t(lang, "在线", "Online"),
        online_cnt,
        icons::PIPE,
        t(lang, "离线", "Offline"),
        offline_cnt,
        icons::PIPE,
        t(
            lang,
            "Enter/点击查看详情  [p] Ping  [x] Exit Node",
            "Enter/Click Detail  [p] Ping  [x] Exit Node"
        )
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(&title, usize::from(inner.width)),
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    if inner.height < 2 {
        return;
    }

    // 展平带分组标题的展示行，确保在线/离线边界清晰可读且滚动稳定。
    enum DisplayRow {
        Header(String),
        Peer { order_pos: usize, raw_idx: usize },
    }
    let mut rows = Vec::with_capacity(order.len() + 2);
    let mut saw_offline = false;
    if online_cnt > 0 {
        rows.push(DisplayRow::Header(format!(
            "{} {} ({online_cnt})",
            icons::DOT_SOLID,
            t(lang, "在线设备", "Online Devices")
        )));
    }
    for (order_pos, &raw_idx) in order.iter().enumerate() {
        let p = &status.peers[raw_idx];
        if !p.online && !saw_offline {
            saw_offline = true;
            rows.push(DisplayRow::Header(format!(
                "{} {} ({offline_cnt})",
                icons::DOT_HOLLOW,
                t(lang, "离线设备", "Offline Devices")
            )));
        }
        rows.push(DisplayRow::Peer { order_pos, raw_idx });
    }

    let list_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    let selected = state.tools.tailnet_selected.min(order.len() - 1);
    state.tools.tailnet_selected = selected;
    let sel_row_idx = rows
        .iter()
        .position(|r| matches!(r, DisplayRow::Peer { order_pos, .. } if *order_pos == selected))
        .unwrap_or(0);
    let visible = usize::from(list_area.height).max(1);
    let scroll =
        compute_scroll_offset(sel_row_idx, state.tools.tailnet_scroll, visible, rows.len());
    state.tools.tailnet_scroll = scroll;

    for (offset, row) in rows.iter().enumerate().skip(scroll).take(visible) {
        let y = list_area.y.saturating_add((offset - scroll) as u16);
        if y >= list_area.y + list_area.height {
            break;
        }
        let row_rect = Rect::new(list_area.x, y, list_area.width, 1);
        match row {
            DisplayRow::Header(label) => {
                let is_online = label.starts_with(icons::DOT_SOLID);
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        theme::truncate_display(label, usize::from(row_rect.width)),
                        Style::default()
                            .fg(if is_online {
                                theme::colors().success
                            } else {
                                theme::colors().text_muted
                            })
                            .bg(theme::colors().bg_card)
                            .add_modifier(Modifier::BOLD),
                    ))
                    .style(theme::card_style()),
                    row_rect,
                );
            }
            DisplayRow::Peer { order_pos, raw_idx } => {
                let peer = &status.peers[*raw_idx];
                let is_sel = *order_pos == selected;
                let bg = if is_sel {
                    theme::colors().bg_active_tint
                } else {
                    theme::colors().bg_card_inner
                };
                let bg_style = Style::default().fg(theme::colors().text_primary).bg(bg);
                frame.render_widget(Block::default().style(bg_style), row_rect);
                hit_map.register(row_rect, MouseTarget::ToolsTailnetPeerRow(*order_pos));

                if is_sel {
                    frame.render_widget(
                        Block::default().style(Style::default().bg(theme::colors().accent)),
                        Rect::new(row_rect.x, row_rect.y, 1, 1),
                    );
                }

                let cx = row_rect.x.saturating_add(2);
                let cw = row_rect.width.saturating_sub(3);
                if cw == 0 {
                    continue;
                }
                let w = usize::from(cw);
                let dot_color = if peer.online {
                    theme::colors().success
                } else {
                    theme::colors().text_muted
                };
                let exit_badge = if peer.exit_node {
                    " [EXIT] "
                } else if peer.exit_node_option {
                    t(lang, " [可选Exit] ", " [ExitOpt] ")
                } else if !peer.routes.is_empty() {
                    " [ROUTE] "
                } else {
                    ""
                };
                let ping_text = if state.tools.tailnet_pinging.contains(&peer.id) {
                    format!(" [{}]", t(lang, "Ping中...", "Ping..."))
                } else if let Some(entry) = state.tools.tailnet_pings.get(&peer.id) {
                    match entry {
                        Ok(res) => format!(" [{}]", format_ping_result(res, lang)),
                        Err(_) => format!(" [{}]", t(lang, "Ping失败", "Ping Err")),
                    }
                } else {
                    String::new()
                };
                let ip_brief = peer.ips.first().map(String::as_str).unwrap_or("--");
                let right_info = format!(
                    "{ping_text}  {ip_brief}  RX {} TX {}",
                    theme::format_bytes_compact(peer.rx_bytes),
                    theme::format_bytes_compact(peer.tx_bytes)
                );
                let name_budget = w.saturating_sub(
                    2 + theme::display_width(exit_badge) + theme::display_width(&right_info) + 1,
                );
                let name = theme::truncate_display(peer_display_name(peer), name_budget);
                let used = 2
                    + theme::display_width(&name)
                    + theme::display_width(exit_badge)
                    + theme::display_width(&right_info);
                let gap = w.saturating_sub(used);

                let mut spans = vec![
                    Span::styled(
                        format!("{} ", icons::DOT_SOLID),
                        Style::default().fg(dot_color).bg(bg),
                    ),
                    Span::styled(
                        name,
                        Style::default()
                            .fg(theme::colors().text_primary)
                            .bg(bg)
                            .add_modifier(Modifier::BOLD),
                    ),
                ];
                if !exit_badge.is_empty() {
                    spans.push(Span::styled(
                        exit_badge,
                        if peer.exit_node {
                            theme::pill_accent_style()
                        } else {
                            theme::pill_subtle_style()
                        },
                    ));
                }
                spans.push(Span::styled(" ".repeat(gap), bg_style));
                spans.push(Span::styled(
                    right_info,
                    Style::default().fg(theme::colors().text_secondary).bg(bg),
                ));
                frame.render_widget(
                    Paragraph::new(Line::from(spans)).style(bg_style),
                    Rect::new(cx, y, cw, 1),
                );
            }
        }
    }
}

/// 渲染 Tailscale 全部上游已确认配置项表单（`authKey` 严格掩码）。
fn render_settings_panel(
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
    hit_map.register(
        inner,
        MouseTarget::ScrollArea(ScrollRegion::ToolsTailnetSettings),
    );

    let cfg = &state.tailnet_config;
    let header_note = if state.has_no_profiles() {
        t(
            lang,
            "配置项（无激活订阅：保存后会在激活配置时自动生效）",
            "Settings (no active profile: applied once a profile is activated)",
        )
    } else {
        t(
            lang,
            "配置项（点击或 Enter 编辑 / 切换；修改后自动重应用配置）",
            "Settings (click or Enter to edit/toggle; auto-applies active config)",
        )
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(header_note, usize::from(inner.width)),
            theme::heading_style(),
        ))
        .style(theme::card_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    if inner.height < 2 {
        return;
    }

    let fmt_ports = |ports: &[u16]| -> String {
        if ports.is_empty() {
            t(lang, "无", "None").to_owned()
        } else {
            ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    let bool_val = |v: bool| {
        if v {
            t(lang, "已开启", "ON")
        } else {
            t(lang, "已关闭", "OFF")
        }
    };
    let opt_str = |s: &str, fallback: &str| {
        if s.is_empty() {
            fallback.to_owned()
        } else {
            s.to_owned()
        }
    };

    let rows: Vec<(&str, String, bool)> = vec![
        (
            t(lang, "启用 Tailscale", "Enable Tailscale"),
            bool_val(cfg.enable).to_owned(),
            cfg.enable,
        ),
        (
            t(lang, "设备名称 (hostname)", "Hostname"),
            opt_str(
                &cfg.hostname,
                t(lang, "默认（系统主机名）", "Default (system)"),
            ),
            false,
        ),
        (
            t(lang, "临时设备 (ephemeral)", "Ephemeral Device"),
            bool_val(cfg.ephemeral).to_owned(),
            cfg.ephemeral,
        ),
        (
            t(lang, "接受子网路由 (accept-routes)", "Accept Subnet Routes"),
            bool_val(cfg.accept_routes).to_owned(),
            cfg.accept_routes,
        ),
        (
            t(
                lang,
                "Exit Node 允许局域网访问",
                "Exit Node Allow LAN Access",
            ),
            bool_val(cfg.exit_node_allow_lan_access).to_owned(),
            cfg.exit_node_allow_lan_access,
        ),
        (
            t(lang, "控制服务器 (control-url)", "Control Server URL"),
            opt_str(&cfg.control_url, t(lang, "官方默认", "Official default")),
            false,
        ),
        (
            t(lang, "授权密钥 (auth-key)", "Auth Key"),
            if cfg.has_auth_key {
                "********".to_owned()
            } else {
                t(lang, "浏览器登录（未设置）", "Browser login (unset)").to_owned()
            },
            cfg.has_auth_key,
        ),
        (
            t(lang, "拨号代理 (dialer-proxy)", "Dialer Proxy"),
            opt_str(&cfg.dialer_proxy, "DIRECT"),
            false,
        ),
        (
            t(lang, "绑定网卡 (interface-name)", "Interface Name"),
            opt_str(&cfg.interface_name, t(lang, "自动", "Auto")),
            false,
        ),
        (
            t(lang, "路由标记 (routing-mark)", "Routing Mark (fwmark)"),
            if cfg.routing_mark == 0 {
                t(lang, "0（默认）", "0 (default)").to_owned()
            } else {
                cfg.routing_mark.to_string()
            },
            false,
        ),
        (
            t(lang, "入站 TCP 端口 (inbound.tcp)", "Inbound TCP Ports"),
            fmt_ports(&cfg.inbound.tcp),
            false,
        ),
        (
            t(lang, "入站 UDP 端口 (inbound.udp)", "Inbound UDP Ports"),
            fmt_ports(&cfg.inbound.udp),
            false,
        ),
    ];

    let list_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    let total = rows.len();
    let selected = state.tools.tailnet_setting_selected.min(total - 1);
    let visible = usize::from(list_area.height).max(1);
    let scroll =
        compute_scroll_offset(selected, state.tools.tailnet_setting_scroll, visible, total);
    state.tools.tailnet_setting_selected = selected;
    state.tools.tailnet_setting_scroll = scroll;

    for (idx, (label, value, highlight)) in rows.iter().enumerate().skip(scroll).take(visible) {
        let y = list_area.y.saturating_add((idx - scroll) as u16);
        if y >= list_area.y + list_area.height {
            break;
        }
        let row_rect = Rect::new(list_area.x, y, list_area.width, 1);
        let is_sel = idx == selected;
        let bg = if is_sel {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_card_inner
        };
        let bg_style = Style::default().fg(theme::colors().text_primary).bg(bg);
        frame.render_widget(Block::default().style(bg_style), row_rect);
        hit_map.register(row_rect, MouseTarget::ToolsTailnetSettingRow(idx));

        if is_sel {
            frame.render_widget(
                Block::default().style(Style::default().bg(theme::colors().accent)),
                Rect::new(row_rect.x, row_rect.y, 1, 1),
            );
        }

        // AuthKey 已配置时在行尾提供独立 [ 清除 ] 按钮，避免误删。
        let mut right_reserved = 0u16;
        if idx == 6 && cfg.has_auth_key && row_rect.width > 36 {
            let clear_lbl = format!("[ {} ]", t(lang, "清除", "Clear"));
            let cw = theme::display_width(&clear_lbl) as u16;
            let clear_rect =
                Rect::new(row_rect.x + row_rect.width.saturating_sub(cw + 1), y, cw, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(
                    clear_lbl,
                    theme::pill_badge_style(theme::colors().danger, bg),
                )),
                clear_rect,
            );
            hit_map.register(clear_rect, MouseTarget::ToolsTailnetAuthKeyClearButton);
            right_reserved = cw + 2;
        }

        let cx = row_rect.x.saturating_add(2);
        let cw = row_rect.width.saturating_sub(3 + right_reserved);
        if cw == 0 {
            continue;
        }
        let w = usize::from(cw);
        let val_budget = (w / 2).max(10);
        let val_str = theme::truncate_display(value, val_budget);
        let label_budget = w.saturating_sub(theme::display_width(&val_str) + 4);
        let label_str = theme::truncate_display(label, label_budget);
        let used = theme::display_width(&label_str) + theme::display_width(&val_str) + 2;
        let gap = w.saturating_sub(used);

        let val_style = if *highlight {
            Style::default()
                .fg(theme::colors().success)
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::colors().text_secondary).bg(bg)
        };
        let spans = vec![
            Span::styled(
                label_str,
                Style::default().fg(theme::colors().text_primary).bg(bg),
            ),
            Span::styled(" ".repeat(gap), bg_style),
            Span::styled(val_str, val_style),
            Span::styled(
                format!(" {}", icons::CHEVRON_RIGHT),
                Style::default().fg(theme::colors().text_muted).bg(bg),
            ),
        ];
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(bg_style),
            Rect::new(cx, y, cw, 1),
        );
    }
}

/// 弹窗：Peer 详情与实时 Ping 测速。
pub fn render_peer_detail_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    state: &AppState,
    peer_id: &str,
    hit_map: &mut HitMap,
) {
    let lang = state.language;
    let width = 72u16.min(full_area.width.saturating_sub(4)).max(32);
    let height = 18u16.min(full_area.height.saturating_sub(2)).max(10);
    let area = centered_rect(full_area, width, height);

    frame.render_widget(Clear, area);
    frame.render_widget(Block::default().style(theme::modal_style()), area);
    hit_map.register(area, MouseTarget::ModalBody);

    let inner = Rect::new(
        area.x.saturating_add(2),
        area.y.saturating_add(1),
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    );
    if inner.height < 4 || inner.width < 10 {
        return;
    }

    let peer_opt = state
        .tailnet_status
        .as_ref()
        .and_then(|s| s.peers.iter().find(|p| p.id == peer_id));

    let Some(peer) = peer_opt else {
        frame.render_widget(
            Paragraph::new(t(
                lang,
                "该节点已从 Tailnet 列表中移除。",
                "This peer is no longer in the tailnet.",
            ))
            .style(theme::modal_style()),
            inner,
        );
        return;
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                format!(
                    "{} {}",
                    if peer.online {
                        icons::DOT_SOLID
                    } else {
                        icons::DOT_HOLLOW
                    },
                    peer_display_name(peer)
                ),
                theme::heading_style(),
            ),
            Span::styled(
                format!(
                    "  [{}]",
                    if peer.online {
                        t(lang, "在线", "Online")
                    } else {
                        t(lang, "离线", "Offline")
                    }
                ),
                Style::default()
                    .fg(if peer.online {
                        theme::colors().success
                    } else {
                        theme::colors().text_muted
                    })
                    .bg(theme::colors().bg_modal),
            ),
        ]),
        Line::from(""),
        detail_kv(t(lang, "节点 ID", "Peer ID"), &peer.id),
        detail_kv(
            t(lang, "DNS 域名", "DNS Name"),
            if peer.dns_name.is_empty() {
                "--"
            } else {
                peer.dns_name.trim_end_matches('.')
            },
        ),
        detail_kv(
            t(lang, "IP 地址", "Addresses"),
            &if peer.ips.is_empty() {
                "--".to_owned()
            } else {
                peer.ips.join(", ")
            },
        ),
        detail_kv(
            t(lang, "操作系统", "OS"),
            if peer.os.is_empty() { "--" } else { &peer.os },
        ),
        detail_kv(
            "Exit Node",
            if peer.exit_node {
                t(lang, "当前使用中", "Current exit node")
            } else if peer.exit_node_option {
                t(lang, "可用作出口节点", "Advertised exit node")
            } else {
                t(lang, "未提供", "No")
            },
        ),
        detail_kv(
            t(lang, "子网路由", "Subnet Routes"),
            &if peer.routes.is_empty() {
                "--".to_owned()
            } else {
                peer.routes.join(", ")
            },
        ),
        detail_kv(
            t(lang, "最近在线", "Last Seen"),
            &if peer.online {
                t(lang, "当前在线", "Now").to_owned()
            } else {
                format_unix_ms(peer.last_seen)
            },
        ),
        detail_kv(
            t(lang, "密钥过期", "Key Expiry"),
            format_unix_ms(peer.key_expiry),
        ),
        detail_kv(
            t(lang, "累计流量", "Traffic"),
            format!(
                "RX {}  /  TX {}",
                theme::format_bytes_compact(peer.rx_bytes),
                theme::format_bytes_compact(peer.tx_bytes)
            ),
        ),
    ];

    let ping_line = if state.tools.tailnet_pinging.contains(&peer.id) {
        Line::from(Span::styled(
            format!("Ping: {}", t(lang, "正在探测延迟...", "Pinging peer...")),
            theme::status_warn_style(),
        ))
    } else if let Some(res) = state.tools.tailnet_pings.get(&peer.id) {
        match res {
            Ok(ok) => Line::from(Span::styled(
                format!("Ping: {} ({})", format_ping_result(ok, lang), ok.addr),
                theme::status_ok_style(),
            )),
            Err(err) => Line::from(Span::styled(
                format!("Ping: {err}"),
                theme::status_error_style(),
            )),
        }
    } else {
        Line::from(Span::styled(
            format!(
                "Ping: {}",
                if peer.online && !peer.ips.is_empty() {
                    t(
                        lang,
                        "按 [p] 或点击按钮开始探测",
                        "Press [p] or click Ping to test",
                    )
                } else {
                    t(lang, "节点离线或无可用 IP", "Peer offline or has no IP")
                }
            ),
            theme::muted_style(),
        ))
    };
    lines.push(Line::from(""));
    lines.push(ping_line);

    let body_area = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(2),
    );
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::modal_style())
            .wrap(Wrap { trim: false }),
        body_area,
    );

    let btn_row = Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1);
    let mut pills = vec![HeaderPill {
        label: format!("[ Esc {} ]", t(lang, "关闭", "Close")),
        style: theme::pill_subtle_style(),
        target: MouseTarget::ModalCancel,
    }];
    if peer.exit_node || peer.exit_node_option {
        pills.push(HeaderPill {
            label: format!(
                "[ x {} ]",
                if peer.exit_node {
                    t(lang, "取消出口", "Clear Exit")
                } else {
                    t(lang, "设为出口", "Use Exit")
                }
            ),
            style: theme::pill_subtle_style(),
            target: MouseTarget::ToolsTailnetPeerToggleExitButton(peer.id.clone()),
        });
    }
    if peer.online && !peer.ips.is_empty() {
        pills.push(HeaderPill {
            label: format!("[ p {} ]", t(lang, "Ping 测速", "Ping")),
            style: theme::pill_accent_style(),
            target: MouseTarget::ToolsTailnetPeerPingButton(peer.id.clone()),
        });
    }
    render_pills_right(frame, btn_row, &pills, hit_map);
}

fn detail_kv<'a>(label: &'a str, value: impl AsRef<str>) -> Line<'a> {
    Line::from(vec![
        Span::styled(
            format!("{label}: "),
            Style::default()
                .fg(theme::colors().text_muted)
                .bg(theme::colors().bg_modal),
        ),
        Span::styled(
            value.as_ref().to_owned(),
            Style::default()
                .fg(theme::colors().text_primary)
                .bg(theme::colors().bg_modal),
        ),
    ])
}

/// 弹窗：Tailscale 文本配置字段编辑（`AuthKey` 全程掩码 `•` 回显）。
pub fn render_edit_field_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    field: TailnetSettingField,
    value: &str,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let width = 64u16.min(full_area.width.saturating_sub(4)).max(32);
    let height = if error.is_some() { 10u16 } else { 9u16 }.min(full_area.height);
    let area = centered_rect(full_area, width, height);

    frame.render_widget(Clear, area);
    frame.render_widget(Block::default().style(theme::modal_style()), area);
    hit_map.register(area, MouseTarget::ModalBody);

    let (title, hint) = match field {
        TailnetSettingField::Hostname => (
            t(lang, "编辑设备名称 (hostname)", "Edit Hostname"),
            t(
                lang,
                "留空使用系统默认主机名",
                "Leave empty for system hostname",
            ),
        ),
        TailnetSettingField::ControlUrl => (
            t(
                lang,
                "编辑控制服务器 (control-url)",
                "Edit Control Server URL",
            ),
            t(
                lang,
                "留空使用官方控制服务器；非空需以 http:// 或 https:// 开头",
                "Empty = official control server; otherwise http:// or https://",
            ),
        ),
        TailnetSettingField::AuthKey => (
            t(lang, "设置授权密钥 (auth-key)", "Set Auth Key"),
            t(
                lang,
                "输入内容已掩码显示，绝不写入日志；留空提交将保留原密钥（清空请用行内 [清除] 按钮）",
                "Input is masked and never logged; submit empty to keep existing key",
            ),
        ),
        TailnetSettingField::DialerProxy => (
            t(lang, "编辑拨号代理 (dialer-proxy)", "Edit Dialer Proxy"),
            t(
                lang,
                "留空使用 DIRECT；禁止填写 TAILSCALE",
                "Empty = DIRECT; TAILSCALE is forbidden",
            ),
        ),
        TailnetSettingField::InterfaceName => (
            t(lang, "编辑绑定网卡 (interface-name)", "Edit Interface Name"),
            t(
                lang,
                "留空自动选择出站网卡",
                "Leave empty for automatic selection",
            ),
        ),
        TailnetSettingField::RoutingMark => (
            t(lang, "编辑路由标记 (routing-mark)", "Edit Routing Mark"),
            t(
                lang,
                "Linux fwmark 整数（0 为默认）",
                "Linux fwmark integer (0 = default)",
            ),
        ),
        TailnetSettingField::InboundTcp => (
            t(lang, "编辑入站 TCP 端口", "Edit Inbound TCP Ports"),
            t(
                lang,
                "逗号分隔 1..=65535（禁用保留端口 1，留空关闭全部）",
                "Comma-separated 1..=65535 (port 1 reserved; empty = none)",
            ),
        ),
        TailnetSettingField::InboundUdp => (
            t(lang, "编辑入站 UDP 端口", "Edit Inbound UDP Ports"),
            t(
                lang,
                "逗号分隔 1..=65535（留空关闭全部）",
                "Comma-separated 1..=65535 (empty = none)",
            ),
        ),
    };

    let display_val = if matches!(field, TailnetSettingField::AuthKey) {
        "*".repeat(value.chars().count())
    } else {
        value.to_owned()
    };

    let inner = Rect::new(
        area.x.saturating_add(2),
        area.y.saturating_add(1),
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    );
    if inner.height < 5 || inner.width < 10 {
        return;
    }

    frame.render_widget(
        Paragraph::new(Span::styled(title, theme::heading_style())).style(theme::modal_style()),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(hint, usize::from(inner.width)),
            theme::muted_style(),
        ))
        .style(theme::modal_style()),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );

    let input_rect = Rect::new(inner.x, inner.y + 3, inner.width, 1);
    frame.render_widget(
        Block::default().style(Style::default().bg(theme::colors().bg_card_inner)),
        input_rect,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(" {display_val}_"),
            Style::default()
                .fg(theme::colors().text_primary)
                .bg(theme::colors().bg_card_inner),
        )),
        input_rect,
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(
                theme::truncate_display(err, usize::from(inner.width)),
                theme::status_error_style(),
            ))
            .style(theme::modal_style()),
            Rect::new(inner.x, inner.y + 5, inner.width, 1),
        );
    }

    let btn_row = Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1);
    let pills = [
        HeaderPill {
            label: format!("[ Esc {} ]", t(lang, "取消", "Cancel")),
            style: theme::pill_subtle_style(),
            target: MouseTarget::ModalCancel,
        },
        HeaderPill {
            label: format!("[ Enter {} ]", t(lang, "保存", "Save")),
            style: theme::pill_accent_style(),
            target: MouseTarget::ModalConfirm,
        },
    ];
    render_pills_right(frame, btn_row, &pills, hit_map);
}

/// 弹窗：完整登录链接展示（无剪贴板环境直接提供可划选复制文本与重试入口）。
pub fn render_login_url_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    url: &str,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let width = 76u16.min(full_area.width.saturating_sub(4)).max(36);
    let height = 11u16.min(full_area.height.saturating_sub(2)).max(8);
    let area = centered_rect(full_area, width, height);

    frame.render_widget(Clear, area);
    frame.render_widget(Block::default().style(theme::modal_style()), area);
    hit_map.register(area, MouseTarget::ModalBody);

    let inner = Rect::new(
        area.x.saturating_add(2),
        area.y.saturating_add(1),
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    );
    if inner.height < 4 || inner.width < 10 {
        return;
    }

    let lines = vec![
        Line::from(Span::styled(
            t(lang, "Tailscale 登录链接", "Tailscale Login URL"),
            theme::heading_style(),
        )),
        Line::from(Span::styled(
            t(
                lang,
                "无头终端环境请用鼠标划选下方 URL（部分终端按住 Shift 拖动）并在浏览器打开：",
                "Select the URL below (hold Shift+drag in some terminals) and open it in a browser:",
            ),
            theme::muted_style(),
        )),
        Line::from(""),
        Line::from(Span::styled(
            url.to_owned(),
            Style::default()
                .fg(theme::colors().accent)
                .bg(theme::colors().bg_modal)
                .add_modifier(Modifier::BOLD),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme::modal_style())
            .wrap(Wrap { trim: false }),
        Rect::new(
            inner.x,
            inner.y,
            inner.width,
            inner.height.saturating_sub(2),
        ),
    );

    let btn_row = Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1);
    let pills = [
        HeaderPill {
            label: format!("[ Esc {} ]", t(lang, "关闭", "Close")),
            style: theme::pill_subtle_style(),
            target: MouseTarget::ModalCancel,
        },
        HeaderPill {
            label: format!("[ l {} ]", t(lang, "重新获取", "New Link")),
            style: theme::pill_accent_style(),
            target: MouseTarget::ToolsTailnetLoginButton,
        },
    ];
    render_pills_right(frame, btn_row, &pills, hit_map);
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect::new(x, y, width.min(area.width), height.min(area.height))
}
