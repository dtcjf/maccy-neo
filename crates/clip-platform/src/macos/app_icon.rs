use image::{ImageFormat, RgbaImage};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
use objc2_foundation::{NSDictionary, NSSize, NSString};
use std::fs;
use std::io::Cursor;
use std::path::Path;

const ICON_SIZE: u32 = 48;

/// Extracts the macOS app icon for `bundle_id`, saves a lightweight 48x48 PNG to `dest_png`,
/// and returns the dominant vibrant RGB accent color extracted from the icon pixels (if any).
pub fn extract_app_icon_and_color(bundle_id: &str, dest_png: &Path) -> Option<u32> {
    if bundle_id.is_empty() || bundle_id == "unknown" {
        return None;
    }

    // Fast path: if the PNG is already cached on disk, compute dominant color directly without AppKit.
    if dest_png.exists()
        && let Ok(img) = image::open(dest_png)
    {
        return dominant_color_from_rgba(&img.to_rgba8());
    }

    let png_bytes = autoreleasepool(|_| -> Option<Vec<u8>> {
        let ws = NSWorkspace::sharedWorkspace();
        let bid = NSString::from_str(bundle_id);
        let url = ws.URLForApplicationWithBundleIdentifier(&bid)?;
        let app_path = url.path()?;
        let ns_img = ws.iconForFile(&app_path);
        ns_img.setSize(NSSize::new(ICON_SIZE as f64, ICON_SIZE as f64));
        let tiff = ns_img.TIFFRepresentation()?;
        let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
        let props = NSDictionary::new();
        let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }?;
        Some(png.to_vec())
    })?;

    let decoded = image::load_from_memory(&png_bytes).ok()?;
    let resized = decoded.thumbnail(ICON_SIZE, ICON_SIZE);
    let rgba = resized.to_rgba8();
    let accent = dominant_color_from_rgba(&rgba);

    if let Some(parent) = dest_png.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut png_out = Cursor::new(Vec::new());
    if resized.write_to(&mut png_out, ImageFormat::Png).is_ok() {
        let _ = fs::write(dest_png, png_out.into_inner());
    }

    accent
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
        let color = extract_app_icon_and_color("com.apple.finder", &out);
        assert!(out.exists(), "expected Finder PNG icon to be written");
        assert!(color.is_some(), "expected Finder accent color to be extracted");
        let _ = fs::remove_file(&out);
    }
}
