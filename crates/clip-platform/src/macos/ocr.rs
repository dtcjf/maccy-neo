use anyhow::{Context, Result, anyhow};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{msg_send, sel};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use std::path::Path;

#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}

/// Runs native offline macOS Apple Vision (`VNRecognizeTextRequest`) OCR on an image file.
/// Zero bundled ML models — uses macOS Neural Engine / Apple Vision directly for Chinese & English.
pub fn recognize_image_text(image_path: &Path) -> Result<String> {
    let bytes = std::fs::read(image_path)
        .with_context(|| format!("read image for OCR: {}", image_path.display()))?;
    recognize_image_bytes(&bytes)
}

pub fn recognize_image_bytes(image_bytes: &[u8]) -> Result<String> {
    if image_bytes.is_empty() {
        return Ok(String::new());
    }

    autoreleasepool(|_| -> Result<String> {
        let req_cls = AnyClass::get(c"VNRecognizeTextRequest")
            .ok_or_else(|| anyhow!("VNRecognizeTextRequest unavailable on this macOS version"))?;
        let handler_cls = AnyClass::get(c"VNImageRequestHandler")
            .ok_or_else(|| anyhow!("VNImageRequestHandler unavailable on this macOS version"))?;

        unsafe {
            // 1. Configure VNRecognizeTextRequest (Accurate + language correction + zh/en)
            let req_alloc: *mut AnyObject = msg_send![req_cls, alloc];
            let req_ptr: *mut AnyObject = msg_send![req_alloc, init];
            let Some(request) = Retained::<AnyObject>::from_raw(req_ptr) else {
                anyhow::bail!("failed to allocate VNRecognizeTextRequest");
            };

            // VNRequestTextRecognitionLevelAccurate = 0
            let _: () = msg_send![&*request, setRecognitionLevel: 0isize];
            let _: () = msg_send![&*request, setUsesLanguageCorrection: Bool::YES];

            // Enable automatic language detection on macOS 13+ when available, plus explicit zh-Hans/zh-Hant/en-US.
            let supports_auto: Bool = msg_send![
                &*request,
                respondsToSelector: sel!(setAutomaticallyDetectsLanguage:)
            ];
            if supports_auto.as_bool() {
                let _: () = msg_send![&*request, setAutomaticallyDetectsLanguage: Bool::YES];
            }
            let langs = NSArray::from_retained_slice(&[
                NSString::from_str("zh-Hans"),
                NSString::from_str("zh-Hant"),
                NSString::from_str("en-US"),
            ]);
            let _: () = msg_send![&*request, setRecognitionLanguages: &*langs];

            // 2. Build VNImageRequestHandler from raw PNG/JPEG/TIFF NSData
            let ns_data = NSData::with_bytes(image_bytes);
            let options: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
            let h_alloc: *mut AnyObject = msg_send![handler_cls, alloc];
            let h_ptr: *mut AnyObject = msg_send![
                h_alloc,
                initWithData: &*ns_data,
                options: &*options
            ];
            let Some(handler) = Retained::<AnyObject>::from_raw(h_ptr) else {
                anyhow::bail!("failed to initialize VNImageRequestHandler");
            };

            // 3. Perform OCR synchronously (caller runs this on a background worker thread)
            let req_array = NSArray::from_retained_slice(std::slice::from_ref(&request));
            let mut err_ptr: *mut AnyObject = std::ptr::null_mut();
            let ok: Bool = msg_send![
                &*handler,
                performRequests: &*req_array,
                error: &mut err_ptr
            ];
            if !ok.as_bool() {
                if !err_ptr.is_null() {
                    let desc: *mut NSString = msg_send![err_ptr, localizedDescription];
                    if let Some(s) = desc.as_ref() {
                        anyhow::bail!("Apple Vision OCR failed: {s}");
                    }
                }
                anyhow::bail!("Apple Vision OCR failed");
            }

            // 4. Collect recognized lines in top-to-bottom order
            let results: *mut NSArray<AnyObject> = msg_send![&*request, results];
            let Some(observations) = results.as_ref() else {
                return Ok(String::new());
            };

            let mut lines = Vec::with_capacity(observations.len());
            for obs in observations.iter() {
                let candidates: *mut NSArray<AnyObject> = msg_send![&*obs, topCandidates: 1usize];
                if let Some(cands) = candidates.as_ref()
                    && let Some(best) = cands.firstObject()
                {
                    let text_ptr: *mut NSString = msg_send![&*best, string];
                    if let Some(ns_text) = text_ptr.as_ref() {
                        let line = ns_text.to_string();
                        if !line.trim().is_empty() {
                            lines.push(line);
                        }
                    }
                }
            }
            Ok(lines.join("\n"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    #[test]
    fn apple_vision_handles_blank_png_without_error() {
        let img = RgbaImage::from_pixel(120, 40, Rgba([255, 255, 255, 255]));
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).unwrap();
        let text = recognize_image_bytes(&png.into_inner()).expect("Vision OCR should succeed");
        assert!(text.is_empty());
    }
}
