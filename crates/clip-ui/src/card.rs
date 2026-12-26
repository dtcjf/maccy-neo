use crate::drawer::DrawerView;
use crate::syntax::highlight_code;
use crate::theme::ThemePalette;
use clip_core::{ClipItem, ClipKind, now_millis};
use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, ObjectFit, SharedString, Window, div, img,
    prelude::*, px, rgb, rgba,
};
use std::path::PathBuf;

pub const CARD_WIDTH: f32 = 264.0;
pub const CARD_HEIGHT: f32 = 224.0;
pub const CARD_GAP: f32 = 12.0;
pub const CARD_STRIDE: f32 = CARD_WIDTH + CARD_GAP;

#[derive(Debug, Clone)]
pub struct DraggedClips {
    pub clip_ids: Vec<i64>,
    pub label: String,
}

struct DragGhostView {
    label: String,
    accent: u32,
}

impl Render for DragGhostView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(12.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(rgb(self.accent))
            .text_color(rgb(0xFFFFFF))
            .text_size(px(12.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .shadow_lg()
            .child(SharedString::from(self.label.clone()))
    }
}

pub fn render_clip_card(
    idx: usize,
    item: &ClipItem,
    selected: bool,
    multi_order: Option<usize>,
    drag_clip_ids: Vec<i64>,
    theme: &ThemePalette,
    cx: &mut Context<DrawerView>,
) -> AnyElement {
    let header_bg = rgb(item.accent_color);
    let header_fg = if is_light_rgb(item.accent_color) {
        rgb(0x0F172A)
    } else {
        rgb(0xFFFFFF)
    };
    let is_pinned = !item.pinboard_ids.is_empty();
    let rel_time = format_relative_time(item.updated_at_ms);
    let shortcut_label = if idx < 9 {
        Some(format!("{}", idx + 1))
    } else {
        None
    };

    let footer_meta = build_footer_meta(item);
    let body = render_card_body(item, theme);

    let border_col = if multi_order.is_some() {
        rgb(0x8B5CF6)
    } else if selected {
        theme.card_selected_border
    } else {
        theme.card_border
    };

    let card_id = ("clip-card", item.id as usize);
    let app_icon_path = item.source_app_icon.clone();
    let alias_text = item.title_alias.clone();
    let drag_label = if drag_clip_ids.len() > 1 {
        format!("拖动 {} 张卡片 → 投入看板或队列", drag_clip_ids.len())
    } else {
        format!("拖动「{}」→ 投入看板或队列", item.source_app_name)
    };
    let drag_accent = item.accent_color;
    let drag_payload = DraggedClips {
        clip_ids: drag_clip_ids,
        label: drag_label,
    };

    div()
        .id(card_id)
        .flex_none()
        .w(px(CARD_WIDTH))
        .h(px(CARD_HEIGHT))
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(theme.card_bg)
        .border_2()
        .border_color(border_col)
        .cursor_pointer()
        .on_drag(drag_payload, move |drag, _, _, cx| {
            let label = drag.label.clone();
            cx.new(|_| DragGhostView {
                label,
                accent: drag_accent,
            })
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, window, cx| {
                if ev.modifiers.platform {
                    view.toggle_multi_select(idx, window, cx);
                } else if ev.modifiers.shift {
                    view.range_select_to(idx, window, cx);
                } else {
                    view.select_index(idx, window, cx);
                    if ev.click_count >= 2 {
                        view.paste_selected(ev.modifiers.shift, window, cx);
                    }
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, ev: &MouseDownEvent, window, cx| {
                view.open_context_menu(idx, ev.position, window, cx);
            }),
        )
        // Header bar (Paste signature app-tinted header + real OS app icon)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(11.0))
                .py(px(7.5))
                .bg(header_bg)
                .text_color(header_fg)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .overflow_hidden()
                        .when_some(app_icon_path, |el, icon_path| {
                            el.child(
                                img(PathBuf::from(icon_path))
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .rounded(px(4.0))
                                    .flex_none()
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .truncate()
                                .child(SharedString::from(item.source_app_name.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .flex_none()
                        .text_size(px(11.0))
                        .when_some(multi_order, |el, ord| {
                            el.child(
                                div()
                                    .px(px(5.0))
                                    .py(px(0.5))
                                    .rounded(px(999.0))
                                    .bg(rgb(0x8B5CF6))
                                    .text_color(rgb(0xFFFFFF))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(SharedString::from(format!("#{ord}"))),
                            )
                        })
                        .when(is_pinned, |el| el.child("★"))
                        .child(SharedString::from(rel_time)),
                ),
        )
        // Optional custom alias ribbon
        .when_some(alias_text, |el, alias| {
            el.child(
                div()
                    .px(px(10.0))
                    .py(px(3.5))
                    .bg(theme.accent_soft)
                    .border_b_1()
                    .border_color(theme.divider)
                    .text_size(px(11.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.accent_text)
                    .truncate()
                    .child(SharedString::from(alias)),
            )
        })
        // Body
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .p(px(10.0))
                .child(body),
        )
        // Footer
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(6.0))
                .bg(theme.card_footer_bg)
                .border_t_1()
                .border_color(theme.divider)
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(SharedString::from(footer_meta))
                .when_some(shortcut_label, |el, label| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(if selected {
                                theme.accent
                            } else {
                                theme.pill_bg
                            })
                            .text_color(if selected {
                                rgb(0xFFFFFF)
                            } else {
                                theme.text_secondary
                            })
                            .child(SharedString::from(label)),
                    )
                }),
        )
        .into_any_element()
}

fn render_card_body(item: &ClipItem, theme: &ThemePalette) -> AnyElement {
    match item.kind {
        ClipKind::Color => {
            let swatch_rgb = item.meta.color_rgb.unwrap_or(0x3B82F6);
            let fg = if is_light_rgb(swatch_rgb) {
                rgb(0x0F172A)
            } else {
                rgb(0xFFFFFF)
            };
            div()
                .size_full()
                .rounded(px(8.0))
                .bg(rgb(swatch_rgb))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .text_color(fg)
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(SharedString::from(item.preview_text.trim().to_string())),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .child(SharedString::from(format!(
                            "RGB({}, {}, {})",
                            (swatch_rgb >> 16) & 0xFF,
                            (swatch_rgb >> 8) & 0xFF,
                            swatch_rgb & 0xFF
                        ))),
                )
                .into_any_element()
        }
        ClipKind::Image => {
            if let Some(ref thumb) = item.thumb_path {
                div()
                    .size_full()
                    .rounded(px(6.0))
                    .bg(theme.image_matte_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(
                        img(PathBuf::from(thumb))
                            .max_w_full()
                            .max_h_full()
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element()
            } else {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.text_muted)
                    .child("🖼️ 图片预览")
                    .into_any_element()
            }
        }
        ClipKind::Link => {
            let domain = item
                .meta
                .domain
                .clone()
                .unwrap_or_else(|| "网页链接".to_string());
            let title = item.meta.link_title.clone();
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().text_size(px(15.0)).child("🔗"))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.accent_text)
                                .truncate()
                                .child(SharedString::from(domain)),
                        ),
                )
                .when_some(title, |el, page_title| {
                    el.child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .line_height(px(18.0))
                            .text_color(theme.text_primary)
                            .overflow_hidden()
                            .child(SharedString::from(compact_lines(&page_title, 2))),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_size(px(11.5))
                        .line_height(px(16.0))
                        .text_color(theme.text_muted)
                        .child(SharedString::from(compact_lines(&item.preview_text, 3))),
                )
                .into_any_element()
        }
        ClipKind::Code => {
            let lang = item
                .meta
                .language
                .clone()
                .unwrap_or_else(|| "Code".to_string());
            let snippet = compact_lines(&item.preview_text, 6);
            let styled = highlight_code(&snippet, item.meta.language.as_deref(), theme);
            let mut code_block = div()
                .flex_1()
                .overflow_hidden()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(theme.text_primary);
            #[cfg(target_os = "macos")]
            {
                code_block = code_block.font_family("Menlo");
            }
            #[cfg(not(target_os = "macos"))]
            {
                code_block = code_block.font_family("monospace");
            }

            div()
                .size_full()
                .rounded(px(6.0))
                .bg(theme.code_bg)
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.syn_type)
                        .child(SharedString::from(lang)),
                )
                .child(code_block.child(styled))
                .into_any_element()
        }
        ClipKind::Files => div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.0))
            .child(div().text_size(px(22.0)).child("📁"))
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(theme.text_primary)
                    .overflow_hidden()
                    .child(SharedString::from(compact_lines(&item.preview_text, 4))),
            )
            .into_any_element(),
        ClipKind::Text | ClipKind::Html | ClipKind::Rtf => div()
            .size_full()
            .overflow_hidden()
            .text_size(px(12.5))
            .line_height(px(18.0))
            .text_color(theme.text_primary)
            .child(SharedString::from(compact_lines(&item.preview_text, 7)))
            .into_any_element(),
    }
}

