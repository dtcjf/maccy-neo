use crate::drawer::DrawerView;
use crate::theme::ThemePalette;
use crate::window_ctrl;
use clip_core::{ClipKind, PastePayload, StackEntry, StackMode, StackState, ThemeMode};
use clip_ipc::{IpcRequest, IpcResponse, send_request};
use clip_platform::{AutoPaster, create_paster};
use gpui::{
    App, Context, FocusHandle, Focusable, KeyBinding, MouseButton, ScrollEvent, ScrollHandle,
    SharedString, Subscription, Window, WindowHandle, actions, div, point, prelude::*, px, rgb,
};
use std::sync::Arc;
use std::time::Duration;

actions!(stack_panel, [CloseStackPanel, StackPasteNextAction]);

pub struct StackPanelView {
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    tokio_handle: tokio::runtime::Handle,
    paster: Arc<dyn AutoPaster>,
    drawer_handle: WindowHandle<DrawerView>,
    _appearance_sub: Subscription,

    theme_mode: ThemeMode,
    state: StackState,
    status_msg: Option<String>,
}

impl StackPanelView {
    pub fn bind_keys(cx: &mut App) {
        cx.bind_keys([
            KeyBinding::new("escape", CloseStackPanel, Some("StackPanel")),
            KeyBinding::new("enter", StackPasteNextAction, Some("StackPanel")),
        ]);
    }

