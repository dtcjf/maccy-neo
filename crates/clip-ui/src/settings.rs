use crate::card::format_byte_size;
use crate::drawer::DrawerView;
use crate::search_input::SearchInput;
use crate::theme::ThemePalette;
use crate::tray_hotkey::format_hotkey_label;
use crate::window_ctrl;
use clip_core::{AppConfig, DockPosition, ThemeMode};
use clip_ipc::{IpcRequest, IpcResponse, send_request};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, ScrollEvent,
    ScrollHandle, SharedString, Subscription, Window, WindowHandle, actions, div, point,
    prelude::*, px, rgb,
};

actions!(settings_window, [CloseSettings]);

const HOTKEY_PRESETS: &[&str] = if cfg!(target_os = "macos") {
    &["cmd+shift+v", "alt+space", "cmd+alt+v", "ctrl+shift+v"]
} else {
    &["alt+v", "ctrl+shift+v", "alt+space", "ctrl+alt+v"]
};

pub struct SettingsView {
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    ignore_input: Entity<SearchInput>,
    tokio_handle: tokio::runtime::Handle,
    drawer_handle: WindowHandle<DrawerView>,
    _appearance_sub: Subscription,

    config: AppConfig,
    status_msg: Option<String>,
    busy: bool,
}

impl SettingsView {
    pub fn bind_keys(cx: &mut App) {
        cx.bind_keys([KeyBinding::new("escape", CloseSettings, Some("Settings"))]);
    }

    pub fn new(
        config: AppConfig,
        tokio_handle: tokio::runtime::Handle,
        drawer_handle: WindowHandle<DrawerView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let ignore_input = cx.new(|cx| {
            SearchInput::new_plain("输入 Bundle ID 或进程名，如 com.apple.Terminal", cx)
        });
        window.focus(&focus_handle, cx);

        let appearance_sub = window.observe_window_appearance({
            let view = cx.entity().downgrade();
            move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        });

        Self {
            focus_handle,
            scroll_handle: ScrollHandle::new(),
            ignore_input,
            tokio_handle,
            drawer_handle,
            _appearance_sub: appearance_sub,
            config,
            status_msg: None,
            busy: false,
        }
    }

    fn close_self(&mut self, _: &CloseSettings, window: &mut Window, cx: &mut Context<Self>) {
        window_ctrl::hide_window_native(window);
        window.remove_window();
        let drawer = self.drawer_handle;
        cx.defer(move |cx| {
            let _ = drawer.update(cx, |view, drawer_win, cx| {
                view.close_settings_window(true, Some(drawer_win), cx);
            });
        });
    }

