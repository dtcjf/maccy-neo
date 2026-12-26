use crate::card::{format_byte_size, format_relative_time, is_light_rgb};
use crate::drawer::DrawerView;
use crate::syntax::highlight_code;
use crate::theme::ThemePalette;
use crate::window_ctrl;
use clip_core::{ClipContent, ClipItem, ClipKind, ThemeMode, rgb_to_hsl};
use clip_ipc::{IpcRequest, IpcResponse, send_request};
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, KeyBinding, MouseButton, ObjectFit,
    ScrollEvent, ScrollHandle, SharedString, Subscription, Window, WindowHandle, actions, div, img,
    point, prelude::*, px, rgb,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

actions!(
    quick_look,
    [
        CloseQuickLook,
        QuickLookPrev,
        QuickLookNext,
        QuickLookPaste,
        QuickLookPlainPaste,
        QuickLookCopyOnly,
        QuickLookEdit,
        QuickLookScrollUp,
        QuickLookScrollDown,
        QuickLookPageUp,
        QuickLookPageDown,
    ]
);

pub struct QuickLookView {
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    tokio_handle: tokio::runtime::Handle,
    drawer_handle: WindowHandle<DrawerView>,
    _activation_sub: Subscription,
    _appearance_sub: Subscription,

    theme_mode: ThemeMode,
    item: ClipItem,
    content: Option<ClipContent>,
    loading: bool,
    error: Option<String>,
    load_generation: u64,
}

impl QuickLookView {
    pub fn bind_keys(cx: &mut App) {
        cx.bind_keys([
            KeyBinding::new("escape", CloseQuickLook, Some("QuickLook")),
            KeyBinding::new("space", CloseQuickLook, Some("QuickLook")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-y", CloseQuickLook, Some("QuickLook")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-y", CloseQuickLook, Some("QuickLook")),
            KeyBinding::new("left", QuickLookPrev, Some("QuickLook")),
            KeyBinding::new("right", QuickLookNext, Some("QuickLook")),
            KeyBinding::new("ctrl-h", QuickLookPrev, Some("QuickLook")),
            KeyBinding::new("ctrl-l", QuickLookNext, Some("QuickLook")),
            KeyBinding::new("up", QuickLookScrollUp, Some("QuickLook")),
            KeyBinding::new("down", QuickLookScrollDown, Some("QuickLook")),
            KeyBinding::new("pageup", QuickLookPageUp, Some("QuickLook")),
            KeyBinding::new("pagedown", QuickLookPageDown, Some("QuickLook")),
            KeyBinding::new("enter", QuickLookPaste, Some("QuickLook")),
            KeyBinding::new("shift-enter", QuickLookPlainPaste, Some("QuickLook")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-c", QuickLookCopyOnly, Some("QuickLook")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-c", QuickLookCopyOnly, Some("QuickLook")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-e", QuickLookEdit, Some("QuickLook")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-e", QuickLookEdit, Some("QuickLook")),
        ]);
    }

