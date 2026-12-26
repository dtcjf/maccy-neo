use gpui::{App, Bounds, Pixels, Window, point, px, size};

pub fn compute_drawer_bounds(cx: &App, drawer_height: f32) -> Bounds<Pixels> {
    #[cfg(target_os = "macos")]
    if let Some((x, y, w, h)) =
        clip_platform::macos::cursor_screen_drawer_bounds_gpui(drawer_height as f64)
    {
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }

    if let Some(display) = cx.primary_display() {
        let db = display.bounds();
        let h = px(drawer_height);
        let y = db.origin.y + db.size.height - h;
        return Bounds::new(point(db.origin.x, y), size(db.size.width, h));
    }
    Bounds::new(
        point(px(0.0), px(600.0)),
        size(px(1440.0), px(drawer_height)),
    )
}

pub fn compute_quick_look_bounds(
    cx: &App,
    preferred_width: f32,
    preferred_height: f32,
    drawer_height: f32,
) -> Bounds<Pixels> {
    #[cfg(target_os = "macos")]
    if let Some((x, y, w, h)) = clip_platform::macos::cursor_screen_centered_bounds_gpui(
        preferred_width as f64,
        preferred_height as f64,
        drawer_height as f64,
    ) {
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }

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
        let y = db_y + ((db_h - drawer_height) - h) / 2.0;
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }
    Bounds::new(
        point(px(330.0), px(80.0)),
        size(px(preferred_width), px(preferred_height)),
    )
}

pub fn reposition_drawer_to_cursor_screen(window: &Window, drawer_height: f32) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            unsafe {
                clip_platform::macos::reposition_window_to_cursor_screen_bottom(
                    appkit.ns_view.as_ptr(),
                    drawer_height as f64,
                );
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, drawer_height);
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
