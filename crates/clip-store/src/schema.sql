PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA temp_store = MEMORY;
PRAGMA mmap_size = 67108864;

CREATE TABLE IF NOT EXISTS clips (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    content_hash TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    preview_text TEXT NOT NULL,
    text_content TEXT,
    html_content TEXT,
    rtf_blob_hash TEXT,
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
);

CREATE INDEX IF NOT EXISTS idx_clips_updated_at ON clips(updated_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_clips_kind_updated ON clips(kind, updated_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_clips_app_updated ON clips(source_app_name, updated_at_ms DESC);

CREATE TABLE IF NOT EXISTS pinboards (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    icon TEXT NOT NULL DEFAULT '★',
    color INTEGER NOT NULL DEFAULT 6514417,
    sort_order INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS pinboard_items (
    pinboard_id INTEGER NOT NULL,
    clip_id INTEGER NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    pinned_at_ms INTEGER NOT NULL,
    PRIMARY KEY (pinboard_id, clip_id),
    FOREIGN KEY (pinboard_id) REFERENCES pinboards(id) ON DELETE CASCADE,
    FOREIGN KEY (clip_id) REFERENCES clips(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_pinboard_items_board ON pinboard_items(pinboard_id, pinned_at_ms DESC);

-- rowid is stored as `-fts_seq` so FTS5's native ascending rowid posting-list order
-- yields the NEWEST matching clips first with O(limit) early termination and zero sorting.
CREATE VIRTUAL TABLE IF NOT EXISTS clips_fts USING fts5(
    clip_id UNINDEXED,
    kind_token,
    spaced_text,
    title_alias,
    ocr_text,
    source_app_name,
    pinyin_full,
    pinyin_initials,
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '2 3'
);
