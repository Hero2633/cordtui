//! 终端交互界面层（ratatui + crossterm）。
//! 严禁直接依赖具体后端实现或网络传输库，仅通过 `cordtui_domain` 定义的 Trait 交互。

pub mod action;
pub mod editor;
pub mod effects;
pub mod hit_map;
pub mod i18n;
pub mod input;
pub mod node_sync;
pub mod preferences;
mod redraw;
pub mod state;
pub mod theme;
pub mod views;

use std::io::{self, IsTerminal, Stdout};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use cordtui_domain::{
    CoreBackend, ProfileStore, ServiceProbeTarget, SystemProxyController, UiLanguage,
    default_service_probes,
};
use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::{Stream, StreamExt};
use ratatui::Terminal;
use ratatui::backend::{Backend, CrosstermBackend};
use redraw::Redraw;
use thiserror::Error;
use tokio::sync::mpsc;

pub use action::{
    Action, BackendEvent, CommandId, CommandSpec, ConfirmAction, DashboardActivityTab,
    DnsQueryField, Effect, ImportField, ModalState, ProxiesLayout, ProxiesViewMode, ProxyCardSize,
    RequestsLeftTab, ResourcesTab, Tab, ToolsSubpage, TrafficRankDimension,
};
pub use effects::EffectExecutor;
pub use hit_map::{DoubleClickTracker, HitMap, MouseTarget, ScrollRegion};
pub use input::{map_key_event, map_mouse_event};
pub use state::releases::{UpgradePlan, UpgradeScope};
pub use state::{AppState, ProxyPaneFocus, StatusMessage, StatusTone};
pub use views::render;

/// 重绘最小节流间隔：合并高频事件，保证空闲 CPU < 1%。
pub const RENDER_THROTTLE: Duration = Duration::from_millis(50);

/// 后端回流事件通道容量（有界背压，防止异常洪峰耗尽内存）。
const BACKEND_EVENT_CHANNEL_CAPACITY: usize = 256;
const MAX_EVENTS_PER_BATCH: usize = 32;
const EVENT_BATCH_BUDGET: Duration = Duration::from_millis(2);

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);
static MOUSE_CAPTURED: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK_ONCE: Once = Once::new();

#[derive(Debug, Error)]
pub enum TuiError {
    #[error("terminal I/O error: {0}")]
    Io(#[from] io::Error),
}

/// TUI 启动配置。
#[derive(Debug, Clone)]
pub struct TuiConfig {
    pub preferences: preferences::Preferences,
    pub persist: Option<preferences::Persist>,
    pub release_checks: [cordtui_domain::release::Check; 2],
    pub check_release: Option<preferences::CheckRelease>,
    pub mouse_enabled: bool,
    /// 可配置的延迟探测 URL（可在 app.toml 中替换为自建探测端点或留空使用占位端点）。
    pub delay_test_url: Option<String>,
    pub delay_test_timeout_ms: u32,
    pub delay_test_concurrency: usize,
    pub log_buffer_capacity: usize,
    pub language: UiLanguage,
    pub probe_exit_ip: bool,
    pub service_probes: Vec<ServiceProbeTarget>,
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            preferences: Default::default(),
            persist: None,
            release_checks: Default::default(),
            check_release: None,
            mouse_enabled: true,
            delay_test_url: None,
            delay_test_timeout_ms: 5000,
            delay_test_concurrency: 16,
            log_buffer_capacity: 2000,
            language: UiLanguage::ZhCn,
            probe_exit_ip: true,
            service_probes: default_service_probes(),
        }
    }
}

/// 幂等终端恢复函数：同时供 `TerminalGuard::drop` 与 `panic::set_hook` 调用，
/// 防止任何异常路径损坏用户的 SSH 终端状态。
pub fn restore_terminal_if_active() {
    if !TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mouse = MOUSE_CAPTURED.swap(false, Ordering::SeqCst);
    let mut stdout = io::stdout();
    if mouse {
        let _ = execute!(stdout, DisableMouseCapture);
    }
    let _ = execute!(stdout, DisableBracketedPaste, LeaveAlternateScreen, Show);
    let _ = disable_raw_mode();
}

fn install_panic_hook() {
    PANIC_HOOK_ONCE.call_once(|| {
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal_if_active();
            prev_hook(info);
        }));
    });
}

fn ensure_interactive_tty(stdin_is_tty: bool, stdout_is_tty: bool) -> Result<(), TuiError> {
    if !stdin_is_tty || !stdout_is_tty {
        return Err(TuiError::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "interactive TUI requires an attached TTY on stdin and stdout",
        )));
    }
    Ok(())
}

