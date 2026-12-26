use anyhow::Result;
use clap::Parser;
use clip_core::{AppConfig, ClipKind, PasteStackManager, PrivacyConfig, should_ignore};
use clip_ipc::{
    IPC_PROTOCOL_VERSION, IpcRequest, IpcResponse, default_endpoint_path, read_frame, write_frame,
};
use clip_platform::{
    create_watcher, current_process_rss_kb, extract_app_icon_and_color, recognize_image_text,
};
use clip_store::ClipStore;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::mpsc;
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
    /// Custom config.toml path
    #[arg(long)]
    config: Option<PathBuf>,
}

struct DaemonState {
    store: Mutex<ClipStore>,
    stack: Mutex<PasteStackManager>,
    config_path: PathBuf,
    config: RwLock<AppConfig>,
    privacy: RwLock<PrivacyConfig>,
    paused: AtomicBool,
    ignored_privacy_count: AtomicU64,
    link_tx: mpsc::UnboundedSender<(i64, String)>,
    ocr_tx: mpsc::UnboundedSender<(i64, PathBuf)>,
    icon_backfill_attempted: Mutex<HashSet<String>>,
    shutdown_notify: Arc<tokio::sync::Notify>,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let config_path = args.config.unwrap_or_else(AppConfig::default_path);
    let config = AppConfig::load_from(&config_path);
    let privacy = config.to_privacy_config();

    let store = match args.data_dir {
        Some(dir) => ClipStore::open_in(&dir)?,
        None => ClipStore::open_default()?,
    };
    info!(
        data_dir = %store.data_dir().display(),
        config_path = %config_path.display(),
        clips = store.total_clips().unwrap_or(0),
        rss_kb = current_process_rss_kb(),
        "clipd initialized"
    );

    let (link_tx, mut link_rx) = mpsc::unbounded_channel::<(i64, String)>();
    let (ocr_tx, mut ocr_rx) = mpsc::unbounded_channel::<(i64, PathBuf)>();
    let shutdown_notify = Arc::new(tokio::sync::Notify::new());

    let state = Arc::new(DaemonState {
        store: Mutex::new(store),
        stack: Mutex::new(PasteStackManager::new()),
        config_path,
        config: RwLock::new(config),
        privacy: RwLock::new(privacy),
        paused: AtomicBool::new(false),
        ignored_privacy_count: AtomicU64::new(0),
        link_tx,
        ocr_tx,
        icon_backfill_attempted: Mutex::new(HashSet::new()),
        shutdown_notify: Arc::clone(&shutdown_notify),
    });

    // 启动时为历史记录补齐缺失或低分辨率（旧 48px）的应用图标缓存
    let backfill_jobs: Vec<(String, PathBuf)> = state
        .store
        .lock()
        .ok()
        .and_then(|s| {
            s.distinct_app_ids().ok().map(|ids| {
                ids.into_iter()
                    .map(|id| {
                        let p = s.app_icon_path_for(&id);
                        (id, p)
                    })
                    .collect()
            })
        })
        .unwrap_or_default();
    for (app_id, dest_path) in backfill_jobs {
        let _ = extract_app_icon_and_color(&app_id, None, &dest_path);
    }

    let running = Arc::new(AtomicBool::new(true));

