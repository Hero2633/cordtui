//! 用户级外观和快捷键。持久化与版本检查由应用入口提供。
use crate::action::{Action, Tab};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Palette {
    #[default]
    Amber,
    Ocean,
    Jade,
    Oled,
    Light,
}
impl Palette {
    pub const ALL: [Self; 5] = [
        Self::Amber,
        Self::Ocean,
        Self::Jade,
        Self::Oled,
        Self::Light,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Amber => "Amber",
            Self::Ocean => "Ocean",
            Self::Jade => "Jade",
            Self::Oled => "OLED",
            Self::Light => "Light",
        }
    }
    pub fn paint(self, frame: &mut ratatui::Frame<'_>) {
        use crate::theme::*;
        use ratatui::style::Color::{self, Rgb};
        if self == Self::Amber {
            return;
        }
        let palette = match self {
            Self::Ocean => [
                Rgb(112, 206, 255),
                Rgb(8, 18, 33),
                Rgb(13, 28, 45),
                Rgb(22, 42, 64),
                Rgb(31, 58, 86),
                Rgb(27, 76, 106),
            ],
            Self::Jade => [
                Rgb(115, 229, 169),
                Rgb(7, 22, 20),
                Rgb(12, 31, 28),
                Rgb(22, 45, 39),
                Rgb(31, 61, 54),
                Rgb(25, 82, 64),
            ],
            Self::Oled => [
                Rgb(197, 168, 255),
                Rgb(0, 0, 0),
                Rgb(0, 0, 0),
                Rgb(10, 10, 12),
                Rgb(24, 23, 30),
                Rgb(51, 37, 78),
            ],
            Self::Light => [
                Rgb(40, 82, 175),
                Rgb(232, 235, 245),
                Rgb(244, 246, 251),
                Rgb(255, 255, 255),
                Rgb(229, 235, 248),
                Rgb(207, 223, 255),
            ],
            Self::Amber => return,
        };
        let [accent, side, canvas, card, inner, active] = palette;
        let map = |c: Color| match c {
            ACCENT => accent,
            BG_SIDEBAR => side,
            BG_CANVAS | BG_DIVIDER => canvas,
            BG_CARD | BG_MODAL => card,
            BG_CARD_INNER | BG_TRACK => inner,
            BG_ACTIVE_TINT | ACCENT_SOFT => active,
            TEXT_PRIMARY if self == Self::Light => Rgb(22, 31, 53),
            TEXT_SECONDARY if self == Self::Light => Rgb(57, 68, 88),
            TEXT_MUTED if self == Self::Light => Rgb(88, 99, 122),
            SUCCESS if self == Self::Light => Rgb(0, 118, 70),
            WARNING if self == Self::Light => Rgb(145, 83, 0),
            DANGER if self == Self::Light => Rgb(184, 37, 56),
            INFO if self == Self::Light => accent,
            _ => c,
        };
        for cell in &mut frame.buffer_mut().content {
            cell.fg = if self == Self::Light
                && cell.fg == TEXT_ON_ACCENT
                && matches!(cell.bg, ACCENT | SUCCESS | WARNING | DANGER | INFO)
            {
                card
            } else {
                map(cell.fg)
            };
            cell.bg = map(cell.bg);
        }
    }
}

pub const SHORTCUTS: [&str; 10] = [
    "dashboard",
    "proxies",
    "profiles",
    "requests",
    "traffic",
    "tools",
    "palette",
    "refresh",
    "copyEnv",
    "help",
];
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub palette: Palette,
    pub today: bool,
    pub shortcuts: std::collections::BTreeMap<String, String>,
}

pub fn key_name(key: KeyEvent) -> Option<String> {
    match (key.code, key.modifiers) {
        (KeyCode::F(n @ 1..=12), KeyModifiers::NONE) => Some(format!("F{n}")),
        (KeyCode::Char(c @ 'a'..='z'), KeyModifiers::ALT) => Some(format!("Alt+{c}")),
        _ => None,
    }
}
impl Preferences {
    pub fn bind(&mut self, command: &str, key: &str) -> Result<(), &'static str> {
        if !SHORTCUTS.contains(&command) {
            return Err("unknown command");
        }
        if key.is_empty() {
            self.shortcuts.remove(command);
            return Ok(());
        }
        if !(1..=12).any(|n| key == format!("F{n}"))
            && !('a'..='z').any(|c| key == format!("Alt+{c}"))
        {
            return Err("expected F1-F12 or Alt+a..z");
        }
        if self
            .shortcuts
            .iter()
            .any(|(cmd, k)| k == key && cmd != command)
        {
            return Err("shortcut already assigned");
        }
        self.shortcuts.insert(command.into(), key.into());
        Ok(())
    }
    pub fn lookup(&self, key: KeyEvent) -> Option<Action> {
        let name = key_name(key)?;
        let (cmd, _) = self.shortcuts.iter().find(|(_, k)| **k == name)?;
        match cmd.as_str() {
            "palette" => Some(Action::OpenCommandPalette),
            "refresh" => Some(Action::RefreshCurrentView),
            "help" => Some(Action::ToggleHelpModal),
            "copyEnv" => Some(Action::CopyEnv),
            _ => SHORTCUTS
                .iter()
                .position(|c| *c == cmd)
                .and_then(|i| Tab::ALL.get(i))
                .copied()
                .map(Action::SwitchTab),
        }
    }
}
pub type Persist = fn(&Preferences) -> Result<(), String>;
pub type CheckRelease = fn(u16) -> Result<String, String>;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_validate_conflicts_and_clear() {
        let mut p = Preferences::default();
        let key = KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE);
        p.bind("tools", "F3").unwrap();
        assert!(p.bind("profiles", "F3").is_err());
        assert!(p.bind("tools", "q").is_err());
        assert_eq!(p.lookup(key), Some(Action::SwitchTab(Tab::Tools)));
        p.bind("tools", "").unwrap();
        assert_eq!(p.lookup(key), None);
        p.bind("copyEnv", "Alt+e").unwrap();
        assert_eq!(
            p.lookup(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::ALT)),
            Some(Action::CopyEnv)
        );
    }
}