    pub fn new(
        initial_state: StackState,
        theme_mode: ThemeMode,
        tokio_handle: tokio::runtime::Handle,
        drawer_handle: WindowHandle<DrawerView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let appearance_sub = window.observe_window_appearance({
            let view = cx.entity().downgrade();
            move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        });

        let rt_poll = tokio_handle.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(650))
                .await;
            let rt = rt_poll.clone();
            let resp = cx
                .background_executor()
                .spawn(async move { rt.block_on(send_request(&IpcRequest::GetStack)) })
                .await;
            let updated = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::Stack(st)) = resp
                    && view.state != st
                {
                    view.state = st;
                    cx.notify();
                }
            });
            if updated.is_err() {
                break;
            }
        })
        .detach();

        Self {
            focus_handle,
            scroll_handle: ScrollHandle::new(),
            tokio_handle,
            paster: Arc::from(create_paster()),
            drawer_handle,
            _appearance_sub: appearance_sub,
            theme_mode,
            state: initial_state,
            status_msg: None,
        }
    }

    pub fn set_state(&mut self, state: StackState, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        cx.notify();
    }

    fn close_self(&mut self, _: &CloseStackPanel, window: &mut Window, cx: &mut Context<Self>) {
        window_ctrl::hide_window_native(window);
        window.remove_window();
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |d, _, cx| d.close_stack_window(cx));
        });
    }

    fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        let next_active = !self.state.active;
        let mode = self.state.mode;
        self.send_stack_cmd(
            IpcRequest::SetStackActive {
                active: next_active,
                mode,
            },
            if next_active {
                "已开启自动入队：后续每次复制将自动加入队列"
            } else {
                "已暂停自动入队"
            },
            cx,
        );
    }

    fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        let next_mode = match self.state.mode {
            StackMode::Fifo => StackMode::Lifo,
            StackMode::Lifo => StackMode::Fifo,
        };
        let active = self.state.active;
        self.send_stack_cmd(
            IpcRequest::SetStackActive {
                active,
                mode: next_mode,
            },
            match next_mode {
                StackMode::Fifo => "已切换为 FIFO 顺序（先复制先粘贴）",
                StackMode::Lifo => "已切换为 LIFO 逆序（后复制先粘贴）",
            },
            cx,
        );
    }

    fn clear_stack(&mut self, cx: &mut Context<Self>) {
        self.send_stack_cmd(IpcRequest::StackClear, "已清空粘贴队列", cx);
    }

    fn remove_at(&mut self, index: usize, cx: &mut Context<Self>) {
        self.send_stack_cmd(IpcRequest::StackRemoveAt { index }, "已移出队列条目", cx);
    }

    fn send_stack_cmd(&mut self, req: IpcRequest, msg: &'static str, cx: &mut Context<Self>) {
        let rt = self.tokio_handle.clone();
        let drawer = self.drawer_handle;
        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move { rt.block_on(send_request(&req)) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::Stack(st)) = resp {
                    view.state = st.clone();
                    view.status_msg = Some(msg.into());
                    let _ = drawer.update(cx, |d, _, cx| d.set_stack_state(st, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn paste_next_action(
        &mut self,
        _: &StackPasteNextAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pop_and_paste(None, cx);
    }

    fn pop_and_paste(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.state.items.is_empty() {
            return;
        }
        let rt = self.tokio_handle.clone();
        let paster = Arc::clone(&self.paster);
        let drawer = self.drawer_handle;
        let prev_app = drawer
            .update(cx, |d, _, _| d.previous_app_cloned())
            .ok()
            .flatten()
            .or_else(|| paster.capture_previous_app());

        let req = match index {
            Some(i) => IpcRequest::StackPopAt { index: i },
            None => IpcRequest::StackPopNext,
        };

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let resp = rt.block_on(send_request(&req))?;
                    let (entry, next_state) = match resp {
                        IpcResponse::StackPopped { entry, state } => (entry, state),
                        _ => anyhow::bail!("unexpected stack pop response"),
                    };
                    let Some(entry) = entry else {
                        return Ok::<_, anyhow::Error>((false, next_state));
                    };
                    let payload = resolve_entry_payload(&rt, &entry)?;
                    paster.write_clipboard(&payload)?;
                    let _ = paster.restore_and_paste(prev_app.as_ref(), false);
                    Ok((true, next_state))
                })
                .await;

            let _ = this.update(cx, |view, cx| match result {
                Ok((pasted, st)) => {
                    view.state = st.clone();
                    if pasted {
                        view.status_msg = Some(format!("已吐出粘贴，剩余 {} 项", st.items.len()));
                    }
                    let _ = drawer.update(cx, |d, _, cx| d.set_stack_state(st, cx));
                    cx.notify();
                }
                Err(err) => {
                    view.status_msg = Some(format!("队列粘贴失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn paste_all(&mut self, cx: &mut Context<Self>) {
        if self.state.items.is_empty() {
            return;
        }
        let entries = if self.state.mode == StackMode::Lifo {
            let mut rev = self.state.items.clone();
            rev.reverse();
            rev
        } else {
            self.state.items.clone()
        };
        let rt = self.tokio_handle.clone();
        let paster = Arc::clone(&self.paster);
        let drawer = self.drawer_handle;
        let prev_app = drawer
            .update(cx, |d, _, _| d.previous_app_cloned())
            .ok()
            .flatten()
            .or_else(|| paster.capture_previous_app());

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut parts = Vec::with_capacity(entries.len());
                    for entry in &entries {
                        if let Some(ref txt) = entry.inline_text {
                            parts.push(txt.clone());
                        } else if let Some(cid) = entry.clip_id
                            && let Ok(IpcResponse::ClipContent { content: Some(c) }) =
                                rt.block_on(send_request(&IpcRequest::GetClipContent { id: cid }))
                        {
                            parts.push(
                                c.text
                                    .or(c.ocr_text)
                                    .unwrap_or_else(|| entry.preview.clone()),
                            );
                        } else {
                            parts.push(entry.preview.clone());
                        }
                    }
                    let merged = parts.join("\n");
                    let payload = PastePayload {
                        text: Some(merged),
                        html: None,
                        rtf: None,
                        image_path: None,
                        files: vec![],
                        plain_text_only: true,
                    };
                    paster.write_clipboard(&payload)?;
                    let _ = paster.restore_and_paste(prev_app.as_ref(), true);
                    let resp = rt.block_on(send_request(&IpcRequest::StackClear))?;
                    match resp {
                        IpcResponse::Stack(st) => Ok::<_, anyhow::Error>(st),
                        _ => Ok(StackState::default()),
                    }
                })
                .await;

            let _ = this.update(cx, |view, cx| match result {
                Ok(st) => {
                    view.state = st.clone();
                    view.status_msg = Some("已合并粘贴全部队列条目并清空".into());
                    let _ = drawer.update(cx, |d, _, cx| d.set_stack_state(st, cx));
                    cx.notify();
                }
                Err(err) => {
                    view.status_msg = Some(format!("全部粘贴失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn on_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dy: f32 = ev.delta.pixel_delta(px(24.0)).y.into();
        if dy.abs() > 0.1 {
            let cur_y: f32 = self.scroll_handle.offset().y.into();
            self.scroll_handle
                .set_offset(point(px(0.0), px((cur_y + dy).min(0.0))));
            cx.notify();
        }
    }
}

fn resolve_entry_payload(
    rt: &tokio::runtime::Handle,
    entry: &StackEntry,
) -> anyhow::Result<PastePayload> {
    if let Some(ref text) = entry.inline_text {
        return Ok(PastePayload {
            text: Some(text.clone()),
            html: None,
            rtf: None,
            image_path: None,
            files: vec![],
            plain_text_only: true,
        });
    }
    if let Some(cid) = entry.clip_id
        && let Ok(IpcResponse::ClipContent {
            content: Some(content),
        }) = rt.block_on(send_request(&IpcRequest::GetClipContent { id: cid }))
    {
        let text_payload = if entry.kind == ClipKind::Image {
            content.text
        } else {
            content.text.or_else(|| Some(entry.preview.clone()))
        };
        return Ok(PastePayload {
            text: text_payload,
            html: content.html,
            rtf: content.rtf,
            image_path: content.image_path,
            files: content.files,
            plain_text_only: false,
        });
    }
    Ok(PastePayload {
        text: Some(entry.preview.clone()),
        html: None,
        rtf: None,
        image_path: None,
        files: vec![],
        plain_text_only: true,
    })
}

impl Focusable for StackPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for StackPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ThemePalette::resolve(self.theme_mode, window.appearance());
        let next_idx = if self.state.items.is_empty() {
            None
        } else if self.state.mode == StackMode::Fifo {
            Some(0)
        } else {
            Some(self.state.items.len() - 1)
        };

        div()
            .id("stack-panel-window")
            .key_context("StackPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(14.0))
            .overflow_hidden()
            .bg(theme.surface_bg)
            .border_1()
            .border_color(theme.drawer_border)
            .text_color(theme.text_primary)
            .on_action(cx.listener(Self::close_self))
            .on_action(cx.listener(Self::paste_next_action))
            // Header
            .child(
                div()
                    .rounded_t(px(13.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .py(px(10.0))
                    .bg(theme.card_footer_bg)
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(SharedString::from(format!(
                                        "Paste Stack 队列 ({})",
                                        self.state.items.len()
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .id("stack-close")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(theme.pill_bg)
                            .hover(|s| s.bg(theme.pill_hover_bg))
                            .text_size(px(11.5))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|v, _, w, cx| v.close_self(&CloseStackPanel, w, cx)),
                            )
                            .child("✕"),
                    ),
            )
            // Control strip
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("stack-toggle-rec")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .bg(if self.state.active {
                                        rgb(0xEF4444)
                                    } else {
                                        theme.pill_bg
                                    })
                                    .text_color(if self.state.active {
                                        rgb(0xFFFFFF)
                                    } else {
                                        theme.text_secondary
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.toggle_recording(cx)),
                                    )
                                    .child(if self.state.active {
                                        "● 自动入队中"
                                    } else {
                                        "开启自动入队"
                                    }),
                            )
                            .child(
                                div()
                                    .id("stack-toggle-mode")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.pill_bg)
                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                    .text_size(px(11.5))
                                    .text_color(theme.text_secondary)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.toggle_mode(cx)),
                                    )
                                    .child(self.state.mode.label_zh()),
                            ),
                    )
                    .child(
                        div()
                            .id("stack-clear")
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(theme.danger_soft)
                            .text_size(px(11.0))
                            .text_color(theme.danger)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|v, _, _, cx| v.clear_stack(cx)),
                            )
                            .child("清空"),
                    ),
            )
            // Scrollable queue items
            .child(
                div()
                    .id("stack-items-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .on_scroll(cx.listener(Self::on_wheel))
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .when(self.state.items.is_empty(), |el| {
                        el.items_center().justify_center().child(
                            div()
                                .p(px(16.0))
                                .text_size(px(12.0))
                                .text_color(theme.text_muted)
                                .child("队列为空：开启「自动入队」后连续 ⌘C，或将卡片拖入顶部「队列」按钮 / 右键按行拆分入队"),
                        )
                    })
                    .children(self.state.items.iter().enumerate().map(|(i, entry)| {
                        let is_next = next_idx == Some(i);
                        let one_line: String =
                            entry.preview.replace('\n', " ↵ ").chars().take(48).collect();
                        div()
                            .id(("stack-row", entry.entry_id as usize))
                            .w_full()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .bg(if is_next {
                                theme.accent_soft
                            } else {
                                theme.card_bg
                            })
                            .border_1()
                            .border_color(if is_next {
                                theme.card_selected_border
                            } else {
                                theme.divider
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, _, _, cx| v.pop_and_paste(Some(i), cx)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_1()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(if is_next {
                                                theme.accent
                                            } else {
                                                theme.pill_bg
                                            })
                                            .text_size(px(10.5))
                                            .text_color(if is_next {
                                                rgb(0xFFFFFF)
                                            } else {
                                                theme.text_muted
                                            })
                                            .flex_none()
                                            .child(SharedString::from(format!("{}", i + 1))),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(theme.text_primary)
                                            .truncate()
                                            .child(SharedString::from(one_line)),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("stack-rm", entry.entry_id as usize))
                                    .px(px(5.0))
                                    .cursor_pointer()
                                    .text_size(px(12.0))
                                    .text_color(theme.text_muted)
                                    .hover(|s| s.text_color(theme.danger))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |v, _, _, cx| {
                                            cx.stop_propagation();
                                            v.remove_at(i, cx);
                                        }),
                                    )
                                    .child("×"),
                            )
                    })),
            )
            // Action footer
            .child(
                div()
                    .rounded_b(px(13.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .bg(theme.card_footer_bg)
                    .border_t_1()
                    .border_color(theme.divider)
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("stack-paste-next")
                                    .flex_1()
                                    .py(px(6.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(theme.accent)
                                    .hover(|s| s.bg(theme.accent_hover))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.0))
                                    .text_color(rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.pop_and_paste(None, cx)),
                                    )
                                    .child("粘贴下一条 (⏎)"),
                            )
                            .child(
                                div()
                                    .id("stack-paste-all")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(theme.pill_bg)
                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                    .text_size(px(12.0))
                                    .text_color(theme.text_primary)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.paste_all(cx)),
                                    )
                                    .child("全部粘贴"),
                            ),
                    )
                    .when_some(self.status_msg.clone(), |el, msg| {
                        el.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.accent_text)
                                .truncate()
                                .child(SharedString::from(msg)),
                        )
                    }),
            )
    }
}