    fn persist_config(&mut self, next: AppConfig, note: impl Into<String>, cx: &mut Context<Self>) {
        let prev_launch = self.config.launch_at_login;
        self.config = next.clone();
        self.status_msg = Some(note.into());
        cx.notify();

        // Apply LaunchAgent immediately when launch_at_login toggled.
        if next.launch_at_login != prev_launch
            && let Ok(exe) = std::env::current_exe()
            && let Err(err) = clip_platform::set_launch_at_login(next.launch_at_login, &exe)
        {
            self.status_msg = Some(format!("更新开机自启失败：{err}"));
            cx.notify();
        }

        // Propagate to Drawer + TrayAndHotkey immediately.
        let drawer = self.drawer_handle;
        let cfg_for_drawer = next.clone();
        let _ = drawer.update(cx, |d, drawer_win, cx| {
            d.apply_config(cfg_for_drawer, Some(drawer_win), cx);
        });

        let rt = self.tokio_handle.clone();
        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move { rt.block_on(send_request(&IpcRequest::UpdateConfig(next))) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(IpcResponse::Error { message }) = resp {
                    view.status_msg = Some(message);
                    cx.notify();
                } else if let Err(err) = resp {
                    view.status_msg = Some(format!("写入配置失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn add_ignored_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.ignore_input.read(cx).text().trim().to_ascii_lowercase();
        if raw.is_empty() {
            return;
        }
        let mut next = self.config.clone();
        if !next.ignored_app_ids.iter().any(|s| s == &raw) {
            next.ignored_app_ids.push(raw.clone());
            next.ignored_app_ids.sort();
            self.ignore_input
                .update(cx, |input, cx| input.clear(window, cx));
            self.persist_config(next, format!("已添加忽略应用：{raw}"), cx);
        } else {
            self.status_msg = Some("该应用已在忽略名单中".into());
            cx.notify();
        }
    }

    fn remove_ignored_app(&mut self, target: &str, cx: &mut Context<Self>) {
        let mut next = self.config.clone();
        next.ignored_app_ids.retain(|s| s != target);
        self.persist_config(next, format!("已移除忽略应用：{target}"), cx);
    }

    fn run_cleanup(&mut self, clear_all_unpinned: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_msg = Some(if clear_all_unpinned {
            "正在清空非置顶历史并回收磁盘空间…".into()
        } else {
            "正在执行过期清理与 CAS 磁盘垃圾回收…".into()
        });
        cx.notify();

        let rt = self.tokio_handle.clone();
        let drawer = self.drawer_handle;
        let req = if clear_all_unpinned {
            IpcRequest::ClearHistory { keep_pinned: true }
        } else {
            IpcRequest::RunCleanup
        };

        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move { rt.block_on(send_request(&req)) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                match resp {
                    Ok(IpcResponse::Cleanup(rep)) => {
                        view.status_msg = Some(format!(
                            "清理完成：删除 {} 条记录，回收 {} 个大对象 / {} 张缩略图（释放 {}）",
                            rep.deleted_clips,
                            rep.removed_blobs,
                            rep.removed_thumbs,
                            format_byte_size(rep.freed_bytes as i64)
                        ));
                        let _ = drawer.update(cx, |d, _, cx| d.refresh_all(cx));
                    }
                    Ok(IpcResponse::Error { message }) => {
                        view.status_msg = Some(format!("清理失败：{message}"));
                    }
                    Err(err) => {
                        view.status_msg = Some(format!("清理失败：{err}"));
                    }
                    _ => {}
                }
                cx.notify();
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

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ThemePalette::resolve(self.config.theme, window.appearance());
        self.ignore_input
            .update(cx, |inp, _| inp.set_dark_mode(theme.is_dark));

        let cfg = self.config.clone();

        div()
            .id("settings-window")
            .key_context("Settings")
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
            // Header
            .child(
                div()
                    .rounded_t(px(13.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(18.0))
                    .py(px(12.0))
                    .bg(theme.card_footer_bg)
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Maccy-Neo 偏好设置"),
                    )
                    .child(
                        div()
                            .id("settings-close")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(theme.pill_bg)
                            .hover(|s| s.bg(theme.pill_hover_bg))
                            .text_size(px(12.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|v, _, w, cx| v.close_self(&CloseSettings, w, cx)),
                            )
                            .child("完成 (Esc)"),
                    ),
            )
            // Scrollable settings body
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .on_scroll(cx.listener(Self::on_wheel))
                    .p(px(18.0))
                    .flex()
                    .flex_col()
                    .gap(px(18.0))
                    // Section 1: Appearance & Hotkey
                    .child(section_box(
                        "外观与交互",
                        &theme,
                        vec![
                            setting_row(
                                "主题外观",
                                &theme,
                                div().flex().gap(px(6.0)).children(
                                    [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light]
                                        .into_iter()
                                        .map(|mode| {
                                            let active = cfg.theme == mode;
                                            let next_cfg = AppConfig {
                                                theme: mode,
                                                ..cfg.clone()
                                            };
                                            pill_btn(
                                                ("theme-opt", mode as usize),
                                                mode.label_zh(),
                                                active,
                                                &theme,
                                                cx.listener(move |v, _, _, cx| {
                                                    v.persist_config(
                                                        next_cfg.clone(),
                                                        format!("已切换主题：{}", mode.label_zh()),
                                                        cx,
                                                    );
                                                }),
                                            )
                                        }),
                                ),
                            ),
                            setting_row(
                                "抽屉停靠位置",
                                &theme,
                                div().flex().gap(px(6.0)).children(
                                    [DockPosition::Bottom, DockPosition::Top]
                                        .into_iter()
                                        .map(|pos| {
                                            let active = cfg.dock_position == pos;
                                            let next_cfg = AppConfig {
                                                dock_position: pos,
                                                ..cfg.clone()
                                            };
                                            pill_btn(
                                                ("dock-opt", pos as usize),
                                                pos.label_zh(),
                                                active,
                                                &theme,
                                                cx.listener(move |v, _, _, cx| {
                                                    v.persist_config(
                                                        next_cfg.clone(),
                                                        format!(
                                                            "已切换停靠位置：{}",
                                                            pos.label_zh()
                                                        ),
                                                        cx,
                                                    );
                                                }),
                                            )
                                        }),
                                ),
                            ),
                            setting_row(
                                "全局呼出热键",
                                &theme,
                                div().flex().gap(px(6.0)).children(
                                    HOTKEY_PRESETS.iter().enumerate().map(|(i, spec)| {
                                        let active = cfg.hotkey.eq_ignore_ascii_case(spec);
                                        let spec_str = (*spec).to_string();
                                        let label = format_hotkey_label(spec);
                                        let next_cfg = AppConfig {
                                            hotkey: spec_str.clone(),
                                            ..cfg.clone()
                                        };
                                        pill_btn(
                                            ("hk-opt", i),
                                            label.clone(),
                                            active,
                                            &theme,
                                            cx.listener(move |v, _, _, cx| {
                                                v.persist_config(
                                                    next_cfg.clone(),
                                                    format!("已切换全局热键：{label}"),
                                                    cx,
                                                );
                                            }),
                                        )
                                    }),
                                ),
                            ),
                            setting_row(
                                "登录时自动启动",
                                &theme,
                                {
                                    let next_val = !cfg.launch_at_login;
                                    let next_cfg = AppConfig {
                                        launch_at_login: next_val,
                                        ..cfg.clone()
                                    };
                                    toggle_btn(
                                        "opt-launch-login",
                                        cfg.launch_at_login,
                                        &theme,
                                        cx.listener(move |v, _, _, cx| {
                                            v.persist_config(
                                                next_cfg.clone(),
                                                if next_val {
                                                    "已开启开机自启 (LaunchAgent)"
                                                } else {
                                                    "已关闭开机自启"
                                                },
                                                cx,
                                            );
                                        }),
                                    )
                                },
                            ),
                        ],
                    ))
                    // Section 2: Retention & Storage GC
                    .child(section_box(
                        "历史保留与磁盘治理（Pinboard 置顶卡片永久豁免清理）",
                        &theme,
                        vec![
                            setting_row(
                                "自动清理周期",
                                &theme,
                                div().flex().gap(px(6.0)).children(
                                    [(7u32, "7 天"), (30, "30 天"), (90, "90 天"), (0, "永久")]
                                        .into_iter()
                                        .map(|(days, label)| {
                                            let active = cfg.retention_days == days;
                                            let next_cfg = AppConfig {
                                                retention_days: days,
                                                ..cfg.clone()
                                            };
                                            pill_btn(
                                                ("ret-days", days as usize),
                                                label,
                                                active,
                                                &theme,
                                                cx.listener(move |v, _, _, cx| {
                                                    v.persist_config(
                                                        next_cfg.clone(),
                                                        format!("保留周期已更新：{label}"),
                                                        cx,
                                                    );
                                                }),
                                            )
                                        }),
                                ),
                            ),
                            setting_row(
                                "非置顶最大条数",
                                &theme,
                                div().flex().gap(px(6.0)).children(
                                    [
                                        (1000usize, "1,000"),
                                        (5000, "5,000"),
                                        (10000, "10,000"),
                                        (0, "不限"),
                                    ]
                                    .into_iter()
                                    .map(|(max_n, label)| {
                                        let active = cfg.max_history_items == max_n;
                                        let next_cfg = AppConfig {
                                            max_history_items: max_n,
                                            ..cfg.clone()
                                        };
                                        pill_btn(
                                            ("ret-max", max_n),
                                            label,
                                            active,
                                            &theme,
                                            cx.listener(move |v, _, _, cx| {
                                                v.persist_config(
                                                    next_cfg.clone(),
                                                    format!("最大历史条数已更新：{label}"),
                                                    cx,
                                                );
                                            }),
                                        )
                                    }),
                                ),
                            ),
                            setting_row(
                                "异步抓取链接网页标题",
                                &theme,
                                {
                                    let next_val = !cfg.fetch_link_metadata;
                                    let next_cfg = AppConfig {
                                        fetch_link_metadata: next_val,
                                        ..cfg.clone()
                                    };
                                    toggle_btn(
                                        "opt-link-meta",
                                        cfg.fetch_link_metadata,
                                        &theme,
                                        cx.listener(move |v, _, _, cx| {
                                            v.persist_config(
                                                next_cfg.clone(),
                                                if next_val {
                                                    "已开启网页标题异步抓取"
                                                } else {
                                                    "已关闭网页标题抓取（纯离线模式）"
                                                },
                                                cx,
                                            );
                                        }),
                                    )
                                },
                            ),
                            setting_row(
                                "自动离线图片 OCR (Apple Vision)",
                                &theme,
                                {
                                    let next_val = !cfg.enable_ocr;
                                    let next_cfg = AppConfig {
                                        enable_ocr: next_val,
                                        ..cfg.clone()
                                    };
                                    toggle_btn(
                                        "opt-ocr",
                                        cfg.enable_ocr,
                                        &theme,
                                        cx.listener(move |v, _, _, cx| {
                                            v.persist_config(
                                                next_cfg.clone(),
                                                if next_val {
                                                    "已开启截图自动离线 OCR 索引"
                                                } else {
                                                    "已关闭自动 OCR（仍可手动提取图片文字）"
                                                },
                                                cx,
                                            );
                                        }),
                                    )
                                },
                            ),
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child("AI 工具接入（MCP）：将 `clip-cli mcp` 配置为 Claude / Cursor / Zed 的 stdio MCP Server 即可安全检索本地剪贴板。")
                                .into_any_element(),
                            div()
                                .pt(px(4.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .id("btn-run-gc")
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(theme.pill_bg)
                                        .hover(|s| s.bg(theme.pill_hover_bg))
                                        .text_size(px(12.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|v, _, _, cx| v.run_cleanup(false, cx)),
                                        )
                                        .child("立即按规则清理并回收磁盘 GC"),
                                )
                                .child(
                                    div()
                                        .id("btn-clear-history")
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(theme.danger_soft)
                                        .text_size(px(12.0))
                                        .text_color(theme.danger)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|v, _, _, cx| v.run_cleanup(true, cx)),
                                        )
                                        .child("清空全部非置顶历史"),
                                )
                                .into_any_element(),
                        ],
                    ))
                    // Section 3: Privacy & Ignored Apps
                    .child(section_box(
                        "隐私防护与忽略应用黑名单",
                        &theme,
                        vec![
                            setting_row(
                                "拦截系统密码/临时标记 (Concealed / Transient)",
                                &theme,
                                {
                                    let next_val = !(cfg.respect_concealed && cfg.respect_transient);
                                    let next_cfg = AppConfig {
                                        respect_concealed: next_val,
                                        respect_transient: next_val,
                                        respect_auto_generated: next_val,
                                        ..cfg.clone()
                                    };
                                    toggle_btn(
                                        "opt-concealed",
                                        cfg.respect_concealed && cfg.respect_transient,
                                        &theme,
                                        cx.listener(move |v, _, _, cx| {
                                            v.persist_config(
                                                next_cfg.clone(),
                                                if next_val {
                                                    "已开启系统隐私标记拦截"
                                                } else {
                                                    "已关闭系统隐私标记拦截"
                                                },
                                                cx,
                                            );
                                        }),
                                    )
                                },
                            ),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(div().flex_1().child(self.ignore_input.clone()))
                                .child(
                                    div()
                                        .id("btn-add-ignore")
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(theme.accent)
                                        .hover(|s| s.bg(theme.accent_hover))
                                        .text_size(px(12.0))
                                        .text_color(rgb(0xFFFFFF))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|v, _, w, cx| v.add_ignored_app(w, cx)),
                                        )
                                        .child("添加"),
                                )
                                .into_any_element(),
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(cfg.ignored_app_ids.iter().enumerate().map(|(i, app_id)| {
                                    let id_owned = app_id.clone();
                                    div()
                                        .id(("ign-chip", i))
                                        .px(px(8.0))
                                        .py(px(3.5))
                                        .rounded(px(6.0))
                                        .bg(theme.pill_bg)
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .text_size(px(11.0))
                                        .text_color(theme.text_secondary)
                                        .child(SharedString::from(app_id.clone()))
                                        .child(
                                            div()
                                                .id(("ign-rm", i))
                                                .cursor_pointer()
                                                .text_color(theme.danger)
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |v, _, _, cx| {
                                                        v.remove_ignored_app(&id_owned, cx);
                                                    }),
                                                )
                                                .child("×"),
                                        )
                                }))
                                .into_any_element(),
                        ],
                    )),
            )
            // Status footer
            .child(
                div()
                    .px(px(18.0))
                    .py(px(9.0))
                    .bg(theme.card_footer_bg)
                    .border_t_1()
                    .border_color(theme.divider)
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child(SharedString::from(
                        self.status_msg
                            .clone()
                            .unwrap_or_else(|| "配置自动保存到 config.toml 并实时生效".into()),
                    )),
            )
    }
}

