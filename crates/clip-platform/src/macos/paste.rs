use crate::AutoPaster;
use crate::macos::clipboard::{SELF_PASTE_MARKER_TYPE, frontmost_app_info};
use anyhow::Result;
use clip_core::{ActiveAppInfo, PasteOutcome, PastePayload};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplicationActivationOptions, NSPasteboard, NSRunningApplication};
use objc2_foundation::{NSData, NSString};
use std::ffi::c_void;
use std::time::Duration;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateKeyboardEvent(
        source: *const c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
}

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 1 << 20;
const MAC_VIRTUAL_KEY_V: u16 = 0x09;

pub struct MacAutoPaster;

impl MacAutoPaster {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MacAutoPaster {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoPaster for MacAutoPaster {
    fn capture_previous_app(&self) -> Option<ActiveAppInfo> {
        Some(frontmost_app_info())
    }

    fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        autoreleasepool(|_| -> Result<()> {
            let pb = NSPasteboard::generalPasteboard();
            pb.clearContents();

            let mark_self_paste = || {
                let marker_ty = NSString::from_str(SELF_PASTE_MARKER_TYPE);
                let empty = NSData::new();
                pb.setData_forType(Some(&empty), &marker_ty);
            };

            if let Some(ref img_path) = payload.image_path
                && !payload.plain_text_only
            {
                let bytes = std::fs::read(img_path)?;
                let data = NSData::with_bytes(&bytes);
                let png_ty = NSString::from_str("public.png");
                pb.setData_forType(Some(&data), &png_ty);
                mark_self_paste();
                return Ok(());
            }

            if let Some(ref html) = payload.html
                && !payload.plain_text_only
            {
                let html_ty = NSString::from_str("public.html");
                let html_ns = NSString::from_str(html);
                pb.setString_forType(&html_ns, &html_ty);
            }

            if let Some(ref text) = payload.text {
                let text_ty = NSString::from_str("public.utf8-plain-text");
                let text_ns = NSString::from_str(text);
                pb.setString_forType(&text_ns, &text_ty);
            } else if !payload.files.is_empty() {
                let joined = payload.files.join("\n");
                let text_ty = NSString::from_str("public.utf8-plain-text");
                let text_ns = NSString::from_str(&joined);
                pb.setString_forType(&text_ns, &text_ty);
            }
            mark_self_paste();
            Ok(())
        })
    }

    fn restore_and_paste(
        &self,
        target: Option<&ActiveAppInfo>,
        _plain_text: bool,
    ) -> Result<PasteOutcome> {
        if let Some(app_info) = target
            && let Some(pid) = app_info.pid
        {
            autoreleasepool(|_| {
                if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
                    #[allow(deprecated)]
                    let _ = app.activateWithOptions(
                        NSApplicationActivationOptions::ActivateIgnoringOtherApps,
                    );
                }
            });
        }

        if !self.has_accessibility_permission() {
            return Ok(PasteOutcome::CopiedOnlyNeedsAccessibility);
        }

        // Brief yield so the previously active app finishes regaining key focus.
        std::thread::sleep(Duration::from_millis(60));
        unsafe {
            let key_down = CGEventCreateKeyboardEvent(std::ptr::null(), MAC_VIRTUAL_KEY_V, true);
            let key_up = CGEventCreateKeyboardEvent(std::ptr::null(), MAC_VIRTUAL_KEY_V, false);
            if !key_down.is_null() && !key_up.is_null() {
                CGEventSetFlags(key_down, K_CG_EVENT_FLAG_MASK_COMMAND);
                CGEventSetFlags(key_up, K_CG_EVENT_FLAG_MASK_COMMAND);
                CGEventPost(K_CG_HID_EVENT_TAP, key_down);
                CGEventPost(K_CG_HID_EVENT_TAP, key_up);
            }
            if !key_down.is_null() {
                CFRelease(key_down.cast());
            }
            if !key_up.is_null() {
                CFRelease(key_up.cast());
            }
        }
        Ok(PasteOutcome::Pasted)
    }

    fn has_accessibility_permission(&self) -> bool {
        unsafe { AXIsProcessTrusted() }
    }
}
