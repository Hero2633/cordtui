//! 二级子页：设置 -> 备份与恢复（保留订阅自动更新间隔与快捷按钮，并新增本地归档导出/校验/恢复表单弹窗）。

use cordtui_domain::{BackupInspectReport, BackupScope, RestoreStrategy, UiLanguage};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::action::{BackupExportField, BackupRestoreField, BackupScopeTarget};
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::t;
use crate::state::{AppState, StatusTone};
use crate::theme::{self, icons};
use crate::views::modals::{render_cancel_confirm_buttons, render_input_box, render_modal_shell};

/// 渲染 `Tools -> 备份与恢复` 主视图：保留原有路径/自动更新间隔/快捷按钮，下方提供本地备份导出与恢复入口。
pub fn render_backup(frame: &mut Frame<'_>, area: Rect, state: &AppState, hit_map: &mut HitMap) {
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
            "  {}: /etc/cordtui/  {}  /var/lib/cordtui/",
            t(lang, "配置存储目录", "Config storage"),
            icons::PIPE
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
        render_button_row(
            frame,
            Rect::new(inner.x, btn_y, inner.width, 1),
            &btns,
            hit_map,
        );
    }

    // 本地备份与恢复区块（支持导出/校验/恢复及范围与策略选择）
    if inner.height >= 13 {
        let section_y = inner.y + 10;
        let sep_rect = Rect::new(inner.x, section_y, inner.width, 1);
        frame.render_widget(
            ratatui::widgets::Block::default()
                .style(Style::default().bg(theme::colors().bg_divider)),
            sep_rect,
        );

        let desc_lines = vec![
            Line::from(Span::styled(
                t(lang, "本地备份与恢复", "Local Backup & Restore"),
                theme::heading_style(),
            )),
            Line::from(Span::styled(
                t(
                    lang,
                    "  归档格式: cordtui-backup v1 (JSON + SHA-256，权限 0600，涵盖 profiles.json / overrides.yaml / sources/ / cordd-settings.json)",
                    "  Format: cordtui-backup v1 (JSON + SHA-256, mode 0600, covers profiles.json / overrides.yaml / sources/ / cordd-settings.json)",
                ),
                theme::secondary_text_style(),
            )),
        ];
        frame.render_widget(
            Paragraph::new(desc_lines)
                .style(theme::card_style())
                .wrap(Wrap { trim: false }),
            Rect::new(
                inner.x,
                section_y + 1,
                inner.width,
                2.min(inner.height.saturating_sub(11)),
            ),
        );
    }

    if inner.height >= 15 {
        let action_y = inner.y + 14;
        let backup_btns = [
            (
                format!("[ {} (e) ]", t(lang, "导出本地备份", "Export Backup")),
                theme::pill_accent_style(),
                MouseTarget::ToolsBackupExportButton,
            ),
            (
                format!("[ {} (i) ]", t(lang, "从本地备份恢复", "Restore Backup")),
                theme::pill_subtle_style(),
                MouseTarget::ToolsBackupRestoreButton,
            ),
        ];
        render_button_row(
            frame,
            Rect::new(inner.x, action_y, inner.width, 1),
            &backup_btns,
            hit_map,
        );
    }

    if inner.height >= 17
        && let Some(notice) = &state.tools.last_backup_notice
    {
        let notice_y = inner.y + 16;
        let remain_h = inner
            .y
            .saturating_add(inner.height)
            .saturating_sub(notice_y);
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("  {}", notice.text),
                match notice.tone {
                    StatusTone::Error => theme::status_error_style(),
                    StatusTone::Warning => theme::status_warn_style(),
                    StatusTone::Info => theme::status_info_style(),
                    StatusTone::Success => theme::status_ok_style(),
                },
            ))
            .style(theme::card_style())
            .wrap(Wrap { trim: false }),
            Rect::new(inner.x, notice_y, inner.width, remain_h.min(4)),
        );
    }
}