fn compact_lines(s: &str, max_lines: usize) -> String {
    let mut out = String::new();
    for (i, line) in s.lines().take(max_lines).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (ci, ch) in line.chars().enumerate() {
            if ci >= 48 {
                out.push('…');
                break;
            }
            out.push(ch);
        }
    }
    if s.lines().count() > max_lines {
        out.push_str("\n…");
    }
    out
}

fn build_footer_meta(item: &ClipItem) -> String {
    match item.kind {
        ClipKind::Image => {
            let ocr_tag = if item.ocr_text.is_some() {
                " · OCR"
            } else {
                ""
            };
            if let (Some(w), Some(h)) = (item.meta.image_width, item.meta.image_height) {
                format!("图片 · {w}×{h}{ocr_tag}")
            } else {
                format!("图片{ocr_tag}")
            }
        }
        ClipKind::Color => "色值 · 双击回贴".into(),
        ClipKind::Files => {
            let count = item.meta.file_count.unwrap_or(1);
            format!("文件 · {count} 项")
        }
        ClipKind::Code => {
            let lang = item.meta.language.as_deref().unwrap_or("代码");
            let lines = item.meta.line_count.unwrap_or(1);
            format!("{lang} · {lines} 行")
        }
        _ => {
            let chars = item
                .meta
                .char_count
                .unwrap_or(item.preview_text.chars().count() as u32);
            format!("{} · {chars} 字符", item.kind.label_zh())
        }
    }
}

pub fn format_relative_time(ts_ms: i64) -> String {
    let diff_sec = ((now_millis() - ts_ms) / 1000).max(0);
    if diff_sec < 60 {
        "刚刚".into()
    } else if diff_sec < 3600 {
        format!("{}m前", diff_sec / 60)
    } else if diff_sec < 86400 {
        format!("{}h前", diff_sec / 3600)
    } else {
        format!("{}d前", diff_sec / 86400)
    }
}

pub fn format_byte_size(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b < 1024.0 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else {
        format!("{:.2} MB", b / (1024.0 * 1024.0))
    }
}

pub fn is_light_rgb(rgb_val: u32) -> bool {
    let r = ((rgb_val >> 16) & 0xFF) as f32;
    let g = ((rgb_val >> 8) & 0xFF) as f32;
    let b = (rgb_val & 0xFF) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) > 165.0
}

#[allow(dead_code)]
fn _unused_rgba_ref() -> gpui::Rgba {
    rgba(0x00000000)
}