    pub fn new(
        item: ClipItem,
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

        let drawer_for_blur = drawer_handle;
        let activation_sub = cx.observe_window_activation(window, move |this, window, cx| {
            if window.is_window_active() {
                return;
            }
            let ql_window = window.window_handle();
            cx.spawn(async move |_this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(90))
                    .await;
                cx.update(|cx| {
                    let ql_active = ql_window
                        .update(cx, |_, w, _| w.is_window_active())
                        .unwrap_or(false);
                    let drawer_active = drawer_for_blur
                        .update(cx, |_, w, _| w.is_window_active())
                        .unwrap_or(false);
                    if !ql_active && !drawer_active {
                        let _ = drawer_for_blur.update(cx, |drawer, drawer_win, cx| {
                            if !drawer.has_active_child_window(cx)
                                && !drawer.should_keep_open_on_blur()
                            {
                                drawer.hide_drawer(false, drawer_win, cx);
                            }
                        });
                    }
                });
            })
            .detach();
            let _ = this;
        });

        let mut view = Self {
            focus_handle,
            scroll_handle: ScrollHandle::new(),
            tokio_handle,
            drawer_handle,
            _activation_sub: activation_sub,
            _appearance_sub: appearance_sub,
            theme_mode,
            item: item.clone(),
            content: None,
            loading: true,
            error: None,
            load_generation: 0,
        };
        view.load_full_content(item.id, cx);
        view
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        cx.notify();
    }

    pub fn set_item(&mut self, item: ClipItem, cx: &mut Context<Self>) {
        if self.item.id == item.id && self.content.is_some() {
            self.item = item;
            cx.notify();
            return;
        }
        self.item = item.clone();
        self.content = None;
        self.loading = true;
        self.error = None;
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
        self.load_full_content(item.id, cx);
    }

    fn load_full_content(&mut self, clip_id: i64, cx: &mut Context<Self>) {
        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;
        let rt = self.tokio_handle.clone();

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::GetClipContent { id: clip_id }))
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                if view.load_generation != generation {
                    return;
                }
                view.loading = false;
                match resp {
                    Ok(IpcResponse::ClipContent {
                        content: Some(content),
                    }) => {
                        view.content = Some(content);
                        view.error = None;
                    }
                    Ok(IpcResponse::ClipContent { content: None }) => {
                        view.error = Some("未找到该条目的完整内容".into());
                    }
                    Ok(IpcResponse::Error { message }) => {
                        view.error = Some(message);
                    }
                    Err(err) => {
                        view.error = Some(format!("加载完整内容失败：{err}"));
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close_self(&mut self, _: &CloseQuickLook, window: &mut Window, cx: &mut Context<Self>) {
        // 先直接在当前窗口上下文执行隐藏与移除，再通过 cx.defer 通知 Drawer 清理句柄并恢复焦点，
        // 避免在 QuickLook 窗口借出期间反向 update 自身导致静默失败。
        window_ctrl::hide_window_native(window);
        window.remove_window();
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.close_quick_look(true, Some(drawer_win), cx);
            });
        });
    }

    fn prev_card(&mut self, _: &QuickLookPrev, _window: &mut Window, cx: &mut Context<Self>) {
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.step_selection(-1, drawer_win, cx);
            });
        });
    }

    fn next_card(&mut self, _: &QuickLookNext, _window: &mut Window, cx: &mut Context<Self>) {
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.step_selection(1, drawer_win, cx);
            });
        });
    }

    fn paste_now(&mut self, plain_text: bool, cx: &mut Context<Self>) {
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.paste_selected(plain_text, drawer_win, cx);
            });
        });
    }

    fn copy_only(&mut self, cx: &mut Context<Self>) {
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.copy_selected_only(false, drawer_win, cx);
            });
        });
    }

    fn edit_clip(&mut self, cx: &mut Context<Self>) {
        if matches!(self.item.kind, ClipKind::Image | ClipKind::Files) {
            return;
        }
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.close_quick_look(false, None, cx);
                view.open_edit_clip_window(drawer_win, cx);
            });
        });
    }

    fn copy_or_run_ocr(&mut self, cx: &mut Context<Self>) {
        let clip_id = self.item.id;
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, _, cx| {
                view.extract_ocr_for_clip(clip_id, cx);
            });
        });
    }

    fn scroll_by(&mut self, delta_y: f32, cx: &mut Context<Self>) {
        let cur_y: f32 = self.scroll_handle.offset().y.into();
        let next_y = (cur_y + delta_y).min(0.0);
        self.scroll_handle.set_offset(point(px(0.0), px(next_y)));
        cx.notify();
    }

    fn on_body_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let delta = ev.delta.pixel_delta(px(24.0));
        let dy: f32 = delta.y.into();
        if dy.abs() > 0.1 {
            self.scroll_by(dy, cx);
        }
    }

    fn render_body(&self, theme: &ThemePalette, cx: &mut Context<Self>) -> AnyElement {
        if self.loading && self.content.is_none() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(theme.text_muted)
                .child("正在加载完整内容…")
                .into_any_element();
        }

        if let Some(ref err) = self.error {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(theme.danger)
                .child(SharedString::from(err.clone()))
                .into_any_element();
        }

        match self.item.kind {
            ClipKind::Image => {
                let path = self
                    .content
                    .as_ref()
                    .and_then(|c| c.image_path.clone())
                    .or_else(|| self.item.thumb_path.clone());
                let ocr_text = self
                    .content
                    .as_ref()
                    .and_then(|c| c.ocr_text.clone())
                    .or_else(|| self.item.ocr_text.clone());
                let image_box = if let Some(img_path) = path {
                    div()
                        .flex_1()
                        .w_full()
                        .rounded(px(10.0))
                        .bg(theme.image_matte_bg)
                        .border_1()
                        .border_color(theme.divider)
                        .p(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            img(PathBuf::from(img_path))
                                .max_w_full()
                                .max_h_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme.text_muted)
                        .child("图片文件不可用")
                        .into_any_element()
                };

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(image_box)
                    .when_some(ocr_text, |el, text| {
                        el.child(
                            div()
                                .id("ql-ocr-box")
                                .w_full()
                                .max_h(px(110.0))
                                .rounded(px(8.0))
                                .bg(theme.code_bg)
                                .border_1()
                                .border_color(theme.divider)
                                .p(px(10.0))
                                .overflow_hidden()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|v, _, _, cx| v.copy_or_run_ocr(cx)),
                                )
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme.accent_text)
                                        .child("Apple Vision OCR 识别文字（点击复制）"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(17.0))
                                        .text_color(theme.text_secondary)
                                        .whitespace_normal()
                                        .child(SharedString::from(text)),
                                ),
                        )
                    })
                    .into_any_element()
            }
            ClipKind::Color => {
                let swatch_rgb = self.item.meta.color_rgb.unwrap_or(0x3B82F6);
                let fg = if is_light_rgb(swatch_rgb) {
                    rgb(0x0F172A)
                } else {
                    rgb(0xFFFFFF)
                };
                let r = (swatch_rgb >> 16) & 0xFF;
                let g = (swatch_rgb >> 8) & 0xFF;
                let b = swatch_rgb & 0xFF;
                let (h, s, l) = rgb_to_hsl(swatch_rgb);
                let hex_str = format!("#{swatch_rgb:06X}");
                let rgb_str = format!("rgb({r}, {g}, {b})");
                let hsl_str = format!("hsl({h}, {s}%, {l}%)");

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .rounded(px(12.0))
                            .bg(rgb(swatch_rgb))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .text_color(fg)
                            .child(
                                div()
                                    .text_size(px(30.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(SharedString::from(
                                        self.item.preview_text.trim().to_string(),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(10.0))
                            .children([("HEX", hex_str), ("RGB", rgb_str), ("HSL", hsl_str)].map(
                                |(label, val)| {
                                    div()
                                        .flex_1()
                                        .rounded(px(8.0))
                                        .bg(theme.code_bg)
                                        .border_1()
                                        .border_color(theme.divider)
                                        .px(px(12.0))
                                        .py(px(10.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(theme.text_muted)
                                                .child(label),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme.text_primary)
                                                .child(SharedString::from(val)),
                                        )
                                },
                            )),
                    )
                    .into_any_element()
            }
            ClipKind::Files => {
                let files = self
                    .content
                    .as_ref()
                    .map(|c| c.files.clone())
                    .unwrap_or_default();
                div()
                    .id("ql-files-scroll")
                    .size_full()
                    .rounded(px(10.0))
                    .bg(theme.code_bg)
                    .border_1()
                    .border_color(theme.divider)
                    .p(px(12.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .on_scroll(cx.listener(Self::on_body_wheel))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(files.into_iter().enumerate().map(|(i, path_str)| {
                        let exists = Path::new(&path_str).exists();
                        let name = Path::new(&path_str)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&path_str)
                            .to_string();
                        let reveal_path = path_str.clone();
                        div()
                            .id(("ql-file-row", i))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(8.0))
                            .bg(theme.pill_bg)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .flex_1()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme.text_primary)
                                                    .truncate()
                                                    .child(SharedString::from(name)),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .text_size(px(10.0))
                                                    .bg(if exists {
                                                        theme.success_soft
                                                    } else {
                                                        theme.danger_soft
                                                    })
                                                    .text_color(if exists {
                                                        theme.success
                                                    } else {
                                                        theme.danger
                                                    })
                                                    .child(if exists { "存在" } else { "已移除" }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(theme.text_muted)
                                            .truncate()
                                            .child(SharedString::from(path_str)),
                                    ),
                            )
                            .when(exists, |el| {
                                el.child(
                                    div()
                                        .id(("ql-reveal-btn", i))
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(theme.accent_soft)
                                        .hover(|s| s.bg(theme.accent))
                                        .text_size(px(11.5))
                                        .text_color(theme.accent_text)
                                        .on_mouse_down(MouseButton::Left, move |_, _, _| {
                                            let _ =
                                                clip_platform::reveal_in_file_manager(&reveal_path);
                                        })
                                        .child("Finder 显示"),
                                )
                            })
                    }))
                    .into_any_element()
            }
            ClipKind::Code | ClipKind::Text | ClipKind::Html | ClipKind::Rtf | ClipKind::Link => {
                let full_text = self
                    .content
                    .as_ref()
                    .and_then(|c| c.text.clone())
                    .unwrap_or_else(|| self.item.preview_text.clone());
                let is_code = self.item.kind == ClipKind::Code;
                let has_rtf = self
                    .content
                    .as_ref()
                    .and_then(|c| c.rtf.as_ref())
                    .is_some();
                let has_html = self
                    .content
                    .as_ref()
                    .and_then(|c| c.html.as_ref())
                    .is_some();
                let link_title = self.item.meta.link_title.clone();

                let mut text_box = div()
                    .id("ql-text-scroll")
                    .flex_1()
                    .w_full()
                    .rounded(px(10.0))
                    .bg(theme.code_bg)
                    .border_1()
                    .border_color(theme.divider)
                    .p(px(14.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .on_scroll(cx.listener(Self::on_body_wheel))
                    .whitespace_normal()
                    .text_size(if is_code { px(12.5) } else { px(13.5) })
                    .line_height(if is_code { px(19.0) } else { px(21.0) })
                    .text_color(theme.text_primary);

                if is_code {
                    #[cfg(target_os = "macos")]
                    {
                        text_box = text_box.font_family("Menlo");
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        text_box = text_box.font_family("monospace");
                    }
                    let highlighted =
                        highlight_code(&full_text, self.item.meta.language.as_deref(), theme);
                    text_box = text_box.child(highlighted);
                } else {
                    text_box = text_box.child(SharedString::from(full_text));
                }

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .when_some(link_title, |el, title| {
                        el.child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child(SharedString::from(title)),
                        )
                    })
                    .when(has_rtf || has_html, |el| {
                        let mut formats = Vec::new();
                        if has_rtf {
                            formats.push("RTF 富文本");
                        }
                        if has_html {
                            formats.push("HTML");
                        }
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child(SharedString::from(format!(
                                    "已保留富文本格式：{}（Enter 原样回贴 · Shift+Enter 纯文本）",
                                    formats.join(" + ")
                                ))),
                        )
                    })
                    .child(text_box)
                    .into_any_element()
            }
        }
    }
}