/// 导出本地备份表单弹窗。
#[allow(clippy::too_many_arguments)]
pub fn render_export_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    path: &str,
    scope: BackupScope,
    focus: BackupExportField,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = super::modals::form_rect(full_area, 17);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "导出本地备份归档", "Export Local Backup Archive"),
        theme::colors().accent,
        hit_map,
    );
    if inner.height < 8 || inner.width < 16 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // 路径标题
            Constraint::Length(1), // 路径输入框
            Constraint::Length(1), // 空行
            Constraint::Length(1), // 范围标题
            Constraint::Length(2), // 复选框 profiles
            Constraint::Length(2), // 复选框 overrides
            Constraint::Length(2), // 复选框 daemon_settings
            Constraint::Min(1),    // 错误/提示
            Constraint::Length(1), // 底部按钮
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "归档输出路径（文件权限 0600）",
                "Output path (private file, mode 0600)",
            ),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );
    render_input_box(
        frame,
        chunks[1],
        path,
        focus == BackupExportField::Path,
        MouseTarget::BackupExportPathInput,
        hit_map,
    );

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(lang, "备份范围", "Backup Scope"),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[3],
    );
    render_scope_checkbox(
        frame,
        chunks[4],
        scope.profiles,
        hit_map.form_focus == crate::action::FormFocus::Field
            && focus == BackupExportField::ScopeProfiles,
        t(
            lang,
            "订阅配置与源 YAML (profiles.json + sources/)",
            "Profiles & Sources (profiles.json + sources/)",
        ),
        BackupScopeTarget::Profiles,
        hit_map,
    );
    render_scope_checkbox(
        frame,
        chunks[5],
        scope.overrides,
        hit_map.form_focus == crate::action::FormFocus::Field
            && focus == BackupExportField::ScopeOverrides,
        t(
            lang,
            "全局覆写 (overrides.yaml)",
            "Global Overrides (overrides.yaml)",
        ),
        BackupScopeTarget::Overrides,
        hit_map,
    );
    render_scope_checkbox(
        frame,
        chunks[6],
        scope.daemon_settings,
        hit_map.form_focus == crate::action::FormFocus::Field
            && focus == BackupExportField::ScopeSettings,
        t(
            lang,
            "守护进程设置 (cordd-settings.json，含自动更新间隔)",
            "Daemon Settings (cordd-settings.json, incl. auto-update)",
        ),
        BackupScopeTarget::DaemonSettings,
        hit_map,
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style())
                .wrap(Wrap { trim: false }),
            chunks[7],
        );
    }

    render_cancel_confirm_buttons(
        frame,
        chunks[8],
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &format!("[ {} (Enter) ]", t(lang, "导出", "Export")),
        hit_map.form_focus,
        hit_map,
    );
}

