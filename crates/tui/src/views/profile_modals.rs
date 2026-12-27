//! 配置单条编辑、只读合并 YAML 预览、导出单条 YAML 三组弹窗渲染模块。

use cordtui_domain::{ProfilePreview, UiLanguage};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::action::EditProfileField;
use crate::hit_map::{HitMap, MouseTarget};
use crate::i18n::t;
use crate::theme;
use crate::views::modals::{
    centered_rect, input_with_hint, render_cancel_confirm_buttons, render_modal_shell,
};

/// 渲染单条配置编辑弹窗（改名、改 URL、按订阅自动更新与分钟级间隔、可选脱敏 Age 私钥）。
#[allow(clippy::too_many_arguments)]
pub fn render_edit_profile_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    name: &str,
    source_url: &str,
    is_remote: bool,
    global: Option<Result<u64, ()>>,
    page: usize,
    auto_update: Option<bool>,
    interval_minutes: &str,
    age_key_input: &str,
    has_existing_age_key: bool,
    clear_age_key: bool,
    focus: EditProfileField,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let popup = super::modals::form_rect(full_area, 21);
    let inner = render_modal_shell(
        frame,
        popup,
        t(lang, "编辑配置", "Edit profile"),
        theme::colors().accent,
        hit_map,
    );
    use crate::action::FormFocus;
    if inner.height < 5 || inner.width < 16 {
        return;
    }
    let fields = EditProfileField::ALL;
    let index = fields.iter().position(|f| *f == focus).unwrap_or_default();
    let stride = if inner.height >= 18 { 3 } else { 2 };
    let count = if stride == 3 {
        5
    } else {
        ((inner.height - 2) / 2).min(5)
    } as usize;
    let start = (index + 1).saturating_sub(count);
    let mut chunks = [Rect::default(); 12];
    for i in start..start + count {
        chunks[i * 2] = super::row(inner, (i - start) as u16 * stride);
        chunks[i * 2 + 1] = super::row(inner, (i - start) as u16 * stride + 1);
    }
    chunks[10] = super::row(inner, inner.height - if stride == 3 { 3 } else { 2 });
    chunks[11] = super::row(inner, inner.height - 1);
    let remote = is_remote || !source_url.trim().is_empty();
    let labels = [
        t(lang, "配置名称", "Profile name"),
        t(lang, "订阅地址", "Subscription URL"),
        t(lang, "自动更新", "Auto-update"),
        t(lang, "更新间隔（分钟）", "Interval (minutes)"),
        t(lang, "Age 私钥", "Age private key"),
    ];
    for i in start..start + count {
        frame.render_widget(
            Paragraph::new(labels[i]).style(theme::secondary_text_style()),
            chunks[i * 2],
        );
    }
    for (i, value) in [(0, name), (1, source_url), (3, interval_minutes)] {
        input_with_hint(
            frame,
            chunks[i * 2 + 1],
            value,
            focus == fields[i],
            MouseTarget::EditProfileInput(fields[i]),
            hit_map,
            match i {
                0 => t(lang, "必填", "Required"),
                3 if remote => t(lang, "跟随全局", "Use global interval"),
                3 => t(lang, "仅远程订阅生效", "Remote subscriptions only"),
                _ if is_remote => t(lang, "保留原地址", "Keep current URL"),
                _ => t(lang, "选填", "Optional"),
            },
        );
    }
    let auto_text = match (auto_update, lang) {
        (None, UiLanguage::ZhCn) => "跟随全局",
        (Some(true), UiLanguage::ZhCn) => "显式启用",
        (Some(false), UiLanguage::ZhCn) => "显式禁用",
        (None, UiLanguage::EnUs) => "Follow Global",
        (Some(true), UiLanguage::EnUs) => "Enabled",
        (Some(false), UiLanguage::EnUs) => "Disabled",
    };
    let auto_style = if hit_map.form_focus == crate::action::FormFocus::Field
        && focus == EditProfileField::AutoUpdate
    {
        theme::active_tint_style()
    } else {
        theme::card_style()
    };
    let auto_rect = chunks[5];
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(" [ {auto_text} ]"),
            auto_style.add_modifier(Modifier::BOLD),
        ))
        .style(auto_style),
        auto_rect,
    );
    hit_map.register(
        auto_rect,
        MouseTarget::EditProfileInput(EditProfileField::AutoUpdate),
    );

    let masked_age = if age_key_input.is_empty() {
        String::new()
    } else {
        "*".repeat(age_key_input.chars().count().min(48))
    };
    let clear_lbl = format!("[ {} ]", t(lang, "清除私钥", "Clear Key"));
    let clear_w = if has_existing_age_key || clear_age_key {
        (theme::display_width(&clear_lbl) as u16).min(chunks[9].width / 2)
    } else {
        0
    };
    let key_w = chunks[9]
        .width
        .saturating_sub(if clear_w > 0 { clear_w + 1 } else { 0 });
    input_with_hint(
        frame,
        Rect::new(chunks[9].x, chunks[9].y, key_w, 1),
        &masked_age,
        focus == EditProfileField::AgeKey,
        MouseTarget::EditProfileInput(EditProfileField::AgeKey),
        hit_map,
        if has_existing_age_key {
            t(lang, "留空保留", "Leave blank to keep")
        } else {
            t(lang, "选填", "Optional")
        },
    );
    if clear_w > 0 {
        let clear_rect = Rect::new(chunks[9].x + key_w + 1, chunks[9].y, clear_w, 1);
        let st = if hit_map.form_focus == FormFocus::Auxiliary {
            theme::pill_accent_style()
        } else if clear_age_key {
            theme::pill_badge_style(theme::colors().text_on_accent, theme::colors().warning)
        } else {
            theme::pill_subtle_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(clear_lbl, st)), clear_rect);
        hit_map.register(clear_rect, MouseTarget::EditProfileClearAgeKey);
    }

    let help = match hit_map.form_focus {
        FormFocus::Cancel => t(lang, "取消并放弃本次修改", "Discard this draft").into(),
        FormFocus::Submit => t(lang, "保存当前配置", "Save these changes").into(),
        FormFocus::Auxiliary => t(
            lang,
            "按空格切换清除状态，保存前需要确认",
            "Space toggles removal. Confirm before saving.",
        )
        .into(),
        FormFocus::Field if focus == EditProfileField::AgeKey => {
            match (clear_age_key, has_existing_age_key) {
                (true, _) => t(lang, "保存时将删除已有私钥", "Saving will remove the key"),
                (_, true) => t(
                    lang,
                    "留空保留已有私钥",
                    "Leave blank to keep the stored key",
                ),
                _ => t(
                    lang,
                    "仅本地保存，内核暂不支持解密",
                    "Stored locally. Core decryption unavailable.",
                ),
            }
            .into()
        }
        _ if !remote => t(
            lang,
            "本地文件不会自动下载。已关联的节点随来源订阅更新。",
            "Local file. Linked nodes follow their sources.",
        )
        .into(),
        _ if !is_remote && focus == EditProfileField::SourceUrl => t(
            lang,
            "保存后将转为远程订阅",
            "Saving converts this file to a subscription",
        )
        .into(),
        _ if focus == EditProfileField::SourceUrl => t(
            lang,
            "使用 HTTP 或 HTTPS，留空保留原地址",
            "HTTP or HTTPS. Blank keeps the previous URL.",
        )
        .into(),
        _ => interval_hint(auto_update, interval_minutes, global, lang),
    };
    let mut feedback = help;
    if let Some(err) = error {
        feedback = err.replace(['\n', '\r'], " ");
        if theme::display_width(&feedback) > inner.width as usize {
            let size = ((usize::from(inner.width) - 16) / 2).max(1);
            let chars = feedback.chars().count();
            let pages = chars.div_ceil(size);
            let page = page.min(pages - 1);
            feedback = format!(
                "PgUp/Dn {}/{} {}",
                page + 1,
                pages,
                feedback
                    .chars()
                    .skip(page * size)
                    .take(size)
                    .collect::<String>()
            );
        }
    }
    frame.render_widget(
        Paragraph::new(feedback).style(if error.is_some() {
            theme::status_error_style()
        } else {
            theme::secondary_text_style()
        }),
        chunks[10],
    );
    frame.render_widget(
        Paragraph::new(t(lang, "Tab 切换焦点", "Tab focus")).style(theme::secondary_text_style()),
        chunks[11],
    );
    render_cancel_confirm_buttons(
        frame,
        chunks[11],
        &format!("[ {} (Esc) ]", t(lang, "取消", "Cancel")),
        &format!("[ {} (Enter) ]", t(lang, "保存", "Save")),
        hit_map.form_focus,
        hit_map,
    );
}

