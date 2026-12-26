//! YAML 编辑器以 UTF-8 字节偏移保存光标，按终端显示列移动，避免拆分字素簇。
use cordtui_domain::UiLanguage;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::i18n::t;

const MAX_BYTES: usize = 64 * 1024;
const EXTENSION_HINT: &str = "# prepend-rules, append-rules, include, exclude, scripts, bindings\n# proxies, proxy-groups, links   |   Ctrl+U: clear\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentKind {
    Extension,
    Links,
    Preview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Document {
    Extension { id: String, content: String },
    Links(String),
    Preview(cordtui_domain::ProfilePreview),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Overrides,
    Providers,
    Extension(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Left,
    Right,
    Home,
    End,
    First,
    Last,
    Vertical(isize),
    Page(isize),
    Point { line: usize, column: usize },
    Delete,
    Backspace,
    Clear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    pub(crate) source: Source,
    original: String,
    text: String,
    caret: usize,
    preferred_column: Option<usize>,
    pub(crate) top: usize,
    pub(crate) height: usize,
    pub(crate) error: Option<String>,
}

/// 双宽字符的第二格仍指向该字的起点。返回字节下标和实际列号。
pub(crate) fn byte_at(line: &str, column: usize) -> (usize, usize) {
    let mut x = 0;
    for (byte, cluster) in line.grapheme_indices(true) {
        let next = x + cluster.width();
        if column < next {
            return (byte, x);
        }
        x = next;
    }
    (line.len(), x)
}

impl Editor {
    pub(crate) fn new(source: Source, original: String) -> Box<Self> {
        let text = if original.is_empty() && matches!(source, Source::Extension(_)) {
            EXTENSION_HINT.to_owned()
        } else {
            original.clone()
        };
        Box::new(Self {
            source,
            original,
            caret: text.len(),
            text,
            preferred_column: None,
            top: 0,
            height: 1,
            error: None,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn original(&self) -> &str {
        &self.original
    }

    pub fn dirty(&self) -> bool {
        if self.original.is_empty() && matches!(self.source, Source::Extension(_)) {
            self.text != EXTENSION_HINT
        } else {
            self.text != self.original
        }
    }

    pub fn position(&self) -> (usize, usize) {
        let prefix = &self.text[..self.caret];
        (prefix.matches('\n').count(), prefix[self.home()..].width())
    }

    fn home(&self) -> usize {
        self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1)
    }
    fn end(&self) -> usize {
        self.text[self.caret..]
            .find('\n')
            .map_or(self.text.len(), |i| self.caret + i)
    }
    fn left(&self) -> usize {
        self.text[..self.caret]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }
    fn right(&self) -> usize {
        self.caret
            + self.text[self.caret..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    fn point(&mut self, line: usize, column: usize) {
        let start = self
            .text
            .match_indices('\n')
            .take(line)
            .last()
            .map_or(0, |(i, _)| i + 1);
        let rest = &self.text[start..];
        let current = rest.split_once('\n').map_or(rest, |(first, _)| first);
        self.caret = start + byte_at(current, column).0;
    }

    pub(crate) fn edit(&mut self, op: Edit) {
        let preferred = self.preferred_column.take();
        match op {
            Edit::Left => self.caret = self.left(),
            Edit::Right => self.caret = self.right(),
            Edit::Home => self.caret = self.home(),
            Edit::End => self.caret = self.end(),
            Edit::First => self.caret = 0,
            Edit::Last => self.caret = self.text.len(),
            Edit::Vertical(delta) | Edit::Page(delta) => {
                let step = if matches!(op, Edit::Page(_)) {
                    delta.saturating_mul(self.height.max(1) as isize)
                } else {
                    delta
                };
                let (line, column) = self.position();
                let column = preferred.unwrap_or(column);
                self.point(line.saturating_add_signed(step), column);
                self.preferred_column = Some(column);
            }
            Edit::Point { line, column } => self.point(line, column),
            Edit::Delete => {
                let next = self.right();
                self.text.replace_range(self.caret..next, "");
                self.error = None;
            }
            Edit::Backspace => {
                let previous = self.left();
                self.text.replace_range(previous..self.caret, "");
                self.caret = previous;
                self.error = None;
            }
            Edit::Clear => {
                self.text.clear();
                self.caret = 0;
                self.error = None;
            }
        }
    }

    pub(crate) fn insert(&mut self, raw: &str, lang: UiLanguage) {
        let text = raw.replace("\r\n", "\n").replace('\r', "\n");
        if self.text.len().saturating_add(text.len()) > MAX_BYTES
            || text.chars().any(|c| c.is_control() && c != '\n')
        {
            self.error = Some(
                t(
                    lang,
                    "上限 64 KiB，不能输入控制字符",
                    "64 KiB limit. Control characters are not allowed.",
                )
                .into(),
            );
            return;
        }
        self.text.insert_str(self.caret, &text);
        self.caret += text.len();
        self.preferred_column = None;
        self.error = None;
    }

    pub(crate) fn reveal(&mut self, height: usize) {
        self.height = height.max(1);
        let (line, _) = self.position();
        let count = self.text.matches('\n').count() + 1;
        let max_top = count.saturating_sub(self.height);
        self.top = self
            .top
            .min(max_top)
            .clamp((line + 1).saturating_sub(self.height), line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_across_short_lines_retains_terminal_column_and_graphemes() {
        let mut editor = Editor::new(Source::Overrides, "中a\u{301}🧭\nk\n東xyz\n".into());
        editor.edit(Edit::First);
        editor.edit(Edit::Right);
        editor.edit(Edit::Right);
        assert_eq!(editor.position(), (0, 3));
        editor.edit(Edit::Vertical(1));
        assert_eq!(editor.position(), (1, 1));
        editor.edit(Edit::Vertical(1));
        assert_eq!(editor.position(), (2, 3));
        editor.edit(Edit::Point { line: 0, column: 1 });
        assert_eq!(editor.position(), (0, 0));
        editor.edit(Edit::Right);
        editor.edit(Edit::Delete);
        editor.edit(Edit::Right);
        editor.edit(Edit::Backspace);
        assert_eq!(editor.text(), "中\nk\n東xyz\n");
        editor.edit(Edit::Last);
        editor.reveal(2);
        assert_eq!(editor.top, 2);
        editor.edit(Edit::Page(-1));
        editor.reveal(2);
        assert_eq!(editor.top, 1);
    }

    #[test]
    fn guarded_paste_and_extension_template_keep_the_original_snapshot() {
        let mut editor = Editor::new(Source::Extension("sample".into()), String::new());
        assert!(!editor.dirty());
        assert!(editor.original().is_empty());
        editor.edit(Edit::Clear);
        editor.insert("a\r\nb", UiLanguage::EnUs);
        editor.edit(Edit::Home);
        editor.insert("x", UiLanguage::EnUs);
        assert_eq!(editor.text(), "a\nxb");
        assert!(editor.dirty());
        editor.insert("\x1b", UiLanguage::EnUs);
        assert!(editor.error.is_some());
        assert_eq!(editor.text(), "a\nxb");
        editor.edit(Edit::Clear);
        editor.insert(&"a".repeat(MAX_BYTES - 1), UiLanguage::EnUs);
        editor.insert("界", UiLanguage::EnUs);
        assert_eq!(editor.text().len(), MAX_BYTES - 1);
        assert!(editor.error.is_some());
    }
}
