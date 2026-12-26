use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSScreen, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::ffi::c_void;

fn target_screen(mtm: MainThreadMarker) -> Option<objc2::rc::Retained<NSScreen>> {
    let mouse = NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    for screen in screens.iter() {
        let f = screen.frame();
        if mouse.x >= f.origin.x
            && mouse.x < f.origin.x + f.size.width
            && mouse.y >= f.origin.y
            && mouse.y < f.origin.y + f.size.height
        {
            return Some(screen);
        }
    }
    NSScreen::mainScreen(mtm).or_else(|| screens.firstObject())
}

fn primary_screen_height(mtm: MainThreadMarker) -> f64 {
    let screens = NSScreen::screens(mtm);
    screens
        .firstObject()
        .map(|s| s.frame().size.height)
        .unwrap_or(900.0)
}

fn drawer_appkit_rect(screen: &NSScreen, drawer_height: f64, dock_top: bool) -> NSRect {
    let f = screen.frame();
    if dock_top {
        // Respect macOS menu bar / notch when docked at the top edge.
        let vf = screen.visibleFrame();
        let top_y = vf.origin.y + vf.size.height;
        NSRect::new(
            NSPoint::new(f.origin.x, top_y - drawer_height),
            NSSize::new(f.size.width, drawer_height),
        )
    } else {
        NSRect::new(
            NSPoint::new(f.origin.x, f.origin.y),
            NSSize::new(f.size.width, drawer_height),
        )
    }
}

/// Computes `(x, y, width, height)` in GPUI top-left primary-screen coordinates for a
/// full-width drawer placed at the bottom or top edge of the display containing the mouse cursor.
pub fn cursor_screen_drawer_bounds_gpui(
    drawer_height: f64,
    dock_top: bool,
) -> Option<(f32, f32, f32, f32)> {
    let mtm = MainThreadMarker::new()?;
    let primary_h = primary_screen_height(mtm);
    let screen = target_screen(mtm)?;
    let rect = drawer_appkit_rect(&screen, drawer_height, dock_top);
    let gpui_x = rect.origin.x as f32;
    let gpui_y = (primary_h - (rect.origin.y + rect.size.height)) as f32;
    Some((gpui_x, gpui_y, rect.size.width as f32, rect.size.height as f32))
}

/// Computes `(x, y, width, height)` in GPUI top-left coordinates for a centered floating window
/// (Quick Look or Settings) positioned cleanly clear of the drawer on the cursor's display.
pub fn cursor_screen_centered_bounds_gpui(
    preferred_width: f64,
    preferred_height: f64,
    drawer_clearance: f64,
    dock_top: bool,
) -> Option<(f32, f32, f32, f32)> {
    let mtm = MainThreadMarker::new()?;
    let primary_h = primary_screen_height(mtm);
    let screen = target_screen(mtm)?;
    let f = screen.frame();

    let avail_w = (f.size.width - 80.0).max(360.0);
    let avail_h = (f.size.height - drawer_clearance - 80.0).max(260.0);
    let w = preferred_width.min(avail_w);
    let h = preferred_height.min(avail_h);

    let appkit_x = f.origin.x + (f.size.width - w) / 2.0;
    let appkit_bottom = if dock_top {
        f.origin.y + (avail_h - h) / 2.0 + 30.0
    } else {
        f.origin.y + drawer_clearance + (avail_h - h) / 2.0 + 20.0
    };
    let gpui_y = primary_h - (appkit_bottom + h);

    Some((appkit_x as f32, gpui_y as f32, w as f32, h as f32))
}

/// Moves and resizes the macOS `NSWindow` backing `ns_view` to the bottom or top edge of the
/// display currently containing the mouse cursor.
///
/// # Safety
/// `ns_view` must be a valid pointer to an `NSView` on the main thread (e.g. from `AppKitWindowHandle`).
pub unsafe fn reposition_window_to_cursor_screen(
    ns_view: *mut c_void,
    drawer_height: f64,
    dock_top: bool,
) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if ns_view.is_null() {
        return;
    }
    let Some(screen) = target_screen(mtm) else {
        return;
    };
    let target = drawer_appkit_rect(&screen, drawer_height, dock_top);
    let view = unsafe { &*(ns_view as *const NSView) };
    if let Some(win) = view.window() {
        win.setFrame_display(target, true);
    }
}

/// Immediately hides (`orderOut:`) the macOS `NSWindow` backing `ns_view`, even if the app
/// is already inactive (e.g. after a click-outside deactivation).
///
/// # Safety
/// `ns_view` must be a valid pointer to an `NSView` on the main thread.
pub unsafe fn hide_window_raw(ns_view: *mut c_void) {
    if MainThreadMarker::new().is_none() || ns_view.is_null() {
        return;
    }
    let view = unsafe { &*(ns_view as *const NSView) };
    if let Some(win) = view.window() {
        win.orderOut(None);
    }
}