/// 从本地备份恢复表单弹窗（支持先校验预览，再按选定范围与策略执行原子恢复）。
#[allow(clippy::too_many_arguments)]
pub fn render_restore_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    path: &str,
    scope: BackupScope,
    strategy: RestoreStrategy,
    focus: BackupRestoreField,
    inspect: Option<&BackupInspectReport>,
    inspecting: bool,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = super::modals::form_rect(full_area, 22);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "从本地备份恢复", "Restore from Local Backup"),
        theme::colors().warning,
        hit_map,
    );
    if inner.height < 10 || inner.width < 16 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),                                      // 路径标题
            Constraint::Length(1),                                      // 路径输入框 + 校验按钮
            Constraint::Length(1),                                      // 空行
            Constraint::Length(1),                                      // 范围标题
            Constraint::Length(2),                                      // profiles
            Constraint::Length(2),                                      // overrides
            Constraint::Length(if inner.height >= 16 { 2 } else { 1 }), // settings
            Constraint::Length(1),                                      // 策略行
            Constraint::Length(1),                                      // 空行
            Constraint::Min(3),                                         // 校验摘要或错误
            Constraint::Length(1),                                      // 底部按钮
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(
                lang,
                "归档路径（校验 SHA-256 与路径安全）",
                "Archive path (SHA-256 and path checks)",
            ),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[0],
    );

    let inspect_label = if inspecting {
        format!("[ {} ]", t(lang, "校验中...", "Checking..."))
    } else {
        format!("[ {} (v) ]", t(lang, "校验归档", "Inspect"))
    };
    let inspect_w = (theme::display_width(&inspect_label) as u16).min(chunks[1].width / 2);
    let path_w = chunks[1].width.saturating_sub(inspect_w + 1);
    render_input_box(
        frame,
        Rect::new(chunks[1].x, chunks[1].y, path_w, 1),
        path,
        focus == BackupRestoreField::Path,
        MouseTarget::BackupRestorePathInput,
        hit_map,
    );
    if inspect_w > 0 {
        let btn_rect = Rect::new(chunks[1].x + path_w + 1, chunks[1].y, inspect_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                inspect_label,
                if hit_map.form_focus == crate::action::FormFocus::Auxiliary {
                    theme::pill_accent_style()
                } else {
                    theme::pill_subtle_style()
                },
            )),
            btn_rect,
        );
        hit_map.register(btn_rect, MouseTarget::BackupInspectButton);
    }

    frame.render_widget(
        Paragraph::new(Span::styled(
            t(lang, "恢复范围", "Restore Scope"),
            theme::secondary_text_style(),
        ))
        .style(theme::modal_style()),
        chunks[3],
    );
    render_scope_checkbox(
        frame,
        chunks[4],
        scope.profiles,
        hit_map.form_focus == crate::action::FormFocus::Field
            && focus == BackupRestoreField::ScopeProfiles,
        t(
            lang,
            "订阅配置与源 YAML (profiles.json + sources/)",
            "Profiles & Sources (profiles.json + sources/)",
        ),
        BackupScopeTarget::Profiles,
        hit_map,
    );
    render_scope_checkbox(
        frame,
        chunks[5],
        scope.overrides,
        hit_map.form_focus == crate::action::FormFocus::Field
            && focus == BackupRestoreField::ScopeOverrides,
        t(
            lang,
            "全局覆写 (overrides.yaml)",
            "Global Overrides (overrides.yaml)",
        ),
        BackupScopeTarget::Overrides,
        hit_map,
    );
    render_scope_checkbox(
        frame,
        chunks[6],
        scope.daemon_settings,
        hit_map.form_focus == crate::action::FormFocus::Field
            && focus == BackupRestoreField::ScopeSettings,
        t(
            lang,
            "守护进程设置 (cordd-settings.json，含自动更新间隔)",
            "Daemon Settings (cordd-settings.json, incl. auto-update)",
        ),
        BackupScopeTarget::DaemonSettings,
        hit_map,
    );

    // 恢复策略切换行（覆盖 / 合并）
    let strategy_y = chunks[7].y;
    let mut sx = chunks[7].x;
    let max_sx = chunks[7].x + chunks[7].width;
    let strat_lbl = format!(" {} ", t(lang, "恢复策略:", "Strategy:"));
    let strat_lbl_w = (theme::display_width(&strat_lbl) as u16).min(max_sx.saturating_sub(sx));
    let strat_style = if hit_map.form_focus == crate::action::FormFocus::Field
        && focus == BackupRestoreField::Strategy
    {
        theme::active_tint_style()
    } else {
        theme::modal_style()
    };
    frame.render_widget(
        Paragraph::new(Span::styled(strat_lbl, theme::secondary_text_style())).style(strat_style),
        Rect::new(sx, strategy_y, strat_lbl_w, 1),
    );
    sx = sx.saturating_add(strat_lbl_w).saturating_add(1);

    for (opt, text) in [
        (RestoreStrategy::Replace, t(lang, "覆盖", "Replace")),
        (RestoreStrategy::Merge, t(lang, "合并", "Merge")),
    ] {
        let pill = format!("[{} {text} ]", if strategy == opt { "*" } else { " " });
        let w = (theme::display_width(&pill) as u16).min(max_sx.saturating_sub(sx));
        if w == 0 {
            break;
        }
        let st = if strategy == opt
            && focus == BackupRestoreField::Strategy
            && hit_map.form_focus == crate::action::FormFocus::Field
        {
            theme::pill_accent_style()
        } else {
            theme::pill_subtle_style()
        };
        let rect = Rect::new(sx, strategy_y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(pill, st)), rect);
        hit_map.register(rect, MouseTarget::BackupStrategyOption(opt));
        sx = sx.saturating_add(w).saturating_add(1);
    }

    // 校验摘要 / 错误提示
    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {err}"), theme::status_error_style()))
                .style(theme::modal_style())
                .wrap(Wrap { trim: false }),
            chunks[9],
        );
    } else if let Some(info) = inspect {
        let sha_short: String = info.sha256.chars().take(16).collect();
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    format!(" {} ", t(lang, "[校验通过]", "[Verified]")),
                    Style::default()
                        .fg(theme::colors().success)
                        .bg(theme::colors().bg_modal)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "v{}  {}  {}  {}  sha256:{sha_short}...",
                        info.format_version,
                        icons::PIPE,
                        info.created_at_rfc3339,
                        theme::format_bytes_compact(info.archive_size_bytes),
                    ),
                    theme::secondary_text_style(),
                ),
            ]),
            Line::from(Span::styled(
                match lang {
                    UiLanguage::ZhCn => format!(
                        "  内容: {} 份配置 / {} 个源 YAML / 覆写:{} / 守护进程设置:{}",
                        info.profile_count,
                        info.source_file_count,
                        if info.has_overrides { "有" } else { "无" },
                        if info.has_daemon_settings {
                            "有"
                        } else {
                            "无"
                        },
                    ),
                    UiLanguage::EnUs => format!(
                        "  Contents: {} profiles / {} source YAML / overrides:{} / settings:{}",
                        info.profile_count,
                        info.source_file_count,
                        if info.has_overrides { "yes" } else { "no" },
                        if info.has_daemon_settings {
                            "yes"
                        } else {
                            "no"
                        },
                    ),
                },
                theme::primary_text_style(),
            )),
        ];
        for w in &info.warnings {
            lines.push(Line::from(Span::styled(
                format!("  [!] {w}"),
                theme::status_warn_style(),
            )));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .style(theme::modal_style())
                .wrap(Wrap { trim: false }),
            chunks[9],
        );
    } else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                t(
                    lang,
                    "先校验归档，再确认恢复。修改路径后需要重新校验。",
                    "Inspect before restoring. Changing the path requires a new check.",
                ),
                theme::muted_style(),
            ))
            .style(theme::modal_style())
            .wrap(Wrap { trim: false }),
            chunks[9],
        );
    }

    let confirm_label = if inspect.is_none() {
        format!("[ {} (Enter) ]", t(lang, "校验归档", "Inspect"))
    } else {
        format!("[ {} (Enter) ]", t(lang, "恢复", "Restore"))
    };
    render_cancel_confirm_buttons(
        frame,
        chunks[10],
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &confirm_label,
        hit_map.form_focus,
        hit_map,
    );
}

