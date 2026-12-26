use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, RgbaImage};
use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSRunningApplication, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSSize, NSString};
use std::fs;
use std::io::Cursor;
use std::path::Path;

/// 128×128 物理像素，保证 Retina 2x/3x 屏幕下 Paste 风格大图标（36pt）清晰锐利
const ICON_SIZE: u32 = 128;

/// Extracts the macOS app icon for `bundle_id` (optionally falling back to `pid`), saves a crisp
/// 128×128 8-bit RGBA PNG to `dest_png`, and returns the dominant vibrant RGB accent color (if any).
pub fn extract_app_icon_and_color(
    bundle_id: &str,
    pid: Option<i32>,
    dest_png: &Path,
) -> Option<u32> {
    if bundle_id.is_empty() || bundle_id == "unknown" {
        return None;
    }

    // 快速路径：若磁盘已缓存且分辨率已达标，直接复用并提取主色调
    if dest_png.exists()
        && image::image_dimensions(dest_png)
            .map(|(w, h)| w >= ICON_SIZE && h >= ICON_SIZE)
            .unwrap_or(false)
        && let Ok(img) = image::open(dest_png)
    {
        return dominant_color_from_rgba(&img.to_rgba8());
    }

    let png_bytes = autoreleasepool(|_| -> Option<Vec<u8>> {
        let ns_img = resolve_ns_image(bundle_id, pid)?;
        ns_img.setSize(NSSize::new(ICON_SIZE as f64, ICON_SIZE as f64));
        let tiff = ns_img.TIFFRepresentation()?;
        let rep = select_best_bitmap_rep(&tiff)?;
        let props = NSDictionary::new();
        let png =
            unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }?;
        Some(png.to_vec())
    })?;

    let decoded = image::load_from_memory(&png_bytes).ok()?;
    let resized = decoded.resize_exact(ICON_SIZE, ICON_SIZE, FilterType::Lanczos3);
    let rgba = resized.to_rgba8();
    let accent = dominant_color_from_rgba(&rgba);

    // 统一保存为标准 8-bit RGBA PNG，采用临时文件原子替换避免 UI 读到半成品
    if let Some(parent) = dest_png.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut png_out = Cursor::new(Vec::new());
    if DynamicImage::ImageRgba8(rgba)
        .write_to(&mut png_out, ImageFormat::Png)
        .is_ok()
    {
        let tmp_path = dest_png.with_extension("png.tmp");
        if fs::write(&tmp_path, png_out.into_inner()).is_ok()
            && fs::rename(&tmp_path, dest_png).is_err()
        {
            let _ = fs::remove_file(&tmp_path);
        }
    }

    accent
}

/// 按优先级查找应用图标：运行中 PID -> 同 bundle_id 运行中实例 -> LaunchServices 路径
fn resolve_ns_image(bundle_id: &str, pid: Option<i32>) -> Option<Retained<NSImage>> {
    let ws = NSWorkspace::sharedWorkspace();

    if let Some(pid) = pid
        && pid > 0
        && let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
    {
        if let Some(icon) = app.icon() {
            return Some(icon);
        }
        if let Some(path) = app
            .bundleURL()
            .or_else(|| app.executableURL())
            .and_then(|u| u.path())
        {
            return Some(ws.iconForFile(&path));
        }
    }

    let bid = NSString::from_str(bundle_id);
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&bid);
    for app in running.iter() {
        if let Some(icon) = app.icon() {
            return Some(icon);
        }
        if let Some(path) = app
            .bundleURL()
            .or_else(|| app.executableURL())
            .and_then(|u| u.path())
        {
            return Some(ws.iconForFile(&path));
        }
    }

    if let Some(url) = ws.URLForApplicationWithBundleIdentifier(&bid)
        && let Some(app_path) = url.path()
    {
        return Some(ws.iconForFile(&app_path));
    }

    None
}

