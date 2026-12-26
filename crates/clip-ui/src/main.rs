mod card;
mod drawer;
mod quick_look;
mod search_input;
mod settings;
mod stack_panel;
mod syntax;
mod text_editor;
mod theme;
mod tray_hotkey;
mod window_ctrl;

use anyhow::Result;
use clap::Parser;
use clip_core::AppConfig;
use clip_ipc::{IPC_PROTOCOL_VERSION, IpcRequest, IpcResponse, send_request};
use clip_platform::create_paster;
use drawer::{DRAWER_HEIGHT, DrawerView};
use gpui::{
    ActivationPolicy, App, QuitMode, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, prelude::*,
};
use quick_look::QuickLookView;
use search_input::SearchInput;
use settings::SettingsView;
use stack_panel::StackPanelView;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use text_editor::EditClipView;
use tracing::{info, warn};
use tray_hotkey::{SystemSignal, TrayAndHotkey};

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
    let initial_config = load_initial_config(&tokio_handle);

    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            // Run as a macOS accessory utility (no Dock takeover, floats over full-screen Spaces).
            cx.set_activation_policy(ActivationPolicy::Accessory);

            SearchInput::bind_keys(cx);
            DrawerView::bind_keys(cx);
            QuickLookView::bind_keys(cx);
            EditClipView::bind_keys(cx);
            SettingsView::bind_keys(cx);
            StackPanelView::bind_keys(cx);

            let tray_hotkey = match TrayAndHotkey::init(&initial_config.hotkey) {
                Ok(th) => {
                    info!(hotkey = %initial_config.hotkey, "registered global hotkey & system tray");
                    Some(Rc::new(RefCell::new(th)))
                }
                Err(err) => {
                    warn!(?err, "failed to register global hotkey or tray icon");
                    None
                }
            };

            let paster = Rc::new(create_paster());
            let bounds = window_ctrl::compute_drawer_bounds(
                cx,
                DRAWER_HEIGHT,
                initial_config.dock_position,
            );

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
            let drawer_visible = Rc::new(Cell::new(true));
            let smoke_mode = args.smoke_frames.is_some();

            let opening = cx.open_window(options, {
                let tokio_handle = tokio_handle.clone();
                let smoke_frames = args.smoke_frames;
                let drawer_visible = Rc::clone(&drawer_visible);
                let cfg = initial_config.clone();
                let th_for_drawer = tray_hotkey.clone();
                move |window, cx| {
                    window_ctrl::configure_overlay_window(window);
                    if let Some(frames) = smoke_frames {
                        schedule_smoke_exit(window, frames);
                    }
                    cx.new(|cx| {
                        DrawerView::new(
                            tokio_handle,
                            cfg,
                            th_for_drawer,
                            drawer_visible,
                            smoke_mode,
                            window,
                            cx,
                        )
                    })
                }
            });

            let handle_cell_open = Rc::clone(&handle_cell);
            cx.spawn(async move |cx| {
                match opening.await {
                    Ok(handle) => {
                        *handle_cell_open.borrow_mut() = Some(handle);
                        cx.update(|cx| {
                            let _ = handle.update(cx, |view, window, _| {
                                view.set_self_handle(handle);
                                window.activate_window();
                            });
                            window_ctrl::activate_app_native(cx);
                        });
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
                let visible_poll = Rc::clone(&drawer_visible);
                let paster_poll = Rc::clone(&paster);
                cx.spawn(async move |cx| loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    let signals = th.borrow().poll_signals();
                    if signals.is_empty() {
                        continue;
                    }
                    cx.update(|cx| {
                        for sig in signals {
                            match sig {
                                SystemSignal::Quit => cx.quit(),
                                SystemSignal::TogglePause => {
                                    if let Some(handle) = *handle_cell_poll.borrow() {
                                        let _ = handle.update(cx, |view, _, cx| {
                                            view.toggle_pause(cx);
                                        });
                                    }
                                }
                                SystemSignal::OpenSettings => {
                                    if let Some(handle) = *handle_cell_poll.borrow() {
                                        let _ = handle.update(cx, |view, window, cx| {
                                            view.open_settings_window(Some(window), cx);
                                        });
                                        window_ctrl::activate_app_native(cx);
                                    }
                                }
                                SystemSignal::ClearHistory => {
                                    if let Some(handle) = *handle_cell_poll.borrow() {
                                        let _ = handle.update(cx, |view, _, cx| {
                                            view.clear_unpinned_history(cx);
                                        });
                                    }
                                }
                                SystemSignal::ToggleDrawer => {
                                    let Some(handle) = *handle_cell_poll.borrow() else {
                                        continue;
                                    };
                                    if visible_poll.get() {
                                        let _ = handle.update(cx, |view, window, cx| {
                                            view.hide_drawer(true, window, cx);
                                        });
                                    } else {
                                        let prev_app = paster_poll.capture_previous_app();
                                        visible_poll.set(true);
                                        let _ = handle.update(cx, |view, window, cx| {
                                            let dock = view.config().dock_position;
                                            window_ctrl::configure_overlay_window(window);
                                            window_ctrl::reposition_drawer_to_cursor_screen(
                                                window,
                                                DRAWER_HEIGHT,
                                                dock,
                                            );
                                            window.activate_window();
                                            view.on_drawer_shown(prev_app.clone(), window, cx);
                                        });
                                        window_ctrl::activate_app_native(cx);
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

fn load_initial_config(rt: &tokio::runtime::Handle) -> AppConfig {
    if let Ok(IpcResponse::Config(cfg)) = rt.block_on(send_request(&IpcRequest::GetConfig)) {
        return cfg;
    }
    AppConfig::load_default()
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

fn ensure_daemon_running(rt: &tokio::runtime::Handle) {
    match rt.block_on(send_request(&IpcRequest::Ping)) {
        Ok(IpcResponse::Pong {
            protocol_version, ..
        }) if protocol_version == IPC_PROTOCOL_VERSION => {
            return;
        }
        Ok(IpcResponse::Pong {
            protocol_version,
            pid,
            ..
        }) => {
            warn!(
                pid,
                running_version = protocol_version,
                expected_version = IPC_PROTOCOL_VERSION,
                "detected outdated clipd daemon, restarting with current version"
            );
            if protocol_version > 0 {
                let _ = rt.block_on(send_request(&IpcRequest::Shutdown));
            }
            #[cfg(unix)]
            if protocol_version == 0 || !wait_daemon_stopped(rt, 6) {
                terminate_unix_pid(pid);
            }
            let _ = wait_daemon_stopped(rt, 30);
        }
        Ok(_) | Err(_) => {}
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
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(50));
            if let Ok(IpcResponse::Pong {
                protocol_version, ..
            }) = rt.block_on(send_request(&IpcRequest::Ping))
                && protocol_version == IPC_PROTOCOL_VERSION
            {
                return;
            }
        }
    }
}

fn wait_daemon_stopped(rt: &tokio::runtime::Handle, attempts: usize) -> bool {
    for _ in 0..attempts {
        if rt.block_on(send_request(&IpcRequest::Ping)).is_err() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[cfg(unix)]
fn terminate_unix_pid(pid: u32) {
    if pid <= 1 || pid == std::process::id() {
        return;
    }
    const SIGTERM: i32 = 15;
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe {
        let _ = kill(pid as i32, SIGTERM);
    }
}
