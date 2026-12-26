//! 来源顺序、关联草稿与最近检查共用一份可滚动视口，提交前单独核对影响范围。
use cordtui_domain::{NodeMatch, UiLanguage};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    widgets::{Block, Paragraph},
};

use super::{
    modals::{centered_rect, render_modal_shell},
    row, section,
};
use crate::{
    HitMap, MouseTarget,
    i18n::t,
    node_sync::{Dialog, NodeAction as A, Stage},
    theme,
};

fn label(frame: &mut Frame<'_>, rect: Rect, text: &str, style: Style) {
    if !rect.is_empty() {
        frame.render_widget(
            Paragraph::new(theme::truncate_display(text, rect.width.into())).style(style),
            rect,
        );
    }
}

fn buttons(
    frame: &mut Frame<'_>,
    rect: Rect,
    hits: &mut HitMap,
    actions: &[(&str, A)],
    focus: Option<A>,
) {
    let mut x = 0;
    for &(text, key) in actions {
        let available = rect.width.saturating_sub(x);
        let width = theme::display_width(text) as u16;
        if width > available {
            break;
        }
        let button = section(rect, x, width);
        let style = if focus == Some(key) {
            theme::pill_accent_style()
        } else if key == A::Unlink {
            theme::status_error_style()
        } else {
            theme::pill_active_tint_style()
        };
        label(frame, button, text, style);
        hits.register(button, MouseTarget::NodeSync(key));
        x += width + 1;
    }
}

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    dialog: &Dialog,
    lang: UiLanguage,
    hits: &mut HitMap,
) {
    let list = dialog.stage == Stage::List;
    let confirm = dialog.confirming;
    let view = dialog.view();
    let narrow = area.width < 89;
    let width = area
        .width
        .saturating_sub(if narrow { 2 } else { 8 })
        .min(if list && !confirm { 114 } else { 82 });
    let count = if confirm {
        if dialog.discard {
            0
        } else {
            view.unlinked.len()
        }
    } else {
        dialog.cursor.rows.len()
    };
    let fixed = if confirm && dialog.discard {
        7
    } else if confirm {
        9
    } else if list {
        11 + u16::from(narrow)
    } else {
        8
    };
    let mut popup = centered_rect(area, 100, fixed + count.clamp(1, 19) as u16);
    popup.x += (popup.width - width) / 2;
    popup.width = width;
    let title = if confirm {
        if dialog.discard {
            t(lang, "放弃草稿并刷新？", "Discard changes and reload?")
        } else {
            t(lang, "确认节点同步", "Review node sync")
        }
    } else {
        match dialog.stage {
            Stage::Targets => t(lang, "节点同步 · 本地配置", "Node sync · Local profile"),
            Stage::Sources => t(lang, "节点同步 · 选择来源", "Node sync · Sources"),
            Stage::List if dialog.draft.is_some() => {
                t(lang, "节点同步 · 预览", "Node sync · Preview")
            }
            Stage::List => t(lang, "节点同步", "Node sync"),
            Stage::AliasSource => t(lang, "编辑关联 · 选择来源", "Edit link · Source"),
            Stage::Upstream => t(lang, "编辑关联 · 上游节点", "Edit link · Upstream node"),
        }
    };
    let name = if dialog.stage == Stage::Upstream {
        dialog.source_name(&dialog.picking)
    } else {
        &dialog.target.name
    };
    let title = if name.is_empty() {
        title.into()
    } else {
        format!("{title}  /  {name}")
    };
    let title = theme::truncate_display(&title, usize::from(width.saturating_sub(13)));
    let accent = if confirm && (dialog.discard || !view.unlinked.is_empty()) {
        theme::colors().warning
    } else {
        theme::colors().accent
    };
    let inner = render_modal_shell(frame, popup, &title, accent, hits);
    if inner.height < 6 || inner.width < 31 {
        return;
    }
    let back = Rect::new(inner.right() - 7, popup.y, 7, 1);
    label(frame, back, "[ Esc ]", theme::muted_style());
    hits.register(back, MouseTarget::NodeSync(A::Back));
    hits.register(inner, MouseTarget::ModalScrollable);
    if confirm {
        confirmation(frame, inner, dialog, lang, hits);
        return;
    }
    let mut top = 0;
    if list {
        summary(frame, row(inner, 0), dialog, lang, hits);
        let last = view
            .sync
            .checked_at
            .as_deref()
            .and_then(|s| s.get(..19))
            .map(|s| format!("{} UTC", s.replace('T', " ")))
            .unwrap_or_else(|| t(lang, "尚未检查", "Not checked").into());
        let check = match lang {
            UiLanguage::ZhCn => format!("最近检查  {last}  ·  {} 个来源", view.sync.sources.len()),
            UiLanguage::EnUs => {
                format!("Last check  {last}  ·  {} sources", view.sync.sources.len())
            }
        };
        label(frame, row(inner, 1), &check, theme::muted_style());
        top = 2;
    } else {
        let instruction = match dialog.stage {
            Stage::Targets => t(
                lang,
                "选择需要维护节点的本地配置",
                "Choose a local profile to maintain",
            )
            .to_string(),
            Stage::Sources => match lang {
                UiLanguage::ZhCn => format!(
                    "已选 {}  ·  同名优先使用后选来源，已有绑定不变",
                    dialog.order.len()
                ),
                UiLanguage::EnUs => format!(
                    "{} selected  ·  Last wins for new name matches",
                    dialog.order.len()
                ),
            },
            _ => format!(
                "{}  {}",
                t(lang, "本地节点", "Local node"),
                dialog.local().unwrap_or_default()
            ),
        };
        label(
            frame,
            row(inner, 0),
            &instruction,
            theme::secondary_text_style(),
        );
        top += 1;
    }
    let search = row(inner, top);
    let position = format!(" {} / {} ", (dialog.cursor.selected + 1).min(count), count);
    let pos_w = theme::display_width(&position) as u16;
    let field = section(search, 0, inner.width.saturating_sub(pos_w + 1));
    let text = if dialog.cursor.searching {
        format!(" / {}_", dialog.cursor.filter)
    } else if !dialog.cursor.filter.is_empty() {
        format!(" / {}", dialog.cursor.filter)
    } else {
        t(lang, " / 搜索", " / Search").into()
    };
    label(
        frame,
        field,
        &text,
        if dialog.cursor.searching {
            theme::active_tint_style()
        } else {
            theme::card_style()
        },
    );
    hits.register(field, MouseTarget::NodeSync(A::Search));
    label(
        frame,
        section(search, field.width + 1, pos_w),
        &position,
        theme::muted_style(),
    );
    top += 1;
    if list {
        if inner.height < 10 {
            return;
        }
        headers(frame, row(inner, top), narrow, lang);
        top += 1;
    }
    let info = inner.height - if list { 3 } else { 2 };
    let bottom = info - u16::from(list && narrow);
    let rows = Rect::new(
        inner.x,
        inner.y + top,
        inner.width,
        bottom.saturating_sub(top),
    );
    if count == 0 {
        let text = if dialog.busy.is_some() {
            t(lang, "正在读取…", "Loading…")
        } else if !dialog.cursor.filter.is_empty() {
            t(
                lang,
                "无匹配项，Esc 清除搜索",
                "No matches. Esc clears the search.",
            )
        } else {
            match dialog.stage {
                Stage::Sources | Stage::AliasSource => t(
                    lang,
                    "暂无来源，请先导入远程订阅",
                    "Import a remote subscription first.",
                ),
                Stage::List if dialog.current.id.is_empty() => {
                    t(lang, "按 r 重试", "Press r to retry")
                }
                _ => t(lang, "没有可用的静态节点", "No static nodes available."),
            }
        };
        label(frame, row(rows, 0), text, theme::muted_style());
    }
    let visible = usize::from(rows.height);
    let start = dialog
        .cursor
        .selected
        .saturating_sub(visible / 2)
        .min(count.saturating_sub(visible));
    for (line, &i) in dialog
        .cursor
        .rows
        .iter()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let index = start + line;
        let selected = index == dialog.cursor.selected;
        let rect = row(rows, line as u16);
        let bg = if selected {
            theme::colors().bg_active_tint
        } else {
            theme::colors().bg_modal
        };
        let style = Style::default().bg(bg).fg(theme::colors().text_primary);
        frame.render_widget(Block::default().style(style), rect);
        if selected {
            label(frame, section(rect, 0, 2), "›", theme::title_style().bg(bg));
        }
        let name = dialog.name(i);
        if list {
            hits.register(rect, MouseTarget::NodeSync(A::Select(index)));
            let parts = columns(rect, narrow);
            label(
                frame,
                parts[0],
                name,
                if selected {
                    style.add_modifier(Modifier::BOLD)
                } else {
                    style
                },
            );
            hits.register(parts[0], MouseTarget::NodeSync(A::Click(index)));
            if let Some(binding) = view.sync.bindings.get(name) {
                let source = dialog.source_name(&binding.source_id);
                if narrow && selected {
                    let detail = row(inner, bottom);
                    let w = detail.width / 3;
                    label(
                        frame,
                        section(detail, 0, w),
                        source,
                        theme::status_info_style(),
                    );
                    label(
                        frame,
                        section(detail, w + 1, detail.width - w - 1),
                        &format!("→ {}", binding.upstream),
                        theme::secondary_text_style(),
                    );
                    hits.register(detail, MouseTarget::NodeSync(A::Click(index)));
                } else if !narrow {
                    label(frame, parts[1], source, style.fg(theme::colors().info));
                    label(
                        frame,
                        parts[2],
                        &binding.upstream,
                        style.fg(theme::colors().text_secondary),
                    );
                }
                let (status, color) = match binding.status {
                    NodeMatch::Matched => (t(lang, "已匹配", "Matched"), theme::colors().success),
                    NodeMatch::Missing => (t(lang, "缺失", "Missing"), theme::colors().warning),
                    NodeMatch::Pending if view.suggested.iter().any(|n| n == name) => {
                        (t(lang, "建议", "Suggested"), theme::colors().info)
                    }
                    NodeMatch::Pending => {
                        (t(lang, "待检查", "Pending"), theme::colors().text_secondary)
                    }
                };
                label(frame, parts[3], status, style.fg(color));
                let toggle = if binding.enabled {
                    t(lang, "[开]", "[On]")
                } else {
                    t(lang, "[停]", "[Off]")
                };
                label(
                    frame,
                    parts[4],
                    toggle,
                    style.fg(if binding.enabled {
                        theme::colors().accent
                    } else {
                        theme::colors().warning
                    }),
                );
                hits.register(parts[4], MouseTarget::NodeSync(A::ToggleAt(index)));
            } else {
                label(
                    frame,
                    parts[3],
                    t(lang, "未关联", "Unlinked"),
                    style.fg(theme::colors().text_muted),
                );
                if narrow && selected {
                    label(
                        frame,
                        row(inner, bottom),
                        t(
                            lang,
                            "Enter 选择上游，保留本地名称",
                            "Enter links an upstream. Local name is kept.",
                        ),
                        theme::muted_style(),
                    );
                }
            }
        } else {
            let source = dialog.stage == Stage::Sources;
            let left = if source { 9 } else { 2 };
            if source {
                let rank = dialog
                    .order
                    .iter()
                    .position(|id| *id == dialog.sources[i].id);
                let mark = rank.map_or_else(|| "[ ]".to_string(), |n| format!("[{}]", n + 1));
                label(
                    frame,
                    section(rect, 2, 6),
                    &mark,
                    style.fg(if rank.is_some() {
                        theme::colors().success
                    } else {
                        theme::colors().text_muted
                    }),
                );
            }
            label(frame, section(rect, left, inner.width - left), name, style);
            hits.register(rect, MouseTarget::NodeSync(A::Click(index)));
            if source {
                // 选中行首后即可用 K/J 按钮排序，不必先取消勾选。
                hits.register(section(rect, 0, 2), MouseTarget::NodeSync(A::Select(index)));
                if dialog.order.contains(&dialog.sources[i].id) {
                    hits.register(
                        section(rect, left, inner.width - left),
                        MouseTarget::NodeSync(A::Select(index)),
                    );
                }
            }
        }
    }
    let notice = row(inner, info);
    if dialog.busy.is_some() {
        label(
            frame,
            notice,
            t(lang, "处理中…", "Working…"),
            theme::status_info_style(),
        );
    } else if let Some((error, text)) = &dialog.message {
        label(
            frame,
            notice,
            text,
            if *error {
                theme::status_error_style()
            } else {
                theme::status_ok_style()
            },
        );
    } else {
        let hint = if dialog.cursor.searching {
            t(
                lang,
                "Enter 保留筛选  ·  Esc 清除",
                "Enter keeps filter  ·  Esc clears",
            )
        } else if dialog.draft.is_some() && list {
            t(
                lang,
                "草稿未保存  ·  Esc 取消预览",
                "Unsaved preview  ·  Esc cancels",
            )
        } else if list {
            t(
                lang,
                "从缓存同步  ·  单个同步可越过暂停",
                "Cached nodes  ·  Sync one overrides pauses",
            )
        } else if dialog.stage == Stage::Sources {
            t(
                lang,
                "点方框勾选，点名称选中后排序",
                "Click box to toggle, name to reorder",
            )
        } else {
            t(lang, "↑↓ 移动  ·  Enter 选择", "↑↓ Move  ·  Enter Select")
        };
        label(frame, notice, hint, theme::muted_style());
    }
    controls(frame, inner, dialog, lang, hits);
}

