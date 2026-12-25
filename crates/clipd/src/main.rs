use anyhow::Result;
use clap::Parser;
use clip_core::{PrivacyConfig, should_ignore};
use clip_ipc::{IpcRequest, IpcResponse, default_endpoint_path, read_frame, write_frame};
use clip_platform::{create_watcher, current_process_rss_kb};
use clip_store::ClipStore;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{error, info, warn};

#[derive(Parser, Debug)]
#[command(name = "clipd", about = "Maccy-Neo lightweight background clipboard daemon")]
struct Args {
    /// Custom data directory (defaults to OS local data dir)
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Custom IPC socket path (Unix)
    #[arg(long)]
    socket: Option<PathBuf>,
}

struct DaemonState {
    store: Mutex<ClipStore>,
    paused: AtomicBool,
    ignored_privacy_count: AtomicU64,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let store = match args.data_dir {
        Some(dir) => ClipStore::open_in(&dir)?,
        None => ClipStore::open_default()?,
    };
    info!(
        data_dir = %store.data_dir().display(),
        clips = store.total_clips().unwrap_or(0),
        rss_kb = current_process_rss_kb(),
        "clipd initialized"
    );

    let state = Arc::new(DaemonState {
        store: Mutex::new(store),
        paused: AtomicBool::new(false),
        ignored_privacy_count: AtomicU64::new(0),
    });

    let running = Arc::new(AtomicBool::new(true));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    // Run Tokio IPC server on a background thread so the main thread stays free to
    // drive the platform clipboard watcher (required on macOS for CFRunLoopGetMain(),
    // which refreshes AppKit's cached NSWorkspace.frontmostApplication).
    let ipc_state = Arc::clone(&state);
    let ipc_running = Arc::clone(&running);
    let ipc_socket = args.socket;
    let ipc_handle = std::thread::Builder::new()
        .name("clip-ipc".into())
        .spawn(move || -> Result<()> {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;

            let ipc_running_inner = Arc::clone(&ipc_running);
            let res = rt.block_on(async move {
                #[cfg(unix)]
                {
                    run_unix_ipc(
                        ipc_socket.unwrap_or_else(default_endpoint_path),
                        ipc_state,
                        ipc_running_inner,
                        shutdown_rx,
                    )
                    .await
                }

                #[cfg(windows)]
                {
                    let _ = ipc_socket;
                    run_windows_ipc(ipc_state, ipc_running_inner, shutdown_rx).await
                }
            });

            ipc_running.store(false, Ordering::Relaxed);
            #[cfg(target_os = "macos")]
            clip_platform::macos::stop_main_run_loop();
            res
        })?;

    run_clipboard_watcher(Arc::clone(&state), Arc::clone(&running));

    running.store(false, Ordering::Relaxed);
    let _ = shutdown_tx.send(());
    let ipc_res = ipc_handle
        .join()
        .map_err(|_| anyhow::anyhow!("clip-ipc thread panicked"))?;
    ipc_res?;
    info!("clipd shutdown cleanly");
    Ok(())
}

fn run_clipboard_watcher(state: Arc<DaemonState>, running: Arc<AtomicBool>) {
    let privacy = PrivacyConfig::default();
    let mut watcher = match create_watcher() {
        Ok(w) => w,
        Err(err) => {
            error!(?err, "failed to initialize platform clipboard watcher");
            return;
        }
    };
    while running.load(Ordering::Relaxed) {
        match watcher.poll_or_wait(Duration::from_millis(500)) {
            Ok(Some(payload)) => {
                if state.paused.load(Ordering::Relaxed) {
                    continue;
                }
                if let Some(reason) = should_ignore(&payload, &privacy) {
                    if !matches!(reason, clip_core::PrivacyRejection::EmptyPayload) {
                        state.ignored_privacy_count.fetch_add(1, Ordering::Relaxed);
                        info!(
                            ?reason,
                            app = %payload.source_app.app_name,
                            "privacy filter blocked clipboard capture"
                        );
                    }
                    continue;
                }
                if let Ok(mut store) = state.store.lock() {
                    match store.ingest(&payload) {
                        Ok(item) => {
                            info!(
                                id = item.id,
                                kind = item.kind.as_str(),
                                app = %item.source_app_name,
                                bytes = item.byte_size,
                                "captured clipboard item"
                            );
                        }
                        Err(err) => warn!(?err, "failed to ingest clipboard item"),
                    }
                }
            }
            Ok(None) => {}
            Err(err) => {
                warn!(?err, "clipboard watcher error");
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

#[cfg(unix)]
async fn run_unix_ipc(
    socket_path: PathBuf,
    state: Arc<DaemonState>,
    running: Arc<AtomicBool>,
    mut shutdown_rx: tokio::sync::oneshot::Receiver<()>,
) -> Result<()> {
    use tokio::net::UnixListener;
    use tokio::signal::unix::{SignalKind, signal};

    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if socket_path.exists() {
        let _ = std::fs::remove_file(&socket_path);
    }

    let listener = UnixListener::bind(&socket_path)?;
    let mut sigterm = signal(SignalKind::terminate())?;
    info!(socket = %socket_path.display(), "clipd IPC listening");

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("received Ctrl-C, stopping clipd");
                running.store(false, Ordering::Relaxed);
                break;
            }
            _ = sigterm.recv() => {
                info!("received SIGTERM, stopping clipd");
                running.store(false, Ordering::Relaxed);
                break;
            }
            _ = &mut shutdown_rx => {
                info!("received internal shutdown signal, stopping clipd");
                running.store(false, Ordering::Relaxed);
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((mut stream, _)) => {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            match read_frame::<_, IpcRequest>(&mut stream).await {
                                Ok(req) => {
                                    let resp = handle_request(&st, req);
                                    if let Err(err) = write_frame(&mut stream, &resp).await {
                                        warn!(?err, "failed to write IPC response");
                                    }
                                }
                                Err(err) => warn!(?err, "failed to read IPC request"),
                            }
                        });
                    }
                    Err(err) => warn!(?err, "IPC accept error"),
                }
            }
        }
    }

    let _ = std::fs::remove_file(&socket_path);
    Ok(())
}

