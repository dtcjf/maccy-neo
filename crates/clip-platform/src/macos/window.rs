use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSEvent, NSScreen, NSStatusWindowLevel, NSView, NSWindow, NSWindowSharingType,
    NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::ffi::c_void;

#[repr(C)]
struct DispatchQueue {
    _private: [u8; 0],
}

unsafe extern "C" {
    static _dispatch_main_q: DispatchQueue;
    fn dispatch_async_f(
        queue: *const DispatchQueue,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

fn dispatch_main_async(f: impl FnOnce() + 'static) {
    extern "C" fn trampoline(ctx: *mut c_void) {
        let task = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce()>) };
        task();
    }
    let boxed: Box<Box<dyn FnOnce()>> = Box::new(Box::new(f));
    unsafe {
        dispatch_async_f(
            &_dispatch_main_q as *const DispatchQueue,
            Box::into_raw(boxed) as *mut c_void,
            trampoline,
        );
    }
}

fn target_screen(mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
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
/// Deferred onto the GCD main queue so AppKit's synchronous `windowDidMove:` / `windowDidResize:`
/// delegate callbacks never re-enter GPUI while an `App` `RefCell` borrow is active.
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
    let Some(win) = view.window() else {
        return;
    };
    if frames_close(win.frame(), target) {
        return;
    }
    let win_ptr = Retained::into_raw(win) as usize;
    dispatch_main_async(move || {
        if let Some(win) = unsafe { Retained::<NSWindow>::from_raw(win_ptr as *mut NSWindow) } {
            win.setFrame_display(target, true);
        }
    });
}

/// Hides (`orderOut:`) the macOS `NSWindow` backing `ns_view`, even if the app is already
/// inactive (e.g. after a click-outside deactivation).
///
/// Deferred onto the GCD main queue to avoid synchronous AppKit delegate re-entrancy into GPUI.
///
/// # Safety
/// `ns_view` must be a valid pointer to an `NSView` on the main thread.
pub unsafe fn hide_window_raw(ns_view: *mut c_void) {
    if MainThreadMarker::new().is_none() || ns_view.is_null() {
        return;
    }
    let view = unsafe { &*(ns_view as *const NSView) };
    let Some(win) = view.window() else {
        return;
    };
    let win_ptr = Retained::into_raw(win) as usize;
    dispatch_main_async(move || {
        if let Some(win) = unsafe { Retained::<NSWindow>::from_raw(win_ptr as *mut NSWindow) } {
            win.orderOut(None);
        }
    });
}

/// Activates the current macOS app (`NSApp.activateIgnoringOtherApps(true)`) on the next
/// GCD main-queue turn so AppKit never fires synchronous `windowDidMove:` / `windowDidBecomeKey:`
/// delegate callbacks while GPUI holds a mutable `App` `RefCell` borrow.
pub fn activate_app_deferred() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    dispatch_main_async(|| {
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }
    });
}

/// Hides the current macOS app (`NSApp.hide(None)`) on the next GCD main-queue turn so
/// synchronous `windowDidResignKey:` callbacks never re-enter GPUI while `App` is borrowed.
pub fn hide_app_deferred() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    dispatch_main_async(|| {
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            app.hide(None);
        }
    });
}

/// Configures a GPUI `PopUp` overlay `NSWindow`/`NSPanel` so it stays visible above normal
/// windows, Dock, and full-screen apps while remaining 100% capturable by macOS & third-party
/// screenshot / screen-recording tools:
/// - `level = NSStatusWindowLevel` (25): above Dock (20) & Menu Bar (24), below screenshot overlays
///   (avoids `NSPopUpWindowLevel` = 101 being skipped by `OnScreenBelowWindow` capture tools).
/// - `hidesOnDeactivate = false`: prevents `NSPanel` from vanishing at t=0ms when a screenshot tool
///   activates (and keeps floating Paste Stack HUD visible across apps).
/// - `sharingType = ReadOnly`: guarantees screen capture & recording access.
///
/// Deferred onto the GCD main queue to run after GPUI's window setup without re-entering `App`.
///
/// # Safety
/// `ns_view` must be a valid pointer to an `NSView` on the main thread.
pub unsafe fn configure_overlay_window(ns_view: *mut c_void) {
    if MainThreadMarker::new().is_none() || ns_view.is_null() {
        return;
    }
    let view = unsafe { &*(ns_view as *const NSView) };
    let Some(win) = view.window() else {
        return;
    };
    let win_ptr = Retained::into_raw(win) as usize;
    dispatch_main_async(move || {
        if let Some(win) = unsafe { Retained::<NSWindow>::from_raw(win_ptr as *mut NSWindow) } {
            win.setHidesOnDeactivate(false);
            win.setLevel(NSStatusWindowLevel);
            win.setSharingType(NSWindowSharingType::ReadOnly);
        }
    });
}

/// Returns `true` when the drawer should NOT auto-hide on focus loss — specifically when macOS
/// native screenshot UI (`⌘⇧4`/`⌘⇧5`), a third-party screenshot/recording app, or our own process
/// is currently frontmost.
pub fn should_preserve_overlay_on_deactivate() -> bool {
    let ws = NSWorkspace::sharedWorkspace();
    let Some(app) = ws.frontmostApplication() else {
        return true;
    };
    if app.processIdentifier() == std::process::id() as i32 {
        return true;
    }
    let bundle_id = app
        .bundleIdentifier()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let app_name = app
        .localizedName()
        .map(|s| s.to_string())
        .unwrap_or_default();
    is_screenshot_or_recorder_app(&bundle_id, &app_name)
}

fn is_screenshot_or_recorder_app(bundle_id: &str, app_name: &str) -> bool {
    let bid = bundle_id.to_ascii_lowercase();
    let name = app_name.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "screencapture",
        "screenshot",
        "snipaste",
        "cleanshot",
        "shottr",
        "pixpin",
        "xnip",
        "ishot",
        "longshot",
        "picsee",
        "flameshot",
        "screenstudio",
        "monosnap",
        "skitch",
        "lightshot",
        "obs-studio",
        "obsproject",
        "quicktime",
        "screenrecorder",
        "com.wulkano.kap",
    ];
    PATTERNS
        .iter()
        .any(|pat| bid.contains(pat) || name.contains(pat))
}

fn frames_close(a: NSRect, b: NSRect) -> bool {
    (a.origin.x - b.origin.x).abs() < 0.5
        && (a.origin.y - b.origin.y).abs() < 0.5
        && (a.size.width - b.size.width).abs() < 0.5
        && (a.size.height - b.size.height).abs() < 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_screenshot_and_recording_apps() {
        assert!(is_screenshot_or_recorder_app(
            "com.apple.screencaptureui",
            "Screenshot"
        ));
        assert!(is_screenshot_or_recorder_app(
            "com.liule.Snipaste",
            "Snipaste"
        ));
        assert!(is_screenshot_or_recorder_app(
            "pl.maketheweb.cleanshotx",
            "CleanShot X"
        ));
        assert!(is_screenshot_or_recorder_app("com.pixpin.app", "PixPin"));
        assert!(!is_screenshot_or_recorder_app(
            "com.apple.Safari",
            "Safari"
        ));
        assert!(!is_screenshot_or_recorder_app(
            "com.apple.finder",
            "Finder"
        ));
    }
}