fn columns(rect: Rect, narrow: bool) -> [Rect; 5] {
    let remaining = rect.width.saturating_sub(21);
    let left = if narrow {
        remaining
    } else {
        remaining * 37 / 100
    };
    let middle = if narrow { 0 } else { remaining * 25 / 100 };
    [
        section(rect, 2, left),
        section(rect, 3 + left, middle),
        section(rect, 4 + left + middle, remaining - left - middle),
        section(rect, rect.width - 16, 10),
        section(rect, rect.width - 5, 5),
    ]
}

fn headers(frame: &mut Frame<'_>, rect: Rect, narrow: bool, lang: UiLanguage) {
    let titles = [
        t(lang, "本地节点", "Local node"),
        t(lang, "来源", "Source"),
        t(lang, "上游节点", "Upstream"),
        t(lang, "状态", "Status"),
        t(lang, "开关", "Sync"),
    ];
    for (part, title) in columns(rect, narrow).into_iter().zip(titles) {
        label(frame, part, title, theme::muted_style());
    }
}

fn summary(
    frame: &mut Frame<'_>,
    rect: Rect,
    dialog: &Dialog,
    lang: UiLanguage,
    hits: &mut HitMap,
) {
    let sync = &dialog.view().sync;
    let toggle = if dialog.confirming || sync.sources.is_empty() {
        if sync.enabled {
            t(lang, " 已开启 ", " On ")
        } else {
            t(lang, " 已暂停 ", " Paused ")
        }
    } else if sync.enabled {
        t(lang, " p 已开启 ", " p On ")
    } else {
        t(lang, " p 已暂停 ", " p Paused ")
    };
    let button = section(rect, 0, theme::display_width(toggle) as u16);
    label(
        frame,
        button,
        toggle,
        if sync.enabled {
            theme::pill_active_tint_style()
        } else {
            theme::status_warn_style()
        },
    );
    if !dialog.confirming && !sync.sources.is_empty() {
        hits.register(button, MouseTarget::NodeSync(A::Pause));
    }
    let total = sync.bindings.len();
    let paused = sync
        .bindings
        .values()
        .filter(|b| !b.enabled || !sync.enabled)
        .count();
    let missing = sync
        .bindings
        .values()
        .filter(|b| b.status == NodeMatch::Missing)
        .count();
    let counts = match lang {
        UiLanguage::ZhCn => format!("关联 {total}   暂停 {paused}   缺失 {missing}"),
        UiLanguage::EnUs => format!("{total} linked  {paused} paused  {missing} missing"),
    };
    label(
        frame,
        section(rect, button.width + 2, rect.width),
        &counts,
        theme::heading_style(),
    );
}

