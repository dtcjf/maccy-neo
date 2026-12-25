use anyhow::{Context, Result};
use image::ImageFormat;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

const MAX_THUMB_EDGE: u32 = 480;

#[derive(Debug, Clone)]
pub struct CasStore {
    blobs_dir: PathBuf,
    thumbs_dir: PathBuf,
}

impl CasStore {
    pub fn open(base_dir: &Path) -> Result<Self> {
        let blobs_dir = base_dir.join("blobs");
        let thumbs_dir = base_dir.join("thumbs");
        fs::create_dir_all(&blobs_dir).context("create CAS blobs directory")?;
        fs::create_dir_all(&thumbs_dir).context("create CAS thumbs directory")?;
        Ok(Self {
            blobs_dir,
            thumbs_dir,
        })
    }

    pub fn put_compressed_blob(&self, data: &[u8]) -> Result<String> {
        let hash = blake3::hash(data).to_hex().to_string();
        let path = self.blob_path(&hash, "zst");
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let compressed = zstd::encode_all(Cursor::new(data), 3)?;
            fs::write(&path, compressed)?;
        }
        Ok(hash)
    }

    pub fn get_compressed_blob(&self, hash: &str) -> Result<Vec<u8>> {
        let path = self.blob_path(hash, "zst");
        let compressed = fs::read(&path)?;
        let raw = zstd::decode_all(Cursor::new(compressed))?;
        Ok(raw)
    }

    /// Saves original image bytes and generates a lightweight WebP thumbnail.
    /// Returns `(blob_hash, original_path, thumb_path, width, height)`.
    pub fn put_image(&self, png_or_img_bytes: &[u8]) -> Result<(String, PathBuf, PathBuf, u32, u32)> {
        let hash = blake3::hash(png_or_img_bytes).to_hex().to_string();
        let orig_path = self.blob_path(&hash, "png");
        let thumb_path = self.thumb_path(&hash, "webp");

        let img = image::load_from_memory(png_or_img_bytes).context("decode clipboard image")?;
        let (width, height) = (img.width(), img.height());

        if !orig_path.exists() {
            if let Some(parent) = orig_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&orig_path, png_or_img_bytes)?;
        }

        if !thumb_path.exists() {
            if let Some(parent) = thumb_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let thumb = if width > MAX_THUMB_EDGE || height > MAX_THUMB_EDGE {
                img.thumbnail(MAX_THUMB_EDGE, MAX_THUMB_EDGE)
            } else {
                img
            };
            let mut out = Cursor::new(Vec::new());
            thumb
                .write_to(&mut out, ImageFormat::WebP)
                .context("encode WebP thumbnail")?;
            fs::write(&thumb_path, out.into_inner())?;
        }

        Ok((hash, orig_path, thumb_path, width, height))
    }

    pub fn image_blob_path(&self, hash: &str) -> PathBuf {
        self.blob_path(hash, "png")
    }

    fn blob_path(&self, hash: &str, ext: &str) -> PathBuf {
        let prefix = &hash[..2.min(hash.len())];
        self.blobs_dir.join(prefix).join(format!("{hash}.{ext}"))
    }

    fn thumb_path(&self, hash: &str, ext: &str) -> PathBuf {
        let prefix = &hash[..2.min(hash.len())];
        self.thumbs_dir.join(prefix).join(format!("{hash}.{ext}"))
    }
}