/// 渲染合并后（已剥离外部控制器）的只读 YAML 预览弹窗。
pub fn render_profile_preview_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    preview: &ProfilePreview,
    scroll: usize,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) -> usize {
    let rows = if preview.truncated {
        preview.merged_yaml.lines().count()
    } else {
        preview.line_count
    };
    let height = (rows.min(usize::from(full_area.height)) as u16)
        .saturating_add(5)
        .max(8);
    let popup = centered_rect(
        full_area,
        if full_area.width < 95 { 92 } else { 86 },
        height,
    );
    let title = match lang {
        UiLanguage::ZhCn => format!(
            "YAML 预览: {} ({} 行 / {})",
            preview.name,
            preview.line_count,
            theme::format_bytes_compact(preview.byte_len as u64)
        ),
        UiLanguage::EnUs => format!(
            "YAML Preview: {} ({} lines / {})",
            preview.name,
            preview.line_count,
            theme::format_bytes_compact(preview.byte_len as u64)
        ),
    };
    let inner = render_modal_shell(frame, popup, &title, theme::colors().info, hit_map);
    if inner.height < 4 || inner.width < 12 {
        return 0;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(2),
            Constraint::Length(1),
        ])
        .split(inner);
    hit_map.register(chunks[1], MouseTarget::ModalScrollable);

    let sub = if preview.truncated {
        t(
            lang,
            "已截断至 256 KiB · 已合并覆写并移除外部控制器",
            "Truncated to 256 KiB · Merged, controllers removed",
        )
    } else {
        t(
            lang,
            "已合并覆写，移除外部控制器 · j/k 或滚轮滚动",
            "Merged, controllers removed · j/k or mouse wheel",
        )
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            theme::truncate_display(sub, usize::from(chunks[0].width)),
            if preview.truncated {
                theme::status_warn_style()
            } else {
                theme::muted_style()
            },
        ))
        .style(theme::modal_style()),
        chunks[0],
    );

    let height = usize::from(chunks[1].height);
    let offset = scroll.min(rows.saturating_sub(height));
    let lines: Vec<_> = preview
        .merged_yaml
        .lines()
        .enumerate()
        .skip(offset)
        .take(height)
        .map(|(i, text)| {
            Line::from(vec![
                Span::styled(format!("{:>4} ", i + 1), theme::muted_style()),
                Span::styled(text, theme::primary_text_style()),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).style(theme::modal_style()), chunks[1]);
    let close_label = format!("[ {} (Esc/Enter) ]", t(lang, "关闭", "Close"));
    let btn_w = (theme::display_width(&close_label) as u16).min(chunks[2].width);
    let btn_rect = Rect::new(
        chunks[2].x + chunks[2].width.saturating_sub(btn_w),
        chunks[2].y,
        btn_w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(close_label, theme::pill_accent_style())),
        btn_rect,
    );
    hit_map.register(btn_rect, MouseTarget::ModalCancel);
    offset
}

