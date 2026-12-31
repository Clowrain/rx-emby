CREATE TABLE catalog_titles (
    id INTEGER PRIMARY KEY,
    source TEXT NOT NULL,
    tmdb_id INTEGER,
    imdb_id TEXT,
    media_type TEXT NOT NULL,
    title TEXT NOT NULL,
    norm_title TEXT NOT NULL,
    char_len INTEGER GENERATED ALWAYS AS (length(norm_title)) STORED,
    year INTEGER,
    popularity REAL NOT NULL DEFAULT 0
);

-- Include nullness in the key so NULL and an explicit zero or empty string remain distinct.
CREATE UNIQUE INDEX idx_catalog_titles_identity
    ON catalog_titles(source, media_type, norm_title,
        year IS NULL, coalesce(year, 0), tmdb_id IS NULL, coalesce(tmdb_id, 0),
        imdb_id IS NULL, coalesce(imdb_id, ''));
CREATE INDEX idx_catalog_titles_exact ON catalog_titles(media_type, norm_title, year);
CREATE INDEX idx_catalog_titles_len_pop ON catalog_titles(media_type, char_len DESC, popularity DESC);

CREATE VIRTUAL TABLE catalog_titles_fts USING fts5(
    norm_title, content='catalog_titles', content_rowid='id', tokenize='trigram'
);
CREATE TRIGGER catalog_titles_fts_insert AFTER INSERT ON catalog_titles BEGIN
    INSERT INTO catalog_titles_fts(rowid, norm_title) VALUES (new.id, new.norm_title);
END;
CREATE TRIGGER catalog_titles_fts_delete AFTER DELETE ON catalog_titles BEGIN
    INSERT INTO catalog_titles_fts(catalog_titles_fts, rowid, norm_title) VALUES ('delete', old.id, old.norm_title);
END;
CREATE TRIGGER catalog_titles_fts_update AFTER UPDATE OF id, norm_title ON catalog_titles BEGIN
    INSERT INTO catalog_titles_fts(catalog_titles_fts, rowid, norm_title) VALUES ('delete', old.id, old.norm_title);
    INSERT INTO catalog_titles_fts(rowid, norm_title) VALUES (new.id, new.norm_title);
END;
