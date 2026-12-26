use crate::card::{CARD_GAP, CARD_STRIDE, render_clip_card};
use crate::quick_look::QuickLookView;
use crate::search_input::{SearchInput, SearchInputEvent};
use crate::window_ctrl;
use clip_core::{
    ActiveAppInfo, ClipItem, ClipKind, PasteOutcome, PastePayload, Pinboard, SearchQuery,
};
use clip_ipc::{IpcRequest, IpcResponse, send_request};
use clip_platform::{AutoPaster, create_paster};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, Pixels,
    Point, ScrollEvent, ScrollHandle, SharedString, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, actions,
    div, point, prelude::*, px, rgb, rgba,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

pub const DRAWER_HEIGHT: f32 = 330.0;
const PAGE_SIZE: usize = 60;
const CONTEXT_MENU_WIDTH: f32 = 216.0;

actions!(
    drawer,
    [
        SelectPrev,
        SelectNext,
        ConfirmPaste,
        ConfirmPlainPaste,
        CopySelected,
        CloseDrawer,
        TogglePinSelected,
        DeleteSelected,
        NextPinboard,
        PrevPinboard,
        ToggleQuickLook,
        OpenContextMenuAction,
        QuickPaste1,
        QuickPaste2,
        QuickPaste3,
        QuickPaste4,
        QuickPaste5,
        QuickPaste6,
        QuickPaste7,
        QuickPaste8,
        QuickPaste9,
        PlainQuickPaste1,
        PlainQuickPaste2,
        PlainQuickPaste3,
        PlainQuickPaste4,
        PlainQuickPaste5,
        PlainQuickPaste6,
        PlainQuickPaste7,
        PlainQuickPaste8,
        PlainQuickPaste9,
    ]
);

#[derive(Debug, Clone)]
struct ContextMenuState {
    item_idx: usize,
    anchor: Point<Pixels>,
}

pub struct DrawerView {
    focus_handle: FocusHandle,
    search_input: Entity<SearchInput>,
    _search_sub: Subscription,
    _activation_sub: Subscription,
    scroll_handle: ScrollHandle,
    paster: Arc<dyn AutoPaster>,
    tokio_handle: tokio::runtime::Handle,

    drawer_visible: Rc<Cell<bool>>,
    smoke_mode: bool,
    self_handle: Option<WindowHandle<DrawerView>>,
    quick_look_window: Option<WindowHandle<QuickLookView>>,

    previous_app: Option<ActiveAppInfo>,
    pinboards: Vec<Pinboard>,
    active_pinboard: Option<i64>,
    items: Vec<ClipItem>,
    total_count: usize,
    last_query_ms: f64,
    daemon_rss_kb: u64,
    daemon_paused: bool,
    privacy_blocked: u64,
    daemon_connected: bool,

    has_more: bool,
    loading_more: bool,
    query_generation: u64,

    selected_idx: usize,
    context_menu: Option<ContextMenuState>,
    status_toast: Option<String>,
}

