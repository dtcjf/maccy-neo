use crate::drawer::DrawerView;
use crate::theme::ThemePalette;
use crate::window_ctrl;
use clip_core::{ClipItem, ThemeMode};
use clip_ipc::{IpcRequest, IpcResponse, send_request};
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton, Pixels, Point,
    ScrollEvent, ScrollHandle, SharedString, Style, Subscription, UTF16Selection, Window,
    WindowHandle, actions, div, point, prelude::*, px, relative, rgb,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(
    edit_clip,
    [
        EditorSave,
        EditorCancel,
        EditorNewline,
        EditorBackspace,
        EditorDelete,
        EditorLeft,
        EditorRight,
        EditorUp,
        EditorDown,
        EditorHome,
        EditorEnd,
        EditorSelectAll,
        EditorCopy,
        EditorCut,
        EditorPaste,
    ]
);

pub struct EditClipView {
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    tokio_handle: tokio::runtime::Handle,
    drawer_handle: WindowHandle<DrawerView>,
    _appearance_sub: Subscription,

    theme_mode: ThemeMode,
    item: ClipItem,
    content: String,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
    loading: bool,
    saving: bool,
    error_msg: Option<String>,
}

impl EditClipView {
    pub fn bind_keys(cx: &mut App) {
        cx.bind_keys([
            KeyBinding::new("escape", EditorCancel, Some("EditClip")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-enter", EditorSave, Some("EditClip")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-enter", EditorSave, Some("EditClip")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-s", EditorSave, Some("EditClip")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-s", EditorSave, Some("EditClip")),
            KeyBinding::new("enter", EditorNewline, Some("EditClip")),
            KeyBinding::new("backspace", EditorBackspace, Some("EditClip")),
            KeyBinding::new("delete", EditorDelete, Some("EditClip")),
            KeyBinding::new("left", EditorLeft, Some("EditClip")),
            KeyBinding::new("right", EditorRight, Some("EditClip")),
            KeyBinding::new("up", EditorUp, Some("EditClip")),
            KeyBinding::new("down", EditorDown, Some("EditClip")),
            KeyBinding::new("home", EditorHome, Some("EditClip")),
            KeyBinding::new("end", EditorEnd, Some("EditClip")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-a", EditorSelectAll, Some("EditClip")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-a", EditorSelectAll, Some("EditClip")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-c", EditorCopy, Some("EditClip")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-c", EditorCopy, Some("EditClip")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-x", EditorCut, Some("EditClip")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-x", EditorCut, Some("EditClip")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-v", EditorPaste, Some("EditClip")),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-v", EditorPaste, Some("EditClip")),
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

        let clip_id = item.id;
        let fallback = item.preview_text.clone();
        let rt = tokio_handle.clone();

        let view = Self {
            focus_handle,
            scroll_handle: ScrollHandle::new(),
            tokio_handle,
            drawer_handle,
            _appearance_sub: appearance_sub,
            theme_mode,
            item,
            content: String::new(),
            selected_range: 0..0,
            marked_range: None,
            loading: true,
            saving: false,
            error_msg: None,
        };

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::GetClipContent { id: clip_id }))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                let text = match resp {
                    Ok(IpcResponse::ClipContent { content: Some(c) }) => c.text.unwrap_or(fallback),
                    _ => fallback,
                };
                let len = text.len();
                v.content = text;
                v.selected_range = len..len;
                cx.notify();
            });
        })
        .detach();

        view
    }

    fn cancel(&mut self, _: &EditorCancel, window: &mut Window, cx: &mut Context<Self>) {
        window_ctrl::hide_window_native(window);
        window.remove_window();
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.close_edit_window(true, Some(drawer_win), cx);
            });
        });
    }

    fn save(&mut self, _: &EditorSave, _window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.loading {
            return;
        }
        if self.content.trim().is_empty() {
            self.error_msg = Some("内容不能为空".into());
            cx.notify();
            return;
        }
        self.saving = true;
        self.error_msg = None;
        cx.notify();

        let clip_id = self.item.id;
        let text = self.content.clone();
        let rt = self.tokio_handle.clone();
        let drawer = self.drawer_handle;

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(send_request(&IpcRequest::EditClipText {
                        id: clip_id,
                        text,
                    }))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.saving = false;
                match resp {
                    Ok(IpcResponse::Clip { clip: Some(_) }) => {
                        cx.defer(move |cx| {
                            let _ = drawer.update(cx, |d, drawer_win, cx| {
                                d.on_clip_edited(drawer_win, cx);
                            });
                        });
                    }
                    Ok(IpcResponse::Error { message }) => {
                        v.error_msg = Some(message);
                        cx.notify();
                    }
                    Err(err) => {
                        v.error_msg = Some(format!("保存失败：{err}"));
                        cx.notify();
                    }
                    _ => {
                        v.error_msg = Some("保存失败：未找到该卡片".into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn cursor(&self) -> usize {
        self.selected_range.end.min(self.content.len())
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn move_cursor(&mut self, pos: usize, window: &Window, cx: &mut Context<Self>) {
        let p = pos.min(self.content.len());
        self.selected_range = p..p;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn move_vertical(&mut self, up: bool, window: &Window, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let line_start = self.content[..cur].rfind('\n').map_or(0, |p| p + 1);
        let col_chars = self.content[line_start..cur].chars().count();

        if up {
            if line_start == 0 {
                self.move_cursor(0, window, cx);
                return;
            }
            let prev_end = line_start - 1;
            let prev_start = self.content[..prev_end].rfind('\n').map_or(0, |p| p + 1);
            let target = byte_offset_after_chars(&self.content[prev_start..prev_end], col_chars);
            self.move_cursor(prev_start + target, window, cx);
        } else {
            let Some(rel_nl) = self.content[cur..].find('\n') else {
                self.move_cursor(self.content.len(), window, cx);
                return;
            };
            let next_start = cur + rel_nl + 1;
            let next_end = self.content[next_start..]
                .find('\n')
                .map_or(self.content.len(), |r| next_start + r);
            let target = byte_offset_after_chars(&self.content[next_start..next_end], col_chars);
            self.move_cursor(next_start + target, window, cx);
        }
    }

    fn on_newline(&mut self, _: &EditorNewline, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn on_backspace(&mut self, _: &EditorBackspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let cur = self.cursor();
            let prev = self.previous_boundary(cur);
            if prev == cur {
                return;
            }
            self.selected_range = prev..cur;
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn on_delete(&mut self, _: &EditorDelete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let cur = self.cursor();
            let next = self.next_boundary(cur);
            if next == cur {
                return;
            }
            self.selected_range = cur..next;
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn on_left(&mut self, _: &EditorLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor());
            self.move_cursor(prev, window, cx);
        } else {
            self.move_cursor(self.selected_range.start, window, cx);
        }
    }

    fn on_right(&mut self, _: &EditorRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor());
            self.move_cursor(next, window, cx);
        } else {
            self.move_cursor(self.selected_range.end, window, cx);
        }
    }

    fn on_up(&mut self, _: &EditorUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(true, window, cx);
    }

    fn on_down(&mut self, _: &EditorDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(false, window, cx);
    }

    fn on_home(&mut self, _: &EditorHome, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let line_start = self.content[..cur].rfind('\n').map_or(0, |p| p + 1);
        self.move_cursor(line_start, window, cx);
    }

    fn on_end(&mut self, _: &EditorEnd, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let line_end = self.content[cur..]
            .find('\n')
            .map_or(self.content.len(), |r| cur + r);
        self.move_cursor(line_end, window, cx);
    }

    fn on_select_all(&mut self, _: &EditorSelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn on_copy(&mut self, _: &EditorCopy, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn on_cut(&mut self, _: &EditorCut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_paste(&mut self, _: &EditorPaste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            self.replace_text_in_range(None, &normalized, window, cx);
        }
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

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }
}

fn byte_offset_after_chars(slice: &str, count: usize) -> usize {
    slice
        .char_indices()
        .nth(count)
        .map_or(slice.len(), |(idx, _)| idx)
}

impl EntityInputHandler for EditClipView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());
        self.content.replace_range(start..end, new_text);
        let new_cur = start + new_text.len();
        self.selected_range = new_cur..new_cur;
        self.marked_range = None;
        self.error_msg = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());
        self.content.replace_range(start..end, new_text);
        if !new_text.is_empty() {
            self.marked_range = Some(start..start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let ins_start_utf16 = self.offset_to_utf16(start);
        let ins_len_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|sel| {
                self.range_from_utf16(
                    &(ins_start_utf16 + sel.start.min(ins_len_utf16)
                        ..ins_start_utf16 + sel.end.min(ins_len_utf16)),
                )
            })
            .unwrap_or_else(|| start + new_text.len()..start + new_text.len());
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(
            point(bounds.left() + px(16.0), bounds.top() + px(16.0)),
            gpui::size(px(2.0), px(20.0)),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        _pt: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct EditorImeAnchor {
    view: Entity<EditClipView>,
}

impl gpui::Element for EditorImeAnchor {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = px(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _req: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _req: &mut Self::RequestLayoutState,
        _pre: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let fh = self.view.read(cx).focus_handle.clone();
        window.handle_input(&fh, ElementInputHandler::new(bounds, self.view.clone()), cx);
    }
}

impl Focusable for EditClipView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for EditClipView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ThemePalette::resolve(self.theme_mode, window.appearance());
        let cursor = self.cursor();
        let all_selected =
            !self.content.is_empty() && self.selected_range == (0..self.content.len());
        let line_count = self.content.split('\n').count();
        let char_count = self.content.chars().count();

        // Build per-line visual rows with a crisp inline cursor caret.
        let mut line_rows = Vec::with_capacity(line_count);
        let mut offset = 0usize;
        for (line_idx, line) in self.content.split('\n').enumerate() {
            let line_end = offset + line.len();
            let has_cursor = cursor >= offset && cursor <= line_end;
            let row_bg = if all_selected {
                theme.accent_soft
            } else if has_cursor {
                theme.pill_bg
            } else {
                gpui::rgba(0x00000000)
            };

            let line_el = if has_cursor && !all_selected {
                let rel = (cursor - offset).min(line.len());
                let before = line[..rel].to_string();
                let after = line[rel..].to_string();
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .child(SharedString::from(before))
                    .child(div().w(px(2.0)).h(px(16.0)).bg(theme.accent).flex_none())
                    .child(SharedString::from(after))
            } else {
                div()
                    .flex_1()
                    .child(SharedString::from(if line.is_empty() {
                        " ".to_string()
                    } else {
                        line.to_string()
                    }))
            };

            let click_offset = line_end;
            line_rows.push(
                div()
                    .id(("edit-line", line_idx))
                    .w_full()
                    .min_h(px(20.0))
                    .px(px(8.0))
                    .py(px(1.5))
                    .rounded(px(4.0))
                    .bg(row_bg)
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(10.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, _, w, cx| {
                            w.focus(&v.focus_handle, cx);
                            v.move_cursor(click_offset, w, cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(28.0))
                            .flex_none()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .child(SharedString::from(format!("{:>3}", line_idx + 1))),
                    )
                    .child(line_el),
            );
            offset = line_end + 1;
        }

        let mut editor_body = div()
            .id("edit-clip-scroll")
            .flex_1()
            .w_full()
            .rounded(px(10.0))
            .bg(theme.code_bg)
            .border_1()
            .border_color(theme.divider)
            .p(px(10.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .on_scroll(cx.listener(Self::on_wheel))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(theme.text_primary)
            .flex()
            .flex_col()
            .child(EditorImeAnchor {
                view: cx.entity().clone(),
            })
            .children(line_rows);

        #[cfg(target_os = "macos")]
        {
            editor_body = editor_body.font_family("Menlo");
        }
        #[cfg(not(target_os = "macos"))]
        {
            editor_body = editor_body.font_family("monospace");
        }

        div()
            .id("edit-clip-window")
            .key_context("EditClip")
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
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::on_newline))
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_left))
            .on_action(cx.listener(Self::on_right))
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .on_action(cx.listener(Self::on_home))
            .on_action(cx.listener(Self::on_end))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_paste))
            // Header
            .child(
                div()
                    .rounded_t(px(13.0))
                    .flex()
                    .items_center()
                    .justify_between()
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
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("编辑剪贴板正文"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.text_muted)
                                    .child(SharedString::from(format!(
                                        "{} · {} 行 · {} 字符",
                                        self.item.source_app_name, line_count, char_count
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("edit-btn-cancel")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.pill_bg)
                                    .hover(|s| s.bg(theme.pill_hover_bg))
                                    .text_size(px(12.0))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, w, cx| v.cancel(&EditorCancel, w, cx)),
                                    )
                                    .child("取消 (Esc)"),
                            )
                            .child(
                                div()
                                    .id("edit-btn-save")
                                    .px(px(12.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .bg(theme.accent)
                                    .hover(|s| s.bg(theme.accent_hover))
                                    .text_size(px(12.0))
                                    .text_color(rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, w, cx| v.save(&EditorSave, w, cx)),
                                    )
                                    .child(if self.saving { "保存中…" } else { "保存 (⌘⏎)" }),
                            ),
                    ),
            )
            // Body
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .when_some(self.error_msg.clone(), |el, msg| {
                        el.child(
                            div()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(theme.danger_soft)
                                .text_size(px(12.0))
                                .text_color(theme.danger)
                                .child(SharedString::from(msg)),
                        )
                    })
                    .child(if self.loading {
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(theme.text_muted)
                            .child("正在加载完整内容…")
                            .into_any_element()
                    } else {
                        editor_body.into_any_element()
                    }),
            )
            // Footer hint
            .child(
                div()
                    .rounded_b(px(13.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .bg(theme.card_footer_bg)
                    .border_t_1()
                    .border_color(theme.divider)
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child("支持多行与中文输入法 · Enter 换行 · ⌘Enter / ⌘S 保存 · Esc 取消"),
            )
    }
}
