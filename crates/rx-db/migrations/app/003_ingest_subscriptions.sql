CREATE TABLE ingest_subscriptions (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('tmdb_work', 'keyword', 'chart')),
    title TEXT NOT NULL,
    tmdb_id INTEGER,
    media_type TEXT,
    query TEXT,
    vault_mode TEXT NOT NULL CHECK (vault_mode IN ('direct_share', 'permanent_share_purge')),
    quality_keywords TEXT NOT NULL DEFAULT '[]',
    exclude_keywords TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_checked_at INTEGER,
    last_matched_at INTEGER,
    matched_count INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX idx_ingest_subscriptions_due ON ingest_subscriptions (last_checked_at, id)
    WHERE enabled = 1;

CREATE TABLE ingest_channel_rules (
    id INTEGER PRIMARY KEY,
    chat_id TEXT NOT NULL,
    name TEXT NOT NULL,
    include_keywords TEXT NOT NULL DEFAULT '[]',
    exclude_keywords TEXT NOT NULL DEFAULT '[]',
    vault_mode TEXT NOT NULL CHECK (vault_mode IN ('direct_share', 'permanent_share_purge')),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    matched_count INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX idx_ingest_channel_rules_chat ON ingest_channel_rules (chat_id, id)
    WHERE enabled = 1;

CREATE TABLE ingest_kv (
    key TEXT NOT NULL PRIMARY KEY,
    value INTEGER NOT NULL
);
