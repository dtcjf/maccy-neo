use clip_core::DockPosition;
use gpui::{App, Bounds, Pixels, Window, point, px, size};

pub fn compute_drawer_bounds(
    cx: &App,
    drawer_height: f32,
    dock_position: DockPosition,
) -> Bounds<Pixels> {
    let dock_top = dock_position == DockPosition::Top;
    #[cfg(target_os = "macos")]
    if let Some((x, y, w, h)) =
        clip_platform::macos::cursor_screen_drawer_bounds_gpui(drawer_height as f64, dock_top)
    {
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }

    if let Some(display) = cx.primary_display() {
        let db = display.bounds();
        let h = px(drawer_height);
        let y = if dock_top {
            db.origin.y
        } else {
            db.origin.y + db.size.height - h
        };
        return Bounds::new(point(db.origin.x, y), size(db.size.width, h));
    }
    Bounds::new(
        point(px(0.0), px(if dock_top { 28.0 } else { 600.0 })),
        size(px(1440.0), px(drawer_height)),
    )
}

pub fn compute_quick_look_bounds(
    cx: &App,
    preferred_width: f32,
    preferred_height: f32,
    drawer_height: f32,
    dock_position: DockPosition,
) -> Bounds<Pixels> {
    let dock_top = dock_position == DockPosition::Top;
    #[cfg(target_os = "macos")]
    if let Some((x, y, w, h)) = clip_platform::macos::cursor_screen_centered_bounds_gpui(
        preferred_width as f64,
        preferred_height as f64,
        drawer_height as f64,
        dock_top,
    ) {
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }

    compute_centered_fallback(cx, preferred_width, preferred_height, drawer_height, dock_top)
}

pub fn compute_centered_window_bounds(
    cx: &App,
    preferred_width: f32,
    preferred_height: f32,
) -> Bounds<Pixels> {
    #[cfg(target_os = "macos")]
    if let Some((x, y, w, h)) = clip_platform::macos::cursor_screen_centered_bounds_gpui(
        preferred_width as f64,
        preferred_height as f64,
        0.0,
        false,
    ) {
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }

    compute_centered_fallback(cx, preferred_width, preferred_height, 0.0, false)
}

/// Computes bounds for the floating Paste Stack HUD anchored near the right edge above the drawer.
pub fn compute_stack_hud_bounds(
    cx: &App,
    width: f32,
    height: f32,
    drawer_height: f32,
    dock_position: DockPosition,
) -> Bounds<Pixels> {
    let drawer = compute_drawer_bounds(cx, drawer_height, dock_position);
    let dx: f32 = drawer.origin.x.into();
    let dy: f32 = drawer.origin.y.into();
    let dw: f32 = drawer.size.width.into();
    let x = dx + (dw - width - 20.0).max(16.0);
    let y = if dock_position == DockPosition::Top {
        dy + drawer_height + 16.0
    } else {
        (dy - height - 16.0).max(40.0)
    };
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

fn compute_centered_fallback(
    cx: &App,
    preferred_width: f32,
    preferred_height: f32,
    drawer_height: f32,
    dock_top: bool,
) -> Bounds<Pixels> {
    if let Some(display) = cx.primary_display() {
        let db = display.bounds();
        let db_w: f32 = db.size.width.into();
        let db_h: f32 = db.size.height.into();
        let db_x: f32 = db.origin.x.into();
        let db_y: f32 = db.origin.y.into();
        let w = preferred_width.min((db_w - 80.0).max(360.0));
        let avail_h = (db_h - drawer_height - 80.0).max(260.0);
        let h = preferred_height.min(avail_h);
        let x = db_x + (db_w - w) / 2.0;
        let y = if dock_top {
            db_y + drawer_height + ((db_h - drawer_height) - h) / 2.0
        } else {
            db_y + ((db_h - drawer_height) - h) / 2.0
        };
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }
    Bounds::new(
        point(px(330.0), px(80.0)),
        size(px(preferred_width), px(preferred_height)),
    )
}

pub fn reposition_drawer_to_cursor_screen(
    window: &Window,
    drawer_height: f32,
    dock_position: DockPosition,
) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            unsafe {
                clip_platform::macos::reposition_window_to_cursor_screen(
                    appkit.ns_view.as_ptr(),
                    drawer_height as f64,
                    dock_position == DockPosition::Top,
                );
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, drawer_height, dock_position);
    }
}

pub fn hide_window_native(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            unsafe {
                clip_platform::macos::hide_window_raw(appkit.ns_view.as_ptr());
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
    }
}

pub fn activate_app_native(cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        clip_platform::macos::activate_app_deferred();
    }
    #[cfg(not(target_os = "macos"))]
    {
        cx.activate(true);
    }
}

pub fn hide_app_native(cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        clip_platform::macos::hide_app_deferred();
    }
    #[cfg(not(target_os = "macos"))]
    {
        cx.hide();
    }
}

pub fn configure_overlay_window(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            unsafe {
                clip_platform::macos::configure_overlay_window(appkit.ns_view.as_ptr());
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
    }
}

pub fn should_preserve_overlay_on_deactivate() -> bool {
    #[cfg(target_os = "macos")]
    {
        clip_platform::macos::should_preserve_overlay_on_deactivate()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