/// 终端 RAII 守护：进入时开启 RawMode / AlternateScreen / 可选 MouseCapture，
/// 离开作用域或发生 panic 时自动调用同一幂等恢复路径。
pub struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    pub fn enter(mouse_enabled: bool) -> Result<Self, TuiError> {
        ensure_interactive_tty(io::stdin().is_terminal(), io::stdout().is_terminal())?;

        install_panic_hook();

        enable_raw_mode()?;
        TERMINAL_ACTIVE.store(true, Ordering::SeqCst);

        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen, EnableBracketedPaste, Hide) {
            restore_terminal_if_active();
            return Err(TuiError::Io(err));
        }

        if mouse_enabled {
            if let Err(err) = execute!(stdout, EnableMouseCapture) {
                restore_terminal_if_active();
                return Err(TuiError::Io(err));
            }
            MOUSE_CAPTURED.store(true, Ordering::SeqCst);
        }

        let backend = CrosstermBackend::new(stdout);
        let mut terminal = match Terminal::new(backend) {
            Ok(t) => t,
            Err(err) => {
                restore_terminal_if_active();
                return Err(TuiError::Io(err));
            }
        };
        if let Err(err) = terminal.clear() {
            restore_terminal_if_active();
            return Err(TuiError::Io(err));
        }

        Ok(Self { terminal })
    }

    pub fn terminal_mut(&mut self) -> &mut Terminal<CrosstermBackend<Stdout>> {
        &mut self.terminal
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal_if_active();
    }
}

/// 启动 `cordtui` 全功能终端界面（完整事件驱动主循环 + 信号安全退出）。
pub async fn run(
    backend: Arc<dyn CoreBackend>,
    profiles: Option<Arc<dyn ProfileStore>>,
    sysproxy: Option<Arc<dyn SystemProxyController>>,
    config: TuiConfig,
) -> Result<Option<UpgradePlan>, TuiError> {
    theme::init_terminal();
    let mut guard = TerminalGuard::enter(config.mouse_enabled)?;
    let events = EventStream::new();
    let state = run_with_events(
        guard.terminal_mut(),
        backend,
        profiles,
        sysproxy,
        config,
        events,
    )
    .await?;
    drop(guard);
    Ok(state.confirmed_upgrade)
}