/// 从多分辨率 TIFF 中挑选像素尺寸最合适的 `NSBitmapImageRep`（避免误选 16×16 缩略层）
fn select_best_bitmap_rep(tiff: &objc2_foundation::NSData) -> Option<Retained<NSBitmapImageRep>> {
    let reps = NSBitmapImageRep::imageRepsWithData(tiff);
    let mut best_large: Option<(i64, Retained<NSBitmapImageRep>)> = None;
    let mut best_any: Option<(i64, Retained<NSBitmapImageRep>)> = None;

    for rep in reps.iter() {
        let Ok(bitmap) = rep.downcast::<NSBitmapImageRep>() else {
            continue;
        };
        let w = bitmap.pixelsWide() as i64;
        let h = bitmap.pixelsHigh() as i64;
        let area = w.saturating_mul(h);
        if area <= 0 {
            continue;
        }
        if w >= ICON_SIZE as i64 && h >= ICON_SIZE as i64 {
            // 优先选 >= 128px 中最紧凑的一层，减少无谓的 1024px 大图解码开销
            if best_large.as_ref().is_none_or(|(best_a, _)| area < *best_a) {
                best_large = Some((area, bitmap.clone()));
            }
        }
        if best_any.as_ref().is_none_or(|(best_a, _)| area > *best_a) {
            best_any = Some((area, bitmap));
        }
    }

    best_large
        .or(best_any)
        .map(|(_, rep)| rep)
        .or_else(|| NSBitmapImageRep::imageRepWithData(tiff))
}

/// Computes a vibrant dominant RGB accent color from an RGBA app icon, ignoring transparent,
/// near-white, near-black, and low-saturation grayscale pixels.
pub fn dominant_color_from_rgba(rgba: &RgbaImage) -> Option<u32> {
    // 24 hue buckets (15 degrees each) weighted by saturation & non-extreme lightness.
    let mut buckets = [(0.0f64, 0.0f64, 0.0f64, 0.0f64); 24];

    for pixel in rgba.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 140 {
            continue;
        }
        let rf = r as f64 / 255.0;
        let gf = g as f64 / 255.0;
        let bf = b as f64 / 255.0;
        let max = rf.max(gf).max(bf);
        let min = rf.min(gf).min(bf);
        let delta = max - min;
        let lightness = (max + min) * 0.5;
        if delta < 0.14 || lightness < 0.14 || lightness > 0.88 {
            continue;
        }
        let sat = delta / (1.0 - (2.0 * lightness - 1.0).abs()).max(0.001);
        if sat < 0.22 {
            continue;
        }
        let hue = if (max - rf).abs() < f64::EPSILON {
            60.0 * (((gf - bf) / delta).rem_euclid(6.0))
        } else if (max - gf).abs() < f64::EPSILON {
            60.0 * (((bf - rf) / delta) + 2.0)
        } else {
            60.0 * (((rf - gf) / delta) + 4.0)
        };
        let bucket_idx = ((hue / 15.0) as usize).min(23);
        let weight = sat * (1.0 - (lightness - 0.5).abs() * 1.2).max(0.2);
        let entry = &mut buckets[bucket_idx];
        entry.0 += weight;
        entry.1 += (r as f64) * weight;
        entry.2 += (g as f64) * weight;
        entry.3 += (b as f64) * weight;
    }

    let best = buckets
        .iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|b| b.0 > 4.0)?;

    let r = (best.1 / best.0).round().clamp(0.0, 255.0) as u32;
    let g = (best.2 / best.0).round().clamp(0.0, 255.0) as u32;
    let b = (best.3 / best.0).round().clamp(0.0, 255.0) as u32;
    Some((r << 16) | (g << 8) | b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn extracts_vibrant_dominant_color_and_skips_gray() {
        let mut img = RgbaImage::from_pixel(24, 24, Rgba([245, 245, 245, 255]));
        for y in 4..20 {
            for x in 4..20 {
                img.put_pixel(x, y, Rgba([34, 197, 94, 255]));
            }
        }
        let rgb = dominant_color_from_rgba(&img).expect("should detect green accent");
        assert_eq!(rgb, 0x22C55E);
    }

    #[test]
    fn extracts_finder_icon_on_macos() {
        let out = std::env::temp_dir().join("maccy-neo-finder-icon-test.png");
        let _ = fs::remove_file(&out);
        let color = extract_app_icon_and_color("com.apple.finder", None, &out);
        assert!(out.exists(), "expected Finder PNG icon to be written");
        assert!(color.is_some(), "expected Finder accent color to be extracted");
        let (w, h) = image::image_dimensions(&out).expect("valid PNG dimensions");
        assert_eq!((w, h), (ICON_SIZE, ICON_SIZE));
        let _ = fs::remove_file(&out);
    }
}
