//! 命令面板只索引当前会话的可见名称。确认时用稳定标识重新定位，
//! 避免后台刷新后旧行号指向另一个订阅或节点。
use std::collections::VecDeque;
use std::sync::Arc;

use cordtui_domain::UiLanguage;

use super::{AppState, NETWORK_RUNTIME_SETTING_COUNT, ProxyPaneFocus, StatusMessage, fuzzy_score};
use crate::action::{
    COMMAND_SPECS, CommandId, DnsTab, Effect, ModalState, SearchScope, Tab, ToolsSubpage,
};
use crate::i18n::{command_description, t, tools_subpage_title};
use crate::views::{config_overrides, tools};

const RECENT_LIMIT: usize = 5;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Target {
    Command(CommandId),
    Group(Arc<str>),
    Member(Arc<str>, String),
    Profile(String),
    Page(ToolsSubpage),
    Setting(ToolsSubpage, DnsTab, usize),
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    target: Target,
    pub scope: SearchScope,
    pub title: String,
    pub detail: Arc<str>,
    key: String,
    aliases: String,
    pub recent: Option<usize>,
}

impl Item {
    pub(crate) fn category(&self, lang: UiLanguage) -> &'static str {
        use CommandId::*;
        match &self.target {
            Target::Command(GoRequests | GoTraffic | GoLogs | GoDns | About | General) => {
                t(lang, "前往", "Open")
            }
            Target::Command(
                ModeRule | ModeGlobal | ModeDirect | TunOn | TunOff | TunToggle | SysProxyOn
                | SysProxyOff | SysProxyToggle,
            ) => t(lang, "网络", "Network"),
            Target::Command(LangZh | LangEn | LangToggle | Quit) => t(lang, "界面", "App"),
            Target::Command(_) => t(lang, "操作", "Action"),
            Target::Group(_) => t(lang, "策略组", "Group"),
            Target::Member(..) => t(lang, "节点", "Node"),
            Target::Profile(_) => t(lang, "订阅", "Profile"),
            Target::Page(_) => t(lang, "工具", "Tools"),
            Target::Setting(..) => t(lang, "设置", "Setting"),
        }
    }

    fn score(&self, query: &str) -> Option<i32> {
        if query.is_empty() {
            return Some(self.recent.map_or(0, |pos| (RECENT_LIMIT - pos) as i32));
        }
        if let Target::Command(id) = self.target {
            let spec = COMMAND_SPECS.iter().find(|spec| spec.id == id)?;
            return fuzzy_score(query, spec.name, spec.description, spec.keywords);
        }
        if self.key == query || self.aliases.split('\n').any(|k| k == query) {
            Some(950)
        } else if self.key.starts_with(query) {
            Some(750)
        } else if self.key.contains(query) {
            Some(550)
        } else if !self.aliases.is_empty() && self.aliases.contains(query) {
            Some(500)
        } else if query.contains(' ')
            && query
                .split_whitespace()
                .all(|word| self.key.contains(word) || self.aliases.contains(word))
        {
            Some(400)
        } else {
            None
        }
    }
}

#[derive(Default, Debug, Clone)]
pub(crate) struct Palette {
    pub scope: SearchScope,
    recent: VecDeque<Target>,
    entries: Vec<Item>,
    matches: Vec<(i32, usize)>,
}

impl Palette {
    pub fn len(&self) -> usize {
        self.matches.len()
    }

    pub fn get(&self, index: usize) -> Option<&Item> {
        self.matches.get(index).map(|(_, i)| &self.entries[*i])
    }

    fn add(&mut self, target: Target, title: &str, detail: impl Into<Arc<str>>, aliases: &str) {
        let scope = match target {
            Target::Command(_) => SearchScope::Commands,
            Target::Group(_) | Target::Member(..) => SearchScope::Nodes,
            Target::Profile(_) => SearchScope::Profiles,
            Target::Setting(..) | Target::Page(_) => SearchScope::Settings,
        };
        self.entries.push(Item {
            scope,
            title: title.to_owned(),
            detail: detail.into(),
            key: title.to_lowercase(),
            aliases: aliases.to_lowercase(),
            recent: self.recent.iter().position(|r| *r == target),
            target,
        });
    }

