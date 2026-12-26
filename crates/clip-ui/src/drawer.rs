use crate::card::{CARD_GAP, CARD_STRIDE, DraggedClips, format_byte_size, render_clip_card};
use crate::quick_look::QuickLookView;
use crate::search_input::{SearchInput, SearchInputEvent};
use crate::settings::SettingsView;
use crate::stack_panel::StackPanelView;
use crate::text_editor::EditClipView;
use crate::theme::ThemePalette;
use crate::tray_hotkey::{TrayAndHotkey, format_hotkey_label};
use crate::window_ctrl;
use clip_core::{
    ActiveAppInfo, AppConfig, ClipItem, ClipKind, PasteOutcome, PastePayload, Pinboard,
    SearchQuery, StackState, TransformId, apply_transform,
};
use clip_ipc::{IpcRequest, IpcResponse, send_request};
use clip_platform::{AutoPaster, create_paster};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, Pixels,
    Point, ScrollEvent, ScrollHandle, SharedString, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, actions,
    div, point, prelude::*, px, rgb, rgba,
};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

pub const DRAWER_HEIGHT: f32 = 330.0;
const PAGE_SIZE: usize = 60;
const CONTEXT_MENU_WIDTH: f32 = 228.0;

const PINBOARD_ICONS: &[&str] = &["★", "💻", "📌", "🎨", "🔗", "📝", "⚡", "🔐"];
const PINBOARD_COLORS: &[u32] = &[
    0xF59E0B, // amber
    0x3B82F6, // blue
    0x10B981, // emerald
    0x8B5CF6, // violet
    0xEC4899, // pink
    0xEF4444, // red
    0x06B6D4, // cyan
    0xF97316, // orange
];