/// 渲染导出单条 YAML 配置文件弹窗。
pub fn render_export_profile_modal(
    frame: &mut Frame<'_>,
    full_area: Rect,
    name: &str,
    path: &str,
    error: Option<&str>,
    lang: UiLanguage,
    hit_map: &mut HitMap,
) {
    let title = match lang {
        UiLanguage::ZhCn => format!("导出配置 YAML: {name}"),
        UiLanguage::EnUs => format!("Export Profile YAML: {name}"),
    };
    super::modals::render_simple_input_modal(
        frame,
        full_area,
        &title,
        t(
            lang,
            "合并覆写并移除外部控制器，文件权限 0600。请使用新路径。",
            "New file (0600). Includes overrides, excludes external controllers.",
        ),
        path,
        error,
        t(lang, "导出", "Export"),
        lang,
        hit_map,
    );
}

fn interval_hint(
    enabled: Option<bool>,
    minutes: &str,
    global: Option<Result<u64, ()>>,
    lang: UiLanguage,
) -> String {
    if enabled == Some(false) {
        return t(
            lang,
            "此订阅已关闭自动更新",
            "Auto-update disabled for this profile",
        )
        .into();
    }
    if !minutes.trim().is_empty() {
        return match minutes.trim().parse::<u32>() {
            Ok(m @ 1..=43200) => format!(
                "{} {m} {}",
                t(lang, "单独设置", "Custom interval"),
                t(lang, "分钟", "min")
            ),
            _ => t(lang, "请输入 1 到 43200 分钟", "Enter 1 to 43200 minutes").into(),
        };
    }
    match global {
        None => t(lang, "正在读取全局设置…", "Loading global settings…").into(),
        Some(Err(())) => t(
            lang,
            "读取全局设置失败，重新打开可重试",
            "Global settings unavailable. Reopen to retry.",
        )
        .into(),
        Some(Ok(0)) => t(lang, "全局自动更新已关闭", "Global auto-update disabled").into(),
        Some(Ok(s)) => {
            let (value, unit) = if s % 60 == 0 {
                (s / 60, t(lang, "分钟", "min"))
            } else {
                (s, t(lang, "秒", "s"))
            };
            format!("{} {value} {unit}", t(lang, "跟随全局", "Global interval"))
        }
    }
}
#[test]
fn effective_interval_matches_scheduler() {
    let hint = |enabled, m, g| interval_hint(enabled, m, g, UiLanguage::EnUs);
    assert!(hint(None, "", None).contains("Loading"));
    assert!(hint(None, "", Some(Err(()))).contains("unavailable"));
    assert!(hint(None, "", Some(Ok(0))).contains("disabled"));
    assert!(hint(Some(false), "10", Some(Ok(3600))).contains("disabled"));
    assert!(hint(None, "10", Some(Ok(0))).contains("10 min"));
    assert!(hint(None, "", Some(Ok(90))).contains("90 s"));
    assert!(hint(None, "", Some(Ok(5400))).contains("90 min"));
}