    // Run Tokio IPC server + background retention GC + async link title fetcher on a background
    // thread so the main thread stays free to drive the platform clipboard watcher (required on
    // macOS for CFRunLoopGetMain(), which refreshes AppKit's cached NSWorkspace.frontmostApplication).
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
                // Background periodic retention cleanup & CAS GC (startup + every 30 min)
                let gc_state = Arc::clone(&ipc_state);
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    loop {
                        let (days, max_items) = gc_state
                            .config
                            .read()
                            .map(|c| (c.retention_days, c.max_history_items))
                            .unwrap_or((30, 5000));
                        if (days > 0 || max_items > 0)
                            && let Ok(mut store) = gc_state.store.lock()
                        {
                            match store.enforce_retention(days, max_items) {
                                Ok(rep)
                                    if rep.deleted_clips > 0
                                        || rep.removed_blobs > 0
                                        || rep.removed_thumbs > 0 =>
                                {
                                    info!(
                                        deleted = rep.deleted_clips,
                                        blobs = rep.removed_blobs,
                                        thumbs = rep.removed_thumbs,
                                        freed_bytes = rep.freed_bytes,
                                        "periodic retention & CAS GC completed"
                                    );
                                }
                                Err(err) => warn!(?err, "periodic retention cleanup failed"),
                                _ => {}
                            }
                        }
                        tokio::time::sleep(Duration::from_secs(30 * 60)).await;
                    }
                });

                // Background async webpage title fetcher for newly copied links
                let link_state = Arc::clone(&ipc_state);
                tokio::spawn(async move {
                    while let Some((clip_id, url)) = link_rx.recv().await {
                        let enabled = link_state
                            .config
                            .read()
                            .map(|c| c.fetch_link_metadata)
                            .unwrap_or(true);
                        if !enabled || !is_safe_public_url(&url) {
                            continue;
                        }
                        let st = Arc::clone(&link_state);
                        tokio::spawn(async move {
                            if let Some(title) = fetch_url_title(&url).await
                                && let Ok(mut store) = st.store.lock()
                            {
                                let _ = store.update_link_title(clip_id, &title);
                            }
                        });
                    }
                });

                // Background sequential native OCR worker (Apple Vision on macOS)
                let ocr_state = Arc::clone(&ipc_state);
                tokio::spawn(async move {
                    while let Some((clip_id, img_path)) = ocr_rx.recv().await {
                        let enabled = ocr_state
                            .config
                            .read()
                            .map(|c| c.enable_ocr)
                            .unwrap_or(true);
                        if !enabled {
                            continue;
                        }
                        let ocr_res =
                            tokio::task::spawn_blocking(move || recognize_image_text(&img_path))
                                .await;
                        if let Ok(Ok(text)) = ocr_res
                            && !text.trim().is_empty()
                            && let Ok(mut store) = ocr_state.store.lock()
                        {
                            match store.update_ocr_text(clip_id, &text) {
                                Ok(true) => {
                                    info!(id = clip_id, chars = text.chars().count(), "indexed image OCR text");
                                }
                                Err(err) => warn!(?err, id = clip_id, "failed to store OCR text"),
                                _ => {}
                            }
                        }
                    }
                });

                #[cfg(unix)]
                {
                    run_unix_ipc(
                        ipc_socket.unwrap_or_else(default_endpoint_path),
                        ipc_state,
                        ipc_running_inner,
                    )
                    .await
                }

                #[cfg(windows)]
                {
                    let _ = ipc_socket;
                    run_windows_ipc(ipc_state, ipc_running_inner).await
                }
            });

            ipc_running.store(false, Ordering::Relaxed);
            #[cfg(target_os = "macos")]
            clip_platform::macos::stop_main_run_loop();
            res
        })?;

    run_clipboard_watcher(Arc::clone(&state), Arc::clone(&running));

    running.store(false, Ordering::Relaxed);
    shutdown_notify.notify_waiters();
    let ipc_res = ipc_handle
        .join()
        .map_err(|_| anyhow::anyhow!("clip-ipc thread panicked"))?;
    ipc_res?;
    info!("clipd shutdown cleanly");
    Ok(())
}