fn controls(
    frame: &mut Frame<'_>,
    inner: Rect,
    dialog: &Dialog,
    lang: UiLanguage,
    hits: &mut HitMap,
) {
    let last = row(inner, inner.height - 1);
    let reload = (t(lang, " r 刷新 ", " r Reload "), A::Reload);
    let open = (t(lang, " Enter 选择 ", " Enter Select "), A::Open);
    match dialog.stage {
        Stage::Sources => buttons(
            frame,
            last,
            hits,
            &[
                (t(lang, " 空格 勾选 ", " Space Pick "), A::Toggle),
                (t(lang, " K 上移 ", " K Up "), A::Promote),
                (t(lang, " J 下移 ", " J Down "), A::Demote),
                (t(lang, " Enter 预览 ", " Enter Preview "), A::Open),
                (" r ", A::Reload),
            ],
            Some(A::Open),
        ),
        Stage::List => {
            buttons(
                frame,
                row(inner, inner.height - 2),
                hits,
                &[
                    (t(lang, " Enter 编辑 ", " Enter Edit "), A::Open),
                    (t(lang, " 空格 开关 ", " Space Toggle "), A::Toggle),
                    (t(lang, " d 解除 ", " d Unlink "), A::Unlink),
                    reload,
                ],
                None,
            );
            if dialog.draft.is_some() {
                buttons(
                    frame,
                    last,
                    hits,
                    &[
                        (t(lang, " s 核对并保存 ", " s Review & save "), A::Apply),
                        (t(lang, " Esc 取消预览 ", " Esc Cancel preview "), A::Back),
                    ],
                    Some(A::Apply),
                );
            } else {
                buttons(
                    frame,
                    last,
                    hits,
                    &[
                        (t(lang, " a 管理来源 ", " a Sources "), A::Sources),
                        (t(lang, " u 同步单个 ", " u Sync one "), A::One),
                        (t(lang, " U 同步全部 ", " U Sync all "), A::All),
                    ],
                    None,
                );
            }
        }
        _ => buttons(
            frame,
            last,
            hits,
            &[open, (t(lang, " Esc 返回 ", " Esc Back "), A::Back)],
            Some(A::Open),
        ),
    }
}