/// 可注入任意 `ratatui::backend::Backend` 与事件流的核心事件循环（供 `TestBackend` 端到端测试复用）。
pub async fn run_with_events<B, S>(
    terminal: &mut Terminal<B>,
    backend: Arc<dyn CoreBackend>,
    profiles: Option<Arc<dyn ProfileStore>>,
    sysproxy: Option<Arc<dyn SystemProxyController>>,
    config: TuiConfig,
    mut term_events: S,
) -> Result<AppState, TuiError>
where
    B: Backend,
    S: Stream<Item = io::Result<Event>> + Unpin,
{
    let capabilities = backend.capabilities();
    let mut state = AppState::new(&config, profiles.is_some(), capabilities);
    state.sysproxy_available = sysproxy.is_some();
    if let Ok(size) = terminal.size() {
        state.terminal_size = (size.width, size.height);
    }

    let (event_tx, mut event_rx) = mpsc::channel::<BackendEvent>(BACKEND_EVENT_CHANNEL_CAPACITY);
    let executor =
        EffectExecutor::new(backend, profiles, config.clone(), event_tx).with_sysproxy(sysproxy);
    executor.start_core_streams();
    executor.dispatch(Effect::SyncStreams {
        tab: state.active_tab,
        tools_subpage: state.tools.subpage,
        log_level: state.logs.min_level,
    });
    executor.dispatch(Effect::LoadInitialData);

    let mut hit_map = HitMap::new();
    let mut double_click = DoubleClickTracker::new();

    // 渲染首帧以初始化画面与 HitMap。
    draw_frame(terminal, &mut state, &mut hit_map)?;
    let mut frames = Redraw::drawn(Instant::now());
    let mut sigterm = create_sigterm_listener();

    // 给首批 general 回执机会提供代理端口。长驻时只在最早的到期时间唤醒。
    let first_check = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut service_spinner = tokio::time::interval(Duration::from_millis(120));
    service_spinner.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while !state.should_quit {
        if frames.due(Instant::now()) {
            draw_frame(terminal, &mut state, &mut hit_map)?;
            frames = Redraw::drawn(Instant::now());
        }

        let check_at = config
            .check_release
            .and_then(|_| state.next_release_check())
            .map(|delay| first_check.max(tokio::time::Instant::now() + Duration::from_secs(delay)));
        tokio::select! {
            biased;
            _ = tokio::signal::ctrl_c() => {
                state.should_quit = true;
            }
            _ = wait_sigterm(&mut sigterm) => {
                state.should_quit = true;
            }
            maybe_event = term_events.next() => {
                match maybe_event {
                    Some(Ok(event)) => {
                        let action = match event {
                            Event::Key(key) => map_key_event(&state, key),
                            Event::Paste(text) if state.is_text_input_active() => Action::Paste(text),
                            Event::Mouse(mouse) if config.mouse_enabled && mouse.kind == crossterm::event::MouseEventKind::Moved => {
                                if hit_map.move_pointer(mouse.column, mouse.row) {
                                    frames.request(RENDER_THROTTLE);
                                }
                                Action::Noop
                            }
                            Event::Mouse(mouse) if config.mouse_enabled => {
                                map_mouse_event(&hit_map, &mut double_click, mouse, Instant::now())
                            }
                            Event::Resize(w, h) => Action::Resize(w, h),
                            _ => Action::Noop,
                        };
                        if action != Action::Noop {
                            hit_map.reset_pointer();
                            if hit_map.is_current(&state, &action) {
                                executor.dispatch_all(state.reduce(action));
                            } else {
                                if state.active_tab == Tab::Proxies {
                                    state.proxies.reveal_group = true;
                                }
                                state.status = Some(StatusMessage::warning(i18n::t(state.language,
                                    "列表已变化，请核对选中项后重试",
                                    "List changed. Check the selection and retry.")));
                            }
                            // 下一次点击必须基于新页面的命中表，后台事件仍合并绘制。
                            frames.request(Duration::ZERO);
                        }
                    }
                    Some(Err(err)) => {
                        executor.shutdown();
                        return Err(TuiError::Io(err));
                    }
                    None => {
                        state.should_quit = true;
                    }
                }
            }
            _ = frames.wait() => {}
            _ = tokio::time::sleep_until(check_at.unwrap_or(first_check)), if check_at.is_some() => {
                executor.dispatch_all(state.check_releases(false));
                if state.active_tab == Tab::Tools && state.tools.subpage == ToolsSubpage::About {
                    frames.request(RENDER_THROTTLE);
                }
            }
            _ = service_spinner.tick(), if state.active_tab == Tab::Dashboard && state.modal.is_none() && state.overview.service_probing => {
                state.overview.service_spinner_frame = state.overview.service_spinner_frame.wrapping_add(1);
                frames.request(Duration::ZERO);
            }
            Some(first) = event_rx.recv() => {
                let started = Instant::now();
                let overlay = state.modal.as_ref().map(std::mem::discriminant);
                // 即使有生产者持续补充队列，也要及时回到输入与绘制检查。
                let batch = std::iter::once(first)
                    .chain(std::iter::from_fn(|| event_rx.try_recv().ok()))
                    .take(MAX_EVENTS_PER_BATCH);
                for event in batch {
                    if let Some(interval) = state.redraw_interval(&event) {
                        frames.request(interval);
                    }
                    executor.dispatch_all(state.apply_backend_event(event));
                    if started.elapsed() >= EVENT_BATCH_BUDGET {
                        break;
                    }
                }
                if overlay != state.modal.as_ref().map(std::mem::discriminant) {
                    hit_map.reset_pointer();
                    frames.request(Duration::ZERO);
                }
            }
        }
    }

    executor.shutdown();
    // 停止接收后释放可能正在等待有界通道空间的写入任务。
    drop(event_rx);
    executor.finish_preferences().await?;
    Ok(state)
}

fn draw_frame<B: Backend>(
    terminal: &mut Terminal<B>,
    state: &mut AppState,
    hit_map: &mut HitMap,
) -> Result<(), TuiError> {
    terminal.draw(|frame| {
        views::render(frame, state, hit_map);
    })?;
    Ok(())
}

#[cfg(unix)]
type SigtermHandle = Option<tokio::signal::unix::Signal>;
#[cfg(not(unix))]
type SigtermHandle = Option<()>;

#[cfg(unix)]
fn create_sigterm_listener() -> SigtermHandle {
    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok()
}

#[cfg(not(unix))]
fn create_sigterm_listener() -> SigtermHandle {
    None
}

#[cfg(unix)]
async fn wait_sigterm(handle: &mut SigtermHandle) {
    match handle {
        Some(sig) => {
            let _ = sig.recv().await;
        }
        None => std::future::pending::<()>().await,
    }
}

#[cfg(not(unix))]
async fn wait_sigterm(_handle: &mut SigtermHandle) {
    std::future::pending::<()>().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_interactive_tty_requires_both_stdin_and_stdout() {
        assert!(ensure_interactive_tty(true, true).is_ok());

        for (stdin_tty, stdout_tty) in [(false, false), (false, true), (true, false)] {
            let err = ensure_interactive_tty(stdin_tty, stdout_tty)
                .expect_err("non-TTY stdin or stdout must be rejected");
            match err {
                TuiError::Io(io_err) => {
                    assert_eq!(io_err.kind(), io::ErrorKind::Unsupported);
                    assert!(io_err.to_string().contains("TTY"));
                }
            }
        }
    }
}
