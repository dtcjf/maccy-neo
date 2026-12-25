use crate::card::{CARD_GAP, CARD_STRIDE, render_clip_card};
use crate::search_input::{SearchInput, SearchInputEvent};
use clip_core::{ActiveAppInfo, ClipItem, PasteOutcome, PastePayload, Pinboard, SearchQuery};
use clip_ipc::{IpcRequest, IpcResponse, send_request};
use clip_platform::{AutoPaster, create_paster};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, ScrollEvent,
    ScrollHandle, SharedString, Subscription, Window, actions, div, point, prelude::*, px, rgb,
    rgba,
};
use std::sync::Arc;
use tracing::{info, warn};

actions!(
    drawer,
    [
        SelectPrev,
        SelectNext,
        ConfirmPaste,
        ConfirmPlainPaste,
        CloseDrawer,
        TogglePinSelected,
        DeleteSelected,
        NextPinboard,
        PrevPinboard,
        ToggleQuickLook,
        QuickPaste1,
        QuickPaste2,
        QuickPaste3,
        QuickPaste4,
        QuickPaste5,
        QuickPaste6,
        QuickPaste7,
        QuickPaste8,
        QuickPaste9,
    ]
);

pub struct DrawerView {
    focus_handle: FocusHandle,
    search_input: Entity<SearchInput>,
    _search_sub: Subscription,
    scroll_handle: ScrollHandle,
    paster: Arc<dyn AutoPaster>,
    tokio_handle: tokio::runtime::Handle,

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

    selected_idx: usize,
    quick_look_open: bool,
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
        ]);
    }

    pub fn new(
        tokio_handle: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            SearchInput::new("搜索剪贴板（支持中文、拼音首字母、type:code / app:vscode）…", cx)
        });
        let search_sub = cx.subscribe(&search_input, |this, _, event, cx| match event {
            SearchInputEvent::Changed => {
                this.selected_idx = 0;
                this.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                this.refresh_clips(cx);
            }
        });

        let focus_handle = cx.focus_handle();
        window.focus(&search_input.read(cx).focus_handle(cx), cx);

        let mut view = Self {
            focus_handle,
            search_input,
            _search_sub: search_sub,
            scroll_handle: ScrollHandle::new(),
            paster: Arc::from(create_paster()),
            tokio_handle,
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
            selected_idx: 0,
            quick_look_open: false,
            status_toast: None,
        };
        view.refresh_all(cx);
        view
    }

    pub fn on_drawer_shown(
        &mut self,
        prev_app: Option<ActiveAppInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.previous_app = prev_app;
        self.quick_look_open = false;
        self.status_toast = None;
        self.selected_idx = 0;
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.search_input.update(cx, |input, cx| input.clear(window, cx));
        window.focus(&self.search_input.read(cx).focus_handle(cx), cx);
        self.refresh_all(cx);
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
                        limit: 80,
                        offset: 0,
                    })))
                })
                .await;

            let _ = this.update(cx, |view, cx| match resp {
                Ok(IpcResponse::Clips(res)) => {
                    view.daemon_connected = true;
                    view.items = res.items;
                    view.total_count = res.total_count;
                    view.last_query_ms = res.query_ms;
                    if view.selected_idx >= view.items.len() {
                        view.selected_idx = view.items.len().saturating_sub(1);
                    }
                    cx.notify();
                }
                Err(err) => {
                    view.daemon_connected = false;
                    view.status_toast = Some(format!("未连接 clipd：{err}"));
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    pub fn select_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        self.selected_idx = idx.min(self.items.len() - 1);
        self.ensure_selected_visible();
        cx.notify();
    }

    fn ensure_selected_visible(&self) {
        let card_left = (self.selected_idx as f32) * CARD_STRIDE;
        let current_scroll_x: f32 = (-self.scroll_handle.offset().x).into();
        let viewport_approx = 1100.0_f32;
        if card_left < current_scroll_x {
            self.scroll_handle.set_offset(point(px(-card_left), px(0.0)));
        } else if card_left + CARD_STRIDE > current_scroll_x + viewport_approx {
            let target = (card_left + CARD_STRIDE - viewport_approx).max(0.0);
            self.scroll_handle.set_offset(point(px(-target), px(0.0)));
        }
    }

    fn select_prev(&mut self, _: &SelectPrev, _window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_idx > 0 {
            self.selected_idx -= 1;
            self.ensure_selected_visible();
            cx.notify();
        }
    }

    fn select_next(&mut self, _: &SelectNext, _window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_idx + 1 < self.items.len() {
            self.selected_idx += 1;
            self.ensure_selected_visible();
            cx.notify();
        }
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

    fn quick_paste_slot(&mut self, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        if slot < self.items.len() {
            self.selected_idx = slot;
            self.paste_selected(false, window, cx);
        }
    }

    pub fn paste_selected(&mut self, plain_text: bool, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected_idx).cloned() else {
            return;
        };
        let rt = self.tokio_handle.clone();
        let paster = Arc::clone(&self.paster);
        let prev_app = self.previous_app.clone();

        cx.hide();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let resp = rt.block_on(send_request(&IpcRequest::GetClipContent { id: item.id }))?;
                    let content = match resp {
                        IpcResponse::ClipContent(Some(c)) => c,
                        _ => anyhow::bail!("clip content not found"),
                    };
                    let _ = rt.block_on(send_request(&IpcRequest::TouchClip { id: item.id }));

                    let payload = PastePayload {
                        text: content.text.or_else(|| Some(item.preview_text.clone())),
                        html: content.html,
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
                        view.status_toast =
                            Some("已复制到剪贴板（在系统设置授予辅助功能权限可启用自动回贴）".into());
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

    fn close_drawer(&mut self, _: &CloseDrawer, _window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_look_open {
            self.quick_look_open = false;
            cx.notify();
            return;
        }
        cx.hide();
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
        let target_board = self
            .active_pinboard
            .or_else(|| self.pinboards.first().map(|p| p.id))
            .unwrap_or(1);
        let rt = self.tokio_handle.clone();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::TogglePinboard {
                        clip_id,
                        pinboard_id: target_board,
                    }))
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::PinnedState { pinned }) = res {
                    view.status_toast = Some(if pinned {
                        "已收藏到常用置顶 ★".into()
                    } else {
                        "已从置顶分组移除".into()
                    });
                    view.refresh_clips(cx);
                }
            });
        })
        .detach();
    }

    fn delete_selected(&mut self, _: &DeleteSelected, _window: &mut Window, cx: &mut Context<Self>) {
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
                view.status_toast = Some("已删除选中卡片".into());
                view.refresh_clips(cx);
            });
        })
        .detach();
    }

    fn switch_pinboard(&mut self, board_id: Option<i64>, cx: &mut Context<Self>) {
        self.active_pinboard = board_id;
        self.selected_idx = 0;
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.items.is_empty() {
            self.quick_look_open = !self.quick_look_open;
            cx.notify();
        }
    }

    fn on_shelf_wheel(
        &mut self,
        ev: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = ev.delta.pixel_delta(px(20.0));
        let dx: f32 = if f32::from(delta.x).abs() > 0.1 {
            delta.x.into()
        } else {
            delta.y.into()
        };
        let cur_x: f32 = self.scroll_handle.offset().x.into();
        let max_scroll = ((self.items.len() as f32) * CARD_STRIDE - 800.0).max(0.0);
        let next_x = (cur_x + dx).clamp(-max_scroll, 0.0);
        self.scroll_handle.set_offset(point(px(next_x), px(0.0)));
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
}