fn render_scope_checkbox(
    frame: &mut Frame<'_>,
    rect: Rect,
    checked: bool,
    focused: bool,
    label: &str,
    target: BackupScopeTarget,
    hit_map: &mut HitMap,
) {
    let rect = super::row(rect, 0);
    let mark = if checked { "[x]" } else { "[ ]" };
    let bg = if focused {
        theme::colors().bg_active_tint
    } else {
        theme::colors().bg_modal
    };
    let line = Line::from(vec![
        Span::styled(
            format!("{}{mark} ", if focused { ">" } else { " " }),
            Style::default()
                .fg(if checked {
                    theme::colors().accent
                } else {
                    theme::colors().text_muted
                })
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            label,
            Style::default()
                .fg(if focused {
                    theme::colors().text_primary
                } else {
                    theme::colors().text_secondary
                })
                .bg(bg),
        ),
    ]);
    frame.render_widget(Paragraph::new(line).style(Style::default().bg(bg)), rect);
    hit_map.register(rect, MouseTarget::BackupScopeToggle(target));
}

fn render_button_row(
    frame: &mut Frame<'_>,
    area: Rect,
    buttons: &[(String, Style, MouseTarget)],
    hit_map: &mut HitMap,
) {
    let mut x = area.x;
    let max_x = area.x + area.width;
    for (lbl, st, target) in buttons {
        let w = (theme::display_width(lbl) as u16).min(max_x.saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(lbl.as_str(), *st)), rect);
        hit_map.register(rect, target.clone());
        x = x.saturating_add(w).saturating_add(2);
    }
}