    pub(super) fn next_scope(&self, back: bool) -> SearchScope {
        let scopes = SearchScope::ALL;
        let index = scopes
            .iter()
            .position(|s| *s == self.scope)
            .unwrap_or_default();
        scopes[(index + if back { scopes.len() - 1 } else { 1 }) % scopes.len()]
    }

    pub(super) fn filter(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        self.matches.clear();
        self.matches
            .extend(self.entries.iter().enumerate().filter_map(|(index, item)| {
                if self.scope != SearchScope::All && self.scope != item.scope {
                    return None;
                }
                item.score(&query).map(|score| (score, index))
            }));
        self.matches
            .sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    }

    pub(super) fn close(&mut self) {
        if !self.entries.is_empty() {
            self.entries = Vec::new();
            self.matches = Vec::new();
            self.scope = SearchScope::All;
        }
    }

    fn add_settings(&mut self, lang: UiLanguage) {
        use ToolsSubpage::*;
        let zh = UiLanguage::ZhCn;
        let en = UiLanguage::EnUs;
        for page in [
            General,
            Network,
            Dns,
            Tun,
            Sniffer,
            Ntp,
            Theme,
            Keybindings,
            Backup,
            Resources,
            Logs,
            Tailscale,
            MitmCapture,
            MitmCertificate,
            MitmModules,
            MitmHostnames,
            MitmOptions,
            About,
        ] {
            let extra = if page == Theme {
                "density\n密度\ncolor\n色板\nappearance\nrefresh rate\nrefresh mode\nrefresh_mode\n刷新策略\n刷新频率\n省资源\n流畅"
            } else {
                ""
            };
            self.add(
                Target::Page(page),
                tools_subpage_title(page, lang),
                t(lang, "工具", "Tools"),
                &format!(
                    "{}\n{}\n{extra}",
                    tools_subpage_title(page, zh),
                    tools_subpage_title(page, en)
                ),
            );
            let tabs = if page == Dns {
                &DnsTab::ALL[1..]
            } else {
                &[DnsTab::Live][..]
            };
            for &tab in tabs {
                let (fields, offset) = if page == Network {
                    (
                        config_overrides::NETWORK_OVERRIDE_FIELDS,
                        NETWORK_RUNTIME_SETTING_COUNT,
                    )
                } else {
                    (config_overrides::fields_for_subpage(page, tab), 0)
                };
                for (index, &field) in fields.iter().enumerate() {
                    let meta = config_overrides::field_meta(field);
                    self.add(
                        Target::Setting(page, tab, index + offset),
                        meta.label(lang),
                        meta.yaml_key,
                        &format!("{}\n{}\n{}", meta.yaml_key, meta.zh_label, meta.en_label),
                    );
                }
            }
        }
        let rows = tools::network_rows(lang);
        for (index, ((zh, _), (en, _))) in tools::network_rows(zh)
            .into_iter()
            .zip(tools::network_rows(en))
            .enumerate()
        {
            self.add(
                Target::Setting(Network, DnsTab::Live, index),
                rows[index].0,
                tools_subpage_title(Network, lang),
                &format!("{zh}\n{en}"),
            );
        }
    }
}

impl AppState {
    pub(super) fn open_palette(&mut self) {
        let lang = self.language;
        let palette = &mut self.palette;
        palette.close();
        for spec in COMMAND_SPECS {
            palette.add(
                Target::Command(spec.id),
                spec.name,
                command_description(spec.id, lang),
                "",
            );
        }
        for profile in &self.profiles.entries {
            let detail = if profile.active {
                t(lang, "当前使用", "Active")
            } else {
                t(lang, "定位配置", "Locate profile")
            };
            palette.add(
                Target::Profile(profile.id.clone()),
                &profile.name,
                detail,
                "",
            );
        }
        for group in &self.proxies.catalog.groups {
            let name: Arc<str> = group.name.as_str().into();
            palette.add(
                Target::Group(name.clone()),
                &name,
                group.group_type.as_str(),
                "",
            );
            for member in &group.members {
                palette.add(
                    Target::Member(name.clone(), member.clone()),
                    member,
                    name.clone(),
                    "",
                );
            }
        }
        palette.add_settings(lang);
        palette.filter("");
    }

