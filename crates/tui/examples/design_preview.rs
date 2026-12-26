//! Phase 5 离线原型。采集与真实终端共用绘制入口。
mod preview;
mod support;

use cordtui_domain::UiLanguage;
use cordtui_tui::{Action, HitMap, Tab, TerminalGuard, ToolsSubpage};
use crossterm::event::{Event, EventStream};
use futures_util::StreamExt;
use preview::{Page, Preview, Skin};
use ratatui::{Terminal, backend::TestBackend};
use std::{env, fs, path::Path};
use tokio::signal::unix::{SignalKind, signal};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn capture(args: &[String]) -> Result {
    let [path, w, h, lang] = args else {
        return Err("expected directory width height zh|en".into());
    };
    let (w, h) = (w.parse()?, h.parse()?);
    let lang = match lang.as_str() {
        "zh" => UiLanguage::ZhCn,
        "en" => UiLanguage::EnUs,
        _ => return Err("unknown language".into()),
    };
    let dir = Path::new(path);
    fs::create_dir_all(dir)?;
    for skin in Skin::ALL {
        let mut app = Preview::new(skin, lang);
        for page in Page::ALL {
            app.page = page;
            let mut term = Terminal::new(TestBackend::new(w, h))?;
            term.draw(|frame| app.draw(frame))?;
            support::write_cells(dir, &format!("{skin:?}-{page:?}"), term.backend().buffer())?;
        }
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result {
    let args: Vec<_> = env::args().skip(1).collect();
    if let Some((flag, rest)) = args.split_first() {
        if flag == "--capture" {
            return capture(rest);
        }
    }
    let mut modes = args.iter().filter(|s| *s != "--empty");
    let mode = modes.next().map(String::as_str);
    let empty = args.iter().any(|s| s == "--empty");
    let skin = match (mode, modes.next(), empty) {
        (Some("A") | None, None, _) | (Some("baseline"), None, false) => Skin::Obsidian,
        (Some("B"), None, _) => Skin::Aurora,
        (Some("C"), None, _) => Skin::Ember,
        _ => return Err("design_preview [A|B|C] [--empty] | baseline".into()),
    };
    // 同一进程入口下用静态样例对比正式渲染器，避免以真实服务负载对比静态预览。
    let mut app = Preview::new(skin, UiLanguage::ZhCn);
    if empty {
        app.empty();
    }
    let mut baseline = (mode == Some("baseline")).then(|| app.baseline());
    let mut term = signal(SignalKind::terminate())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut guard = TerminalGuard::enter(true)?;
    let mut events = EventStream::new();
    let mut dirty = true;
    loop {
        if dirty {
            guard.terminal_mut().draw(|frame| {
                if let Some(state) = &mut baseline {
                    state.terminal_size = (frame.area().width, frame.area().height);
                    cordtui_tui::render(frame, state, &mut HitMap::new());
                } else {
                    app.draw(frame);
                }
            })?;
        }
        let event = tokio::select! {
            _=term.recv()=>break,
            _=hup.recv()=>break,
            _=interrupt.recv()=>break,
            next=events.next()=>match next {Some(ev)=>ev?,None=>break},
        };
        let old_page = app.page;
        let resize = matches!(event, Event::Resize(..));
        dirty = app.event(event);
        if app.quit {
            break;
        }
        if let Some(state) = &mut baseline {
            dirty = resize || old_page != app.page;
            if old_page != app.page {
                state.reduce(match app.page {
                    Page::Dashboard => Action::SwitchTab(Tab::Dashboard),
                    Page::Proxies => Action::SwitchTab(Tab::Proxies),
                    Page::Profiles => Action::SwitchTab(Tab::Profiles),
                    Page::Requests => Action::SwitchTab(Tab::Requests),
                    Page::Traffic => Action::SwitchTab(Tab::Traffic),
                    Page::Tools => Action::OpenToolsSubpage(ToolsSubpage::Menu),
                    Page::General => Action::OpenToolsSubpage(ToolsSubpage::General),
                });
            }
        }
    }
    Ok(())
}