impl Focusable for DrawerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DrawerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Horizontal virtualization window based on current scroll offset
        let scroll_x: f32 = f32::from(-self.scroll_handle.offset().x).max(0.0);
        let total_items = self.items.len();
        let start_idx = ((scroll_x / CARD_STRIDE).floor() as usize).saturating_sub(2);
        let visible_slots = 12usize;
        let end_idx = (start_idx + visible_slots).min(total_items);
        let left_spacer_w = (start_idx as f32) * CARD_STRIDE;
        let right_spacer_w = (total_items.saturating_sub(end_idx) as f32) * CARD_STRIDE;

        let visible_cards: Vec<_> = (start_idx..end_idx)
            .map(|idx| render_clip_card(idx, &self.items[idx], idx == self.selected_idx, cx))
            .collect();

        let metrics_text = if self.daemon_connected {
            format!(
                "{:.1} ms · {} 条 · 守护 {:.1} MB{}",
                self.last_query_ms,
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
            .on_action(cx.listener(Self::close_drawer))
            .on_action(cx.listener(Self::toggle_pin_selected))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::next_pinboard))
            .on_action(cx.listener(Self::prev_pinboard))
            .on_action(cx.listener(Self::toggle_quick_look))
            .on_action(cx.listener(|v, _: &QuickPaste1, w, cx| v.quick_paste_slot(0, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste2, w, cx| v.quick_paste_slot(1, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste3, w, cx| v.quick_paste_slot(2, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste4, w, cx| v.quick_paste_slot(3, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste5, w, cx| v.quick_paste_slot(4, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste6, w, cx| v.quick_paste_slot(5, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste7, w, cx| v.quick_paste_slot(6, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste8, w, cx| v.quick_paste_slot(7, w, cx)))
            .on_action(cx.listener(|v, _: &QuickPaste9, w, cx| v.quick_paste_slot(8, w, cx)))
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
                                .child("暂无匹配的剪贴板记录 — 复制任意文本、代码、色值或截图即可实时呈现"),
                        )
                    })
                    .when(left_spacer_w > 0.0, |el| {
                        el.child(div().flex_none().w(px(left_spacer_w)).h(px(1.0)))
                    })
                    .children(visible_cards)
                    .when(right_spacer_w > 0.0, |el| {
                        el.child(div().flex_none().w(px(right_spacer_w)).h(px(1.0)))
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
                    .child("←/→ 选卡 · Enter 直接回贴 · Shift+Enter 纯文本 · ⌘1-9 秒贴 · ⌘P 置顶 · ⌘Y 预览 · Esc 关闭")
                    .when_some(self.status_toast.clone(), |el, msg| {
                        el.child(div().text_color(rgb(0x60A5FA)).child(SharedString::from(msg)))
                    }),
            )
            // Optional inline Quick Look preview overlay
            .when(self.quick_look_open, |el| {
                if let Some(item) = self.items.get(self.selected_idx) {
                    el.child(
                        div()
                            .id("quick-look-overlay")
                            .absolute()
                            .inset_0()
                            .bg(rgba(0x0B0E14EB))
                            .p(px(20.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x93C5FD))
                                            .child(SharedString::from(format!(
                                                "快速预览 · {} ({})",
                                                item.source_app_name,
                                                item.kind.label_zh()
                                            ))),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(0x94A3B8))
                                            .child("按 Esc 或 ⌘Y 返回卡片流"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .rounded(px(8.0))
                                    .bg(rgb(0x161A22))
                                    .p(px(12.0))
                                    .text_size(px(13.0))
                                    .line_height(px(19.0))
                                    .text_color(rgb(0xF1F5F9))
                                    .child(SharedString::from(item.preview_text.clone())),
                            ),
                    )
                } else {
                    el
                }
            })
    }
}
