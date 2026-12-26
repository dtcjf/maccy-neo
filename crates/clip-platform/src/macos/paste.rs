use crate::AutoPaster;
use crate::macos::clipboard::{SELF_PASTE_MARKER_TYPE, frontmost_app_info};
use anyhow::Result;
use clip_core::{ActiveAppInfo, PasteOutcome, PastePayload};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSPasteboard, NSPasteboardItem, NSPasteboardWriting,
    NSRunningApplication,
};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};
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

fn write_payload_to_pasteboard(pb: &NSPasteboard, payload: &PastePayload) -> Result<()> {
    let marker_ty = NSString::from_str(SELF_PASTE_MARKER_TYPE);
    let empty_marker = NSData::new();

    // 1. Real file references (public.file-url) unless plain-text mode is requested.
    if !payload.files.is_empty() && !payload.plain_text_only {
        let file_url_ty = NSString::from_str("public.file-url");
        let text_ty = NSString::from_str("public.utf8-plain-text");
        let mut items: Vec<Retained<NSPasteboardItem>> = Vec::with_capacity(payload.files.len());

        for (idx, path) in payload.files.iter().enumerate() {
            let item = NSPasteboardItem::new();
            let ns_path = NSString::from_str(path);
            let url = NSURL::fileURLWithPath(&ns_path);
            if let Some(abs_url) = url.absoluteString() {
                let _ = item.setString_forType(&abs_url, &file_url_ty);
            }
            // Attach plain-text path list + self-paste marker on the primary item so text
            // editors can still paste paths while Finder/WeChat/Mail paste the real files.
            if idx == 0 {
                let joined = payload.files.join("\n");
                let text_ns = NSString::from_str(&joined);
                let _ = item.setString_forType(&text_ns, &text_ty);
                let _ = item.setData_forType(&empty_marker, &marker_ty);
            }
            items.push(item);
        }

        write_items(pb, &items);
        return Ok(());
    }

    // 2. Image payload (PNG bytes) unless plain-text mode is requested.
    if let Some(ref img_path) = payload.image_path
        && !payload.plain_text_only
    {
        let bytes = std::fs::read(img_path)?;
        let item = NSPasteboardItem::new();
        let data = NSData::with_bytes(&bytes);
        let png_ty = NSString::from_str("public.png");
        let _ = item.setData_forType(&data, &png_ty);
        let _ = item.setData_forType(&empty_marker, &marker_ty);
        write_items(pb, &[item]);
        return Ok(());
    }

    // 3. Rich text (RTF / HTML) and/or plain text on a single NSPasteboardItem so target apps
    //    can pick their preferred representation cleanly.
    let item = NSPasteboardItem::new();
    if !payload.plain_text_only {
        if let Some(ref rtf_bytes) = payload.rtf
            && !rtf_bytes.is_empty()
        {
            let rtf_ty = NSString::from_str("public.rtf");
            let rtf_data = NSData::with_bytes(rtf_bytes);
            let _ = item.setData_forType(&rtf_data, &rtf_ty);
        }
        if let Some(ref html) = payload.html {
            let html_ty = NSString::from_str("public.html");
            let html_ns = NSString::from_str(html);
            let _ = item.setString_forType(&html_ns, &html_ty);
        }
    }

    if let Some(ref text) = payload.text {
        let text_ty = NSString::from_str("public.utf8-plain-text");
        let text_ns = NSString::from_str(text);
        let _ = item.setString_forType(&text_ns, &text_ty);
    } else if !payload.files.is_empty() {
        let joined = payload.files.join("\n");
        let text_ty = NSString::from_str("public.utf8-plain-text");
        let text_ns = NSString::from_str(&joined);
        let _ = item.setString_forType(&text_ns, &text_ty);
    }

    let _ = item.setData_forType(&empty_marker, &marker_ty);
    write_items(pb, &[item]);
    Ok(())
}

fn write_items(pb: &NSPasteboard, items: &[Retained<NSPasteboardItem>]) {
    let writable: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = items
        .iter()
        .map(|item| ProtocolObject::from_retained(item.clone()))
        .collect();
    let array = NSArray::from_retained_slice(&writable);
    pb.clearContents();
    let _ = pb.writeObjects(&array);
}