fn section_box(
    title: &'static str,
    theme: &ThemePalette,
    children: Vec<gpui::AnyElement>,
) -> gpui::AnyElement {
    div()
        .w_full()
        .rounded(px(10.0))
        .bg(theme.card_bg)
        .border_1()
        .border_color(theme.divider)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.accent_text)
                .child(title),
        )
        .children(children)
        .into_any_element()
}

fn setting_row(
    label: &'static str,
    theme: &ThemePalette,
    control: impl IntoElement,
) -> gpui::AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(12.5))
                .text_color(theme.text_primary)
                .child(label),
        )
        .child(control)
        .into_any_element()
}

fn pill_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    theme: &ThemePalette,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hover_bg = if active {
        theme.accent_hover
    } else {
        theme.pill_hover_bg
    };
    div()
        .id(id)
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(px(11.5))
        .bg(if active { theme.accent } else { theme.pill_bg })
        .hover(move |s| s.bg(hover_bg))
        .text_color(if active {
            rgb(0xFFFFFF)
        } else {
            theme.text_secondary
        })
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn toggle_btn(
    id: impl Into<gpui::ElementId>,
    enabled: bool,
    theme: &ThemePalette,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(12.0))
        .py(px(4.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .text_size(px(11.5))
        .bg(if enabled {
            theme.success_soft
        } else {
            theme.pill_bg
        })
        .text_color(if enabled {
            theme.success
        } else {
            theme.text_muted
        })
        .on_mouse_down(MouseButton::Left, on_click)
        .child(if enabled { "已开启" } else { "已关闭" })
}