#[cfg(windows)]
async fn run_windows_ipc(
    state: Arc<DaemonState>,
    running: Arc<AtomicBool>,
    mut shutdown_rx: tokio::sync::oneshot::Receiver<()>,
) -> Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let pipe_name = r"\\.\pipe\maccy-neo";
    info!(pipe = pipe_name, "clipd IPC listening");

    loop {
        let mut server = ServerOptions::new().create(pipe_name)?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                running.store(false, Ordering::Relaxed);
                break;
            }
            _ = &mut shutdown_rx => {
                running.store(false, Ordering::Relaxed);
                break;
            }
            res = server.connect() => {
                if let Err(err) = res {
                    warn!(?err, "named pipe connect error");
                    continue;
                }
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    if let Ok(req) = read_frame::<_, IpcRequest>(&mut server).await {
                        let resp = handle_request(&st, req);
                        let _ = write_frame(&mut server, &resp).await;
                    }
                });
            }
        }
    }
    Ok(())
}

fn handle_request(state: &DaemonState, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => {
            let clip_count = state
                .store
                .lock()
                .ok()
                .and_then(|s| s.total_clips().ok())
                .unwrap_or(0);
            IpcResponse::Pong {
                pid: std::process::id(),
                rss_kb: current_process_rss_kb(),
                clip_count,
                paused: state.paused.load(Ordering::Relaxed),
                ignored_privacy_count: state.ignored_privacy_count.load(Ordering::Relaxed),
            }
        }
        IpcRequest::QueryClips(q) => match state.store.lock() {
            Ok(store) => match store.query_clips(&q) {
                Ok(res) => IpcResponse::Clips(res),
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::GetClipContent { id } => match state.store.lock() {
            Ok(store) => match store.get_clip_content(id) {
                Ok(c) => IpcResponse::ClipContent(c),
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::TouchClip { id } => match state.store.lock() {
            Ok(store) => match store.touch_clip(id) {
                Ok(()) => IpcResponse::Ok,
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::DeleteClip { id } => match state.store.lock() {
            Ok(mut store) => match store.delete_clip(id) {
                Ok(()) => IpcResponse::Ok,
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::ListPinboards => match state.store.lock() {
            Ok(store) => match store.list_pinboards() {
                Ok(boards) => IpcResponse::Pinboards(boards),
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::CreatePinboard { name, icon, color } => match state.store.lock() {
            Ok(store) => match store.create_pinboard(&name, &icon, color) {
                Ok(board) => IpcResponse::Pinboard(board),
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::TogglePinboard {
            clip_id,
            pinboard_id,
        } => match state.store.lock() {
            Ok(store) => match store.toggle_pinboard(clip_id, pinboard_id) {
                Ok(pinned) => IpcResponse::PinnedState { pinned },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::SetPaused { paused } => {
            state.paused.store(paused, Ordering::Relaxed);
            IpcResponse::Ok
        }
        IpcRequest::SeedMockData { count } => match state.store.lock() {
            Ok(mut store) => match store.seed_mock_items(count) {
                Ok(elapsed_ms) => IpcResponse::Seeded { count, elapsed_ms },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
    }
}