impl AutoPaster for MacAutoPaster {
    fn capture_previous_app(&self) -> Option<ActiveAppInfo> {
        Some(frontmost_app_info())
    }

    fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        autoreleasepool(|_| {
            let pb = NSPasteboard::generalPasteboard();
            write_payload_to_pasteboard(&pb, payload)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_files_and_rtf_to_isolated_pasteboard_with_self_marker() {
        autoreleasepool(|_| {
            let pb = NSPasteboard::pasteboardWithUniqueName();

            // 1. Multiple files round-trip (including spaces & Chinese path characters)
            let files = vec![
                "/tmp/maccy neo test.txt".to_string(),
                "/tmp/测试文件.pdf".to_string(),
            ];
            let file_payload = PastePayload {
                text: None,
                html: None,
                rtf: None,
                image_path: None,
                files: files.clone(),
                plain_text_only: false,
            };
            write_payload_to_pasteboard(&pb, &file_payload).unwrap();

            let types = pb.types().expect("pasteboard should have types");
            assert!(
                types.iter().any(|t| t.to_string() == "public.file-url"),
                "expected public.file-url on pasteboard"
            );
            assert!(
                types.iter().any(|t| t.to_string() == SELF_PASTE_MARKER_TYPE),
                "expected self-paste marker on pasteboard"
            );
            let pb_items = pb.pasteboardItems().expect("pasteboard items");
            assert_eq!(pb_items.len(), 2);
            let file_url_ty = NSString::from_str("public.file-url");
            let decoded: Vec<String> = pb_items
                .iter()
                .filter_map(|it| it.stringForType(&file_url_ty))
                .filter_map(|s| NSURL::URLWithString(&s).and_then(|u| u.path()))
                .map(|p| p.to_string())
                .collect();
            assert_eq!(decoded, files);

            // 2. Plain-text mode for files writes ONLY plain text + self marker (no file-url)
            let plain_files_payload = PastePayload {
                plain_text_only: true,
                ..file_payload
            };
            write_payload_to_pasteboard(&pb, &plain_files_payload).unwrap();
            let types = pb.types().expect("types");
            assert!(!types.iter().any(|t| t.to_string() == "public.file-url"));
            assert!(types.iter().any(|t| t.to_string() == SELF_PASTE_MARKER_TYPE));

            // 3. RTF + HTML + plain text multi-representation write
            let rtf_bytes = br"{\rtf1\ansi {\b Bold} Text}".to_vec();
            let rich_payload = PastePayload {
                text: Some("Bold Text".into()),
                html: Some("<b>Bold</b> Text".into()),
                rtf: Some(rtf_bytes.clone()),
                image_path: None,
                files: vec![],
                plain_text_only: false,
            };
            write_payload_to_pasteboard(&pb, &rich_payload).unwrap();
            let rtf_ty = NSString::from_str("public.rtf");
            let html_ty = NSString::from_str("public.html");
            let text_ty = NSString::from_str("public.utf8-plain-text");
            assert_eq!(
                pb.dataForType(&rtf_ty).map(|d| d.to_vec()),
                Some(rtf_bytes)
            );
            assert_eq!(
                pb.stringForType(&html_ty).map(|s| s.to_string()),
                Some("<b>Bold</b> Text".into())
            );
            assert_eq!(
                pb.stringForType(&text_ty).map(|s| s.to_string()),
                Some("Bold Text".into())
            );
            assert!(
                pb.types()
                    .unwrap()
                    .iter()
                    .any(|t| t.to_string() == SELF_PASTE_MARKER_TYPE)
            );

            // 4. Plain-text mode strips RTF & HTML
            let stripped_payload = PastePayload {
                plain_text_only: true,
                ..rich_payload
            };
            write_payload_to_pasteboard(&pb, &stripped_payload).unwrap();
            assert!(pb.dataForType(&rtf_ty).is_none());
            assert!(pb.stringForType(&html_ty).is_none());
            assert_eq!(
                pb.stringForType(&text_ty).map(|s| s.to_string()),
                Some("Bold Text".into())
            );

            pb.clearContents();
        });
    }
}
