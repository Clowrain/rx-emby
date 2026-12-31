CREATE TABLE vault_tasks (
    id INTEGER PRIMARY KEY,
    input_hash TEXT NOT NULL UNIQUE,
    mode TEXT NOT NULL CHECK (mode IN ('direct_share', 'permanent_share_purge')),
    input_kind TEXT NOT NULL CHECK (input_kind IN ('share', 'magnet', 'ed2k')),
    input_raw TEXT NOT NULL,
    stage TEXT NOT NULL DEFAULT 'queued' CHECK (stage IN (
        'queued', 'receiving', 'offline_downloading', 'sharing', 'observing',
        'ingested', 'purged', 'manual_review', 'failed', 'uncertain'
    )),
    remote_cid TEXT,
    remote_info_hash TEXT,
    share_code TEXT,
    receive_code TEXT,
    observe_until INTEGER,
    last_error TEXT,
    attempt_count INTEGER NOT NULL DEFAULT 0,
    claimed INTEGER NOT NULL DEFAULT 0 CHECK (claimed IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    CHECK (mode <> 'direct_share' OR input_kind = 'share'),
    CHECK (stage <> 'observing' OR observe_until IS NOT NULL)
);

CREATE INDEX idx_vault_tasks_stage_id ON vault_tasks (stage, id);
CREATE INDEX idx_vault_tasks_ready ON vault_tasks (updated_at, id, observe_until)
    WHERE claimed = 0 AND stage IN ('queued', 'offline_downloading', 'sharing', 'observing');

CREATE TABLE vault_task_events (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES vault_tasks(id),
    from_stage TEXT,
    to_stage TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_vault_task_events_task ON vault_task_events (task_id, id);

CREATE TRIGGER vault_task_events_no_update
BEFORE UPDATE ON vault_task_events
BEGIN
    SELECT RAISE(ABORT, 'vault task events are immutable');
END;

CREATE TRIGGER vault_task_events_no_delete
BEFORE DELETE ON vault_task_events
BEGIN
    SELECT RAISE(ABORT, 'vault task events are immutable');
END;

CREATE TRIGGER vault_task_events_no_replace
BEFORE INSERT ON vault_task_events
WHEN EXISTS (SELECT 1 FROM vault_task_events WHERE id = NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'vault task events are immutable');
END;

CREATE TABLE p115_temp_files (
    file_id TEXT NOT NULL PRIMARY KEY,
    source_path_hash INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    deleted_at INTEGER,
    claim_until INTEGER
);

CREATE INDEX idx_p115_temp_files_pending ON p115_temp_files (expires_at, file_id)
    WHERE deleted_at IS NULL;
