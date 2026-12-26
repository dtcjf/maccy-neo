use clip_core::{ClipItem, ClipKind, now_millis};
use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, ObjectFit, SharedString, div, img,
    prelude::*, px, rgb, rgba,
};
use std::path::PathBuf;

use crate::drawer::DrawerView;

pub const CARD_WIDTH: f32 = 264.0;
pub const CARD_HEIGHT: f32 = 224.0;
pub const CARD_GAP: f32 = 12.0;
pub const CARD_STRIDE: f32 = CARD_WIDTH + CARD_GAP;

pub fn render_clip_card(
    idx: usize,
    item: &ClipItem,
    selected: bool,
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
    let body = render_card_body(item);

    let border_col = if selected {
        rgb(0x60A5FA)
    } else {
        rgba(0xFFFFFF24)
    };

    let card_id = ("clip-card", item.id as usize);

    div()
        .id(card_id)
        .flex_none()
        .w(px(CARD_WIDTH))
        .h(px(CARD_HEIGHT))
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(rgb(0x1E222B))
        .border_2()
        .border_color(border_col)
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, window, cx| {
                view.select_index(idx, window, cx);
                if ev.click_count >= 2 {
                    view.paste_selected(ev.modifiers.shift, window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, ev: &MouseDownEvent, window, cx| {
                view.open_context_menu(idx, ev.position, window, cx);
            }),
        )
        // Header bar (Paste signature app-tinted header)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(8.0))
                .bg(header_bg)
                .text_color(header_fg)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .overflow_hidden()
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
                        .gap(px(6.0))
                        .text_size(px(11.0))
                        .when(is_pinned, |el| el.child("★"))
                        .child(SharedString::from(rel_time)),
                ),
        )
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
                .bg(rgba(0x00000038))
                .border_t_1()
                .border_color(rgba(0xFFFFFF12))
                .text_size(px(11.0))
                .text_color(rgb(0x94A3B8))
                .child(SharedString::from(footer_meta))
                .when_some(shortcut_label, |el, label| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(if selected {
                                rgba(0x3B82F666)
                            } else {
                                rgba(0xFFFFFF16)
                            })
                            .text_color(if selected {
                                rgb(0xFFFFFF)
                            } else {
                                rgb(0xCBD5E1)
                            })
                            .child(SharedString::from(label)),
                    )
                }),
        )
        .into_any_element()
}

fn render_card_body(item: &ClipItem) -> AnyElement {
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
                    .bg(rgb(0x111318))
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
                    .text_color(rgb(0x94A3B8))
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
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().text_size(px(16.0)).child("🔗"))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(0x93C5FD))
                                .truncate()
                                .child(SharedString::from(domain)),
                        ),
                )
                .child(
                    div()
                        .mt(px(8.0))
                        .flex_1()
                        .overflow_hidden()
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(rgb(0xCBD5E1))
                        .child(SharedString::from(item.preview_text.clone())),
                )
                .into_any_element()
        }
        ClipKind::Code => {
            let lang = item
                .meta
                .language
                .clone()
                .unwrap_or_else(|| "Code".to_string());
            let mut code_block = div()
                .flex_1()
                .overflow_hidden()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(rgb(0xE2E8F0));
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
                .bg(rgb(0x13161D))
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0x38BDF8))
                        .child(SharedString::from(lang)),
                )
                .child(code_block.child(SharedString::from(compact_lines(&item.preview_text, 6))))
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
                    .text_color(rgb(0xE2E8F0))
                    .overflow_hidden()
                    .child(SharedString::from(compact_lines(&item.preview_text, 4))),
            )
            .into_any_element(),
        ClipKind::Text | ClipKind::Html | ClipKind::Rtf => div()
            .size_full()
            .overflow_hidden()
            .text_size(px(12.5))
            .line_height(px(18.0))
            .text_color(rgb(0xE2E8F0))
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
            if let (Some(w), Some(h)) = (item.meta.image_width, item.meta.image_height) {
                format!("图片 · {w}×{h}")
            } else {
                "图片".into()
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
