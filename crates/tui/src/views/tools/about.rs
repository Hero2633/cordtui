use super::*;
use crate::state::releases::{ABOUT_ACTIONS, CLIENT, compatibility_label, display_version};
use crate::views::{row, section};
use crate::{Action, UpgradeScope};
use cordtui_domain::compatibility::Compatibility;
use cordtui_domain::release::{Check, CheckError, Component, PairStatus, VersionStatus, compare};

fn status(
    state: &AppState,
    component: Component,
    current: &str,
    check: &Check,
) -> (&'static str, Style) {
    let lang = state.language;
    if state.restart_required(component) {
        return (
            t(lang, "待重启", "Restart required"),
            theme::status_warn_style(),
        );
    }
    if component == Component::Cordtui {
        match state.pair_status() {
            PairStatus::Mismatch => {
                return (
                    t(lang, "版本不一致", "Pair mismatch"),
                    theme::status_warn_style(),
                );
            }
            PairStatus::Unknown => {
                return (
                    t(lang, "配套版本未确认", "Pair unconfirmed"),
                    theme::status_warn_style(),
                );
            }
            PairStatus::Match => {}
        }
    }
    if check.checking {
        return (t(lang, "检查中…", "Checking…"), theme::status_info_style());
    }
    if check.error.is_some() {
        return (
            t(lang, "检查失败", "Check failed"),
            theme::status_error_style(),
        );
    }
    let Some(latest) = &check.latest else {
        return (t(lang, "未检查", "Not checked"), theme::muted_style());
    };
    match compare(component, current, &latest.tag) {
        VersionStatus::Current => (t(lang, "已是最新", "Up to date"), theme::status_ok_style()),
        VersionStatus::UpdateAvailable => (
            t(lang, "可更新", "Update available"),
            theme::status_info_style(),
        ),
        VersionStatus::Newer => (
            t(lang, "本地较新", "Local newer"),
            theme::primary_text_style(),
        ),
        VersionStatus::Unverified => (
            t(lang, "构建待核实", "Build unverified"),
            theme::status_warn_style(),
        ),
    }
}

fn checked_at(check: &Check, lang: UiLanguage) -> Line<'static> {
    let date = check
        .success_at
        .map(|s| {
            format!(
                "{} {:02}:{:02}",
                theme::format_unix_date(s),
                s / 3600 % 24,
                s / 60 % 60
            )
        })
        .unwrap_or_else(|| "—".to_owned());
    let (note, style) = if check.checking {
        (t(lang, "检查中…", "Checking…"), theme::status_info_style())
    } else if let Some(error) = check.error {
        (
            match error {
                CheckError::Network => t(lang, "检查失败 · 网络不可达", "Failed · Network"),
                CheckError::NoStableRelease => {
                    t(lang, "检查失败 · 无正式版", "Failed · No stable release")
                }
                CheckError::RateLimited => t(lang, "检查失败 · 请求受限", "Failed · Rate limit"),
            },
            theme::status_error_style(),
        )
    } else {
        ("", theme::muted_style())
    };
    Line::from(vec![
        Span::styled(format!("{date:<18}"), theme::secondary_text_style()),
        Span::styled(note, style),
    ])
}

fn label(state: &AppState, action: &Action) -> (&'static str, MouseTarget, bool) {
    let lang = state.language;
    match action {
        Action::RequestUpgrade(scope) => {
            let label = match scope {
                UpgradeScope::Pair if state.pair_status() == PairStatus::Mismatch => {
                    t(lang, "修复配套版本", "Repair pair")
                }
                UpgradeScope::Pair => t(lang, "升级 cordtui", "Upgrade cordtui"),
                UpgradeScope::Core => t(lang, "升级内核", "Upgrade core"),
                UpgradeScope::All => t(lang, "全部升级", "Upgrade all"),
            };
            (
                label,
                MouseTarget::Upgrade(*scope),
                state.upgrade_plan(*scope).is_ok(),
            )
        }
        Action::ToggleAutoCheck => {
            let label = if state.preferences.disable_auto_check {
                t(lang, "每日自动检查 · 关闭", "Daily checks · Off")
            } else {
                t(lang, "每日自动检查 · 开启", "Daily checks · On")
            };
            (label, MouseTarget::ToggleAutoCheck, true)
        }
        Action::CopyEnv => (
            t(lang, "e 复制环境变量", "e Copy env"),
            MouseTarget::CopyEnv,
            true,
        ),
        _ => (
            t(lang, "u 检查更新", "u Check updates"),
            MouseTarget::CheckRelease,
            true,
        ),
    }
}

fn controls(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let cols = if area.width >= 75 { 4 } else { 2 };
    let stride = if cols == 4 {
        (area.width.saturating_add(1) / 4).min(21)
    } else {
        area.width.div_ceil(2).min(24)
    };
    let mut y = 0;
    let mut x = 0;
    for (i, action) in ABOUT_ACTIONS.iter().enumerate() {
        if i == 4 || i == 2 && cols == 2 {
            x = 0;
            y += 1;
        }
        let (label, target, enabled) = label(state, action);
        let selected = state.tools.info_scroll == i;
        let prefix = if selected {
            "›"
        } else if enabled {
            " "
        } else {
            "·"
        };
        let text = format!("{prefix} {label} ");
        let span = if i >= 4 && cols == 4 {
            2 * stride
        } else {
            stride
        };
        let rect = section(row(area, y), x, span.saturating_sub(1));
        let style = match (selected, enabled) {
            (true, true) => theme::pill_accent_style(),
            (true, false) => theme::pill_active_tint_style().add_modifier(theme::emphasis()),
            (false, true) => theme::pill_subtle_style(),
            (false, false) => theme::muted_style(),
        };
        frame.render_widget(Paragraph::new(text).style(style), rect);
        hits.register(rect, target);
        if !enabled {
            hits.disable_hover(rect);
        }
        x += rect.width + 1;
    }
}