impl Focusable for QuickLookView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for QuickLookView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ThemePalette::resolve(self.theme_mode, window.appearance());

        let kind_badge = match self.item.kind {
            ClipKind::Code => self
                .item
                .meta
                .language
                .clone()
                .unwrap_or_else(|| "代码".into()),
            ClipKind::Image => {
                if let (Some(w), Some(h)) = (self.item.meta.image_width, self.item.meta.image_height)
                {
                    format!("图片 {w}×{h}")
                } else {
                    "图片".into()
                }
            }
            ClipKind::Files => {
                let n = self.item.meta.file_count.unwrap_or(1);
                format!("文件 · {n} 项")
            }
            _ => self.item.kind.label_zh().to_string(),
        };

        let meta_info = format!(
            "{} · {} · {}",
            kind_badge,
            format_byte_size(self.item.byte_size),
            format_relative_time(self.item.updated_at_ms)
        );
        let open_link_url = if self.item.kind == ClipKind::Link {
            self.content
                .as_ref()
                .and_then(|c| c.text.clone())
                .or_else(|| Some(self.item.preview_text.clone()))
        } else {
            None
        };
        let can_edit = !matches!(self.item.kind, ClipKind::Image | ClipKind::Files);
        let app_icon = self.item.source_app_icon.clone();
        let alias = self.item.title_alias.clone();

        let body = self.render_body(&theme, cx);

        div()
            .id("quick-look-window")
            .key_context("QuickLook")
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
            .on_action(cx.listener(Self::prev_card))
            .on_action(cx.listener(Self::next_card))
            .on_action(cx.listener(|v, _: &QuickLookPaste, _, cx| v.paste_now(false, cx)))
            .on_action(cx.listener(|v, _: &QuickLookPlainPaste, _, cx| v.paste_now(true, cx)))
            .on_action(cx.listener(|v, _: &QuickLookCopyOnly, _, cx| v.copy_only(cx)))
            .on_action(cx.listener(|v, _: &QuickLookEdit, _, cx| v.edit_clip(cx)))
            .on_action(cx.listener(|v, _: &QuickLookScrollUp, _, cx| v.scroll_by(64.0, cx)))
            .on_action(cx.listener(|v, _: &QuickLookScrollDown, _, cx| v.scroll_by(-64.0, cx)))
            .on_action(cx.listener(|v, _: &QuickLookPageUp, _, cx| v.scroll_by(280.0, cx)))
            .on_action(cx.listener(|v, _: &QuickLookPageDown, _, cx| v.scroll_by(-280.0, cx)))
            // Top bar
            .child(
                div()
                    .rounded_t(px(13.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(16.0))
                    .py(px(11.0))
                    .bg(theme.card_footer_bg)
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .overflow_hidden()
                            .child(if let Some(icon_path) = app_icon {
                                img(PathBuf::from(icon_path))
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(5.0))
                                    .flex_none()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element()
                            } else {
                                div()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(5.0))
                                    .bg(rgb(self.item.accent_color))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(0xFFFFFF))
                                    .child(SharedString::from(
                                        self.item
                                            .source_app_name
                                            .trim()
                                            .chars()
                                            .find(|c| c.is_alphanumeric())
                                            .map(|c| c.to_uppercase().collect::<String>())
                                            .unwrap_or_else(|| "⌘".to_string()),
                                    ))
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .truncate()
                                    .child(SharedString::from(self.item.source_app_name.clone())),
                            )
                            .when_some(alias, |el, a| {
                                el.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(1.5))
                                        .rounded(px(5.0))
                                        .bg(theme.accent_soft)
                                        .text_size(px(11.0))
                                        .text_color(theme.accent_text)
                                        .truncate()
                                        .child(SharedString::from(a)),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.text_muted)
                                    .truncate()
                                    .child(SharedString::from(meta_info)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_none()
                            .when_some(open_link_url, |el, url| {
                                el.child(
                                    div()
                                        .id("ql-btn-open-url")
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(theme.pill_bg)
                                        .hover(|s| s.bg(theme.pill_hover_bg))
                                        .text_size(px(11.5))
                                        .on_mouse_down(MouseButton::Left, move |_, _, _| {
                                            let _ = clip_platform::open_url(url.trim());
                                        })
                                        .child("打开链接"),
                                )
                            })
                            .when(self.item.kind == ClipKind::Image, |el| {
                                el.child(
                                    div()
                                        .id("ql-btn-ocr")
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(theme.pill_bg)
                                        .hover(|s| s.bg(theme.pill_hover_bg))
                                        .text_size(px(11.5))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|v, _, _, cx| v.copy_or_run_ocr(cx)),
                                        )
                                        .child("提取文字 (OCR)"),
                                )
                            })
                            .when(can_edit, |el| {
                                el.child(
                                    div()
                                        .id("ql-btn-edit")
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(theme.pill_bg)
                                        .hover(|s| s.bg(theme.pill_hover_bg))
                                        .text_size(px(11.5))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|v, _, _, cx| v.edit_clip(cx)),
                                        )
                                        .child("编辑"),
                                )
                            })
                            .child(
                                div()
                                    .id("ql-btn-copy")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.pill_bg)
                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                    .text_size(px(11.5))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.copy_only(cx)),
                                    )
                                    .child("仅复制"),
                            )
                            .child(
                                div()
                                    .id("ql-btn-paste")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.accent)
                                    .hover(|s| s.bg(theme.accent_hover))
                                    .text_size(px(11.5))
                                    .text_color(rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| v.paste_now(false, cx)),
                                    )
                                    .child("粘贴 ⏎"),
                            )
                            .child(
                                div()
                                    .id("ql-btn-close")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.pill_bg)
                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                    .text_size(px(11.5))
                                    .text_color(theme.text_secondary)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, w, cx| {
                                            v.close_self(&CloseQuickLook, w, cx);
                                        }),
                                    )
                                    .child("✕"),
                            ),
                    ),
            )
            // Body
            .child(div().flex_1().w_full().overflow_hidden().p(px(14.0)).child(body))
            // Footer hint
            .child(
                div()
                    .rounded_b(px(13.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .py(px(8.0))
                    .bg(theme.card_footer_bg)
                    .border_t_1()
                    .border_color(theme.divider)
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child("←/→ 切换卡片 · ↑/↓ 滚动 · Enter 粘贴 · ⇧Enter 纯文本 · ⌘C 仅复制 · ⌘E 编辑 · Space/Esc 返回"),
            )
    }
}