fn confirmation(
    frame: &mut Frame<'_>,
    inner: Rect,
    dialog: &Dialog,
    lang: UiLanguage,
    hits: &mut HitMap,
) {
    let view = dialog.view();
    if dialog.discard {
        label(
            frame,
            row(inner, 0),
            t(
                lang,
                "未保存的关联将丢失，磁盘内容不变。",
                "Unsaved links will be lost. Files stay unchanged.",
            ),
            theme::status_warn_style(),
        );
    } else {
        summary(frame, row(inner, 0), dialog, lang, hits);
        let desc = if view.sync.enabled {
            t(
                lang,
                "同名节点可能更换线路。仅更新托管副本。",
                "A reused name may switch routes. Managed copy only.",
            )
        } else {
            t(
                lang,
                "自动同步保持暂停。保留原有本地节点。",
                "Automatic sync paused. Local nodes are kept.",
            )
        };
        label(frame, row(inner, 2), desc, theme::status_warn_style());
        if !view.unlinked.is_empty() {
            let rows = usize::from(inner.height.saturating_sub(6));
            let start = dialog
                .confirm_scroll
                .min(view.unlinked.len().saturating_sub(rows));
            let title = match lang {
                UiLanguage::ZhCn => format!(
                    "将解除关联 · {}–{} / {}  ↑↓ 查看",
                    start + 1,
                    start + rows.min(view.unlinked.len()),
                    view.unlinked.len()
                ),
                UiLanguage::EnUs => format!(
                    "Unlink · {}–{} / {}  ↑↓ Scroll",
                    start + 1,
                    start + rows.min(view.unlinked.len()),
                    view.unlinked.len()
                ),
            };
            label(frame, row(inner, 3), &title, theme::status_error_style());
            for (line, name) in view.unlinked.iter().skip(start).take(rows).enumerate() {
                label(
                    frame,
                    row(inner, 4 + line as u16),
                    name,
                    theme::secondary_text_style(),
                );
            }
        } else if view.sync.enabled {
            label(
                frame,
                row(inner, 3),
                t(
                    lang,
                    "确认后立即使用最新缓存检查新关联。",
                    "New links use the latest saved sources.",
                ),
                theme::secondary_text_style(),
            );
        }
    }
    let confirm = if dialog.discard {
        t(lang, " y 放弃并刷新 ", " y Discard & reload ")
    } else if view.sync.enabled && !dialog.current.sync.enabled {
        t(lang, " y 保存并启用 ", " y Save & enable ")
    } else {
        t(lang, " y 确认保存 ", " y Save changes ")
    };
    buttons(
        frame,
        row(inner, inner.height - 1),
        hits,
        &[
            (t(lang, " Esc 取消 ", " Esc Cancel "), A::Back),
            (confirm, A::Confirm),
        ],
        Some(if dialog.affirmative {
            A::Confirm
        } else {
            A::Back
        }),
    );
}
