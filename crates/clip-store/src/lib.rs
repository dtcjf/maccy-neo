pub mod cas;
pub mod search;

use anyhow::{Context, Result};
use cas::CasStore;
use clip_core::{
    ActiveAppInfo, ClipContent, ClipItem, ClipKind, ClipMeta, RawClipboardPayload, SearchQuery,
    SearchResult, classify_text, compute_content_hash, now_millis, Pinboard,
};
use directories::ProjectDirs;
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use rusqlite::{Connection, OptionalExtension, params};
use search::{build_fts_match_expr, parse_search_query, space_cjk_for_fts, to_pinyin_index};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const INLINE_TEXT_LIMIT: usize = 64 * 1024;
const PREVIEW_CHAR_LIMIT: usize = 360;

pub struct ClipStore {
    conn: Connection,
    cas: CasStore,
    data_dir: PathBuf,
    next_fts_seq: i64,
    cached_total_clips: usize,
}

impl ClipStore {
    pub fn default_data_dir() -> Result<PathBuf> {
        if let Some(proj) = ProjectDirs::from("io", "maccy-neo", "maccy-neo") {
            Ok(proj.data_local_dir().to_path_buf())
        } else {
            Ok(std::env::temp_dir().join("maccy-neo"))
        }
    }

    pub fn open_default() -> Result<Self> {
        let dir = Self::default_data_dir()?;
        Self::open_in(&dir)
    }

    pub fn open_in(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir).context("create maccy-neo data dir")?;
        let db_path = data_dir.join("maccy-neo.db");
        let conn = Connection::open(&db_path).context("open sqlite database")?;
        conn.execute_batch(include_str!("schema.sql"))
            .context("initialize sqlite schema")?;
        migrate_schema(&conn)?;
        let cas = CasStore::open(data_dir)?;
        let next_fts_seq: i64 = conn
            .query_row("SELECT COALESCE(MAX(fts_seq), 0) + 1 FROM clips", [], |r| r.get(0))
            .unwrap_or(1);
        let cached_total_clips: i64 = conn
            .query_row("SELECT COUNT(*) FROM clips", [], |r| r.get(0))
            .unwrap_or(0);

