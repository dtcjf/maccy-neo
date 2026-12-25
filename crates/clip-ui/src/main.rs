mod card;
mod drawer;
mod search_input;
mod tray_hotkey;

use anyhow::Result;
use clap::Parser;
use clip_ipc::{IpcRequest, send_request};
use clip_platform::create_paster;
use drawer::DrawerView;
use gpui::{
    App, Bounds, QuitMode, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, point, prelude::*, px, size,
};
use search_input::SearchInput;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use tracing::{info, warn};
use tray_hotkey::{SystemSignal, TrayAndHotkey};

const DRAWER_HEIGHT: f32 = 330.0;

#[derive(Parser, Debug)]
#[command(name = "clip-ui", about = "Maccy-Neo GPUI visual clipboard shelf")]
struct Args {
    /// Automatically exit after rendering N frames (for headless/automated smoke verification)
    #[arg(long)]
    smoke_frames: Option<u32>,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();

    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let tokio_handle = tokio_rt.handle().clone();

    ensure_daemon_running(&tokio_handle);

    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            SearchInput::bind_keys(cx);
            DrawerView::bind_keys(cx);

            let tray_hotkey = match TrayAndHotkey::init() {
                Ok(th) => {
                    info!("registered global hotkey & system tray");
                    Some(Rc::new(th))
                }
                Err(err) => {
                    warn!(?err, "failed to register global hotkey or tray icon");
                    None
                }
            };

            let paster = Rc::new(create_paster());
            let bounds = compute_bottom_drawer_bounds(cx);

            let options = WindowOptions {
                kind: WindowKind::PopUp,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_background: WindowBackgroundAppearance::Blurred,
                titlebar: None,
                focus: true,
                show: true,
                ..Default::default()
            };

            let handle_cell: Rc<RefCell<Option<WindowHandle<DrawerView>>>> =
                Rc::new(RefCell::new(None));
            let visible_cell = Rc::new(RefCell::new(true));

            let opening = cx.open_window(options, {
                let tokio_handle = tokio_handle.clone();
                let smoke_frames = args.smoke_frames;
                move |window, cx| {
                    if let Some(frames) = smoke_frames {
                        schedule_smoke_exit(window, frames);
                    }
                    cx.new(|cx| DrawerView::new(tokio_handle, window, cx))
                }
            });

            let handle_cell_open = Rc::clone(&handle_cell);
            cx.spawn(async move |cx| {
                match opening.await {
                    Ok(handle) => {
                        *handle_cell_open.borrow_mut() = Some(handle);
                        cx.update(|cx| cx.activate(true));
                    }
                    Err(err) => {
                        warn!(?err, "failed to open GPUI drawer window");
                        cx.update(|cx| cx.quit());
                    }
                }
            })
            .detach();

            // Poll global hotkey & tray menu signals on foreground executor
            if let Some(th) = tray_hotkey {
                let handle_cell_poll = Rc::clone(&handle_cell);
                let visible_poll = Rc::clone(&visible_cell);
                let paster_poll = Rc::clone(&paster);
                cx.spawn(async move |cx| loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    let signals = th.poll_signals();
                    if signals.is_empty() {
                        continue;
                    }
                    cx.update(|cx| {
                        for sig in signals {
                            match sig {
                                SystemSignal::Quit => cx.quit(),
                                SystemSignal::ToggleDrawer => {
                                    let is_visible = *visible_poll.borrow();
                                    if is_visible {
                                        *visible_poll.borrow_mut() = false;
                                        cx.hide();
                                    } else {
                                        let prev_app = paster_poll.capture_previous_app();
                                        *visible_poll.borrow_mut() = true;
                                        cx.activate(true);
                                        if let Some(handle) = *handle_cell_poll.borrow() {
                                            let _ = handle.update(cx, |view, window, cx| {
                                                window.activate_window();
                                                view.on_drawer_shown(prev_app.clone(), window, cx);
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    });
                })
                .detach();
            }
        });

    Ok(())
}

fn schedule_smoke_exit(window: &mut gpui::Window, remaining: u32) {
    window.on_next_frame(move |window, cx| {
        if remaining <= 1 {
            info!("GPUI smoke frames rendered cleanly, exiting");
            cx.quit();
        } else {
            schedule_smoke_exit(window, remaining - 1);
            window.refresh();
        }
    });
}

fn compute_bottom_drawer_bounds(cx: &App) -> Bounds<gpui::Pixels> {
    if let Some(display) = cx.primary_display() {
        let db = display.bounds();
        let h = px(DRAWER_HEIGHT);
        let y = db.origin.y + db.size.height - h;
        return Bounds::new(point(db.origin.x, y), size(db.size.width, h));
    }
    Bounds::new(point(px(0.0), px(600.0)), size(px(1440.0), px(DRAWER_HEIGHT)))
}

fn ensure_daemon_running(rt: &tokio::runtime::Handle) {
    if rt.block_on(send_request(&IpcRequest::Ping)).is_ok() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let daemon_name = if cfg!(windows) { "clipd.exe" } else { "clipd" };
    let daemon_path = dir.join(daemon_name);
    if daemon_path.exists() {
        info!(path = %daemon_path.display(), "auto-spawning sibling clipd daemon");
        let _ = std::process::Command::new(daemon_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        std::thread::sleep(Duration::from_millis(200));
    }
}