fn run_clipboard_watcher(state: Arc<DaemonState>, running: Arc<AtomicBool>) {
    let mut watcher = match create_watcher() {
        Ok(w) => w,
        Err(err) => {
            error!(?err, "failed to initialize platform clipboard watcher");
            return;
        }
    };
    let mut icon_color_cache: HashMap<String, Option<u32>> = HashMap::new();

    while running.load(Ordering::Relaxed) {
        match watcher.poll_or_wait(Duration::from_millis(500)) {
            Ok(Some(mut payload)) => {
                if state.paused.load(Ordering::Relaxed) {
                    continue;
                }
                let rejected = state
                    .privacy
                    .read()
                    .ok()
                    .and_then(|cfg| should_ignore(&payload, &cfg));
                if let Some(reason) = rejected {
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

                // Extract & cache real OS app icon + dominant color once per app_id.
                let app_id = payload.source_app.app_id.clone();
                if !app_id.is_empty() && app_id != "unknown" {
                    let cached_color = if let Some(&c) = icon_color_cache.get(&app_id) {
                        c
                    } else {
                        let dest_path = state
                            .store
                            .lock()
                            .ok()
                            .map(|s| s.app_icon_path_for(&app_id));
                        let extracted = dest_path.as_ref().and_then(|p| {
                            extract_app_icon_and_color(&app_id, payload.source_app.pid, p)
                        });
                        // 仅当磁盘上成功生成图标 PNG 时才写入内存缓存，避免短暂查找失败被永久锁死
                        if dest_path.as_ref().is_some_and(|p| p.exists()) {
                            icon_color_cache.insert(app_id, extracted);
                        }
                        extracted
                    };
                    if let Some(rgb) = cached_color {
                        payload.source_app.accent_color = rgb;
                    }
                }

                let link_candidate = payload.text.clone();
                let mut ocr_job: Option<(i64, PathBuf)> = None;
                let mut stack_item: Option<(i64, String, ClipKind)> = None;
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
                            stack_item = Some((item.id, item.preview_text.clone(), item.kind));
                            if item.kind == ClipKind::Link
                                && item.meta.link_title.is_none()
                                && let Some(url) = link_candidate
                            {
                                let _ = state.link_tx.send((item.id, url.trim().to_string()));
                            } else if item.kind == ClipKind::Image
                                && item.ocr_text.is_none()
                                && let Ok(Some(content)) = store.get_clip_content(item.id)
                                && let Some(img_path) = content.image_path
                            {
                                ocr_job = Some((item.id, PathBuf::from(img_path)));
                            }
                        }
                        Err(err) => warn!(?err, "failed to ingest clipboard item"),
                    }
                }
                if let Some((id, path)) = ocr_job {
                    let _ = state.ocr_tx.send((id, path));
                }
                if let Some((id, preview, kind)) = stack_item
                    && let Ok(mut stack) = state.stack.lock()
                    && stack.is_active()
                {
                    stack.push_clip(id, preview, kind);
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
    info!(socket = %socket_path.display(), protocol = IPC_PROTOCOL_VERSION, "clipd IPC listening");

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
            _ = state.shutdown_notify.notified() => {
                info!("received shutdown signal, stopping clipd");
                running.store(false, Ordering::Relaxed);
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((mut stream, _)) => {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            match read_frame::<_, IpcRequest>(&mut stream).await {
                                Ok(IpcRequest::Shutdown) => {
                                    info!("received IPC Shutdown request, stopping clipd");
                                    let _ = write_frame(&mut stream, &IpcResponse::Ok).await;
                                    st.shutdown_notify.notify_waiters();
                                }
                                Ok(req) => {
                                    let resp = handle_request_async(&st, req).await;
                                    if let Err(err) = write_frame(&mut stream, &resp).await {
                                        error!(?err, "failed to write IPC response");
                                        let _ = write_frame(
                                            &mut stream,
                                            &IpcResponse::Error {
                                                message: format!("IPC response error: {err}"),
                                            },
                                        )
                                        .await;
                                    }
                                }
                                Err(err) => {
                                    warn!(?err, "failed to read IPC request");
                                    let _ = write_frame(
                                        &mut stream,
                                        &IpcResponse::Error {
                                            message: format!("IPC request error: {err}"),
                                        },
                                    )
                                    .await;
                                }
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
) -> Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let pipe_name = r"\\.\pipe\maccy-neo";
    info!(pipe = pipe_name, protocol = IPC_PROTOCOL_VERSION, "clipd IPC listening");

    loop {
        let mut server = ServerOptions::new().create(pipe_name)?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                running.store(false, Ordering::Relaxed);
                break;
            }
            _ = state.shutdown_notify.notified() => {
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
                    match read_frame::<_, IpcRequest>(&mut server).await {
                        Ok(IpcRequest::Shutdown) => {
                            let _ = write_frame(&mut server, &IpcResponse::Ok).await;
                            st.shutdown_notify.notify_waiters();
                        }
                        Ok(req) => {
                            let resp = handle_request_async(&st, req).await;
                            if let Err(err) = write_frame(&mut server, &resp).await {
                                error!(?err, "failed to write IPC response");
                                let _ = write_frame(
                                    &mut server,
                                    &IpcResponse::Error {
                                        message: format!("IPC response error: {err}"),
                                    },
                                )
                                .await;
                            }
                        }
                        Err(err) => {
                            warn!(?err, "failed to read IPC request");
                            let _ = write_frame(
                                &mut server,
                                &IpcResponse::Error {
                                    message: format!("IPC request error: {err}"),
                                },
                            )
                            .await;
                        }
                    }
                });
            }
        }
    }
    Ok(())
}

