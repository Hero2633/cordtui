//! 只有可见变化才安排绘制。按键立即更新命中区域，后台事件只提前期限。
use std::time::{Duration, Instant};

use cordtui_domain::StreamEvent::Data;

use crate::{AppState, BackendEvent, ModalState, RENDER_THROTTLE, Tab, ToolsSubpage};

pub(crate) struct Redraw {
    last: Instant,
    deadline: Option<Instant>,
}

impl Redraw {
    pub fn drawn(now: Instant) -> Self {
        Self {
            last: now,
            deadline: None,
        }
    }

    pub fn request(&mut self, interval: Duration) {
        let next = self.last + interval;
        self.deadline = Some(self.deadline.map_or(next, |old| old.min(next)));
    }

    pub fn due(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|at| at <= now)
    }

    pub async fn wait(&self) {
        match self.deadline {
            Some(at) => tokio::time::sleep_until(at.into()).await,
            None => std::future::pending().await,
        }
    }
}

impl AppState {
    /// 只判断是否需要画面更新，采样、历史、计数及配置读写仍按原顺序处理。
    pub(crate) fn redraw_interval(&self, event: &BackendEvent) -> Option<Duration> {
        use BackendEvent::*;
        let recovering = !self.connected || self.stream_notice.is_some();
        let visible = match event {
            TrafficStream(Data(sample)) => {
                // 仪表盘还有运行时长，趋势图在采样值重复时也会滚动。
                recovering
                    || self.active_tab == Tab::Dashboard
                    || (self.active_tab == Tab::Requests
                        && (*sample != Default::default()
                            || self.overview.current_traffic != *sample
                            || self.overview.down_history.len() < 2
                            || self.overview.down_history.iter().any(|&n| n > 0)))
                    || (self.terminal_size.0 >= 100
                        && self.terminal_size.1 >= 22
                        && *sample != self.overview.current_traffic)
            }
            MemoryStream {
                event: Data(sample),
                app_bytes,
            } => {
                recovering
                    || ((self.active_tab == Tab::Dashboard
                        || matches!(self.modal, Some(ModalState::MemoryDetail { .. })))
                        && (*sample != self.overview.current_memory
                            || *app_bytes != self.overview.app_memory_bytes))
            }
            ConnectionsStream(Data(snapshot)) => {
                recovering
                    || (!self.connections.paused
                        && matches!(self.active_tab, Tab::Dashboard | Tab::Requests)
                        && (*snapshot != *self.connections.snapshot
                            || self.connections.rates.values().any(|&rate| rate != 0)))
            }
            ProxiesStream(Data(catalog)) => recovering || *catalog != *self.proxies.catalog,
            RuntimeInfoLoaded(Ok(info)) => recovering || self.runtime_info.as_ref() != Some(info),
            TailnetStream(Data(status)) => {
                recovering || self.tailnet_status.as_ref() != Some(status)
            }
            LogStream(Data(_)) => {
                recovering
                    || (self.active_tab == Tab::Tools && self.tools.subpage == ToolsSubpage::Logs)
            }
            DnsStream(Data(_)) => recovering || self.active_tab == Tab::Requests,
            PreferencesSaved(Ok(())) => false,
            _ => true,
        };
        visible.then_some(RENDER_THROTTLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, TuiConfig};
    use cordtui_domain::{ConnectionSnapshot, TrafficSample};

    fn connected() -> AppState {
        let mut state = AppState::new(&TuiConfig::default(), true, Default::default());
        state.apply_backend_event(BackendEvent::TrafficStream(Data(TrafficSample::default())));
        state
    }

    #[test]
    fn deadlines_coalesce_without_starving_the_next_frame() {
        let now = Instant::now();
        let mut frames = Redraw::drawn(now);
        assert!(!frames.due(now + Duration::from_secs(5)));
        frames.request(Duration::from_secs(1));
        frames.request(RENDER_THROTTLE);
        frames.request(Duration::from_secs(2));
        assert!(!frames.due(now));
        assert!(frames.due(now + RENDER_THROTTLE));
        frames.request(Duration::ZERO);
        assert!(frames.due(now));
    }

    #[test]
    fn unchanged_sidebar_stays_idle_but_keeps_all_samples() {
        let mut state = connected();
        state.terminal_size = (120, 36);
        state.reduce(Action::SwitchTab(Tab::Tools));
        let event = || {
            BackendEvent::TrafficStream(Data(TrafficSample {
                up_bytes_per_sec: 10,
                down_bytes_per_sec: 0,
            }))
        };
        assert!(state.redraw_interval(&event()).is_some());
        state.apply_backend_event(event());
        assert_eq!(state.redraw_interval(&event()), None);
        state.apply_backend_event(event());
        assert_eq!(state.overview.session_upload_total, 20);
        assert_eq!(state.overview.up_history.len(), 3);
        state.connected = false;
        assert!(state.redraw_interval(&event()).is_some());
        state.apply_backend_event(event());
        state.reduce(Action::SwitchTab(Tab::Requests));
        assert!(state.redraw_interval(&event()).is_some());
    }

    #[test]
    fn repeated_snapshots_can_still_change_displayed_rates() {
        let mut state = connected();
        let event = BackendEvent::ConnectionsStream(Data(ConnectionSnapshot::default()));
        assert_eq!(state.redraw_interval(&event), None);
        state.connections.rates.insert("test".into(), 4096);
        assert!(state.redraw_interval(&event).is_some());
        state.connections.paused = true;
        assert_eq!(state.redraw_interval(&event), None);
        assert!(
            state
                .redraw_interval(&BackendEvent::PreferencesSaved(Err("read only".into())))
                .is_some()
        );
    }
}
