//! 用户级外观和快捷键。持久化与版本检查由应用入口提供。
use crate::action::{Action, ProxiesLayout, ProxiesViewMode, ProxyCardSize, Tab};
use cordtui_domain::ProxySortOrder;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Palette {
    #[default]
    Obsidian,
    Aurora,
    Ember,
    Amber,
    Ocean,
    Jade,
    Oled,
    Light,
}
impl Palette {
    pub const ALL: [Self; 8] = [
        Self::Obsidian,
        Self::Aurora,
        Self::Ember,
        Self::Amber,
        Self::Ocean,
        Self::Jade,
        Self::Oled,
        Self::Light,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Obsidian => "Obsidian",
            Self::Aurora => "Aurora",
            Self::Ember => "Ember",
            Self::Amber => "Amber",
            Self::Ocean => "Ocean",
            Self::Jade => "Jade",
            Self::Oled => "OLED",
            Self::Light => "Light",
        }
    }
}

/// 页面密度独立于代理页已经保存的网格列数和卡片大小。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    #[default]
    Comfortable,
    Balanced,
    Compact,
}

impl Density {
    pub const ALL: [Self; 3] = [Self::Comfortable, Self::Balanced, Self::Compact];

    pub fn label(self, lang: cordtui_domain::UiLanguage) -> &'static str {
        use crate::i18n::t;
        match self {
            Self::Comfortable => t(lang, "舒适", "Comfortable"),
            Self::Balanced => t(lang, "均衡", "Balanced"),
            Self::Compact => t(lang, "紧凑", "Compact"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Comfortable => Self::Balanced,
            Self::Balanced => Self::Compact,
            Self::Compact => Self::Comfortable,
        }
    }

    pub(crate) fn columns(self) -> u16 {
        match self {
            Self::Comfortable => 3,
            Self::Balanced => 2,
            Self::Compact => 1,
        }
    }

    pub(crate) fn compact(self) -> bool {
        self == Self::Compact
    }
    pub(crate) fn comfortable(self) -> bool {
        self == Self::Comfortable
    }
}

/// 只影响实时数据触发的绘制期限，输入、配置和上游采样不受此选项限速。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefreshMode {
    Economy,
    #[default]
    Balanced,
    Smooth,
}

impl RefreshMode {
    pub const ALL: [Self; 3] = [Self::Economy, Self::Balanced, Self::Smooth];

    pub fn label(self, lang: cordtui_domain::UiLanguage) -> &'static str {
        use crate::i18n::t;
        match self {
            Self::Economy => t(lang, "省资源", "Eco"),
            Self::Balanced => t(lang, "均衡", "Balanced"),
            Self::Smooth => t(lang, "流畅", "Smooth"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Economy => Self::Balanced,
            Self::Balanced => Self::Smooth,
            Self::Smooth => Self::Economy,
        }
    }

    pub(crate) fn traffic(self) -> std::time::Duration {
        std::time::Duration::from_millis(match self {
            Self::Economy => 2000,
            Self::Balanced => 1000,
            Self::Smooth => 500,
        })
    }

    pub(crate) fn activity(self) -> std::time::Duration {
        std::time::Duration::from_millis(match self {
            Self::Economy => 500,
            Self::Balanced => 200,
            Self::Smooth => 100,
        })
    }

    pub(crate) fn memory(self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Self::Economy => 5,
            Self::Balanced => 2,
            Self::Smooth => 1,
        })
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
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ProxyPreferences {
    pub sort: ProxySortOrder,
    pub view_mode: ProxiesViewMode,
    pub layout: ProxiesLayout,
    pub card_size: ProxyCardSize,
    pub hide_timeout_proxies: bool,
    pub selected_group: Option<String>,
    pub collapsed_groups: std::collections::BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub language: Option<cordtui_domain::UiLanguage>,
    pub show_region_code: bool,
    pub proxies: ProxyPreferences,
    pub palette: Palette,
    pub density: Density,
    pub refresh_mode: RefreshMode,
    pub today: bool,
    pub disable_auto_check: bool,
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
pub type Persist = fn(&Preferences, &Preferences) -> Result<(), String>;
pub type CheckFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = cordtui_domain::release::Check> + Send>>;
pub type CheckRelease =
    fn(cordtui_domain::release::Component, u16, cordtui_domain::release::Check) -> CheckFuture;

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