impl DrawerView {
    pub fn bind_keys(cx: &mut App) {
        cx.bind_keys([
            KeyBinding::new("left", SelectPrev, Some("Drawer")),
            KeyBinding::new("right", SelectNext, Some("Drawer")),
            KeyBinding::new("ctrl-h", SelectPrev, Some("Drawer")),
            KeyBinding::new("ctrl-l", SelectNext, Some("Drawer")),
            KeyBinding::new("enter", ConfirmPaste, Some("Drawer")),
            KeyBinding::new("shift-enter", ConfirmPlainPaste, Some("Drawer")),
            KeyBinding::new("escape", CloseDrawer, Some("Drawer")),
            KeyBinding::new("tab", OpenContextMenuAction, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-k", OpenContextMenuAction, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-k", OpenContextMenuAction, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-c", CopySelected, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-c", CopySelected, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-p", TogglePinSelected, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-p", TogglePinSelected, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-backspace", DeleteSelected, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-delete", DeleteSelected, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-[", PrevPinboard, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-[", PrevPinboard, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-]", NextPinboard, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-]", NextPinboard, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-y", ToggleQuickLook, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-y", ToggleQuickLook, Some("Drawer")),
            // Cmd/Ctrl + 1..9 instant paste
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-1", QuickPaste1, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-2", QuickPaste2, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-3", QuickPaste3, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-4", QuickPaste4, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-5", QuickPaste5, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-6", QuickPaste6, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-7", QuickPaste7, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-8", QuickPaste8, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-9", QuickPaste9, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-1", QuickPaste1, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-2", QuickPaste2, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-3", QuickPaste3, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-4", QuickPaste4, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-5", QuickPaste5, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-6", QuickPaste6, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-7", QuickPaste7, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-8", QuickPaste8, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-9", QuickPaste9, Some("Drawer")),
            // Shift + Cmd/Ctrl + 1..9 instant plain-text paste
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-1", PlainQuickPaste1, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-2", PlainQuickPaste2, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-3", PlainQuickPaste3, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-4", PlainQuickPaste4, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-5", PlainQuickPaste5, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-6", PlainQuickPaste6, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-7", PlainQuickPaste7, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-8", PlainQuickPaste8, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-9", PlainQuickPaste9, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-1", PlainQuickPaste1, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-2", PlainQuickPaste2, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-3", PlainQuickPaste3, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-4", PlainQuickPaste4, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-5", PlainQuickPaste5, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-6", PlainQuickPaste6, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-7", PlainQuickPaste7, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-8", PlainQuickPaste8, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-9", PlainQuickPaste9, Some("Drawer")),
        ]);
    }

    pub fn new(
        tokio_handle: tokio::runtime::Handle,
        drawer_visible: Rc<Cell<bool>>,
        smoke_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            SearchInput::new(
                "搜索剪贴板（支持中文、拼音首字母、type:code / app:vscode）…",
                cx,
            )
        });
        let search_sub =
            cx.subscribe_in(&search_input, window, |this, _, event, window, cx| match event {
                SearchInputEvent::Changed => {
                    this.selected_idx = 0;
                    this.context_menu = None;
                    this.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                    this.refresh_clips(cx);
                }
                SearchInputEvent::ToggleQuickLook => {
                    this.open_or_toggle_quick_look(window, cx);
                }
            });

        // Auto-hide drawer when user clicks outside into another application (unless Quick Look is active).
        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if this.smoke_mode || !this.drawer_visible.get() || window.is_window_active() {
                return;
            }
            let drawer_win_handle = window.window_handle();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(90))
                    .await;
                cx.update(|cx| {
                    let drawer_active = drawer_win_handle
                        .update(cx, |_, w, _| w.is_window_active())
                        .unwrap_or(false);
                    if drawer_active {
                        return;
                    }
                    let ql_active = this
                        .read_with(cx, |view, _| view.quick_look_window)
                        .ok()
                        .flatten()
                        .and_then(|ql| ql.update(cx, |_, w, _| w.is_window_active()).ok())
                        .unwrap_or(false);
                    if ql_active {
                        return;
                    }
                    let _ = drawer_win_handle.update(cx, |_, drawer_win, cx| {
                        let _ = this.update(cx, |view, cx| {
                            if view.drawer_visible.get() {
                                view.hide_drawer(false, drawer_win, cx);
                            }
                        });
                    });
                });
            })
            .detach();
        });

        let focus_handle = cx.focus_handle();
        window.focus(&search_input.read(cx).focus_handle(cx), cx);

        let mut view = Self {
            focus_handle,
            search_input,
            _search_sub: search_sub,
            _activation_sub: activation_sub,
            scroll_handle: ScrollHandle::new(),
            paster: Arc::from(create_paster()),
            tokio_handle,
            drawer_visible,
            smoke_mode,
            self_handle: None,
            quick_look_window: None,
            previous_app: None,
            pinboards: Vec::new(),
            active_pinboard: None,
            items: Vec::new(),
            total_count: 0,
            last_query_ms: 0.0,
            daemon_rss_kb: 0,
            daemon_paused: false,
            privacy_blocked: 0,
            daemon_connected: false,
            has_more: true,
            loading_more: false,
            query_generation: 0,
            selected_idx: 0,
            context_menu: None,
            status_toast: None,
        };
        view.refresh_all(cx);
        view
    }

    pub fn set_self_handle(&mut self, handle: WindowHandle<DrawerView>) {
        self.self_handle = Some(handle);
    }

    pub fn on_drawer_shown(
        &mut self,
        prev_app: Option<ActiveAppInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.previous_app = prev_app;
        self.close_quick_look(false, None, cx);
        self.context_menu = None;
        self.status_toast = None;
        self.selected_idx = 0;
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.search_input
            .update(cx, |input, cx| input.clear(window, cx));
        window.focus(&self.search_input.read(cx).focus_handle(cx), cx);
        self.refresh_all(cx);
    }

    pub fn hide_drawer(
        &mut self,
        restore_previous_app: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_quick_look(false, None, cx);
        self.context_menu = None;
        self.drawer_visible.set(false);
        window_ctrl::hide_window_native(window);
        if restore_previous_app {
            cx.hide();
        }
        cx.notify();
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_ping_and_pinboards(cx);
        self.refresh_clips(cx);
    }

    fn refresh_ping_and_pinboards(&mut self, cx: &mut Context<Self>) {
        let rt = self.tokio_handle.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let ping = rt.block_on(send_request(&IpcRequest::Ping));
                    let boards = rt.block_on(send_request(&IpcRequest::ListPinboards));
                    (ping, boards)
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                match result.0 {
                    Ok(IpcResponse::Pong {
                        rss_kb,
                        clip_count,
                        paused,
                        ignored_privacy_count,
                        ..
                    }) => {
                        view.daemon_connected = true;
                        view.daemon_rss_kb = rss_kb;
                        view.total_count = clip_count;
                        view.daemon_paused = paused;
                        view.privacy_blocked = ignored_privacy_count;
                    }
                    _ => {
                        view.daemon_connected = false;
                    }
                }
                if let Ok(IpcResponse::Pinboards(boards)) = result.1 {
                    view.pinboards = boards;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_clips(&mut self, cx: &mut Context<Self>) {
        self.query_generation = self.query_generation.wrapping_add(1);
        let generation = self.query_generation;
        self.loading_more = false;
        self.has_more = true;

        let query = self.search_input.read(cx).text().to_string();
        let pinboard_id = self.active_pinboard;
        let rt = self.tokio_handle.clone();

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::QueryClips(SearchQuery {
                        query,
                        pinboard_id,
                        limit: PAGE_SIZE,
                        offset: 0,
                    })))
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                if view.query_generation != generation {
                    return;
                }
                match resp {
                    Ok(IpcResponse::Clips(res)) => {
                        view.daemon_connected = true;
                        view.has_more = res.items.len() >= PAGE_SIZE;
                        view.items = res.items;
                        view.total_count = res.total_count;
                        view.last_query_ms = res.query_ms;
                        if view.selected_idx >= view.items.len() {
                            view.selected_idx = view.items.len().saturating_sub(1);
                        }
                        view.sync_quick_look_item(cx);
                        cx.notify();
                    }
                    Err(err) => {
                        view.daemon_connected = false;
                        view.has_more = false;
                        view.status_toast = Some(format!("未连接 clipd：{err}"));
                        cx.notify();
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    fn maybe_load_more(&mut self, near_index: usize, cx: &mut Context<Self>) {
        if !self.has_more || self.loading_more {
            return;
        }
        if near_index.saturating_add(14) < self.items.len() {
            return;
        }
        self.loading_more = true;
        let generation = self.query_generation;
        let offset = self.items.len();
        let query = self.search_input.read(cx).text().to_string();
        let pinboard_id = self.active_pinboard;
        let rt = self.tokio_handle.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::QueryClips(SearchQuery {
                        query,
                        pinboard_id,
                        limit: PAGE_SIZE,
                        offset,
                    })))
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                if view.query_generation != generation {
                    return;
                }
                view.loading_more = false;
                if let Ok(IpcResponse::Clips(res)) = resp {
                    view.total_count = res.total_count;
                    if res.items.len() < PAGE_SIZE {
                        view.has_more = false;
                    }
                    let existing: HashSet<i64> = view.items.iter().map(|i| i.id).collect();
                    let mut appended = 0usize;
                    for item in res.items {
                        if !existing.contains(&item.id) {
                            view.items.push(item);
                            appended += 1;
                        }
                    }
                    if appended == 0 {
                        view.has_more = false;
                    }
                } else {
                    view.has_more = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        self.context_menu = None;
        self.selected_idx = idx.min(self.items.len() - 1);
        self.ensure_selected_visible(window);
        self.maybe_load_more(self.selected_idx, cx);
        self.sync_quick_look_item(cx);
        cx.notify();
    }

    pub fn step_selection(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let next = if delta < 0 {
            self.selected_idx.saturating_sub((-delta) as usize)
        } else {
            (self.selected_idx + delta as usize).min(self.items.len() - 1)
        };
        if next != self.selected_idx {
            self.selected_idx = next;
            self.context_menu = None;
            self.ensure_selected_visible(window);
            self.maybe_load_more(self.selected_idx, cx);
            self.sync_quick_look_item(cx);
            cx.notify();
        }
    }

    pub fn open_context_menu(
        &mut self,
        idx: usize,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx >= self.items.len() {
            return;
        }
        self.selected_idx = idx;
        self.ensure_selected_visible(window);
        self.sync_quick_look_item(cx);
        self.context_menu = Some(ContextMenuState {
            item_idx: idx,
            anchor,
        });
        cx.notify();
    }

    fn open_context_menu_for_selected(
        &mut self,
        _: &OpenContextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.context_menu.is_some() {
            self.context_menu = None;
            cx.notify();
            return;
        }
        if self.items.is_empty() {
            return;
        }
        self.ensure_selected_visible(window);
        let scroll_x: f32 = (-self.scroll_handle.offset().x).into();
        let card_x = 18.0 + (self.selected_idx as f32) * CARD_STRIDE - scroll_x + 36.0;
        self.context_menu = Some(ContextMenuState {
            item_idx: self.selected_idx,
            anchor: point(px(card_x), px(72.0)),
        });
        cx.notify();
    }

    fn ensure_selected_visible(&self, window: &Window) {
        let viewport_w: f32 = f32::from(window.viewport_size().width).max(600.0) - 36.0;
        let card_left = (self.selected_idx as f32) * CARD_STRIDE;
        let current_scroll_x: f32 = (-self.scroll_handle.offset().x).into();
        if card_left < current_scroll_x {
            self.scroll_handle.set_offset(point(px(-card_left), px(0.0)));
        } else if card_left + CARD_STRIDE > current_scroll_x + viewport_w {
            let target = (card_left + CARD_STRIDE - viewport_w).max(0.0);
            self.scroll_handle.set_offset(point(px(-target), px(0.0)));
        }
    }

    fn select_prev(&mut self, _: &SelectPrev, window: &mut Window, cx: &mut Context<Self>) {
        self.step_selection(-1, window, cx);
    }

    fn select_next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step_selection(1, window, cx);
    }

    fn confirm_paste(&mut self, _: &ConfirmPaste, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.read(cx).is_composing_ime() {
            return;
        }
        self.paste_selected(false, window, cx);
    }

    fn confirm_plain_paste(
        &mut self,
        _: &ConfirmPlainPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste_selected(true, window, cx);
    }

    fn copy_selected_action(
        &mut self,
        _: &CopySelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_selected_only(false, window, cx);
    }

    fn quick_paste_slot(
        &mut self,
        slot: usize,
        plain_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if slot < self.items.len() {
            self.selected_idx = slot;
            self.paste_selected(plain_text, window, cx);
        }
    }

    pub fn paste_selected(
        &mut self,
        plain_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        let rt = self.tokio_handle.clone();
        let paster = Arc::clone(&self.paster);
        let prev_app = self.previous_app.clone();

        self.hide_drawer(true, window, cx);

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let resp =
                        rt.block_on(send_request(&IpcRequest::GetClipContent { id: item.id }))?;
                    let content = match resp {
                        IpcResponse::ClipContent(Some(c)) => c,
                        _ => anyhow::bail!("clip content not found"),
                    };
                    let _ = rt.block_on(send_request(&IpcRequest::TouchClip { id: item.id }));

                    let text_payload = if item.kind == ClipKind::Image && !plain_text {
                        content.text
                    } else {
                        content.text.or_else(|| Some(item.preview_text.clone()))
                    };

                    let payload = PastePayload {
                        text: text_payload,
                        html: content.html,
                        rtf: content.rtf,
                        image_path: content.image_path,
                        files: content.files,
                        plain_text_only: plain_text,
                    };
                    paster.write_clipboard(&payload)?;
                    paster.restore_and_paste(prev_app.as_ref(), plain_text)
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                match outcome {
                    Ok(PasteOutcome::Pasted) => {
                        info!("auto-paste succeeded");
                    }
                    Ok(PasteOutcome::CopiedOnlyNeedsAccessibility) => {
                        view.status_toast = Some(
                            "已复制到剪贴板（在系统设置授予辅助功能权限可启用自动回贴）".into(),
                        );
                    }
                    Ok(PasteOutcome::CopiedOnlyUnsupportedPlatform) => {
                        view.status_toast = Some("已复制到剪贴板，请按 Ctrl+V 粘贴".into());
                    }
                    Err(err) => {
                        warn!(?err, "paste action failed");
                        view.status_toast = Some(format!("回贴失败：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn copy_selected_only(
        &mut self,
        plain_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        let rt = self.tokio_handle.clone();
        let paster = Arc::clone(&self.paster);

        self.hide_drawer(true, window, cx);

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let resp =
                        rt.block_on(send_request(&IpcRequest::GetClipContent { id: item.id }))?;
                    let content = match resp {
                        IpcResponse::ClipContent(Some(c)) => c,
                        _ => anyhow::bail!("clip content not found"),
                    };
                    let _ = rt.block_on(send_request(&IpcRequest::TouchClip { id: item.id }));

                    let text_payload = if item.kind == ClipKind::Image && !plain_text {
                        content.text
                    } else {
                        content.text.or_else(|| Some(item.preview_text.clone()))
                    };

                    let payload = PastePayload {
                        text: text_payload,
                        html: content.html,
                        rtf: content.rtf,
                        image_path: content.image_path,
                        files: content.files,
                        plain_text_only: plain_text,
                    };
                    paster.write_clipboard(&payload)
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(()) => {
                        view.status_toast = Some("已复制到剪贴板（未触发自动粘贴）".into());
                    }
                    Err(err) => {
                        view.status_toast = Some(format!("复制失败：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_selected_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        let rt = self.tokio_handle.clone();
        self.hide_drawer(false, window, cx);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let url = match rt.block_on(send_request(&IpcRequest::GetClipContent {
                        id: item.id,
                    })) {
                        Ok(IpcResponse::ClipContent(Some(c))) => {
                            c.text.unwrap_or(item.preview_text)
                        }
                        _ => item.preview_text,
                    };
                    clip_platform::open_url(url.trim())
                })
                .await;
            if let Err(err) = res {
                let _ = this.update(cx, |view, cx| {
                    view.status_toast = Some(format!("打开链接失败：{err}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn reveal_selected_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        let rt = self.tokio_handle.clone();
        self.hide_drawer(false, window, cx);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let resp =
                        rt.block_on(send_request(&IpcRequest::GetClipContent { id: item.id }))?;
                    let files = match resp {
                        IpcResponse::ClipContent(Some(c)) => c.files,
                        _ => vec![],
                    };
                    let Some(first) = files.first() else {
                        anyhow::bail!("未找到文件路径");
                    };
                    if !std::path::Path::new(first).exists() {
                        anyhow::bail!("原文件已被移动或删除：{first}");
                    }
                    clip_platform::reveal_in_file_manager(first)
                })
                .await;
            if let Err(err) = res {
                let _ = this.update(cx, |view, cx| {
                    view.status_toast = Some(format!("{err}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn close_drawer(&mut self, _: &CloseDrawer, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu.is_some() {
            self.context_menu = None;
            cx.notify();
            return;
        }
        if self.quick_look_window.is_some() {
            self.close_quick_look(true, Some(window), cx);
            return;
        }
        self.hide_drawer(true, window, cx);
    }

    fn toggle_pin_selected(
        &mut self,
        _: &TogglePinSelected,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.items.get(self.selected_idx) else {
            return;
        };
        let clip_id = item.id;
        let (target_board, board_name) = if let Some(active) = self.active_pinboard {
            let name = self
                .pinboards
                .iter()
                .find(|b| b.id == active)
                .map(|b| b.name.clone())
                .unwrap_or_else(|| "常用置顶".into());
            (active, name)
        } else if let Some(first) = self.pinboards.first() {
            (first.id, first.name.clone())
        } else {
            (1, "常用置顶".into())
        };
        self.toggle_pin_for_board(clip_id, target_board, board_name, cx);
    }

    fn toggle_pin_for_board(
        &mut self,
        clip_id: i64,
        pinboard_id: i64,
        board_name: String,
        cx: &mut Context<Self>,
    ) {
        let rt = self.tokio_handle.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::TogglePinboard {
                        clip_id,
                        pinboard_id,
                    }))
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::PinnedState { pinned }) = res {
                    view.status_toast = Some(if pinned {
                        format!("已收藏到「{board_name}」★")
                    } else {
                        format!("已从「{board_name}」移除")
                    });
                    view.refresh_clips(cx);
                }
            });
        })
        .detach();
    }

    fn delete_selected(&mut self, _: &DeleteSelected, _window: &mut Window, cx: &mut Context<Self>) {
        self.delete_selected_item(cx);
    }

    fn delete_selected_item(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected_idx) else {
            return;
        };
        let clip_id = item.id;
        let rt = self.tokio_handle.clone();

        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::DeleteClip { id: clip_id }))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.context_menu = None;
                view.status_toast = Some("已删除选中卡片".into());
                view.refresh_clips(cx);
            });
        })
        .detach();
    }

    fn switch_pinboard(&mut self, board_id: Option<i64>, cx: &mut Context<Self>) {
        self.active_pinboard = board_id;
        self.selected_idx = 0;
        self.context_menu = None;
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.refresh_clips(cx);
    }

    fn next_pinboard(&mut self, _: &NextPinboard, _window: &mut Window, cx: &mut Context<Self>) {
        let mut options: Vec<Option<i64>> = vec![None];
        options.extend(self.pinboards.iter().map(|b| Some(b.id)));
        let pos = options
            .iter()
            .position(|o| *o == self.active_pinboard)
            .unwrap_or(0);
        let next = options[(pos + 1) % options.len()];
        self.switch_pinboard(next, cx);
    }

    fn prev_pinboard(&mut self, _: &PrevPinboard, _window: &mut Window, cx: &mut Context<Self>) {
        let mut options: Vec<Option<i64>> = vec![None];
        options.extend(self.pinboards.iter().map(|b| Some(b.id)));
        let pos = options
            .iter()
            .position(|o| *o == self.active_pinboard)
            .unwrap_or(0);
        let prev = options[(pos + options.len() - 1) % options.len()];
        self.switch_pinboard(prev, cx);
    }

    fn toggle_quick_look(
        &mut self,
        _: &ToggleQuickLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_or_toggle_quick_look(window, cx);
    }

    pub fn open_or_toggle_quick_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        if self.quick_look_window.is_some() {
            self.close_quick_look(true, Some(window), cx);
            return;
        }
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        let Some(drawer_handle) = self.self_handle else {
            return;
        };

        let bounds = window_ctrl::compute_quick_look_bounds(cx, 780.0, 520.0, DRAWER_HEIGHT);
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_background: WindowBackgroundAppearance::Blurred,
            titlebar: None,
            focus: true,
            show: true,
            ..Default::default()
        };

        let tokio_handle = self.tokio_handle.clone();
        let opening = cx.open_window(options, move |ql_window, cx| {
            cx.new(|cx| QuickLookView::new(item, tokio_handle, drawer_handle, ql_window, cx))
        });

        cx.spawn(async move |this, cx| {
            match opening.await {
                Ok(ql_handle) => {
                    let _ = this.update(cx, |view, cx| {
                        view.quick_look_window = Some(ql_handle);
                        let _ = ql_handle.update(cx, |_, ql_win, _| {
                            ql_win.activate_window();
                        });
                        cx.notify();
                    });
                }
                Err(err) => {
                    warn!(?err, "failed to open Quick Look window");
                }
            }
        })
        .detach();
    }

    pub fn close_quick_look(
        &mut self,
        refocus_drawer: bool,
        drawer_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if let Some(ql_handle) = self.quick_look_window.take() {
            let _ = ql_handle.update(cx, |_, ql_win, _| {
                window_ctrl::hide_window_native(ql_win);
                ql_win.remove_window();
            });
        }
        if refocus_drawer
            && let Some(win) = drawer_window
        {
            win.activate_window();
            win.focus(&self.search_input.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn sync_quick_look_item(&mut self, cx: &mut Context<Self>) {
        let Some(ql_handle) = self.quick_look_window else {
            return;
        };
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            self.close_quick_look(false, None, cx);
            return;
        };
        if ql_handle
            .update(cx, |ql_view, _, cx| ql_view.set_item(item, cx))
            .is_err()
        {
            self.quick_look_window = None;
        }
    }

    fn on_shelf_wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu.is_some() {
            self.context_menu = None;
        }
        let delta = ev.delta.pixel_delta(px(20.0));
        let dx: f32 = if f32::from(delta.x).abs() > 0.1 {
            delta.x.into()
        } else {
            delta.y.into()
        };
        let viewport_w: f32 = f32::from(window.viewport_size().width).max(600.0) - 36.0;
        let cur_x: f32 = self.scroll_handle.offset().x.into();
        let max_scroll = ((self.items.len() as f32) * CARD_STRIDE - viewport_w).max(0.0);
        let next_x = (cur_x + dx).clamp(-max_scroll, 0.0);
        self.scroll_handle.set_offset(point(px(next_x), px(0.0)));

        let visible_right_idx = ((-next_x + viewport_w) / CARD_STRIDE).ceil() as usize;
        self.maybe_load_more(visible_right_idx, cx);
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let next = !self.daemon_paused;
        let rt = self.tokio_handle.clone();
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::SetPaused { paused: next }))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.daemon_paused = next;
                view.status_toast = Some(if next {
                    "已暂停剪贴板录制（隐私模式）".into()
                } else {
                    "已恢复剪贴板录制".into()
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn render_context_menu(
        &self,
        menu: &ContextMenuState,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.items.get(menu.item_idx)?;
        let clip_id = item.id;
        let kind = item.kind;
        let pinned_ids = item.pinboard_ids.clone();
        let boards = self.pinboards.clone();

        let has_extra_action = matches!(kind, ClipKind::Link | ClipKind::Files);
        let row_count = 4 + usize::from(has_extra_action) + boards.len().min(4) + 1;
        let est_height = (row_count as f32) * 28.0 + 28.0;

        let raw_x: f32 = menu.anchor.x.into();
        let raw_y: f32 = menu.anchor.y.into();
        let left_x = raw_x
            .min((viewport_w - CONTEXT_MENU_WIDTH - 12.0).max(8.0))
            .max(8.0);
        let top_y = raw_y
            .min((viewport_h - est_height - 10.0).max(8.0))
            .max(8.0);

        let mut panel = div()
            .id("card-context-menu")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(CONTEXT_MENU_WIDTH))
            .py(px(6.0))
            .rounded(px(10.0))
            .bg(rgb(0x1B202C))
            .border_1()
            .border_color(rgba(0xFFFFFF2A))
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(menu_row(
                "ctx-paste",
                "粘贴",
                "⏎",
                false,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.paste_selected(false, w, cx);
                }),
            ))
            .child(menu_row(
                "ctx-plain-paste",
                "粘贴为纯文本",
                "⇧⏎",
                false,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.paste_selected(true, w, cx);
                }),
            ))
            .child(menu_row(
                "ctx-copy-only",
                "仅复制到剪贴板",
                "⌘C",
                false,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.copy_selected_only(false, w, cx);
                }),
            ))
            .child(menu_row(
                "ctx-quick-look",
                "快速预览",
                "Space",
                false,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.open_or_toggle_quick_look(w, cx);
                }),
            ));

        if kind == ClipKind::Link {
            panel = panel.child(menu_row(
                "ctx-open-link",
                "在浏览器中打开",
                "↗",
                false,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.open_selected_link(w, cx);
                }),
            ));
        } else if kind == ClipKind::Files {
            panel = panel.child(menu_row(
                "ctx-reveal-file",
                "在 Finder 中显示",
                "↗",
                false,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.reveal_selected_file(w, cx);
                }),
            ));
        }

        if !boards.is_empty() {
            panel = panel.child(menu_divider());
            for board in boards.into_iter().take(4) {
                let bid = board.id;
                let bname = board.name.clone();
                let is_in = pinned_ids.contains(&bid);
                let label = format!(
                    "{} {} {}",
                    if is_in { "✓" } else { "☆" },
                    board.icon,
                    board.name
                );
                let hint = if is_in { "移出" } else { "收藏" };
                panel = panel.child(menu_row(
                    ("ctx-pin", bid as usize),
                    label,
                    hint,
                    false,
                    cx.listener(move |v, _, _, cx| {
                        v.context_menu = None;
                        v.toggle_pin_for_board(clip_id, bid, bname.clone(), cx);
                    }),
                ));
            }
        }

        panel = panel.child(menu_divider()).child(menu_row(
            "ctx-delete",
            "删除此记录",
            "⌘⌫",
            true,
            cx.listener(|v, _, _, cx| {
                v.context_menu = None;
                v.delete_selected_item(cx);
            }),
        ));

        Some(
            div()
                .id("context-menu-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, _, _, cx| {
                        v.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|v, _, _, cx| {
                        v.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

fn menu_divider() -> impl IntoElement {
    div()
        .my(px(4.0))
        .mx(px(8.0))
        .h(px(1.0))
        .bg(rgba(0xFFFFFF18))
}

fn menu_row(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    shortcut: impl Into<SharedString>,
    danger: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .mx(px(5.0))
        .px(px(9.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .text_size(px(12.0))
        .text_color(if danger { rgb(0xF87171) } else { rgb(0xE2E8F0) })
        .hover(move |s| {
            s.bg(if danger {
                rgba(0xEF444430)
            } else {
                rgba(0x3B82F644)
            })
        })
        .on_mouse_down(MouseButton::Left, on_click)
        .child(div().truncate().child(label.into()))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(if danger { rgb(0xFCA5A5) } else { rgb(0x94A3B8) })
                .flex_none()
                .child(shortcut.into()),
        )
}

impl Focusable for DrawerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DrawerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_size = window.viewport_size();
        let viewport_w: f32 = f32::from(viewport_size.width).max(600.0);
        let viewport_h: f32 = f32::from(viewport_size.height).max(DRAWER_HEIGHT);

        // Dynamic horizontal virtualization window based on actual monitor viewport width
        let scroll_x: f32 = f32::from(-self.scroll_handle.offset().x).max(0.0);
        let total_items = self.items.len();
        let start_idx = ((scroll_x / CARD_STRIDE).floor() as usize).saturating_sub(2);
        let visible_slots = ((viewport_w / CARD_STRIDE).ceil() as usize + 5).max(8);
        let end_idx = (start_idx + visible_slots).min(total_items);
        let left_spacer_w = (start_idx as f32) * CARD_STRIDE;
        let right_spacer_w = (total_items.saturating_sub(end_idx) as f32) * CARD_STRIDE;

        let visible_cards: Vec<_> = (start_idx..end_idx)
            .map(|idx| render_clip_card(idx, &self.items[idx], idx == self.selected_idx, cx))
            .collect();

        let metrics_text = if self.daemon_connected {
            format!(
                "{:.1} ms · {}/{} 条 · 守护 {:.1} MB{}",
                self.last_query_ms,
                self.items.len(),
                self.total_count,
                self.daemon_rss_kb as f64 / 1024.0,
                if self.privacy_blocked > 0 {
                    format!(" · 隐私拦截 {}", self.privacy_blocked)
                } else {
                    String::new()
                }
            )
        } else {
            "未连接 clipd 守护进程".to_string()
        };

        let all_active = self.active_pinboard.is_none();
        let context_menu_el = self
            .context_menu
            .as_ref()
            .and_then(|menu| self.render_context_menu(menu, viewport_w, viewport_h, cx));

        div()
            .id("maccy-neo-drawer")
            .key_context("Drawer")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgba(0x14171FE6))
            .border_t_1()
            .border_color(rgba(0xFFFFFF28))
            .text_color(rgb(0xF8FAFC))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::confirm_paste))
            .on_action(cx.listener(Self::confirm_plain_paste))
            .on_action(cx.listener(Self::copy_selected_action))
            .on_action(cx.listener(Self::close_drawer))
            .on_action(cx.listener(Self::toggle_pin_selected))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::next_pinboard))
            .on_action(cx.listener(Self::prev_pinboard))
            .on_action(cx.listener(Self::toggle_quick_look))
            .on_action(cx.listener(Self::open_context_menu_for_selected))
            .on_action(cx.listener(|v, _: &QuickPaste1, w, cx| v.quick_paste_slot(0, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste2, w, cx| v.quick_paste_slot(1, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste3, w, cx| v.quick_paste_slot(2, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste4, w, cx| v.quick_paste_slot(3, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste5, w, cx| v.quick_paste_slot(4, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste6, w, cx| v.quick_paste_slot(5, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste7, w, cx| v.quick_paste_slot(6, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste8, w, cx| v.quick_paste_slot(7, false, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste9, w, cx| v.quick_paste_slot(8, false, w, cx)))
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste1, w, cx| v.quick_paste_slot(0, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste2, w, cx| v.quick_paste_slot(1, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste3, w, cx| v.quick_paste_slot(2, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste4, w, cx| v.quick_paste_slot(3, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste5, w, cx| v.quick_paste_slot(4, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste6, w, cx| v.quick_paste_slot(5, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste7, w, cx| v.quick_paste_slot(6, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste8, w, cx| v.quick_paste_slot(7, true, w, cx)),
            )
            .on_action(
                cx.listener(|v, _: &PlainQuickPaste9, w, cx| v.quick_paste_slot(8, true, w, cx)),
            )
            // Top bar: Search + Pinboards + Live Metrics
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    .px(px(18.0))
                    .pt(px(12.0))
                    .pb(px(10.0))
                    // Search box
                    .child(div().w(px(360.0)).flex_none().child(self.search_input.clone()))
                    // Pinboard tabs
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_1()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("tab-all")
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .text_size(px(12.5))
                                    .bg(if all_active {
                                        rgb(0x3B82F6)
                                    } else {
                                        rgba(0xFFFFFF14)
                                    })
                                    .text_color(if all_active {
                                        rgb(0xFFFFFF)
                                    } else {
                                        rgb(0xCBD5E1)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.switch_pinboard(None, cx)),
                                    )
                                    .child("全部历史"),
                            )
                            .children(self.pinboards.iter().map(|board| {
                                let bid = board.id;
                                let active = self.active_pinboard == Some(bid);
                                let label = format!("{} {}", board.icon, board.name);
                                div()
                                    .id(("tab-board", bid as usize))
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .text_size(px(12.5))
                                    .bg(if active {
                                        rgb(board.color)
                                    } else {
                                        rgba(0xFFFFFF14)
                                    })
                                    .text_color(if active {
                                        rgb(0xFFFFFF)
                                    } else {
                                        rgb(0xCBD5E1)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |v, _, _, cx| {
                                            v.switch_pinboard(Some(bid), cx);
                                        }),
                                    )
                                    .child(SharedString::from(label))
                            })),
                    )
                    // Status & quick actions
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_none()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(0x94A3B8))
                                    .child(SharedString::from(metrics_text)),
                            )
                            .child(
                                div()
                                    .id("btn-pause")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .bg(if self.daemon_paused {
                                        rgb(0xEF4444)
                                    } else {
                                        rgba(0xFFFFFF16)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.toggle_pause(cx)),
                                    )
                                    .child(if self.daemon_paused {
                                        "隐私暂停中"
                                    } else {
                                        "录制中"
                                    }),
                            ),
                    ),
            )
            // Main horizontal card shelf (Paste style)
            .child(
                div()
                    .id("card-shelf")
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(18.0))
                    .pb(px(8.0))
                    .gap(px(CARD_GAP))
                    .overflow_x_scroll()
                    .track_scroll(&self.scroll_handle)
                    .on_scroll(cx.listener(Self::on_shelf_wheel))
                    .when(total_items == 0, |el| {
                        el.justify_center().child(
                            div()
                                .text_size(px(14.0))
                                .text_color(rgb(0x94A3B8))
                                .child("暂无匹配的剪贴板记录 — 复制任意文本、代码、色值、文件或截图即可实时呈现"),
                        )
                    })
                    .when(left_spacer_w > 0.0, |el| {
                        el.child(div().flex_none().w(px(left_spacer_w)).h(px(1.0)))
                    })
                    .children(visible_cards)
                    .when(right_spacer_w > 0.0, |el| {
                        el.child(div().flex_none().w(px(right_spacer_w)).h(px(1.0)))
                    })
                    .when(self.loading_more, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .px(px(16.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(rgba(0xFFFFFF12))
                                .text_size(px(12.0))
                                .text_color(rgb(0x94A3B8))
                                .child("加载更多…"),
                        )
                    }),
            )
            // Bottom hint bar / toast
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(18.0))
                    .pb(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(0x64748B))
                    .child("←/→ 选卡 · Enter 回贴 · ⇧Enter 纯文本 · ⌘C 仅复制 · Space/⌘Y 预览 · 右键/Tab 菜单 · ⌘1-9 秒贴")
                    .when_some(self.status_toast.clone(), |el, msg| {
                        el.child(div().text_color(rgb(0x60A5FA)).child(SharedString::from(msg)))
                    }),
            )
            // Optional floating context menu
            .when_some(context_menu_el, |el, menu| el.child(menu))
    }
}