    pub(super) fn set_command_scope(&mut self, scope: SearchScope) {
        if let Some(ModalState::CommandPalette { query, selected }) = &mut self.modal {
            self.palette.scope = scope;
            self.palette.filter(query);
            *selected = 0;
        }
    }

    pub(super) fn activate_result(&mut self, selected: usize, effects: &mut Vec<Effect>) {
        let Some(item) = self.palette.get(selected) else {
            return;
        };
        let target = item.target.clone();
        self.modal = None;
        let stale = || {
            StatusMessage::warning(t(
                self.language,
                "列表已变化，请重新搜索",
                "List changed. Search again.",
            ))
        };
        match &target {
            Target::Command(id) => self.execute_command(*id, effects),
            Target::Profile(id) => {
                let Some(index) = self.profiles.entries.iter().position(|p| p.id == *id) else {
                    self.status = Some(stale());
                    return;
                };
                self.switch_tab(Tab::Profiles, effects);
                self.profiles.searching = false;
                self.profiles.search_query.clear();
                self.profiles.selected = index;
            }
            Target::Group(group) | Target::Member(group, _) => {
                let view = &mut self.proxies;
                let Some(index) = view.catalog.groups.iter().position(|g| g.name == **group) else {
                    self.status = Some(stale());
                    return;
                };
                let old = std::mem::take(&mut view.search_query);
                let mut node = 0;
                if let Target::Member(_, name) = &target {
                    let Some(pos) = view.position(index, name) else {
                        view.search_query = old;
                        self.status = Some(if view.catalog.groups[index].members.contains(name) {
                            StatusMessage::warning(t(
                                self.language,
                                "节点已被隐藏，请先取消隐藏超时节点",
                                "Node hidden. Turn off Hide timeouts first.",
                            ))
                        } else {
                            stale()
                        });
                        return;
                    };
                    node = pos;
                }
                view.selected_group = index;
                view.selected_node = node;
                view.searching = false;
                view.focus = ProxyPaneFocus::Nodes;
                view.collapsed_groups.remove(group.as_ref());
                view.reveal_group = true;
                self.switch_tab(Tab::Proxies, effects);
            }
            Target::Page(page) | Target::Setting(page, ..) => {
                self.exit_search_mode();
                self.active_tab = Tab::Tools;
                if let Target::Setting(ToolsSubpage::Dns, tab, _) = target {
                    self.tools.dns_tab = tab;
                }
                self.set_tools_subpage(*page, effects);
                if let Target::Setting(_, _, index) = target {
                    if *page == ToolsSubpage::Network {
                        self.tools.network_selected = index;
                    } else {
                        self.tools.config_overrides_selected = index;
                    }
                }
            }
        }
        self.palette.recent.retain(|r| *r != target);
        self.palette.recent.push_front(target);
        self.palette.recent.truncate(RECENT_LIMIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, TuiConfig};
    use cordtui_domain::{CoreBackend, MockBackend, ProfileEntry};

    fn sample() -> AppState {
        let backend = MockBackend::with_sample_data();
        let mut app = AppState::new(&TuiConfig::default(), true, backend.capabilities());
        app.proxies.catalog = backend.snapshot().proxies.into();
        app
    }

    fn find(app: &mut AppState, text: &str) {
        app.reduce(Action::OpenCommandPalette);
        for ch in text.chars() {
            app.reduce(Action::InputChar(ch));
        }
    }

    #[test]
    fn profile_snapshot_uses_identity_and_never_indexes_the_url() {
        let mut app = sample();
        app.profiles.entries = ["First", "Second"]
            .map(|name| ProfileEntry {
                id: name.into(),
                name: name.into(),
                active: name == "First",
                source_url: Some("https://example.com/private-feed.yaml".into()),
                subscription_info: None,
                updated_at_rfc3339: None,
                auto_update: None,
                auto_update_interval_minutes: None,
                has_age_key: false,
            })
            .into();
        find(&mut app, "private-feed");
        assert_eq!(app.palette.len(), 0);
        app.reduce(Action::ModalConfirm);
        assert!(app.modal.is_some());
        app.reduce(Action::ModalCancel);
        find(&mut app, "second");
        app.profiles.entries.reverse();
        let effects = app.reduce(Action::ModalConfirm);
        assert_eq!(app.active_tab, Tab::Profiles);
        assert_eq!(app.profiles.selected_entry().unwrap().id, "Second");
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, Effect::ActivateProfile { .. }))
        );
        find(&mut app, "first");
        app.profiles.entries.pop();
        assert!(app.reduce(Action::ModalConfirm).is_empty());
        assert_eq!(app.status.unwrap().tone, crate::StatusTone::Warning);
    }

    #[test]
    fn recent_targets_are_unique_bounded_and_session_only() {
        let mut app = sample();
        for name in [
            "about", "logs", "general", "requests", "traffic", "dns", "logs",
        ] {
            find(&mut app, name);
            app.reduce(Action::ModalConfirm);
        }
        assert_eq!(app.palette.recent.len(), RECENT_LIMIT);
        assert!(app.palette.entries.is_empty());
        find(&mut app, "");
        assert_eq!(app.palette.get(0).unwrap().title, "logs");
        assert!(app.palette.get(4).unwrap().recent.is_some());
        assert!(app.palette.get(5).unwrap().recent.is_none());
        let mut next = AppState::new(
            &TuiConfig {
                preferences: app.preferences,
                ..Default::default()
            },
            true,
            app.capabilities,
        );
        find(&mut next, "");
        assert!(next.palette.get(0).unwrap().recent.is_none());
    }

    #[test]
    fn hidden_or_retired_node_cannot_select_another_member() {
        let mut app = sample();
        app.proxies.search_query = "running".into();
        app.proxies.hide_timeout_proxies = true;
        find(&mut app, "JP-01");
        app.proxies.catalog.nodes[1].alive = false;
        assert!(app.reduce(Action::ModalConfirm).is_empty());
        assert_eq!(app.active_tab, Tab::Dashboard);
        assert_eq!(app.proxies.search_query, "running");
        assert!(app.proxies.hide_timeout_proxies);
        assert_eq!(
            app.status.as_ref().unwrap().tone,
            crate::StatusTone::Warning
        );
        find(&mut app, "JP-01");
        app.proxies.catalog.groups.remove(0);
        assert!(app.reduce(Action::ModalConfirm).is_empty());
        assert_eq!(app.active_tab, Tab::Dashboard);
    }

    #[test]
    fn close_all_explains_read_only_history_and_never_issues_a_close() {
        let mut app = sample();
        app.connections.closed = MockBackend::with_sample_data()
            .snapshot()
            .connections
            .into();
        assert!(app.connections.showing_closed());
        find(&mut app, "connections close-all");
        assert!(app.reduce(Action::ModalConfirm).is_empty());
        assert!(app.modal.is_none());
        assert_eq!(app.status.unwrap().tone, crate::StatusTone::Warning);
    }

    #[test]
    fn settings_index_tracks_every_override_and_runtime_row() {
        let mut app = sample();
        find(&mut app, "");
        let mut count = 0;
        for item in &app.palette.entries {
            if let Target::Setting(page, tab, idx) = item.target {
                count += 1;
                if page == ToolsSubpage::Network && idx < NETWORK_RUNTIME_SETTING_COUNT {
                    continue;
                }
                let field = if page == ToolsSubpage::Network {
                    config_overrides::NETWORK_OVERRIDE_FIELDS[idx - NETWORK_RUNTIME_SETTING_COUNT]
                } else {
                    config_overrides::fields_for_subpage(page, tab)[idx]
                };
                let meta = config_overrides::field_meta(field);
                for q in [meta.en_label, meta.zh_label, meta.yaml_key] {
                    assert_eq!(item.score(&q.to_lowercase()), Some(950));
                }
            }
        }
        assert!(count >= 100);
    }
}