actions!(
    drawer,
    [
        SelectPrev,
        SelectNext,
        ExtendSelectPrev,
        ExtendSelectNext,
        ConfirmPaste,
        ConfirmPlainPaste,
        CopySelected,
        CloseDrawer,
        TogglePinSelected,
        DeleteSelected,
        RenameSelected,
        EditSelected,
        OpenTransformPalette,
        TransformUp,
        TransformDown,
        PushSelectedToStack,
        ToggleKeepOpen,
        OpenSettingsAction,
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

#[derive(Debug, Clone)]
struct PinboardMenuState {
    board: Pinboard,
    anchor: Point<Pixels>,
}

#[derive(Debug, Clone)]
enum ActiveModal {
    PinboardEditor {
        editing_id: Option<i64>,
        icon: String,
        color: u32,
    },
    RenameClip {
        clip_id: i64,
    },
    TransformPalette {
        source_text: String,
        actions: Vec<TransformId>,
        selected_idx: usize,
    },
}

pub struct DrawerView {
    focus_handle: FocusHandle,
    search_input: Entity<SearchInput>,
    modal_input: Entity<SearchInput>,
    _search_sub: Subscription,
    _activation_sub: Subscription,
    _appearance_sub: Subscription,
    scroll_handle: ScrollHandle,
    transform_scroll: ScrollHandle,
    paster: Arc<dyn AutoPaster>,
    tokio_handle: tokio::runtime::Handle,
    tray_hotkey: Option<Rc<RefCell<TrayAndHotkey>>>,

    drawer_visible: Rc<Cell<bool>>,
    keep_open: bool,
    smoke_mode: bool,
    self_handle: Option<WindowHandle<DrawerView>>,
    quick_look_window: Option<WindowHandle<QuickLookView>>,
    edit_window: Option<WindowHandle<EditClipView>>,
    settings_window: Option<WindowHandle<SettingsView>>,
    stack_window: Option<WindowHandle<StackPanelView>>,

    config: AppConfig,
    stack_state: StackState,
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
    multi_selected: Vec<i64>,
    context_menu: Option<ContextMenuState>,
    pinboard_menu: Option<PinboardMenuState>,
    active_modal: Option<ActiveModal>,
    status_toast: Option<String>,
}

impl DrawerView {
    pub fn bind_keys(cx: &mut App) {
        cx.bind_keys([
            KeyBinding::new("left", SelectPrev, Some("Drawer")),
            KeyBinding::new("right", SelectNext, Some("Drawer")),
            KeyBinding::new("shift-left", ExtendSelectPrev, Some("Drawer")),
            KeyBinding::new("shift-right", ExtendSelectNext, Some("Drawer")),
            KeyBinding::new("up", TransformUp, Some("Drawer")),
            KeyBinding::new("down", TransformDown, Some("Drawer")),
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
            KeyBinding::new("cmd-t", OpenTransformPalette, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-t", OpenTransformPalette, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("shift-cmd-c", PushSelectedToStack, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("shift-ctrl-c", PushSelectedToStack, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-c", CopySelected, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-c", CopySelected, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-p", TogglePinSelected, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-p", TogglePinSelected, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-r", RenameSelected, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-r", RenameSelected, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-e", EditSelected, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-e", EditSelected, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-l", ToggleKeepOpen, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("alt-l", ToggleKeepOpen, Some("Drawer")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-,", OpenSettingsAction, Some("Drawer")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-,", OpenSettingsAction, Some("Drawer")),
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
            KeyBinding::new("space", ToggleQuickLook, Some("Drawer")),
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

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tokio_handle: tokio::runtime::Handle,
        config: AppConfig,
        tray_hotkey: Option<Rc<RefCell<TrayAndHotkey>>>,
        drawer_visible: Rc<Cell<bool>>,
        smoke_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            SearchInput::new(
                "搜索剪贴板（支持中文、拼音首字母、OCR、type:code / app:vscode）…",
                cx,
            )
        });
        let modal_input = cx.new(|cx| SearchInput::new_plain("输入名称…", cx));

        let search_sub =
            cx.subscribe_in(&search_input, window, |this, _, event, window, cx| match event {
                SearchInputEvent::Changed => {
                    this.selected_idx = 0;
                    this.multi_selected.clear();
                    this.context_menu = None;
                    this.pinboard_menu = None;
                    this.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                    this.refresh_clips(cx);
                }
                SearchInputEvent::ToggleQuickLook => {
                    if this.active_modal.is_none() {
                        this.open_or_toggle_quick_look(window, cx);
                    }
                }
            });

        let appearance_sub = window.observe_window_appearance({
            let view = cx.entity().downgrade();
            move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        });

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
                    let child_handles = this
                        .read_with(cx, |view, _| {
                            (
                                view.quick_look_window,
                                view.edit_window,
                                view.settings_window,
                                view.stack_window,
                            )
                        })
                        .ok();
                    let child_active = if let Some((ql, edit, settings, stack)) = child_handles {
                        ql.and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
                            .unwrap_or(false)
                            || edit
                                .and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
                                .unwrap_or(false)
                            || settings
                                .and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
                                .unwrap_or(false)
                            || stack
                                .and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
                                .unwrap_or(false)
                    } else {
                        false
                    };
                    if child_active {
                        return;
                    }
                    let _ = drawer_win_handle.update(cx, |_, drawer_win, cx| {
                        let _ = this.update(cx, |view, cx| {
                            if view.drawer_visible.get() && !view.should_keep_open_on_blur() {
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
            modal_input,
            _search_sub: search_sub,
            _activation_sub: activation_sub,
            _appearance_sub: appearance_sub,
            scroll_handle: ScrollHandle::new(),
            transform_scroll: ScrollHandle::new(),
            paster: Arc::from(create_paster()),
            tokio_handle,
            tray_hotkey,
            drawer_visible,
            keep_open: false,
            smoke_mode,
            self_handle: None,
            quick_look_window: None,
            edit_window: None,
            settings_window: None,
            stack_window: None,
            config,
            stack_state: StackState::default(),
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
            multi_selected: Vec::new(),
            context_menu: None,
            pinboard_menu: None,
            active_modal: None,
            status_toast: None,
        };
        view.refresh_all(cx);
        view
    }

    pub fn set_self_handle(&mut self, handle: WindowHandle<DrawerView>) {
        self.self_handle = Some(handle);
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn previous_app_cloned(&self) -> Option<ActiveAppInfo> {
        self.previous_app.clone()
    }

    pub fn set_stack_state(&mut self, state: StackState, cx: &mut Context<Self>) {
        self.stack_state = state;
        cx.notify();
    }

    pub fn should_keep_open_on_blur(&self) -> bool {
        self.keep_open || window_ctrl::should_preserve_overlay_on_deactivate()
    }

    pub fn toggle_keep_open(&mut self, cx: &mut Context<Self>) {
        self.keep_open = !self.keep_open;
        self.status_toast = Some(if self.keep_open {
            "已固定抽屉（失焦不自动隐藏，方便截图或对照；按 ⌘L 取消）".into()
        } else {
            "已恢复失焦自动收起抽屉".into()
        });
        cx.notify();
    }

    fn toggle_keep_open_action(
        &mut self,
        _: &ToggleKeepOpen,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_keep_open(cx);
    }

    pub fn has_active_child_window(&self, cx: &mut App) -> bool {
        let ql = self
            .quick_look_window
            .and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
            .unwrap_or(false);
        let edit = self
            .edit_window
            .and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
            .unwrap_or(false);
        let settings = self
            .settings_window
            .and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
            .unwrap_or(false);
        let stack = self
            .stack_window
            .and_then(|h| h.update(cx, |_, w, _| w.is_window_active()).ok())
            .unwrap_or(false);
        ql || edit || settings || stack
    }

    pub fn apply_config(
        &mut self,
        next: AppConfig,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let dock_changed = next.dock_position != self.config.dock_position;
        let hotkey_changed = !next.hotkey.eq_ignore_ascii_case(&self.config.hotkey);
        let theme_changed = next.theme != self.config.theme;
        self.config = next.clone();

        if hotkey_changed
            && let Some(ref th) = self.tray_hotkey
            && let Err(err) = th.borrow_mut().update_hotkey(&next.hotkey)
        {
            self.status_toast = Some(format!(
                "热键 {} 注册冲突（可能被其他应用占用）：{err}",
                format_hotkey_label(&next.hotkey)
            ));
        }

        if dock_changed
            && let Some(win) = window
        {
            window_ctrl::reposition_drawer_to_cursor_screen(win, DRAWER_HEIGHT, next.dock_position);
        }

        if theme_changed {
            if let Some(ql) = self.quick_look_window {
                let _ = ql.update(cx, |view, _, cx| view.set_theme_mode(next.theme, cx));
            }
            if let Some(st) = self.stack_window {
                let _ = st.update(cx, |view, _, cx| view.set_theme_mode(next.theme, cx));
            }
        }

        cx.notify();
    }

    pub fn on_drawer_shown(
        &mut self,
        prev_app: Option<ActiveAppInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.previous_app = prev_app;
        self.close_quick_look(false, None, cx);
        self.close_edit_window(false, None, cx);
        self.multi_selected.clear();
        self.context_menu = None;
        self.pinboard_menu = None;
        self.active_modal = None;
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
        self.close_edit_window(false, None, cx);
        self.context_menu = None;
        self.pinboard_menu = None;
        self.active_modal = None;
        self.drawer_visible.set(false);
        window_ctrl::hide_window_native(window);
        // Only hide the app if Stack HUD isn't intentionally staying pinned on screen.
        if restore_previous_app && self.stack_window.is_none() {
            window_ctrl::hide_app_native(cx);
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
                    let cfg = rt.block_on(send_request(&IpcRequest::GetConfig));
                    let stack = rt.block_on(send_request(&IpcRequest::GetStack));
                    (ping, boards, cfg, stack)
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
                if let Ok(IpcResponse::Pinboards { pinboards: boards }) = result.1 {
                    if let Some(active) = view.active_pinboard
                        && !boards.iter().any(|b| b.id == active)
                    {
                        view.active_pinboard = None;
                    }
                    view.pinboards = boards;
                }
                if let Ok(IpcResponse::Config(cfg)) = result.2 {
                    view.config = cfg;
                }
                if let Ok(IpcResponse::Stack(st)) = result.3 {
                    view.stack_state = st.clone();
                    if let Some(sw) = view.stack_window {
                        let _ = sw.update(cx, |sv, _, cx| sv.set_state(st, cx));
                    }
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
                        let live_ids: HashSet<i64> = view.items.iter().map(|i| i.id).collect();
                        view.multi_selected.retain(|id| live_ids.contains(id));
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
        self.pinboard_menu = None;
        self.multi_selected.clear();
        self.selected_idx = idx.min(self.items.len() - 1);
        self.ensure_selected_visible(window);
        self.maybe_load_more(self.selected_idx, cx);
        self.sync_quick_look_item(cx);
        cx.notify();
    }

    pub fn toggle_multi_select(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(idx) else {
            return;
        };
        let id = item.id;
        // Include previously focused card when starting a multi-selection from single-select.
        if self.multi_selected.is_empty()
            && idx != self.selected_idx
            && let Some(prev) = self.items.get(self.selected_idx)
        {
            self.multi_selected.push(prev.id);
        }
        if let Some(pos) = self.multi_selected.iter().position(|&x| x == id) {
            self.multi_selected.remove(pos);
        } else {
            self.multi_selected.push(id);
        }
        self.selected_idx = idx;
        self.context_menu = None;
        self.ensure_selected_visible(window);
        cx.notify();
    }

    pub fn range_select_to(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.items.len() {
            return;
        }
        let start = self.selected_idx.min(idx);
        let end = self.selected_idx.max(idx);
        let forward = idx >= self.selected_idx;
        let range: Vec<usize> = if forward {
            (start..=end).collect()
        } else {
            (start..=end).rev().collect()
        };
        for i in range {
            let cid = self.items[i].id;
            if !self.multi_selected.contains(&cid) {
                self.multi_selected.push(cid);
            }
        }
        self.selected_idx = idx;
        self.context_menu = None;
        self.ensure_selected_visible(window);
        self.maybe_load_more(idx, cx);
        cx.notify();
    }

    fn extend_select(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() || self.active_modal.is_some() {
            return;
        }
        let next = if delta < 0 {
            self.selected_idx.saturating_sub((-delta) as usize)
        } else {
            (self.selected_idx + delta as usize).min(self.items.len() - 1)
        };
        if next == self.selected_idx {
            return;
        }
        if self.multi_selected.is_empty()
            && let Some(cur) = self.items.get(self.selected_idx)
        {
            self.multi_selected.push(cur.id);
        }
        // 按反方向回退到已选中末尾的前一项时，收缩多选区
        let cur_id = self.items[self.selected_idx].id;
        let next_id = self.items[next].id;
        if self.multi_selected.len() >= 2
            && self.multi_selected.last() == Some(&cur_id)
            && self.multi_selected.contains(&next_id)
        {
            self.multi_selected.pop();
            if self.multi_selected.len() <= 1 {
                self.multi_selected.clear();
            }
            self.selected_idx = next;
            self.context_menu = None;
            self.ensure_selected_visible(window);
            cx.notify();
            return;
        }
        self.range_select_to(next, window, cx);
    }

    fn active_selection_ids(&self) -> Vec<i64> {
        if !self.multi_selected.is_empty() {
            return self.multi_selected.clone();
        }
        self.items
            .get(self.selected_idx)
            .map(|i| vec![i.id])
            .unwrap_or_default()
    }

    pub fn step_selection(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() || self.active_modal.is_some() {
            return;
        }
        self.multi_selected.clear();
        let next = if delta < 0 {
            self.selected_idx.saturating_sub((-delta) as usize)
        } else {
            (self.selected_idx + delta as usize).min(self.items.len() - 1)
        };
        if next != self.selected_idx {
            self.selected_idx = next;
            self.context_menu = None;
            self.pinboard_menu = None;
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
        self.pinboard_menu = None;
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
        if self.active_modal.is_some() {
            return;
        }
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
            anchor: point(px(card_x), px(60.0)),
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

    fn extend_select_prev(
        &mut self,
        _: &ExtendSelectPrev,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extend_select(-1, window, cx);
    }

    fn extend_select_next(
        &mut self,
        _: &ExtendSelectNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extend_select(1, window, cx);
    }

    fn transform_up(&mut self, _: &TransformUp, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveModal::TransformPalette { selected_idx, .. }) = &mut self.active_modal
            && *selected_idx > 0
        {
            *selected_idx -= 1;
            cx.notify();
        }
    }

    fn transform_down(&mut self, _: &TransformDown, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveModal::TransformPalette {
            actions,
            selected_idx,
            ..
        }) = &mut self.active_modal
            && *selected_idx + 1 < actions.len()
        {
            *selected_idx += 1;
            cx.notify();
        }
    }

    fn confirm_paste(&mut self, _: &ConfirmPaste, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_modal.is_some() {
            if !self.modal_input.read(cx).is_composing_ime() {
                self.submit_active_modal(window, cx);
            }
            return;
        }
        if self.search_input.read(cx).is_composing_ime() {
            return;
        }
        if self.multi_selected.len() > 1 {
            self.paste_multi_selected("\n", window, cx);
        } else {
            self.paste_selected(false, window, cx);
        }
    }

    fn confirm_plain_paste(
        &mut self,
        _: &ConfirmPlainPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_modal.is_some() {
            return;
        }
        if self.multi_selected.len() > 1 {
            self.paste_multi_selected(" ", window, cx);
        } else {
            self.paste_selected(true, window, cx);
        }
    }

    fn copy_selected_action(
        &mut self,
        _: &CopySelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ActiveModal::TransformPalette {
            source_text,
            actions,
            selected_idx,
        }) = self.active_modal.clone()
        {
            if let Some(&tid) = actions.get(selected_idx) {
                self.apply_and_deliver_transform(tid, &source_text, false, window, cx);
            }
            return;
        }
        if self.active_modal.is_some() {
            return;
        }
        self.copy_selected_only(false, window, cx);
    }

    fn quick_paste_slot(
        &mut self,
        slot: usize,
        plain_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_modal.is_some() {
            return;
        }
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
                        IpcResponse::ClipContent { content: Some(c) } => c,
                        IpcResponse::Error { message } => anyhow::bail!(message),
                        _ => anyhow::bail!("clip content not found"),
                    };
                    let _ = rt.block_on(send_request(&IpcRequest::TouchClip { id: item.id }));

                    let text_payload = if item.kind == ClipKind::Image && !plain_text {
                        content.text
                    } else {
                        content
                            .text
                            .or(content.ocr_text)
                            .or_else(|| Some(item.preview_text.clone()))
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

    fn paste_multi_selected(
        &mut self,
        separator: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.active_selection_ids();
        if ids.is_empty() {
            return;
        }
        let rt = self.tokio_handle.clone();
        let paster = Arc::clone(&self.paster);
        let prev_app = self.previous_app.clone();
        self.multi_selected.clear();
        self.hide_drawer(true, window, cx);

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let mut parts = Vec::with_capacity(ids.len());
                    for id in ids {
                        if let Ok(IpcResponse::ClipContent { content: Some(c) }) =
                            rt.block_on(send_request(&IpcRequest::GetClipContent { id }))
                        {
                            let piece = c
                                .text
                                .or(c.ocr_text)
                                .unwrap_or_else(|| c.files.join("\n"));
                            if !piece.is_empty() {
                                parts.push(piece);
                            }
                        }
                    }
                    let merged = parts.join(separator);
                    let payload = PastePayload {
                        text: Some(merged),
                        html: None,
                        rtf: None,
                        image_path: None,
                        files: vec![],
                        plain_text_only: true,
                    };
                    paster.write_clipboard(&payload)?;
                    paster.restore_and_paste(prev_app.as_ref(), true)
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                if let Err(err) = res {
                    view.status_toast = Some(format!("批量粘贴失败：{err}"));
                    cx.notify();
                }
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
                        IpcResponse::ClipContent { content: Some(c) } => c,
                        IpcResponse::Error { message } => anyhow::bail!(message),
                        _ => anyhow::bail!("clip content not found"),
                    };
                    let _ = rt.block_on(send_request(&IpcRequest::TouchClip { id: item.id }));

                    let text_payload = if item.kind == ClipKind::Image && !plain_text {
                        content.text
                    } else {
                        content
                            .text
                            .or(content.ocr_text)
                            .or_else(|| Some(item.preview_text.clone()))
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

    pub fn extract_ocr_for_clip(&mut self, clip_id: i64, cx: &mut Context<Self>) {
        self.status_toast = Some("正在调用 Apple Vision 识别图片文字…".into());
        cx.notify();

        let rt = self.tokio_handle.clone();
        let paster = Arc::clone(&self.paster);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let resp = rt.block_on(send_request(&IpcRequest::RunOcr { id: clip_id }))?;
                    match resp {
                        IpcResponse::OcrText { text, .. } => {
                            if !text.trim().is_empty() {
                                let payload = PastePayload {
                                    text: Some(text.clone()),
                                    html: None,
                                    rtf: None,
                                    image_path: None,
                                    files: vec![],
                                    plain_text_only: true,
                                };
                                paster.write_clipboard(&payload)?;
                            }
                            Ok::<_, anyhow::Error>(text)
                        }
                        IpcResponse::Error { message } => anyhow::bail!(message),
                        _ => anyhow::bail!("unexpected OCR response"),
                    }
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(text) if text.trim().is_empty() => {
                        view.status_toast = Some("未在图片中识别到文字内容".into());
                    }
                    Ok(text) => {
                        view.status_toast = Some(format!(
                            "已识别并复制 {} 字符图片文字（同时已写入全文检索）",
                            text.chars().count()
                        ));
                        view.refresh_clips(cx);
                    }
                    Err(err) => {
                        view.status_toast = Some(format!("{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_transform_palette_action(
        &mut self,
        _: &OpenTransformPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_transform_palette(window, cx);
    }

    fn open_transform_palette(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.pinboard_menu = None;
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        if item.kind == ClipKind::Image && item.ocr_text.is_none() {
            self.status_toast = Some("请先对图片提取 OCR 文字后再执行文本转换".into());
            cx.notify();
            return;
        }
        let clip_id = item.id;
        let kind = item.kind;
        let fallback = item
            .ocr_text
            .clone()
            .unwrap_or_else(|| item.preview_text.clone());
        let rt = self.tokio_handle.clone();

        cx.spawn(async move |this, cx| {
            let text = cx
                .background_executor()
                .spawn(async move {
                    match rt.block_on(send_request(&IpcRequest::GetClipContent { id: clip_id })) {
                        Ok(IpcResponse::ClipContent { content: Some(c) }) => {
                            c.text.or(c.ocr_text).unwrap_or(fallback)
                        }
                        _ => fallback,
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                let actions = TransformId::ranked_for(kind, &text);
                view.transform_scroll.set_offset(point(px(0.0), px(0.0)));
                view.active_modal = Some(ActiveModal::TransformPalette {
                    source_text: text,
                    actions,
                    selected_idx: 0,
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_and_deliver_transform(
        &mut self,
        tid: TransformId,
        source_text: &str,
        paste_immediately: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match apply_transform(tid, source_text) {
            Ok(transformed) => {
                let paster = Arc::clone(&self.paster);
                let prev_app = self.previous_app.clone();
                let label = tid.label_zh();
                self.active_modal = None;
                self.hide_drawer(true, window, cx);

                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            let payload = PastePayload {
                                text: Some(transformed),
                                html: None,
                                rtf: None,
                                image_path: None,
                                files: vec![],
                                plain_text_only: true,
                            };
                            paster.write_clipboard(&payload)?;
                            if paste_immediately {
                                let _ = paster.restore_and_paste(prev_app.as_ref(), true)?;
                            }
                            Ok::<_, anyhow::Error>(())
                        })
                        .await;
                    let _ = this.update(cx, |view, cx| {
                        match res {
                            Ok(()) => {
                                view.status_toast = Some(if paste_immediately {
                                    format!("已执行「{label}」并粘贴")
                                } else {
                                    format!("已执行「{label}」并复制到剪贴板")
                                });
                            }
                            Err(err) => {
                                view.status_toast = Some(format!("转换执行失败：{err}"));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.status_toast = Some(format!("{err}"));
                cx.notify();
            }
        }
    }

    fn push_selected_to_stack_action(
        &mut self,
        _: &PushSelectedToStack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.active_selection_ids();
        if !ids.is_empty() {
            self.push_clips_to_stack(ids, window, cx);
        }
    }

    fn push_clips_to_stack(
        &mut self,
        clip_ids: Vec<i64>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if clip_ids.is_empty() {
            return;
        }
        let count = clip_ids.len();
        let rt = self.tokio_handle.clone();
        self.multi_selected.clear();
        self.context_menu = None;

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::StackPushClips { clip_ids }))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::Stack(st)) = resp {
                    view.stack_state = st.clone();
                    view.status_toast = Some(format!(
                        "已将 {count} 项加入 Paste Stack（共 {} 项待粘贴）",
                        st.items.len()
                    ));
                    if let Some(sw) = view.stack_window {
                        let _ = sw.update(cx, |sv, _, cx| sv.set_state(st, cx));
                    } else {
                        view.open_or_toggle_stack_window(cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn split_selected_into_stack(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        let clip_id = item.id;
        let fallback = item.preview_text.clone();
        let rt = self.tokio_handle.clone();
        self.context_menu = None;

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    let text = match rt.block_on(send_request(&IpcRequest::GetClipContent {
                        id: clip_id,
                    })) {
                        Ok(IpcResponse::ClipContent { content: Some(c) }) => {
                            c.text.or(c.ocr_text).unwrap_or(fallback)
                        }
                        _ => fallback,
                    };
                    rt.block_on(send_request(&IpcRequest::StackSplitText { text }))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::Stack(st)) = resp {
                    view.stack_state = st.clone();
                    view.status_toast = Some(format!(
                        "已按行拆分入队（当前队列共 {} 项）",
                        st.items.len()
                    ));
                    if let Some(sw) = view.stack_window {
                        let _ = sw.update(cx, |sv, _, cx| sv.set_state(st, cx));
                    } else {
                        view.open_or_toggle_stack_window(cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_or_toggle_stack_window(&mut self, cx: &mut Context<Self>) {
        if let Some(existing) = self.stack_window {
            if existing
                .update(cx, |_, w, _| w.activate_window())
                .is_ok()
            {
                return;
            }
            self.stack_window = None;
        }
        let Some(drawer_handle) = self.self_handle else {
            return;
        };

        let bounds = window_ctrl::compute_stack_hud_bounds(
            cx,
            330.0,
            370.0,
            DRAWER_HEIGHT,
            self.config.dock_position,
        );
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_background: WindowBackgroundAppearance::Blurred,
            titlebar: None,
            focus: false,
            show: true,
            ..Default::default()
        };
        let state = self.stack_state.clone();
        let theme_mode = self.config.theme;
        let rt = self.tokio_handle.clone();
        let opening = cx.open_window(options, move |win, cx| {
            window_ctrl::configure_overlay_window(win);
            cx.new(|cx| StackPanelView::new(state, theme_mode, rt, drawer_handle, win, cx))
        });

        cx.spawn(async move |this, cx| {
            if let Ok(handle) = opening.await {
                let _ = this.update(cx, |view, cx| {
                    view.stack_window = Some(handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn close_stack_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.stack_window.take() {
            close_child_window(handle, cx);
        }
        cx.notify();
    }

    fn pin_clips_to_board(
        &mut self,
        clip_ids: Vec<i64>,
        pinboard_id: i64,
        board_name: String,
        cx: &mut Context<Self>,
    ) {
        if clip_ids.is_empty() {
            return;
        }
        let count = clip_ids.len();
        let already_map: HashSet<i64> = self
            .items
            .iter()
            .filter(|it| it.pinboard_ids.contains(&pinboard_id))
            .map(|it| it.id)
            .collect();
        let to_pin: Vec<i64> = clip_ids
            .into_iter()
            .filter(|id| !already_map.contains(id))
            .collect();
        if to_pin.is_empty() {
            self.status_toast = Some(format!("所选卡片均已在「{board_name}」中"));
            cx.notify();
            return;
        }
        let rt = self.tokio_handle.clone();
        self.multi_selected.clear();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move {
                    for cid in to_pin {
                        let _ = rt.block_on(send_request(&IpcRequest::TogglePinboard {
                            clip_id: cid,
                            pinboard_id,
                        }));
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.status_toast = Some(format!("已归档 {count} 张卡片到「{board_name}」★"));
                view.refresh_clips(cx);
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
                        Ok(IpcResponse::ClipContent { content: Some(c) }) => {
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
                        IpcResponse::ClipContent { content: Some(c) } => c.files,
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
        if self.active_modal.is_some() {
            self.dismiss_modal(window, cx);
            return;
        }
        if self.context_menu.is_some() || self.pinboard_menu.is_some() {
            self.context_menu = None;
            self.pinboard_menu = None;
            cx.notify();
            return;
        }
        if !self.multi_selected.is_empty() {
            self.multi_selected.clear();
            cx.notify();
            return;
        }
        if self.quick_look_window.is_some() {
            self.close_quick_look(true, Some(window), cx);
            return;
        }
        self.hide_drawer(true, window, cx);
    }

    fn dismiss_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_modal = None;
        window.focus(&self.search_input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn open_create_pinboard_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.pinboard_menu = None;
        let next_idx = self.pinboards.len() % PINBOARD_COLORS.len();
        self.modal_input
            .update(cx, |inp, cx| inp.set_text("", window, cx));
        self.active_modal = Some(ActiveModal::PinboardEditor {
            editing_id: None,
            icon: PINBOARD_ICONS[next_idx % PINBOARD_ICONS.len()].to_string(),
            color: PINBOARD_COLORS[next_idx],
        });
        window.focus(&self.modal_input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn open_edit_pinboard_modal(
        &mut self,
        board: Pinboard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.pinboard_menu = None;
        self.modal_input
            .update(cx, |inp, cx| inp.set_text(board.name.clone(), window, cx));
        self.active_modal = Some(ActiveModal::PinboardEditor {
            editing_id: Some(board.id),
            icon: board.icon,
            color: board.color,
        });
        window.focus(&self.modal_input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn delete_pinboard_by_id(&mut self, board_id: i64, board_name: String, cx: &mut Context<Self>) {
        self.pinboard_menu = None;
        let rt = self.tokio_handle.clone();
        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::DeletePinboard { id: board_id }))
                })
                .await;
            let _ = this.update(cx, |view, cx| match resp {
                Ok(IpcResponse::Ok) => {
                    if view.active_pinboard == Some(board_id) {
                        view.active_pinboard = None;
                    }
                    view.status_toast = Some(format!("已删除看板「{board_name}」（历史条目已保留）"));
                    view.refresh_all(cx);
                }
                Ok(IpcResponse::Error { message }) => {
                    view.status_toast = Some(message);
                    cx.notify();
                }
                Err(err) => {
                    view.status_toast = Some(format!("删除看板失败：{err}"));
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn rename_selected_action(
        &mut self,
        _: &RenameSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_rename_modal(window, cx);
    }

    fn open_rename_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        self.context_menu = None;
        self.pinboard_menu = None;
        let initial = item.title_alias.unwrap_or_default();
        self.modal_input
            .update(cx, |inp, cx| inp.set_text(initial, window, cx));
        self.active_modal = Some(ActiveModal::RenameClip { clip_id: item.id });
        window.focus(&self.modal_input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn submit_active_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.active_modal.clone() else {
            return;
        };
        let input_val = self.modal_input.read(cx).text().trim().to_string();
        let rt = self.tokio_handle.clone();

        match modal {
            ActiveModal::TransformPalette {
                source_text,
                actions,
                selected_idx,
            } => {
                if let Some(&tid) = actions.get(selected_idx) {
                    self.apply_and_deliver_transform(tid, &source_text, true, window, cx);
                }
            }
            ActiveModal::PinboardEditor {
                editing_id,
                icon,
                color,
            } => {
                if input_val.is_empty() {
                    self.status_toast = Some("看板名称不能为空".into());
                    cx.notify();
                    return;
                }
                self.dismiss_modal(window, cx);
                let req = match editing_id {
                    Some(id) => IpcRequest::UpdatePinboard {
                        id,
                        name: input_val.clone(),
                        icon,
                        color,
                    },
                    None => IpcRequest::CreatePinboard {
                        name: input_val.clone(),
                        icon,
                        color,
                    },
                };
                cx.spawn(async move |this, cx| {
                    let resp = cx
                        .background_executor()
                        .spawn(async move { rt.block_on(send_request(&req)) })
                        .await;
                    let _ = this.update(cx, |view, cx| match resp {
                        Ok(IpcResponse::Pinboard(board)) => {
                            view.status_toast = Some(if editing_id.is_some() {
                                format!("已更新看板「{}」", board.name)
                            } else {
                                format!("已新建看板「{}」", board.name)
                            });
                            view.refresh_all(cx);
                        }
                        Ok(IpcResponse::Error { message }) => {
                            view.status_toast = Some(message);
                            cx.notify();
                        }
                        Err(err) => {
                            view.status_toast = Some(format!("保存看板失败：{err}"));
                            cx.notify();
                        }
                        _ => {}
                    });
                })
                .detach();
            }
            ActiveModal::RenameClip { clip_id } => {
                self.dismiss_modal(window, cx);
                let title_alias = (!input_val.is_empty()).then_some(input_val);
                let is_clearing = title_alias.is_none();
                cx.spawn(async move |this, cx| {
                    let resp = cx
                        .background_executor()
                        .spawn(async move {
                            rt.block_on(send_request(&IpcRequest::RenameClip {
                                id: clip_id,
                                title_alias,
                            }))
                        })
                        .await;
                    let _ = this.update(cx, |view, cx| match resp {
                        Ok(IpcResponse::Clip { clip: Some(_) }) => {
                            view.status_toast = Some(if is_clearing {
                                "已清除卡片别名".into()
                            } else {
                                "已更新卡片别名（可直接按别名或拼音搜索）".into()
                            });
                            view.refresh_clips(cx);
                        }
                        Ok(IpcResponse::Error { message }) => {
                            view.status_toast = Some(message);
                            cx.notify();
                        }
                        Err(err) => {
                            view.status_toast = Some(format!("重命名失败：{err}"));
                            cx.notify();
                        }
                        _ => {}
                    });
                })
                .detach();
            }
        }
    }

    fn edit_selected_action(
        &mut self,
        _: &EditSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_edit_clip_window(window, cx);
    }

    pub fn open_edit_clip_window(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.pinboard_menu = None;
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        if matches!(item.kind, ClipKind::Image | ClipKind::Files) {
            self.status_toast = Some("图片和文件条目不支持直接编辑文本".into());
            cx.notify();
            return;
        }
        let Some(drawer_handle) = self.self_handle else {
            return;
        };
        self.close_edit_window(false, None, cx);

        let bounds = window_ctrl::compute_quick_look_bounds(
            cx,
            680.0,
            440.0,
            DRAWER_HEIGHT,
            self.config.dock_position,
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
        let tokio_handle = self.tokio_handle.clone();
        let theme_mode = self.config.theme;
        let opening = cx.open_window(options, move |edit_win, cx| {
            window_ctrl::configure_overlay_window(edit_win);
            cx.new(|cx| {
                EditClipView::new(item, theme_mode, tokio_handle, drawer_handle, edit_win, cx)
            })
        });

        cx.spawn(async move |this, cx| {
            if let Ok(edit_handle) = opening.await {
                let _ = this.update(cx, |view, cx| {
                    view.edit_window = Some(edit_handle);
                    let _ = edit_handle.update(cx, |_, w, _| w.activate_window());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn close_edit_window(
        &mut self,
        refocus_drawer: bool,
        drawer_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.edit_window.take() {
            close_child_window(handle, cx);
        }
        if refocus_drawer
            && let Some(win) = drawer_window
        {
            win.activate_window();
            win.focus(&self.search_input.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub fn on_clip_edited(&mut self, drawer_window: &mut Window, cx: &mut Context<Self>) {
        self.close_edit_window(true, Some(drawer_window), cx);
        self.status_toast = Some("已保存正文修改并更新全文索引".into());
        self.refresh_clips(cx);
    }

    fn open_settings_action(
        &mut self,
        _: &OpenSettingsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_window(Some(window), cx);
    }

    pub fn open_settings_window(&mut self, _window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.pinboard_menu = None;
        if let Some(existing) = self.settings_window {
            if existing
                .update(cx, |_, w, _| w.activate_window())
                .is_ok()
            {
                return;
            }
            self.settings_window = None;
        }
        let Some(drawer_handle) = self.self_handle else {
            return;
        };

        let bounds = window_ctrl::compute_centered_window_bounds(cx, 580.0, 560.0);
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_background: WindowBackgroundAppearance::Blurred,
            titlebar: None,
            focus: true,
            show: true,
            ..Default::default()
        };
        let cfg = self.config.clone();
        let rt = self.tokio_handle.clone();
        let opening = cx.open_window(options, move |win, cx| {
            window_ctrl::configure_overlay_window(win);
            cx.new(|cx| SettingsView::new(cfg, rt, drawer_handle, win, cx))
        });

        cx.spawn(async move |this, cx| {
            if let Ok(handle) = opening.await {
                let _ = this.update(cx, |view, cx| {
                    view.settings_window = Some(handle);
                    let _ = handle.update(cx, |_, w, _| w.activate_window());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn close_settings_window(
        &mut self,
        refocus_drawer: bool,
        drawer_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.settings_window.take() {
            close_child_window(handle, cx);
        }
        if refocus_drawer
            && self.drawer_visible.get()
            && let Some(win) = drawer_window
        {
            win.activate_window();
            win.focus(&self.search_input.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub fn clear_unpinned_history(&mut self, cx: &mut Context<Self>) {
        let rt = self.tokio_handle.clone();
        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::ClearHistory {
                        keep_pinned: true,
                    }))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::Cleanup(rep)) = resp {
                    view.status_toast = Some(format!(
                        "已清空 {} 条非置顶历史（释放 {}）",
                        rep.deleted_clips,
                        format_byte_size(rep.freed_bytes as i64)
                    ));
                    view.refresh_all(cx);
                }
            });
        })
        .detach();
    }

    fn toggle_pin_selected(
        &mut self,
        _: &TogglePinSelected,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

        if self.multi_selected.len() > 1 {
            let ids = self.multi_selected.clone();
            self.pin_clips_to_board(ids, target_board, board_name, cx);
            return;
        }
        let Some(item) = self.items.get(self.selected_idx) else {
            return;
        };
        self.toggle_pin_for_board(item.id, target_board, board_name, cx);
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
        if self.active_modal.is_some() {
            return;
        }
        if self.multi_selected.len() > 1 {
            self.batch_delete_selected(cx);
        } else {
            self.delete_selected_item(cx);
        }
    }

    fn batch_delete_selected(&mut self, cx: &mut Context<Self>) {
        let ids = std::mem::take(&mut self.multi_selected);
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let rt = self.tokio_handle.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move {
                    for id in ids {
                        let _ = rt.block_on(send_request(&IpcRequest::DeleteClip { id }));
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.status_toast = Some(format!("已批量删除 {count} 张卡片"));
                view.refresh_clips(cx);
            });
        })
        .detach();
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
        self.multi_selected.clear();
        self.context_menu = None;
        self.pinboard_menu = None;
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
        if self.active_modal.is_some() {
            return;
        }
        self.open_or_toggle_quick_look(window, cx);
    }

    pub fn open_or_toggle_quick_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.pinboard_menu = None;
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

        let bounds = window_ctrl::compute_quick_look_bounds(
            cx,
            780.0,
            520.0,
            DRAWER_HEIGHT,
            self.config.dock_position,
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

        let tokio_handle = self.tokio_handle.clone();
        let theme_mode = self.config.theme;
        let opening = cx.open_window(options, move |ql_window, cx| {
            window_ctrl::configure_overlay_window(ql_window);
            cx.new(|cx| {
                QuickLookView::new(item, theme_mode, tokio_handle, drawer_handle, ql_window, cx)
            })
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
            close_child_window(ql_handle, cx);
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
            .update(cx, |ql_view, _, cx| ql_view.set_item(item.clone(), cx))
            .is_err()
        {
            // 若当前处于预览窗自身回调栈内，推迟至本轮结束后同步，避免误判为窗口已销毁
            let drawer = cx.entity().downgrade();
            cx.defer(move |cx| {
                if ql_handle
                    .update(cx, |ql_view, _, cx| ql_view.set_item(item, cx))
                    .is_err()
                {
                    let _ = drawer.update(cx, |view, _| {
                        if view.quick_look_window == Some(ql_handle) {
                            view.quick_look_window = None;
                        }
                    });
                }
            });
        }
    }

    fn on_shelf_wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu.is_some() || self.pinboard_menu.is_some() {
            self.context_menu = None;
            self.pinboard_menu = None;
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

    fn on_transform_wheel(
        &mut self,
        ev: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dy: f32 = ev.delta.pixel_delta(px(24.0)).y.into();
        if dy.abs() > 0.1 {
            let cur_y: f32 = self.transform_scroll.offset().y.into();
            self.transform_scroll
                .set_offset(point(px(0.0), px((cur_y + dy).min(0.0))));
            cx.notify();
        }
    }

    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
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
        theme: &ThemePalette,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.items.get(menu.item_idx)?;
        let clip_id = item.id;
        let kind = item.kind;
        let pinned_ids = item.pinboard_ids.clone();
        let boards = self.pinboards.clone();
        let can_edit = !matches!(kind, ClipKind::Image | ClipKind::Files);
        let is_multiline = item.meta.line_count.unwrap_or(1) > 1;
        let ids_for_stack = self.active_selection_ids();

        let est_height = 295.0_f32;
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
            .max_h(px(viewport_h - 16.0))
            .overflow_hidden()
            .py(px(4.0))
            .rounded(px(10.0))
            .bg(theme.modal_bg)
            .border_1()
            .border_color(theme.drawer_border)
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
                theme,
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
                theme,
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
                theme,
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
                theme,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.open_or_toggle_quick_look(w, cx);
                }),
            ));

        if kind == ClipKind::Image {
            panel = panel.child(menu_row(
                "ctx-ocr",
                "提取图片文字 (OCR)",
                "Vision",
                false,
                theme,
                cx.listener(move |v, _, _, cx| {
                    v.context_menu = None;
                    v.extract_ocr_for_clip(clip_id, cx);
                }),
            ));
        }

        if can_edit {
            panel = panel
                .child(menu_row(
                    "ctx-transform",
                    "文本转换管道…",
                    "⌘T",
                    false,
                    theme,
                    cx.listener(|v, _, w, cx| {
                        v.open_transform_palette(w, cx);
                    }),
                ))
                .child(menu_row(
                    "ctx-edit-text",
                    "编辑文本内容",
                    "⌘E",
                    false,
                    theme,
                    cx.listener(|v, _, w, cx| {
                        v.open_edit_clip_window(w, cx);
                    }),
                ));
        }

        panel = panel
            .child(menu_row(
                "ctx-rename",
                "重命名 / 添加备注",
                "⌘R",
                false,
                theme,
                cx.listener(|v, _, w, cx| {
                    v.open_rename_modal(w, cx);
                }),
            ))
            .child(menu_row(
                "ctx-stack-push",
                "加入 Paste Stack 队列",
                "⇧⌘C",
                false,
                theme,
                cx.listener(move |v, _, w, cx| {
                    v.push_clips_to_stack(ids_for_stack.clone(), w, cx);
                }),
            ));

        if can_edit && is_multiline {
            panel = panel.child(menu_row(
                "ctx-stack-split",
                "按行拆分入队 (Split)",
                "",
                false,
                theme,
                cx.listener(|v, _, w, cx| {
                    v.split_selected_into_stack(w, cx);
                }),
            ));
        }

        if kind == ClipKind::Link {
            panel = panel.child(menu_row(
                "ctx-open-link",
                "在浏览器中打开",
                "↗",
                false,
                theme,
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
                theme,
                cx.listener(|v, _, w, cx| {
                    v.context_menu = None;
                    v.reveal_selected_file(w, cx);
                }),
            ));
        }

        if !boards.is_empty() {
            panel = panel.child(menu_divider(theme));
            for board in boards.into_iter().take(2) {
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
                    theme,
                    cx.listener(move |v, _, _, cx| {
                        v.context_menu = None;
                        v.toggle_pin_for_board(clip_id, bid, bname.clone(), cx);
                    }),
                ));
            }
        }

        panel = panel.child(menu_divider(theme)).child(menu_row(
            "ctx-delete",
            "删除此记录",
            "⌘⌫",
            true,
            theme,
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

    fn render_pinboard_menu(
        &self,
        menu: &PinboardMenuState,
        theme: &ThemePalette,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let board = menu.board.clone();
        let board_for_edit = board.clone();
        let board_id = board.id;
        let board_name = board.name.clone();
        let can_delete = self.pinboards.len() > 1;
        let left_x = f32::from(menu.anchor.x)
            .min((viewport_w - 176.0).max(8.0))
            .max(8.0);
        let top_y = f32::from(menu.anchor.y).clamp(40.0, 200.0);

        let mut panel = div()
            .id("pinboard-ctx-menu")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(164.0))
            .py(px(5.0))
            .rounded(px(10.0))
            .bg(theme.modal_bg)
            .border_1()
            .border_color(theme.drawer_border)
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(menu_row(
                "pb-ctx-edit",
                "编辑看板…",
                "",
                false,
                theme,
                cx.listener(move |v, _, w, cx| {
                    v.open_edit_pinboard_modal(board_for_edit.clone(), w, cx);
                }),
            ));

        if can_delete {
            panel = panel.child(menu_row(
                "pb-ctx-del",
                "删除此看板",
                "",
                true,
                theme,
                cx.listener(move |v, _, _, cx| {
                    v.delete_pinboard_by_id(board_id, board_name.clone(), cx);
                }),
            ));
        }

        div()
            .id("pb-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.pinboard_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|v, _, _, cx| {
                    v.pinboard_menu = None;
                    cx.notify();
                }),
            )
            .child(panel)
            .into_any_element()
    }

    fn render_active_modal(
        &self,
        modal: &ActiveModal,
        theme: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dialog = match modal {
            ActiveModal::TransformPalette {
                source_text,
                actions,
                selected_idx,
            } => {
                let cur_action = actions
                    .get(*selected_idx)
                    .copied()
                    .unwrap_or(TransformId::TrimWhitespace);
                let preview_res = apply_transform(cur_action, source_text);
                let (preview_str, is_err) = match preview_res {
                    Ok(s) => (s.chars().take(600).collect::<String>(), false),
                    Err(e) => (e.to_string(), true),
                };
                let src_for_paste = source_text.clone();
                let src_for_copy = source_text.clone();

                div()
                    .w(px(720.0))
                    .h(px(278.0))
                    .rounded(px(12.0))
                    .bg(theme.modal_bg)
                    .border_1()
                    .border_color(theme.drawer_border)
                    .shadow_lg()
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child("文本与代码转换管道（20 种内置动作 · 实时预览）"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child("↑/↓ 切换 · Enter 转换并粘贴 · ⌘C 仅复制 · Esc 取消"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_row()
                            .gap(px(10.0))
                            // Left: transform list
                            .child(
                                div()
                                    .id("transform-list-scroll")
                                    .w(px(310.0))
                                    .h_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.transform_scroll)
                                    .on_scroll(cx.listener(Self::on_transform_wheel))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .children(actions.iter().enumerate().map(|(i, &tid)| {
                                        let active = i == *selected_idx;
                                        let src_click = source_text.clone();
                                        div()
                                            .id(("tr-opt", i))
                                            .px(px(9.0))
                                            .py(px(5.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(if active {
                                                theme.accent
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .hover(|s| {
                                                s.bg(if active {
                                                    theme.accent
                                                } else {
                                                    theme.pill_bg
                                                })
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |v, ev: &gpui::MouseDownEvent, w, cx| {
                                                    if let Some(ActiveModal::TransformPalette {
                                                        selected_idx,
                                                        ..
                                                    }) = &mut v.active_modal
                                                    {
                                                        *selected_idx = i;
                                                    }
                                                    if ev.click_count >= 2 {
                                                        v.apply_and_deliver_transform(
                                                            tid, &src_click, true, w, cx,
                                                        );
                                                    } else {
                                                        cx.notify();
                                                    }
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(if active {
                                                        rgb(0xFFFFFF)
                                                    } else {
                                                        theme.text_primary
                                                    })
                                                    .truncate()
                                                    .child(tid.label_zh()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(if active {
                                                        rgba(0xFFFFFF28)
                                                    } else {
                                                        theme.pill_bg
                                                    })
                                                    .text_size(px(10.0))
                                                    .text_color(if active {
                                                        rgb(0xFFFFFF)
                                                    } else {
                                                        theme.text_muted
                                                    })
                                                    .flex_none()
                                                    .child(tid.category()),
                                            )
                                    })),
                            )
                            // Right: live output preview + actions
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .w_full()
                                            .rounded(px(8.0))
                                            .bg(theme.code_bg)
                                            .border_1()
                                            .border_color(theme.divider)
                                            .p(px(10.0))
                                            .overflow_hidden()
                                            .whitespace_normal()
                                            .text_size(px(12.0))
                                            .line_height(px(17.5))
                                            .text_color(if is_err {
                                                theme.danger
                                            } else {
                                                theme.text_primary
                                            })
                                            .child(SharedString::from(preview_str)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .id("tr-copy-only")
                                                    .px(px(11.0))
                                                    .py(px(5.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(theme.pill_bg)
                                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                                    .text_size(px(12.0))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |v, _, w, cx| {
                                                            v.apply_and_deliver_transform(
                                                                cur_action,
                                                                &src_for_copy,
                                                                false,
                                                                w,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                    .child("仅复制 (⌘C)"),
                                            )
                                            .child(
                                                div()
                                                    .id("tr-apply-paste")
                                                    .px(px(13.0))
                                                    .py(px(5.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(theme.accent)
                                                    .hover(|s| s.bg(theme.accent_hover))
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(0xFFFFFF))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |v, _, w, cx| {
                                                            v.apply_and_deliver_transform(
                                                                cur_action,
                                                                &src_for_paste,
                                                                true,
                                                                w,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                    .child("转换并粘贴 ⏎"),
                                            ),
                                    ),
                            ),
                    )
            }
            ActiveModal::PinboardEditor {
                editing_id,
                icon,
                color,
            } => {
                let title = if editing_id.is_some() {
                    "编辑置顶看板"
                } else {
                    "新建置顶看板"
                };
                let cur_icon = icon.clone();
                let cur_color = *color;

                div()
                    .w(px(420.0))
                    .rounded(px(12.0))
                    .bg(theme.modal_bg)
                    .border_1()
                    .border_color(theme.drawer_border)
                    .shadow_lg()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(title),
                    )
                    .child(self.modal_input.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .children(PINBOARD_ICONS.iter().enumerate().map(|(i, ic)| {
                                let active = cur_icon == *ic;
                                let ic_str = (*ic).to_string();
                                div()
                                    .id(("pb-icon", i))
                                    .w(px(30.0))
                                    .h(px(28.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if active { theme.accent } else { theme.pill_bg })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |v, _, _, cx| {
                                            if let Some(ActiveModal::PinboardEditor {
                                                icon, ..
                                            }) = &mut v.active_modal
                                            {
                                                *icon = ic_str.clone();
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(*ic)
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .children(PINBOARD_COLORS.iter().enumerate().map(|(i, &col)| {
                                let active = cur_color == col;
                                div()
                                    .id(("pb-col", i))
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .bg(rgb(col))
                                    .border_2()
                                    .border_color(if active {
                                        theme.text_primary
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |v, _, _, cx| {
                                            if let Some(ActiveModal::PinboardEditor {
                                                color, ..
                                            }) = &mut v.active_modal
                                            {
                                                *color = col;
                                                cx.notify();
                                            }
                                        }),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("modal-cancel")
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.pill_bg)
                                    .text_size(px(12.0))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, w, cx| v.dismiss_modal(w, cx)),
                                    )
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id("modal-submit")
                                    .px(px(14.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.accent)
                                    .text_size(px(12.0))
                                    .text_color(rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, w, cx| v.submit_active_modal(w, cx)),
                                    )
                                    .child("保存 ⏎"),
                            ),
                    )
            }
            ActiveModal::RenameClip { .. } => div()
                .w(px(400.0))
                .rounded(px(12.0))
                .bg(theme.modal_bg)
                .border_1()
                .border_color(theme.drawer_border)
                .shadow_lg()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("重命名卡片 / 添加检索备注"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text_muted)
                        .child("支持按自定义别名和拼音首字母搜索，留空保存可清除别名"),
                )
                .child(self.modal_input.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("rename-cancel")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(theme.pill_bg)
                                .text_size(px(12.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|v, _, w, cx| v.dismiss_modal(w, cx)),
                                )
                                .child("取消"),
                        )
                        .child(
                            div()
                                .id("rename-save")
                                .px(px(14.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(theme.accent)
                                .text_size(px(12.0))
                                .text_color(rgb(0xFFFFFF))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|v, _, w, cx| v.submit_active_modal(w, cx)),
                                )
                                .child("保存 ⏎"),
                        ),
                ),
        };

        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000066))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, w, cx| v.dismiss_modal(w, cx)),
            )
            .child(dialog)
            .into_any_element()
    }
}

fn menu_divider(theme: &ThemePalette) -> impl IntoElement {
    div().my(px(3.0)).mx(px(8.0)).h(px(1.0)).bg(theme.divider)
}

fn menu_row(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    shortcut: impl Into<SharedString>,
    danger: bool,
    theme: &ThemePalette,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hover_bg = if danger {
        theme.danger_soft
    } else {
        theme.accent_soft
    };
    div()
        .id(id)
        .mx(px(5.0))
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .text_size(px(11.5))
        .text_color(if danger {
            theme.danger
        } else {
            theme.text_primary
        })
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(div().truncate().child(label.into()))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(if danger {
                    theme.danger
                } else {
                    theme.text_muted
                })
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
        let theme = ThemePalette::resolve(self.config.theme, window.appearance());
        self.search_input
            .update(cx, |inp, _| inp.set_dark_mode(theme.is_dark));
        self.modal_input
            .update(cx, |inp, _| inp.set_dark_mode(theme.is_dark));

        let viewport_size = window.viewport_size();
        let viewport_w: f32 = f32::from(viewport_size.width).max(600.0);
        let viewport_h: f32 = f32::from(viewport_size.height).max(DRAWER_HEIGHT);

        let scroll_x: f32 = f32::from(-self.scroll_handle.offset().x).max(0.0);
        let total_items = self.items.len();
        let start_idx = ((scroll_x / CARD_STRIDE).floor() as usize).saturating_sub(2);
        let visible_slots = ((viewport_w / CARD_STRIDE).ceil() as usize + 5).max(8);
        let end_idx = (start_idx + visible_slots).min(total_items);
        let left_spacer_w = (start_idx as f32) * CARD_STRIDE;
        let right_spacer_w = (total_items.saturating_sub(end_idx) as f32) * CARD_STRIDE;

        let visible_cards: Vec<_> = (start_idx..end_idx)
            .map(|idx| {
                let item = &self.items[idx];
                let multi_order = self
                    .multi_selected
                    .iter()
                    .position(|&id| id == item.id)
                    .map(|p| p + 1);
                let drag_ids = if multi_order.is_some() {
                    self.multi_selected.clone()
                } else {
                    vec![item.id]
                };
                render_clip_card(
                    idx,
                    item,
                    idx == self.selected_idx,
                    multi_order,
                    drag_ids,
                    &theme,
                    cx,
                )
            })
            .collect();

        let metrics_text = if self.daemon_connected {
            format!(
                "{:.1} ms · {}/{} 条 · {:.1} MB",
                self.last_query_ms,
                self.items.len(),
                self.total_count,
                self.daemon_rss_kb as f64 / 1024.0,
            )
        } else {
            "未连接 clipd".to_string()
        };

        let stack_label = if self.stack_state.active {
            format!("● 队列 {}", self.stack_state.items.len())
        } else if !self.stack_state.items.is_empty() {
            format!("队列 {}", self.stack_state.items.len())
        } else {
            "队列".to_string()
        };
        let stack_highlighted = self.stack_state.active || !self.stack_state.items.is_empty();

        let all_active = self.active_pinboard.is_none();
        let multi_count = self.multi_selected.len();
        let context_menu_el = self
            .context_menu
            .as_ref()
            .and_then(|menu| self.render_context_menu(menu, &theme, viewport_w, viewport_h, cx));
        let pinboard_menu_el = self
            .pinboard_menu
            .as_ref()
            .map(|menu| self.render_pinboard_menu(menu, &theme, viewport_w, cx));
        let modal_el = self
            .active_modal
            .as_ref()
            .map(|m| self.render_active_modal(m, &theme, cx));

        div()
            .id("maccy-neo-drawer")
            .key_context("Drawer")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.drawer_bg)
            .border_t_1()
            .border_b_1()
            .border_color(theme.drawer_border)
            .text_color(theme.text_primary)
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::extend_select_prev))
            .on_action(cx.listener(Self::extend_select_next))
            .on_action(cx.listener(Self::transform_up))
            .on_action(cx.listener(Self::transform_down))
            .on_action(cx.listener(Self::confirm_paste))
            .on_action(cx.listener(Self::confirm_plain_paste))
            .on_action(cx.listener(Self::copy_selected_action))
            .on_action(cx.listener(Self::close_drawer))
            .on_action(cx.listener(Self::toggle_pin_selected))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::rename_selected_action))
            .on_action(cx.listener(Self::edit_selected_action))
            .on_action(cx.listener(Self::open_transform_palette_action))
            .on_action(cx.listener(Self::push_selected_to_stack_action))
            .on_action(cx.listener(Self::toggle_keep_open_action))
            .on_action(cx.listener(Self::open_settings_action))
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
            // Top bar: Search + Pinboards (drop targets!) + "+" + Stack (drop target!) + Pause + Settings
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(18.0))
                    .pt(px(12.0))
                    .pb(px(10.0))
                    .child(div().w(px(320.0)).flex_none().child(self.search_input.clone()))
                    // Pinboard tabs + "+" button
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .flex_1()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("tab-all")
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .flex_none()
                                    .text_size(px(12.5))
                                    .bg(if all_active {
                                        theme.accent
                                    } else {
                                        theme.pill_bg
                                    })
                                    .text_color(if all_active {
                                        rgb(0xFFFFFF)
                                    } else {
                                        theme.text_secondary
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.switch_pinboard(None, cx)),
                                    )
                                    .child("全部历史"),
                            )
                            .children(self.pinboards.iter().map(|board| {
                                let bid = board.id;
                                let bname = board.name.clone();
                                let active = self.active_pinboard == Some(bid);
                                let label = format!("{} {}", board.icon, board.name);
                                let board_for_menu = board.clone();
                                let drop_color = rgb(board.color);
                                div()
                                    .id(("tab-board", bid as usize))
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .flex_none()
                                    .text_size(px(12.5))
                                    .bg(if active {
                                        rgb(board.color)
                                    } else {
                                        theme.pill_bg
                                    })
                                    .text_color(if active {
                                        rgb(0xFFFFFF)
                                    } else {
                                        theme.text_secondary
                                    })
                                    .drag_over::<DraggedClips>(move |s, _, _, _| {
                                        s.bg(drop_color).text_color(rgb(0xFFFFFF))
                                    })
                                    .on_drop::<DraggedClips>(cx.listener(
                                        move |v, drag: &DraggedClips, _, cx| {
                                            v.pin_clips_to_board(
                                                drag.clip_ids.clone(),
                                                bid,
                                                bname.clone(),
                                                cx,
                                            );
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |v, _, _, cx| {
                                            v.switch_pinboard(Some(bid), cx);
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |v, ev: &gpui::MouseDownEvent, _, cx| {
                                            v.context_menu = None;
                                            v.pinboard_menu = Some(PinboardMenuState {
                                                board: board_for_menu.clone(),
                                                anchor: ev.position,
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(SharedString::from(label))
                            }))
                            .child(
                                div()
                                    .id("btn-add-pinboard")
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(theme.pill_bg)
                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                    .text_size(px(14.0))
                                    .text_color(theme.text_secondary)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, w, cx| {
                                            v.open_create_pinboard_modal(w, cx);
                                        }),
                                    )
                                    .child("+"),
                            ),
                    )
                    // Status & quick actions
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .flex_none()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(SharedString::from(metrics_text)),
                            )
                            .child(
                                div()
                                    .id("btn-stack")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .bg(if stack_highlighted {
                                        rgb(0x8B5CF6)
                                    } else {
                                        theme.pill_bg
                                    })
                                    .text_color(if stack_highlighted {
                                        rgb(0xFFFFFF)
                                    } else {
                                        theme.text_secondary
                                    })
                                    .drag_over::<DraggedClips>(|s, _, _, _| {
                                        s.bg(rgb(0x8B5CF6)).text_color(rgb(0xFFFFFF))
                                    })
                                    .on_drop::<DraggedClips>(cx.listener(
                                        |v, drag: &DraggedClips, w, cx| {
                                            v.push_clips_to_stack(drag.clip_ids.clone(), w, cx);
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| {
                                            v.open_or_toggle_stack_window(cx);
                                        }),
                                    )
                                    .child(SharedString::from(stack_label)),
                            )
                            .child(
                                div()
                                    .id("btn-keep-open")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .bg(if self.keep_open {
                                        rgb(0xF59E0B)
                                    } else {
                                        theme.pill_bg
                                    })
                                    .text_color(if self.keep_open {
                                        rgb(0xFFFFFF)
                                    } else {
                                        theme.text_secondary
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.toggle_keep_open(cx)),
                                    )
                                    .child(if self.keep_open {
                                        "📌 已固定"
                                    } else {
                                        "📌 固定"
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-pause")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .bg(if self.daemon_paused {
                                        rgb(0xEF4444)
                                    } else {
                                        theme.pill_bg
                                    })
                                    .text_color(if self.daemon_paused {
                                        rgb(0xFFFFFF)
                                    } else {
                                        theme.text_secondary
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.toggle_pause(cx)),
                                    )
                                    .child(if self.daemon_paused {
                                        "暂停中"
                                    } else {
                                        "录制中"
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-settings")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.pill_bg)
                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                    .text_size(px(12.0))
                                    .text_color(theme.text_secondary)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, w, cx| {
                                            v.open_settings_window(Some(w), cx);
                                        }),
                                    )
                                    .child("⚙"),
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
                                .text_color(theme.text_muted)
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
                                .bg(theme.pill_bg)
                                .text_size(px(12.0))
                                .text_color(theme.text_muted)
                                .child("加载更多…"),
                        )
                    }),
            )
            // Bottom bar: Multi-select action bar OR shortcut hints + toast
            .child(if multi_count > 1 {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(18.0))
                    .pb(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(rgb(0x8B5CF6))
                                    .text_size(px(11.0))
                                    .text_color(rgb(0xFFFFFF))
                                    .child(SharedString::from(format!("已多选 {multi_count} 项"))),
                            )
                            .child(batch_pill(
                                "ms-merge-nl",
                                "换行合并粘贴 ⏎",
                                true,
                                &theme,
                                cx.listener(|v, _, w, cx| v.paste_multi_selected("\n", w, cx)),
                            ))
                            .child(batch_pill(
                                "ms-merge-sp",
                                "空格合并",
                                false,
                                &theme,
                                cx.listener(|v, _, w, cx| v.paste_multi_selected(" ", w, cx)),
                            ))
                            .child(batch_pill(
                                "ms-merge-comma",
                                "逗号合并",
                                false,
                                &theme,
                                cx.listener(|v, _, w, cx| v.paste_multi_selected(", ", w, cx)),
                            ))
                            .child(batch_pill(
                                "ms-to-stack",
                                "加入队列 ⇧⌘C",
                                false,
                                &theme,
                                cx.listener(|v, _, w, cx| {
                                    let ids = v.multi_selected.clone();
                                    v.push_clips_to_stack(ids, w, cx);
                                }),
                            ))
                            .child(batch_pill(
                                "ms-del",
                                "批量删除 ⌘⌫",
                                false,
                                &theme,
                                cx.listener(|v, _, _, cx| v.batch_delete_selected(cx)),
                            )),
                    )
                    .child(
                        div()
                            .id("ms-clear")
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|v, _, _, cx| {
                                    v.multi_selected.clear();
                                    cx.notify();
                                }),
                            )
                            .child("取消多选 (Esc)"),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(18.0))
                    .pb(px(8.0))
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child("←/→ 选卡 · ⇧←/→ 或 ⌘点击多选 · 拖拽卡片入看板/队列 · ⌘T 文本转换 · Space 预览 · ⌘R 备注 · ⌘E 编辑")
                    .when_some(self.status_toast.clone(), |el, msg| {
                        el.child(div().text_color(theme.accent_text).child(SharedString::from(msg)))
                    })
                    .into_any_element()
            })
            // Floating overlays (menus + modal)
            .when_some(context_menu_el, |el, menu| el.child(menu))
            .when_some(pinboard_menu_el, |el, menu| el.child(menu))
            .when_some(modal_el, |el, modal| el.child(modal))
    }
}

/// 关闭并移除子窗口；若当前正处于该子窗口的回调栈内导致 `handle.update` 重入失败，
/// 则自动通过 `cx.defer` 推迟至本轮更新结束后执行关闭，彻底避免窗口卡死在屏幕上。
fn close_child_window<V: 'static>(handle: WindowHandle<V>, cx: &mut App) {
    let closed_now = handle
        .update(cx, |_, w, _| {
            window_ctrl::hide_window_native(w);
            w.remove_window();
        })
        .is_ok();
    if !closed_now {
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, w, _| {
                window_ctrl::hide_window_native(w);
                w.remove_window();
            });
        });
    }
}

fn batch_pill(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    primary: bool,
    theme: &ThemePalette,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(9.0))
        .py(px(2.5))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(px(11.0))
        .bg(if primary { theme.accent } else { theme.pill_bg })
        .text_color(if primary {
            rgb(0xFFFFFF)
        } else {
            theme.text_primary
        })
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label)
}