        let store = Self {
            conn,
            cas,
            data_dir: data_dir.to_path_buf(),
            next_fts_seq,
            cached_total_clips: cached_total_clips as usize,
        };
        store.ensure_default_pinboard()?;
        Ok(store)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn ensure_default_pinboard(&self) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO pinboards (id, name, icon, color, sort_order) VALUES (1, '常用置顶', '★', ?1, 0)",
            params![0xF59E0Bu32 as i64],
        )?;
        Ok(())
    }

    pub fn total_clips(&self) -> Result<usize> {
        Ok(self.cached_total_clips)
    }

    pub fn ingest(&mut self, payload: &RawClipboardPayload) -> Result<ClipItem> {
        let rtf_bytes = payload
            .rtf
            .as_deref()
            .filter(|b| !b.is_empty());
        let rtf_blob_hash = match rtf_bytes {
            Some(bytes) => Some(self.cas.put_compressed_blob(bytes)?),
            None => None,
        };

        let (
            kind,
            mut meta,
            preview,
            full_index_text,
            inline_text,
            blob_hash,
            thumb_path,
            files_json,
            byte_size,
            content_hash,
        ) = if let Some(img_bytes) = payload.image_png.as_deref() {
            let (bhash, _orig, tpath, w, h) = self.cas.put_image(img_bytes)?;
            let hash = compute_content_hash(ClipKind::Image, None, Some(img_bytes), &[]);
            let meta = ClipMeta {
                image_width: Some(w),
                image_height: Some(h),
                ..Default::default()
            };
            let preview = format!("图片 {w}×{h}");
            (
                ClipKind::Image,
                meta,
                preview.clone(),
                preview,
                None,
                Some(bhash),
                Some(tpath.to_string_lossy().to_string()),
                None,
                img_bytes.len() as i64,
                hash,
            )
        } else if !payload.files.is_empty() {
            let hash = compute_content_hash(ClipKind::Files, None, None, &payload.files);
            let first_name = Path::new(&payload.files[0])
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&payload.files[0]);
            let preview = if payload.files.len() == 1 {
                format!("{first_name}\n{}", payload.files[0])
            } else {
                format!("{first_name} 等 {} 个文件", payload.files.len())
            };
            let meta = ClipMeta {
                file_count: Some(payload.files.len() as u32),
                ..Default::default()
            };
            let joined_files = payload.files.join("\n");
            let files_json = serde_json::to_string(&payload.files)?;
            (
                ClipKind::Files,
                meta,
                preview,
                joined_files.clone(),
                Some(joined_files),
                None,
                None,
                Some(files_json),
                payload.approx_byte_size() as i64,
                hash,
            )
        } else {
            let text = payload.text.as_deref().unwrap_or_default();
            let (mut kind, meta) = classify_text(text);
            if kind == ClipKind::Text {
                if payload.html.is_some() {
                    kind = ClipKind::Html;
                } else if rtf_blob_hash.is_some() {
                    kind = ClipKind::Rtf;
                }
            }
            let hash = if text.is_empty() && rtf_bytes.is_some() {
                compute_content_hash(ClipKind::Rtf, None, rtf_bytes, &[])
            } else {
                compute_content_hash(kind, Some(text), None, &[])
            };
            let preview = if text.trim().is_empty() && rtf_blob_hash.is_some() {
                "富文本 (RTF)".to_string()
            } else {
                truncate_preview(text, PREVIEW_CHAR_LIMIT)
            };
            let (inline_text, blob_hash) = if text.len() <= INLINE_TEXT_LIMIT {
                (Some(text.to_string()), None)
            } else {
                let bhash = self.cas.put_compressed_blob(text.as_bytes())?;
                (None, Some(bhash))
            };
            let byte_size = text.len()
                + payload.html.as_ref().map_or(0, |s| s.len())
                + rtf_bytes.map_or(0, |b| b.len());
            (
                kind,
                meta,
                preview,
                text.to_string(),
                inline_text,
                blob_hash,
                None,
                None,
                byte_size as i64,
                hash,
            )
        };

        if let Some((w, h)) = payload.image_dimensions {
            meta.image_width.get_or_insert(w);
            meta.image_height.get_or_insert(h);
        }

        let (pinyin_full, pinyin_initials) = to_pinyin_index(&full_index_text);
        let meta_json = serde_json::to_string(&meta)?;
        let now = payload.captured_at_ms;
        let tx = self.conn.transaction()?;

        let existing_row: Option<(i64, i64, String, String)> = tx
            .query_row(
                "SELECT id, fts_seq, COALESCE(title_alias, ''), COALESCE(ocr_text, '')
                 FROM clips WHERE content_hash = ?1",
                params![content_hash],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        let fts_seq = self.next_fts_seq;
        self.next_fts_seq += 1;
        let kind_tok = format!("k_{}", kind.as_str());
        let spaced = space_cjk_for_fts(&full_index_text);

        let (clip_id, is_new) = if let Some((id, old_seq, title_alias, ocr_text)) = existing_row {
            tx.execute(
                "UPDATE clips
                 SET updated_at_ms = ?1,
                     use_count = use_count + 1,
                     kind = ?2,
                     html_content = COALESCE(?3, html_content),
                     rtf_blob_hash = COALESCE(?4, rtf_blob_hash),
                     source_app_id = ?5,
                     source_app_name = ?6,
                     accent_color = ?7,
                     fts_seq = ?8,
                     pinyin_full = ?9,
                     pinyin_initials = ?10
                 WHERE id = ?11",
                params![
                    now,
                    kind.as_str(),
                    payload.html,
                    rtf_blob_hash,
                    payload.source_app.app_id,
                    payload.source_app.app_name,
                    payload.source_app.accent_color as i64,
                    fts_seq,
                    pinyin_full,
                    pinyin_initials,
                    id,
                ],
            )?;
            // Refresh negative rowid so bumped clip sorts first in FTS5 ascending scan.
            tx.execute("DELETE FROM clips_fts WHERE rowid = ?1", params![-old_seq])?;
            tx.execute(
                "INSERT INTO clips_fts (
                    rowid, clip_id, kind_token, spaced_text, title_alias, ocr_text, source_app_name, pinyin_full, pinyin_initials
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    -fts_seq,
                    id,
                    kind_tok,
                    spaced,
                    title_alias,
                    ocr_text,
                    payload.source_app.app_name,
                    pinyin_full,
                    pinyin_initials,
                ],
            )?;
            (id, false)
        } else {
            tx.execute(
                "INSERT INTO clips (
                    content_hash, kind, preview_text, text_content, html_content, rtf_blob_hash,
                    blob_hash, thumb_path, files_json, source_app_id, source_app_name,
                    accent_color, byte_size, use_count, created_at_ms, updated_at_ms,
                    fts_seq, meta_json, pinyin_full, pinyin_initials
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11,
                    ?12, ?13, 1, ?14, ?15,
                    ?16, ?17, ?18, ?19
                )",
                params![
                    content_hash,
                    kind.as_str(),
                    preview,
                    inline_text,
                    payload.html,
                    rtf_blob_hash,
                    blob_hash,
                    thumb_path,
                    files_json,
                    payload.source_app.app_id,
                    payload.source_app.app_name,
                    payload.source_app.accent_color as i64,
                    byte_size,
                    now,
                    now,
                    fts_seq,
                    meta_json,
                    pinyin_full,
                    pinyin_initials,
                ],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO clips_fts (
                    rowid, clip_id, kind_token, spaced_text, title_alias, ocr_text, source_app_name, pinyin_full, pinyin_initials
                ) VALUES (?1, ?2, ?3, ?4, '', '', ?5, ?6, ?7)",
                params![
                    -fts_seq,
                    id,
                    kind_tok,
                    spaced,
                    payload.source_app.app_name,
                    pinyin_full,
                    pinyin_initials,
                ],
            )?;
            (id, true)
        };

        tx.commit()?;
        if is_new {
            self.cached_total_clips += 1;
        }
        self.get_clip_item(clip_id)?
            .context("clip missing immediately after ingest")
    }

    pub fn get_clip_item(&self, id: i64) -> Result<Option<ClipItem>> {
        let mut item = self
            .conn
            .query_row(
                "SELECT id, content_hash, kind, preview_text, title_alias,
                        source_app_id, source_app_name, accent_color, thumb_path,
                        byte_size, use_count, created_at_ms, updated_at_ms, meta_json
                 FROM clips WHERE id = ?1",
                params![id],
                row_to_clip_item,
            )
            .optional()?;
        if let Some(ref mut clip) = item {
            clip.pinboard_ids = self.pinboard_ids_for_clip(clip.id)?;
        }
        Ok(item)
    }

    pub fn get_clip_content(&self, id: i64) -> Result<Option<ClipContent>> {
        type ContentRow = (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let row: Option<ContentRow> = self
            .conn
            .query_row(
                "SELECT kind, text_content, html_content, rtf_blob_hash, blob_hash, files_json
                 FROM clips WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;

        let Some((kind_str, text_content, html_content, rtf_blob_hash, blob_hash, files_json)) =
            row
        else {
            return Ok(None);
        };
        let kind = ClipKind::from_db_str(&kind_str);
        let mut text = text_content;
        let mut image_path = None;

        if kind == ClipKind::Image {
            if let Some(ref bhash) = blob_hash {
                image_path = Some(self.cas.image_blob_path(bhash).to_string_lossy().to_string());
            }
        } else if text.is_none()
            && let Some(ref bhash) = blob_hash
        {
            let raw = self.cas.get_compressed_blob(bhash)?;
            text = Some(String::from_utf8_lossy(&raw).to_string());
        }

        let rtf = match rtf_blob_hash.as_deref() {
            Some(hash) => self.cas.get_compressed_blob(hash).ok(),
            None => None,
        };

        let files: Vec<String> = files_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();

        Ok(Some(ClipContent {
            id,
            kind,
            text,
            html: html_content,
            rtf,
            image_path,
            files,
        }))
    }

    pub fn touch_clip(&self, id: i64) -> Result<()> {
        let now = now_millis();
        self.conn.execute(
            "UPDATE clips SET updated_at_ms = ?1, use_count = use_count + 1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    }

    pub fn delete_clip(&mut self, id: i64) -> Result<()> {
        let old_seq: Option<i64> = self
            .conn
            .query_row("SELECT fts_seq FROM clips WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?;
        let deleted = self
            .conn
            .execute("DELETE FROM clips WHERE id = ?1", params![id])?;
        if let Some(seq) = old_seq {
            self.conn
                .execute("DELETE FROM clips_fts WHERE rowid = ?1", params![-seq])?;
        }
        if deleted > 0 {
            self.cached_total_clips = self.cached_total_clips.saturating_sub(1);
        }
        Ok(())
    }

    pub fn list_pinboards(&self) -> Result<Vec<Pinboard>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, icon, color, sort_order FROM pinboards ORDER BY sort_order ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Pinboard {
                id: r.get(0)?,
                name: r.get(1)?,
                icon: r.get(2)?,
                color: r.get::<_, i64>(3)? as u32,
                sort_order: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn create_pinboard(&self, name: &str, icon: &str, color: u32) -> Result<Pinboard> {
        let next_order: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pinboards",
            [],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO pinboards (name, icon, color, sort_order) VALUES (?1, ?2, ?3, ?4)",
            params![name.trim(), icon, color as i64, next_order],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(Pinboard {
            id,
            name: name.trim().to_string(),
            icon: icon.to_string(),
            color,
            sort_order: next_order,
        })
    }

    pub fn toggle_pinboard(&self, clip_id: i64, pinboard_id: i64) -> Result<bool> {
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM pinboard_items WHERE pinboard_id = ?1 AND clip_id = ?2",
                params![pinboard_id, clip_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            self.conn.execute(
                "DELETE FROM pinboard_items WHERE pinboard_id = ?1 AND clip_id = ?2",
                params![pinboard_id, clip_id],
            )?;
            Ok(false)
        } else {
            self.conn.execute(
                "INSERT OR IGNORE INTO pinboard_items (pinboard_id, clip_id, sort_order, pinned_at_ms)
                 VALUES (?1, ?2, 0, ?3)",
                params![pinboard_id, clip_id, now_millis()],
            )?;
            Ok(true)
        }
    }

    pub fn query_clips(&self, req: &SearchQuery) -> Result<SearchResult> {
        let started = Instant::now();
        let limit = if req.limit == 0 { 60 } else { req.limit.min(500) };
        let parsed = parse_search_query(&req.query);
        let total_count = self.total_clips()?;

        let mut items = if parsed.free_terms.is_empty() {
            self.query_without_text(
                req.pinboard_id,
                parsed.kind_filter,
                parsed.app_filter.as_deref(),
                limit,
                req.offset,
            )?
        } else {
            self.query_with_fts_and_nucleo(
                req.pinboard_id,
                parsed.kind_filter,
                parsed.app_filter.as_deref(),
                &parsed.free_terms,
                &parsed.raw_free_text,
                limit,
                req.offset,
            )?
        };

        self.attach_pinboards(&mut items)?;

        Ok(SearchResult {
            items,
            total_count,
            query_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    fn query_without_text(
        &self,
        pinboard_id: Option<i64>,
        kind_filter: Option<ClipKind>,
        app_filter: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<ClipItem>> {
        let mut sql = String::from(
            "SELECT c.id, c.content_hash, c.kind, c.preview_text, c.title_alias,
                    c.source_app_id, c.source_app_name, c.accent_color, c.thumb_path,
                    c.byte_size, c.use_count, c.created_at_ms, c.updated_at_ms, c.meta_json
             FROM clips c ",
        );
        let mut where_clauses = Vec::new();
        let mut dyn_params: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(pid) = pinboard_id {
            sql.push_str("INNER JOIN pinboard_items pi ON pi.clip_id = c.id ");
            where_clauses.push("pi.pinboard_id = ?".to_string());
            dyn_params.push(pid.into());
        }
        if let Some(kind) = kind_filter {
            where_clauses.push("c.kind = ?".to_string());
            dyn_params.push(kind.as_str().to_string().into());
        }
        if let Some(app) = app_filter {
            where_clauses.push("LOWER(c.source_app_name) LIKE ?".to_string());
            dyn_params.push(format!("%{}%", app.to_ascii_lowercase()).into());
        }

        if !where_clauses.is_empty() {
            sql.push_str("WHERE ");
            sql.push_str(&where_clauses.join(" AND "));
            sql.push(' ');
        }

        if pinboard_id.is_some() {
            sql.push_str("ORDER BY pi.pinned_at_ms DESC LIMIT ? OFFSET ?");
        } else {
            sql.push_str("ORDER BY c.updated_at_ms DESC LIMIT ? OFFSET ?");
        }
        dyn_params.push((limit as i64).into());
        dyn_params.push((offset as i64).into());

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(dyn_params), row_to_clip_item)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn query_with_fts_and_nucleo(
        &self,
        pinboard_id: Option<i64>,
        kind_filter: Option<ClipKind>,
        app_filter: Option<&str>,
        free_terms: &[String],
        raw_free_text: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<ClipItem>> {
        struct Candidate {
            item: ClipItem,
            py_full: String,
            py_init: String,
            full_text: Option<String>,
            from_fts: bool,
        }

        let needed = offset.saturating_add(limit);
        let candidate_limit = (needed * 3).clamp(160, 600);
        let mut candidates: Vec<Candidate> = Vec::new();

        if let Some(fts_expr) = build_fts_match_expr(free_terms, kind_filter, app_filter) {
            // Subquery reads ONLY the first `candidate_limit` matching entries from FTS5 in
            // ascending `rowid` order (= newest first because rowid = -fts_seq), achieving
            // O(candidate_limit) early termination with ZERO sorting even when 100k rows match.
            let mut sql = String::from(
                "WITH matched AS (
                    SELECT clip_id FROM clips_fts
                    WHERE clips_fts MATCH ?1
                    LIMIT ?2
                 )
                 SELECT c.id, c.content_hash, c.kind, c.preview_text, c.title_alias,
                        c.source_app_id, c.source_app_name, c.accent_color, c.thumb_path,
                        c.byte_size, c.use_count, c.created_at_ms, c.updated_at_ms, c.meta_json,
                        c.pinyin_full, c.pinyin_initials, c.text_content
                 FROM matched m
                 INNER JOIN clips c ON c.id = m.clip_id ",
            );
            let mut dyn_params: Vec<rusqlite::types::Value> =
                vec![fts_expr.into(), (candidate_limit as i64).into()];

            if let Some(pid) = pinboard_id {
                sql.push_str("INNER JOIN pinboard_items pi ON pi.clip_id = c.id WHERE pi.pinboard_id = ?3");
                dyn_params.push(pid.into());
            }

            if let Ok(mut stmt) = self.conn.prepare(&sql) {
                let rows = stmt.query_map(rusqlite::params_from_iter(dyn_params), |r| {
                    let item = row_to_clip_item(r)?;
                    let py_full: String = r.get(14)?;
                    let py_init: String = r.get(15)?;
                    let full_text: Option<String> = r.get(16)?;
                    Ok(Candidate {
                        item,
                        py_full,
                        py_init,
                        full_text,
                        from_fts: true,
                    })
                })?;
                for r in rows {
                    candidates.push(r?);
                }
            }
        }

        // Bounded fuzzy fallback on recent 600 items when FTS5 yields very few results (e.g. typos / non-prefix).
        if candidates.len() < 20 {
            let mut sql = String::from(
                "SELECT c.id, c.content_hash, c.kind, c.preview_text, c.title_alias,
                        c.source_app_id, c.source_app_name, c.accent_color, c.thumb_path,
                        c.byte_size, c.use_count, c.created_at_ms, c.updated_at_ms, c.meta_json,
                        c.pinyin_full, c.pinyin_initials, c.text_content
                 FROM clips c ",
            );
            let mut where_clauses = Vec::new();
            let mut dyn_params: Vec<rusqlite::types::Value> = Vec::new();
            if let Some(pid) = pinboard_id {
                sql.push_str("INNER JOIN pinboard_items pi ON pi.clip_id = c.id ");
                where_clauses.push("pi.pinboard_id = ?".to_string());
                dyn_params.push(pid.into());
            }
            if let Some(kind) = kind_filter {
                where_clauses.push("c.kind = ?".to_string());
                dyn_params.push(kind.as_str().to_string().into());
            }
            if let Some(app) = app_filter {
                where_clauses.push("LOWER(c.source_app_name) LIKE ?".to_string());
                dyn_params.push(format!("%{}%", app.to_ascii_lowercase()).into());
            }
            if !where_clauses.is_empty() {
                sql.push_str("WHERE ");
                sql.push_str(&where_clauses.join(" AND "));
                sql.push(' ');
            }
            sql.push_str("ORDER BY c.updated_at_ms DESC LIMIT 600");

            let existing_ids: std::collections::HashSet<i64> =
                candidates.iter().map(|c| c.item.id).collect();
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(dyn_params), |r| {
                let item = row_to_clip_item(r)?;
                let py_full: String = r.get(14)?;
                let py_init: String = r.get(15)?;
                let full_text: Option<String> = r.get(16)?;
                Ok(Candidate {
                    item,
                    py_full,
                    py_init,
                    full_text,
                    from_fts: false,
                })
            })?;
            for r in rows {
                let cand = r?;
                if !existing_ids.contains(&cand.item.id) {
                    candidates.push(cand);
                }
            }
        }

        // SIMD fuzzy re-ranking using nucleo-matcher
        let mut matcher = Matcher::new(Config::DEFAULT);
        let pattern = Pattern::new(
            raw_free_text,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let mut buf = Vec::new();
        let now = now_millis();

        let mut scored: Vec<(i64, ClipItem)> = candidates
            .into_iter()
            .filter_map(|cand| {
                let mut best_score = 0u32;
                for hay in [
                    cand.item.preview_text.as_str(),
                    cand.item.title_alias.as_deref().unwrap_or(""),
                    cand.item.source_app_name.as_str(),
                    cand.py_full.as_str(),
                    cand.py_init.as_str(),
                ] {
                    if hay.is_empty() {
                        continue;
                    }
                    buf.clear();
                    let u32_str = Utf32Str::new(hay, &mut buf);
                    if let Some(s) = pattern.score(u32_str, &mut matcher)
                        && s > best_score
                    {
                        best_score = s;
                    }
                }
                // If not matched in the 360-char preview, check the full inline text (bounded to 16 KiB).
                if best_score == 0
                    && let Some(ref full) = cand.full_text
                    && full.len() > cand.item.preview_text.len()
                {
                    let slice = floor_char_boundary_slice(full, 16 * 1024);
                    buf.clear();
                    let u32_str = Utf32Str::new(slice, &mut buf);
                    if let Some(s) = pattern.score(u32_str, &mut matcher) {
                        best_score = s;
                    }
                }
                // Never drop a verified FTS5 match even if the hit occurred deep inside a >64 KiB CAS document.
                if best_score == 0 {
                    if cand.from_fts {
                        best_score = 40;
                    } else {
                        return None;
                    }
                }
                let age_hours = ((now - cand.item.updated_at_ms).max(0) as f64) / 3_600_000.0;
                let recency_bonus = (200.0 / (1.0 + age_hours * 0.1)) as i64;
                let freq_bonus = cand.item.use_count.min(50) * 3;
                let final_score = (best_score as i64) * 10 + recency_bonus + freq_bonus;
                Some((final_score, cand.item))
            })
            .collect();

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.updated_at_ms.cmp(&a.1.updated_at_ms)));
        Ok(scored
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(_, item)| item)
            .collect())
    }

    fn pinboard_ids_for_clip(&self, clip_id: i64) -> Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT pinboard_id FROM pinboard_items WHERE clip_id = ?1")?;
        let rows = stmt.query_map(params![clip_id], |r| r.get(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn attach_pinboards(&self, items: &mut [ClipItem]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let placeholders = vec!["?"; items.len()].join(",");
        let sql = format!(
            "SELECT clip_id, pinboard_id FROM pinboard_items WHERE clip_id IN ({placeholders})"
        );
        let ids: Vec<rusqlite::types::Value> = items.iter().map(|i| i.id.into()).collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(ids), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut map: HashMap<i64, Vec<i64>> = HashMap::new();
        for r in rows {
            let (cid, pid) = r?;
            map.entry(cid).or_default().push(pid);
        }
        for item in items.iter_mut() {
            if let Some(pids) = map.remove(&item.id) {
                item.pinboard_ids = pids;
            }
        }
        Ok(())
    }

    /// Bulk-seeds realistic mixed Chinese/English/Code/Link/Color items for Phase 0 PoC-4 benchmarking.
    pub fn seed_mock_items(&mut self, count: usize) -> Result<f64> {
        let started = Instant::now();
        let apps = [
            ("com.microsoft.VSCode", "VS Code", 0x007ACC_u32),
            ("com.google.Chrome", "Chrome", 0x3B82F6_u32),
            ("com.apple.Terminal", "Terminal", 0x10B981_u32),
            ("com.figma.Desktop", "Figma", 0xA855F7_u32),
            ("com.tencent.xinWeChat", "微信", 0x22C55E_u32),
            ("dev.zed.Zed", "Zed", 0x084CCF_u32),
        ];
        let templates = [
            "Maccy-Neo 跨平台轻量剪贴板管理工具设计与架构验证 #{i}",
            "pub fn search_clips(query: &str, idx: usize) -> Result<Vec<ClipItem>> {{\n    // Rust GPUI 虚拟列表渲染 #{i}\n    Ok(vec![])\n}}",
            "https://github.com/dtcjf/maccy-neo/issues/{i}",
            "SELECT id, preview_text, updated_at_ms FROM clips WHERE kind = 'code' LIMIT {i};",
            "{\"service\":\"maccy-neo\",\"worker\":{i},\"memory_mb\":14}",
            "项目周报：完成剪贴板历史拼音首字母模糊检索优化，延迟降至 10ms 以内（迭代 {i}）",
            "cargo test -p clip-store --release -- --ignored bench_100k_search #{i}",
        ];
        let colors = ["#3B82F6", "#10B981", "#F59E0B", "#EC4899", "#8B5CF6", "#0EA5E9"];

        let base_ts = now_millis() - (count as i64) * 1000;
        let mut inserted_total = 0usize;
        let tx = self.conn.transaction()?;
        {
            let mut insert_clip = tx.prepare_cached(
                "INSERT OR IGNORE INTO clips (
                    content_hash, kind, preview_text, text_content,
                    source_app_id, source_app_name, accent_color, byte_size,
                    use_count, created_at_ms, updated_at_ms, fts_seq, meta_json,
                    pinyin_full, pinyin_initials
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?10, ?11, ?12, ?13, ?14)",
            )?;
            let mut insert_fts = tx.prepare_cached(
                "INSERT INTO clips_fts (
                    rowid, clip_id, kind_token, spaced_text, title_alias, ocr_text, source_app_name, pinyin_full, pinyin_initials
                ) VALUES (?1, ?2, ?3, ?4, '', '', ?5, ?6, ?7)",
            )?;

            for i in 0..count {
                let (app_id, app_name, accent) = apps[i % apps.len()];
                let text = if i % 15 == 0 {
                    format!(
                        "#{:06X}",
                        (u32::from_str_radix(&colors[(i / 15) % colors.len()][1..], 16)
                            .unwrap_or(0x3B82F6)
                            .wrapping_add((i as u32) * 37))
                            & 0xFFFFFF
                    )
                } else {
                    templates[i % templates.len()].replace("{i}", &i.to_string())
                };
                let (kind, meta) = classify_text(&text);
                let hash = compute_content_hash(kind, Some(&text), None, &[]);
                let meta_json = serde_json::to_string(&meta)?;
                let (py_full, py_init) = to_pinyin_index(&text);
                let ts = base_ts + (i as i64) * 1000;
                let fts_seq = self.next_fts_seq;

                let inserted = insert_clip.execute(params![
                    hash,
                    kind.as_str(),
                    text,
                    text,
                    app_id,
                    app_name,
                    accent as i64,
                    text.len() as i64,
                    ts,
                    ts,
                    fts_seq,
                    meta_json,
                    py_full,
                    py_init,
                ])?;
                if inserted > 0 {
                    self.next_fts_seq += 1;
                    inserted_total += 1;
                    let row_id = tx.last_insert_rowid();
                    let spaced = space_cjk_for_fts(&text);
                    let kind_tok = format!("k_{}", kind.as_str());
                    insert_fts.execute(params![
                        -fts_seq, row_id, kind_tok, spaced, app_name, py_full, py_init
                    ])?;
                }
            }
        }
        tx.commit()?;
        self.cached_total_clips += inserted_total;
        Ok(started.elapsed().as_secs_f64() * 1000.0)
    }

    pub fn ingest_text_simple(&mut self, text: &str, app: ActiveAppInfo) -> Result<ClipItem> {
        let payload = RawClipboardPayload {
            text: Some(text.to_string()),
            html: None,
            rtf: None,
            image_png: None,
            image_dimensions: None,
            files: vec![],
            source_app: app,
            is_concealed: false,
            is_transient: false,
            is_auto_generated: false,
            captured_at_ms: now_millis(),
        };
        self.ingest(&payload)
    }
}

fn row_to_clip_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<ClipItem> {
    let kind_str: String = r.get(2)?;
    let meta_json: String = r.get(13)?;
    let meta: ClipMeta = serde_json::from_str(&meta_json).unwrap_or_default();
    Ok(ClipItem {
        id: r.get(0)?,
        content_hash: r.get(1)?,
        kind: ClipKind::from_db_str(&kind_str),
        preview_text: r.get(3)?,
        title_alias: r.get(4)?,
        source_app_id: r.get(5)?,
        source_app_name: r.get(6)?,
        accent_color: r.get::<_, i64>(7)? as u32,
        thumb_path: r.get(8)?,
        byte_size: r.get(9)?,
        use_count: r.get(10)?,
        created_at_ms: r.get(11)?,
        updated_at_ms: r.get(12)?,
        meta,
        pinboard_ids: Vec::new(),
    })
}

fn migrate_schema(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(clips)")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !cols.iter().any(|c| c == "rtf_blob_hash") {
        conn.execute("ALTER TABLE clips ADD COLUMN rtf_blob_hash TEXT", [])
            .context("add rtf_blob_hash column to clips")?;
    }
    Ok(())
}

fn floor_char_boundary_slice(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_store(name: &str) -> ClipStore {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("maccy-neo-test-{name}-{ts}"));
        ClipStore::open_in(&dir).unwrap()
    }

    #[test]
    fn dedup_and_pinyin_and_filters() {
        let mut store = temp_store("basic");
        let app = ActiveAppInfo {
            app_id: "com.microsoft.VSCode".into(),
            app_name: "VS Code".into(),
            pid: Some(100),
            accent_color: 0x007ACC,
        };
        let first = store
            .ingest_text_simple("剪贴板管理工具 Maccy-Neo 极速检索", app.clone())
            .unwrap();
        let second = store
            .ingest_text_simple("剪贴板管理工具 Maccy-Neo 极速检索", app.clone())
            .unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(second.use_count, 2);

        store.ingest_text_simple("#3B82F6", app.clone()).unwrap();
        store
            .ingest_text_simple("https://github.com/dtcjf/maccy-neo", app.clone())
            .unwrap();

        // Pinyin initials search
        let res = store
            .query_clips(&SearchQuery {
                query: "jtb".into(),
                limit: 20,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.items.len(), 1);
        assert!(res.items[0].preview_text.contains("剪贴板"));

        // Pinyin full search
        let res_full = store
            .query_clips(&SearchQuery {
                query: "jiantieban".into(),
                limit: 20,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_full.items.len(), 1);

        // CJK substring search
        let res_cjk = store
            .query_clips(&SearchQuery {
                query: "工具".into(),
                limit: 20,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_cjk.items.len(), 1);

        // Type filter search
        let res_color = store
            .query_clips(&SearchQuery {
                query: "type:color".into(),
                limit: 20,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res_color.items.len(), 1);
        assert_eq!(res_color.items[0].kind, ClipKind::Color);

        // Pinboard toggle
        let pinned = store.toggle_pinboard(first.id, 1).unwrap();
        assert!(pinned);
        let pinned_list = store
            .query_clips(&SearchQuery {
                pinboard_id: Some(1),
                limit: 20,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(pinned_list.items.len(), 1);
    }

    #[test]
    fn rtf_roundtrip_and_full_text_search_beyond_preview() {
        let mut store = temp_store("rtf_fulltext");
        let app = ActiveAppInfo::default();

        // 1. RTF persistence & roundtrip
        let rtf_raw = br"{\rtf1\ansi {\b Hello} Rich World}".to_vec();
        let rtf_item = store
            .ingest(&RawClipboardPayload {
                text: Some("Hello Rich World".into()),
                html: None,
                rtf: Some(rtf_raw.clone()),
                image_png: None,
                image_dimensions: None,
                files: vec![],
                source_app: app.clone(),
                is_concealed: false,
                is_transient: false,
                is_auto_generated: false,
                captured_at_ms: now_millis(),
            })
            .unwrap();
        assert_eq!(rtf_item.kind, ClipKind::Rtf);
        let loaded = store.get_clip_content(rtf_item.id).unwrap().unwrap();
        assert_eq!(loaded.rtf.as_deref(), Some(rtf_raw.as_slice()));
        assert_eq!(loaded.text.as_deref(), Some("Hello Rich World"));

        // 2. Full-text search beyond the 360-char preview window (including Chinese + English + large >64 KiB CAS doc)
        let padding = "Lorem ipsum dolor sit amet. ".repeat(40); // > 1000 chars
        let long_doc = format!("{padding}\n深层正文唯一暗号_NEEDLE_7788_跨平台剪贴板");
        let long_item = store.ingest_text_simple(&long_doc, app.clone()).unwrap();
        assert!(long_item.preview_text.chars().count() <= PREVIEW_CHAR_LIMIT + 1);
        assert!(!long_item.preview_text.contains("NEEDLE_7788"));

        let hit_en = store
            .query_clips(&SearchQuery {
                query: "NEEDLE_7788".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(hit_en.items.len(), 1);
        assert_eq!(hit_en.items[0].id, long_item.id);

        let hit_zh = store
            .query_clips(&SearchQuery {
                query: "深层正文唯一暗号".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(hit_zh.items.len(), 1);
        assert_eq!(hit_zh.items[0].id, long_item.id);

        // 3. Pagination (offset + limit) works for both timeline and search results
        for i in 0..25 {
            store
                .ingest_text_simple(&format!("paginate_token item #{i}"), app.clone())
                .unwrap();
        }
        let page1 = store
            .query_clips(&SearchQuery {
                query: "paginate_token".into(),
                limit: 10,
                offset: 0,
                ..Default::default()
            })
            .unwrap();
        let page2 = store
            .query_clips(&SearchQuery {
                query: "paginate_token".into(),
                limit: 10,
                offset: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page1.items.len(), 10);
        assert_eq!(page2.items.len(), 10);
        assert_ne!(page1.items[0].id, page2.items[0].id);
        assert!(!page1.items.iter().any(|a| page2.items.iter().any(|b| a.id == b.id)));

        // 4. >64 KiB CAS-compressed document still found via FTS5 even though inline text_content is NULL
        let cas_doc = format!(
            "{} CAS_NEEDLE_9944 {}",
            "alpha beta ".repeat(1500),
            "omega ".repeat(12000)
        );
        assert!(cas_doc.len() > INLINE_TEXT_LIMIT);
        let cas_item = store.ingest_text_simple(&cas_doc, app.clone()).unwrap();
        let cas_hit = store
            .query_clips(&SearchQuery {
                query: "CAS_NEEDLE_9944".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(cas_hit.items.len(), 1);
        assert_eq!(cas_hit.items[0].id, cas_item.id);
        let cas_loaded = store.get_clip_content(cas_item.id).unwrap().unwrap();
        assert_eq!(cas_loaded.text.as_deref(), Some(cas_doc.as_str()));
    }

    #[test]
    fn migrates_legacy_db_missing_rtf_column() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("maccy-neo-legacy-{ts}"));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("maccy-neo.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE clips (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    content_hash TEXT NOT NULL UNIQUE,
                    kind TEXT NOT NULL,
                    preview_text TEXT NOT NULL,
                    text_content TEXT,
                    html_content TEXT,
                    blob_hash TEXT,
                    thumb_path TEXT,
                    files_json TEXT,
                    ocr_text TEXT,
                    title_alias TEXT,
                    source_app_id TEXT NOT NULL,
                    source_app_name TEXT NOT NULL,
                    accent_color INTEGER NOT NULL,
                    byte_size INTEGER NOT NULL,
                    use_count INTEGER NOT NULL DEFAULT 1,
                    created_at_ms INTEGER NOT NULL,
                    updated_at_ms INTEGER NOT NULL,
                    fts_seq INTEGER NOT NULL DEFAULT 0,
                    meta_json TEXT NOT NULL,
                    pinyin_full TEXT NOT NULL DEFAULT '',
                    pinyin_initials TEXT NOT NULL DEFAULT ''
                );",
            )
            .unwrap();
        }
        let mut store = ClipStore::open_in(&dir).unwrap();
        let item = store
            .ingest(&RawClipboardPayload {
                text: Some("migrated rtf".into()),
                html: None,
                rtf: Some(br"{\rtf1 migrated}".to_vec()),
                image_png: None,
                image_dimensions: None,
                files: vec![],
                source_app: ActiveAppInfo::default(),
                is_concealed: false,
                is_transient: false,
                is_auto_generated: false,
                captured_at_ms: now_millis(),
            })
            .unwrap();
        let content = store.get_clip_content(item.id).unwrap().unwrap();
        assert_eq!(content.rtf.as_deref(), Some(&br"{\rtf1 migrated}"[..]));
    }

    #[test]
    #[ignore = "100k benchmark: run with `cargo test -p clip-store --release -- --ignored bench_100k_search --nocapture`"]
    fn bench_100k_search() {
        let mut store = temp_store("bench100k");
        let seed_ms = store.seed_mock_items(100_000).unwrap();
        let total = store.total_clips().unwrap();
        println!("Seeded {total} items in {seed_ms:.1} ms");
        assert!(total >= 99_000);

        let queries = [
            "",
            "jtb",
            "jiantieban",
            "剪贴板",
            "工具",
            "type:code Rust",
            "type:link github",
            "app:chrome github",
            "SELECT",
            "99988",
            "周报",
            "maccy-neo",
        ];

        let mut latencies = Vec::new();
        for q in queries {
            for _ in 0..5 {
                let res = store
                    .query_clips(&SearchQuery {
                        query: q.into(),
                        limit: 50,
                        ..Default::default()
                    })
                    .unwrap();
                latencies.push(res.query_ms);
                if !q.is_empty() {
                    assert!(
                        !res.items.is_empty(),
                        "expected hits for query `{q}`, got 0"
                    );
                }
            }
        }
        latencies.sort_by(|a, b| a.total_cmp(b));
        let p50 = latencies[latencies.len() / 2];
        let p95 = latencies[(latencies.len() as f64 * 0.95) as usize];
        let max = *latencies.last().unwrap();
        println!(
            "100k search benchmark ({} runs): P50={p50:.2} ms, P95={p95:.2} ms, Max={max:.2} ms",
            latencies.len()
        );
        assert!(
            p95 < 15.0,
            "P95 search latency {p95:.2} ms exceeded 15 ms SLA!"
        );
    }
}
