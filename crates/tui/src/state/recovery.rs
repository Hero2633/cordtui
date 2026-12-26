use super::*;

// 其他流仍有数据时，不能清除失败流的重试提示。按枚举顺序优先显示控制面断线。
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Feed {
    Traffic,
    Connections,
    Dns,
    Logs,
    Memory,
    Proxies,
    Tailnet,
}

impl Feed {
    fn visible(self, tab: Tab, page: ToolsSubpage) -> bool {
        match self {
            Self::Traffic => true,
            Self::Connections => matches!(tab, Tab::Dashboard | Tab::Requests),
            Self::Dns => tab == Tab::Requests,
            Self::Logs => tab == Tab::Tools && page == ToolsSubpage::Logs,
            Self::Memory => tab == Tab::Dashboard,
            Self::Proxies => matches!(tab, Tab::Dashboard | Tab::Proxies),
            Self::Tailnet => tab == Tab::Tools && page == ToolsSubpage::Tailscale,
        }
    }

    fn name(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Traffic => t(lang, "流量", "traffic"),
            Self::Connections => t(lang, "连接", "connections"),
            Self::Dns => "DNS",
            Self::Logs => t(lang, "日志", "logs"),
            Self::Memory => t(lang, "内存", "memory"),
            Self::Proxies => t(lang, "代理", "proxies"),
            Self::Tailnet => "Tailnet",
        }
    }
}

impl AppState {
    pub fn stream_notice(&self) -> Option<&str> {
        self.notices.values().next().map(String::as_str)
    }

    pub(super) fn observe_feed<T>(&mut self, feed: Feed, event: &StreamEvent<T>) {
        if !feed.visible(self.active_tab, self.tools.subpage) {
            return;
        }
        match event {
            StreamEvent::Reconnecting { attempt, reason } => {
                if feed == Feed::Traffic {
                    self.connected = false;
                    self.connected_since = None;
                }
                self.notices.insert(
                    feed,
                    stream_reconnecting_notice(
                        self.language,
                        feed.name(self.language),
                        *attempt,
                        reason,
                    ),
                );
            }
            StreamEvent::Closed { error: Some(msg) } => {
                self.notices.insert(
                    feed,
                    stream_closed_notice(self.language, feed.name(self.language), msg),
                );
            }
            StreamEvent::Data(_)
            | StreamEvent::ResyncRequired
            | StreamEvent::Closed { error: None } => {
                self.notices.remove(&feed);
            }
        }
    }

    pub(super) fn clear_inactive_notices(&mut self) {
        self.notices
            .retain(|feed, _| feed.visible(self.active_tab, self.tools.subpage));
        if self.tools.preview_pending.is_some() && !self.preview_visible() {
            self.clear_preview();
        }
    }

    pub(super) fn preview_visible(&self) -> bool {
        self.active_tab == Tab::Tools
            && self.tools.subpage == ToolsSubpage::Resources
            && self.tools.resources_tab == ResourcesTab::Providers
            && self.modal.is_none()
            && self
                .tools
                .preview_pending
                .as_ref()
                .is_some_and(|(_, name, _)| {
                    self.tools
                        .provider_rows()
                        .nth(self.tools.provider_selected)
                        .is_some_and(|r| r.kind == ProviderKind::Rule && r.item.name == *name)
                })
    }

    pub(super) fn clear_preview(&mut self) {
        if let Some((_, _, loading)) = self.tools.preview_pending.take()
            && self.status.as_ref() == Some(&loading)
        {
            self.status = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> AppState {
        AppState::new(
            &TuiConfig::default(),
            true,
            BackendCapabilities::daemon_native(),
        )
    }

    #[test]
    fn snapshot_retry_clears_only_the_matching_failure() {
        let mut state = app();
        state.apply_backend_event(BackendEvent::RulesLoaded(Err(BackendError::Timeout {
            timeout_ms: 100,
        })));
        let failed = state.status.clone();
        state.apply_backend_event(BackendEvent::GeneralLoaded(Ok(Default::default())));
        assert_eq!(state.status, failed);
        state.apply_backend_event(BackendEvent::RulesLoaded(Ok(vec![])));
        assert!(state.status.is_none());
        state.apply_backend_event(BackendEvent::RulesLoaded(Err(BackendError::Timeout {
            timeout_ms: 100,
        })));
        state.status = Some(StatusMessage::success("user action"));
        state.apply_backend_event(BackendEvent::RulesLoaded(Ok(vec![])));
        assert_eq!(state.status, Some(StatusMessage::success("user action")));
    }

    #[test]
    fn healthy_traffic_cannot_clear_an_unrelated_retry() {
        let mut state = app();
        state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Logs));
        let retry = BackendEvent::LogStream(StreamEvent::Reconnecting {
            attempt: 1,
            reason: "offline".into(),
        });
        state.apply_backend_event(retry.clone());
        state.apply_backend_event(BackendEvent::TrafficStream(StreamEvent::Data(
            TrafficSample::default(),
        )));
        assert!(state.stream_notice().is_some());
        state.apply_backend_event(BackendEvent::LogStream(StreamEvent::ResyncRequired));
        assert!(state.stream_notice().is_none());
        state.apply_backend_event(retry.clone());
        state.reduce(Action::ToolsBackToMenu);
        state.apply_backend_event(retry);
        assert!(state.stream_notice().is_none());
    }

    #[test]
    fn late_preview_cannot_reopen_after_switching_away_and_back() {
        let mut state = app();
        state.reduce(Action::OpenToolsSubpage(ToolsSubpage::Resources));
        state.reduce(Action::SetResourcesTab(ResourcesTab::Providers));
        state.apply_backend_event(BackendEvent::ProvidersLoaded(Err(BackendError::Timeout {
            timeout_ms: 100,
        })));
        assert!(state.tools.providers_error.is_some());
        state.apply_backend_event(BackendEvent::ProvidersLoaded(Ok(ProviderCatalog {
            rules: vec![ProviderItem {
                name: "demo".into(),
                behavior: None,
                format: None,
                path: None,
                subscription_info: None,
                vehicle_type: "http".into(),
                count: 1,
                updated_at_rfc3339: None,
            }],
            ..Default::default()
        })));
        assert!(state.tools.providers_error.is_none() && state.status.is_none());
        let open = |state: &mut AppState| {
            let Effect::PreviewRuleProvider { serial, .. } =
                state.reduce(Action::PreviewSelectedProvider).remove(0)
            else {
                panic!()
            };
            serial
        };
        let old = open(&mut state);
        state.reduce(Action::SetResourcesTab(ResourcesTab::Rules));
        assert!(state.status.is_none());
        state.reduce(Action::SetResourcesTab(ResourcesTab::Providers));
        let current = open(&mut state);
        let loading = state.status.clone();
        for result in [
            Ok(Default::default()),
            Err(BackendError::Timeout { timeout_ms: 100 }),
        ] {
            state.apply_backend_event(BackendEvent::RuleSetPreviewLoaded {
                serial: old,
                result,
            });
            assert!(state.modal.is_none());
            assert_eq!(state.status, loading);
        }
        state.apply_backend_event(BackendEvent::RuleSetPreviewLoaded {
            serial: current,
            result: Ok(Default::default()),
        });
        assert!(matches!(
            state.modal,
            Some(ModalState::RuleSetPreview { .. })
        ));
    }
}