pub(super) fn render(frame: &mut Frame<'_>, area: Rect, state: &AppState, hits: &mut HitMap) {
    let lang = state.language;
    let block = theme::card_block();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hits.register(inner, MouseTarget::ScrollArea(ScrollRegion::ToolsInfo));
    let width = inner.width;
    let wide = width >= 75;
    let gaps = inner.height.saturating_sub(if wide { 13 } else { 14 });
    let mut y = 0;
    let title = row(inner, y);
    frame.render_widget(
        Paragraph::new(t(lang, "版本管理", "Version management")).style(theme::title_style()),
        title,
    );
    frame.render_widget(
        Paragraph::new("GPL-3.0-or-later")
            .style(theme::muted_style())
            .right_aligned(),
        title,
    );
    y += 1 + u16::from(gaps >= 4);
    let name = (width / 6).clamp(10, 20);
    let ver = (width.saturating_sub(name + 18) / 2).clamp(10, 24);
    let columns = [
        (0, name),
        (name, ver),
        (name + ver, ver),
        (name + 2 * ver, width),
    ];
    let headings = [
        t(lang, "组件", "Component"),
        t(lang, "当前版本", "Running"),
        t(lang, "最新正式版", "Stable"),
        t(lang, "状态", "Status"),
    ];
    for ((x, w), heading) in columns.into_iter().zip(headings) {
        frame.render_widget(
            Paragraph::new(heading).style(theme::muted_style()),
            section(row(inner, y), x, w),
        );
    }
    for component in Component::ALL {
        y += 1;
        let current = match component {
            Component::Cordtui => CLIENT,
            Component::Concord => state.running_core(),
        };
        let check = &state.release_checks[component as usize];
        let (status, style) = status(state, component, current, check);
        let running = display_version(current);
        let latest = check
            .latest
            .as_ref()
            .map_or_else(|| "—".into(), |r| display_version(&r.tag));
        for ((x, w), (value, style)) in columns.into_iter().zip([
            (component.name(), theme::heading_style()),
            (&running, theme::primary_text_style()),
            (&latest, theme::primary_text_style()),
            (status, style),
        ]) {
            let cell = section(row(inner, y), x, w);
            frame.render_widget(
                Paragraph::new(theme::truncate_display(
                    value,
                    cell.width.saturating_sub(1).into(),
                ))
                .style(style),
                cell,
            );
        }
    }
    y += 1 + u16::from(gaps >= 2);
    let daemon = state
        .daemon_version()
        .map(display_version)
        .unwrap_or_else(|| t(lang, "未确认", "Unknown").to_owned());
    let pair = format!(
        "{} {}   ·   cordd {daemon}",
        t(lang, "客户端", "Client"),
        display_version(CLIENT)
    );
    frame.render_widget(
        Paragraph::new(pair).style(theme::secondary_text_style()),
        row(inner, y),
    );
    y += 1;
    let target = state.release_checks[Component::Concord as usize]
        .latest
        .as_ref()
        .map(|r| r.tag.as_str());
    let compatibility = state.compatibility(None, target);
    let style = match compatibility {
        Compatibility::Verified => theme::status_ok_style(),
        Compatibility::Pending => theme::status_warn_style(),
        Compatibility::Incompatible { .. } => theme::status_error_style(),
    };
    let hint = if target.is_some() {
        t(lang, "正式版内核兼容性", "Stable core compatibility")
    } else {
        t(lang, "当前内核兼容性", "Current core compatibility")
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{hint}  "), theme::secondary_text_style()),
            Span::styled(compatibility_label(compatibility, lang), style),
        ])),
        row(inner, y),
    );
    y += 1 + u16::from(gaps >= 3);
    frame.render_widget(
        Paragraph::new(t(
            lang,
            "上次成功检查  ·  UTC",
            "Last successful check  ·  UTC",
        ))
        .style(theme::muted_style()),
        row(inner, y),
    );
    for component in Component::ALL {
        y += 1;
        let rect = row(inner, y);
        frame.render_widget(
            Paragraph::new(component.name()).style(theme::secondary_text_style()),
            section(rect, 0, name),
        );
        frame.render_widget(
            Paragraph::new(checked_at(&state.release_checks[component as usize], lang)),
            section(rect, name, width),
        );
    }
    y += 1 + u16::from(gaps >= 1);
    let buttons = if wide { 2 } else { 3 };
    controls(
        frame,
        Rect::new(inner.x, inner.y + y, width, buttons).intersection(inner),
        state,
        hits,
    );
    y += buttons + u16::from(gaps >= 5);
    for url in [
        "https://github.com/Hero2633/cordtui",
        "https://github.com/concord-net/concord",
    ] {
        frame.render_widget(
            Paragraph::new(url).style(theme::muted_style()),
            row(inner, y),
        );
        y += 1;
    }
}