async fn handle_request_async(state: &Arc<DaemonState>, req: IpcRequest) -> IpcResponse {
    if let IpcRequest::RunOcr { id } = req {
        let img_path = match state.store.lock() {
            Ok(store) => match store.get_clip_content(id) {
                Ok(Some(c)) => {
                    if let Some(existing) = c.ocr_text
                        && !existing.trim().is_empty()
                    {
                        return IpcResponse::OcrText { id, text: existing };
                    }
                    c.image_path.map(PathBuf::from)
                }
                Ok(None) => {
                    return IpcResponse::Error {
                        message: "未找到该图片记录".into(),
                    };
                }
                Err(e) => {
                    return IpcResponse::Error {
                        message: e.to_string(),
                    };
                }
            },
            Err(e) => {
                return IpcResponse::Error {
                    message: e.to_string(),
                };
            }
        };
        let Some(path) = img_path else {
            return IpcResponse::Error {
                message: "该记录不含可识别的图片文件".into(),
            };
        };
        return match tokio::task::spawn_blocking(move || recognize_image_text(&path)).await {
            Ok(Ok(text)) => {
                if !text.trim().is_empty()
                    && let Ok(mut store) = state.store.lock()
                {
                    let _ = store.update_ocr_text(id, &text);
                }
                IpcResponse::OcrText { id, text }
            }
            Ok(Err(e)) => IpcResponse::Error {
                message: format!("OCR 识别失败：{e}"),
            },
            Err(e) => IpcResponse::Error {
                message: format!("OCR 任务异常：{e}"),
            },
        };
    }

    handle_request(state, req)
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
                protocol_version: IPC_PROTOCOL_VERSION,
                pid: std::process::id(),
                rss_kb: current_process_rss_kb(),
                clip_count,
                paused: state.paused.load(Ordering::Relaxed),
                ignored_privacy_count: state.ignored_privacy_count.load(Ordering::Relaxed),
            }
        }
        IpcRequest::Shutdown => IpcResponse::Ok,
        IpcRequest::QueryClips(q) => {
            let query_out = match state.store.lock() {
                Ok(store) => match store.query_clips(&q) {
                    Ok(res) => {
                        let missing: Vec<(String, PathBuf)> = res
                            .items
                            .iter()
                            .filter(|it| {
                                it.source_app_icon.is_none()
                                    && !it.source_app_id.is_empty()
                                    && it.source_app_id != "unknown"
                            })
                            .map(|it| (it.source_app_id.clone(), store.app_icon_path_for(&it.source_app_id)))
                            .collect();
                        Ok((res, missing))
                    }
                    Err(e) => Err(e.to_string()),
                },
                Err(e) => Err(e.to_string()),
            };
            match query_out {
                Ok((mut res, missing)) => {
                    if !missing.is_empty() {
                        let mut resolved: HashMap<String, String> = HashMap::new();
                        for (app_id, dest_path) in missing {
                            if resolved.contains_key(&app_id) {
                                continue;
                            }
                            let should_try = state
                                .icon_backfill_attempted
                                .lock()
                                .map(|mut set| set.insert(app_id.clone()))
                                .unwrap_or(false);
                            if should_try {
                                let _ = extract_app_icon_and_color(&app_id, None, &dest_path);
                            }
                            if dest_path.exists() {
                                resolved.insert(app_id, dest_path.to_string_lossy().to_string());
                            }
                        }
                        if !resolved.is_empty() {
                            for item in &mut res.items {
                                if item.source_app_icon.is_none()
                                    && let Some(path) = resolved.get(&item.source_app_id)
                                {
                                    item.source_app_icon = Some(path.clone());
                                }
                            }
                        }
                    }
                    IpcResponse::Clips(res)
                }
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcRequest::GetClipContent { id } => match state.store.lock() {
            Ok(store) => match store.get_clip_content(id) {
                Ok(content) => IpcResponse::ClipContent { content },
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
        IpcRequest::RenameClip { id, title_alias } => match state.store.lock() {
            Ok(mut store) => match store.rename_clip(id, title_alias.as_deref()) {
                Ok(item) => IpcResponse::Clip {
                    clip: item.map(Box::new),
                },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::EditClipText { id, text } => match state.store.lock() {
            Ok(mut store) => match store.edit_clip_text(id, &text) {
                Ok(item) => IpcResponse::Clip {
                    clip: item.map(Box::new),
                },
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
                Ok(pinboards) => IpcResponse::Pinboards { pinboards },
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
        IpcRequest::UpdatePinboard {
            id,
            name,
            icon,
            color,
        } => match state.store.lock() {
            Ok(store) => match store.update_pinboard(id, &name, &icon, color) {
                Ok(board) => IpcResponse::Pinboard(board),
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::DeletePinboard { id } => match state.store.lock() {
            Ok(store) => match store.delete_pinboard(id) {
                Ok(()) => IpcResponse::Ok,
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
        IpcRequest::ClearHistory { keep_pinned } => match state.store.lock() {
            Ok(mut store) => match store.clear_history(keep_pinned) {
                Ok(report) => IpcResponse::Cleanup(report),
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::GetConfig => match state.config.read() {
            Ok(cfg) => IpcResponse::Config(cfg.clone()),
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::UpdateConfig(new_cfg) => {
            if let Err(err) = new_cfg.save_to(&state.config_path) {
                return IpcResponse::Error {
                    message: format!("保存配置文件失败：{err}"),
                };
            }
            let new_privacy = new_cfg.to_privacy_config();
            if let Ok(mut cfg) = state.config.write() {
                *cfg = new_cfg.clone();
            }
            if let Ok(mut priv_cfg) = state.privacy.write() {
                *priv_cfg = new_privacy;
            }
            IpcResponse::Config(new_cfg)
        }
        IpcRequest::RunCleanup => {
            let (days, max_items) = state
                .config
                .read()
                .map(|c| (c.retention_days, c.max_history_items))
                .unwrap_or((30, 5000));
            match state.store.lock() {
                Ok(mut store) => match store.enforce_retention(days, max_items) {
                    Ok(report) => IpcResponse::Cleanup(report),
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::RunOcr { .. } => IpcResponse::Error {
            message: "handled asynchronously".into(),
        },
        IpcRequest::GetStack => match state.stack.lock() {
            Ok(stack) => IpcResponse::Stack(stack.snapshot()),
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::SetStackActive { active, mode } => match state.stack.lock() {
            Ok(mut stack) => IpcResponse::Stack(stack.set_active(active, mode)),
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::StackPushClips { clip_ids } => {
            let mut items_meta = Vec::with_capacity(clip_ids.len());
            if let Ok(store) = state.store.lock() {
                for id in clip_ids {
                    if let Ok(Some(clip)) = store.get_clip_item(id) {
                        items_meta.push((clip.id, clip.preview_text, clip.kind));
                    }
                }
            }
            match state.stack.lock() {
                Ok(mut stack) => {
                    for (id, preview, kind) in items_meta {
                        stack.push_clip(id, preview, kind);
                    }
                    IpcResponse::Stack(stack.snapshot())
                }
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::StackSplitText { text } => match state.stack.lock() {
            Ok(mut stack) => {
                let (_added, snap) = stack.push_split_lines(&text);
                IpcResponse::Stack(snap)
            }
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::StackPopNext => match state.stack.lock() {
            Ok(mut stack) => {
                let (entry, snap) = stack.pop_next();
                IpcResponse::StackPopped { entry, state: snap }
            }
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::StackPopAt { index } => match state.stack.lock() {
            Ok(mut stack) => {
                let (entry, snap) = stack.pop_at(index);
                IpcResponse::StackPopped { entry, state: snap }
            }
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::StackRemoveAt { index } => match state.stack.lock() {
            Ok(mut stack) => IpcResponse::Stack(stack.remove_at(index)),
            Err(e) => IpcResponse::Error {
                message: e.to_string(),
            },
        },
        IpcRequest::StackClear => match state.stack.lock() {
            Ok(mut stack) => IpcResponse::Stack(stack.clear()),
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

fn is_safe_public_url(url: &str) -> bool {
    let rest = match url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    {
        Some(r) => r,
        None => return false,
    };
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host_port
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty()
        || !host.contains('.')
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.starts_with('[')
    {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>()
        && (ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified())
    {
        return false;
    }
    true
}

async fn fetch_url_title(url: &str) -> Option<String> {
    let url_owned = url.to_string();
    let curl_bin = if cfg!(target_os = "macos") {
        "/usr/bin/curl"
    } else {
        "curl"
    };
    let out = tokio::task::spawn_blocking(move || {
        std::process::Command::new(curl_bin)
            .args([
                "-sSL",
                "--max-time",
                "4",
                "--connect-timeout",
                "2",
                "--range",
                "0-65535",
                "-A",
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36",
                "--",
                &url_owned,
            ])
            .output()
    })
    .await
    .ok()?
    .ok()?;
    if !out.status.success() && out.stdout.is_empty() {
        return None;
    }
    let body = String::from_utf8_lossy(&out.stdout);
    extract_html_title(&body)
}

fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open_pos = lower.find("<title")?;
    let after_open = &html[open_pos..];
    let gt_rel = after_open.find('>')?;
    let content_start = open_pos + gt_rel + 1;
    let close_rel = lower[content_start..].find("</title>")?;
    let raw_title = &html[content_start..content_start + close_rel];

    let decoded = decode_html_entities(raw_title);
    let collapsed: String = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let truncated: String = collapsed.chars().take(120).collect();
    Some(truncated)
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        if let Some(semi) = rest.find(';')
            && semi <= 10
        {
            let entity = &rest[1..semi];
            let replacement = match entity {
                "amp" => Some("&".to_string()),
                "lt" => Some("<".to_string()),
                "gt" => Some(">".to_string()),
                "quot" => Some("\"".to_string()),
                "apos" | "#39" => Some("'".to_string()),
                "nbsp" => Some(" ".to_string()),
                s if s.starts_with("#x") || s.starts_with("#X") => u32::from_str_radix(&s[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                s if s.starts_with('#') => s[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                _ => None,
            };
            if let Some(rep) = replacement {
                out.push_str(&rep);
                rest = &rest[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_html_titles_and_filters_private_urls() {
        let html = r#"<html><head><TITLE lang="zh">  GitHub &amp; Rust &#8212; Maccy-Neo  </title></head></html>"#;
        assert_eq!(
            extract_html_title(html).as_deref(),
            Some("GitHub & Rust — Maccy-Neo")
        );

        assert!(is_safe_public_url("https://github.com/dtcjf/maccy-neo"));
        assert!(!is_safe_public_url("http://localhost:8080/secret"));
        assert!(!is_safe_public_url("http://127.0.0.1:3000/admin"));
        assert!(!is_safe_public_url("http://192.168.1.1/"));
        assert!(!is_safe_public_url("file:///etc/passwd"));
    }
}
