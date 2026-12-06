//! Schema migrations, applied in order. `PRAGMA user_version` records how many have run.
//! Never edit a shipped migration; add a new one.

pub const MIGRATIONS: &[&str] = &[
    // 1: the M1 schema.
    r#"
CREATE TABLE accounts (
    id            TEXT PRIMARY KEY,
    provider      TEXT NOT NULL,
    email         TEXT NOT NULL,
    display_name  TEXT,
    color         INTEGER NOT NULL DEFAULT 0,
    -- Server settings as JSON (pm_core::ImapSettings). Never credentials: those are in the Keychain.
    settings      TEXT,
    position      INTEGER NOT NULL DEFAULT 0,
    created_at    INTEGER NOT NULL
);

CREATE TABLE mailboxes (
    id              TEXT PRIMARY KEY,
    account_id      TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    remote_name     TEXT NOT NULL,
    name            TEXT NOT NULL,
    role            TEXT NOT NULL DEFAULT 'other',
    uid_validity    INTEGER,
    uid_next        INTEGER,
    highest_modseq  INTEGER,
    unread          INTEGER NOT NULL DEFAULT 0,
    total           INTEGER NOT NULL DEFAULT 0,
    synced_at       INTEGER,
    UNIQUE (account_id, remote_name)
);

CREATE TABLE messages (
    id               TEXT PRIMARY KEY,
    account_id       TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    mailbox_id       TEXT NOT NULL REFERENCES mailboxes(id) ON DELETE CASCADE,
    uid              INTEGER NOT NULL DEFAULT 0,
    remote_id        TEXT,
    message_id       TEXT,
    in_reply_to      TEXT,
    refs             TEXT NOT NULL DEFAULT '[]',
    thread_id        TEXT NOT NULL,
    from_name        TEXT,
    from_email       TEXT,
    to_json          TEXT NOT NULL DEFAULT '[]',
    cc_json          TEXT NOT NULL DEFAULT '[]',
    subject          TEXT NOT NULL DEFAULT '',
    snippet          TEXT NOT NULL DEFAULT '',
    date             INTEGER NOT NULL,
    flags            INTEGER NOT NULL DEFAULT 0,
    size             INTEGER NOT NULL DEFAULT 0,
    has_attachments  INTEGER NOT NULL DEFAULT 0,
    -- Relative path of the encrypted raw message under the body cache, once fetched.
    body_path        TEXT
);
CREATE INDEX messages_by_date ON messages (date DESC);
CREATE INDEX messages_by_mailbox ON messages (mailbox_id, date DESC);
CREATE INDEX messages_by_thread ON messages (thread_id);
CREATE INDEX messages_by_message_id ON messages (message_id);
CREATE UNIQUE INDEX messages_by_uid ON messages (mailbox_id, uid) WHERE uid > 0;

CREATE TABLE identities (
    id          INTEGER PRIMARY KEY,
    account_id  TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    email       TEXT NOT NULL,
    name        TEXT,
    signature   TEXT,
    is_default  INTEGER NOT NULL DEFAULT 0,
    UNIQUE (account_id, email)
);

-- Header search, kept in step with `messages` by triggers.
CREATE VIRTUAL TABLE messages_fts USING fts5 (
    subject, from_name, from_email, snippet,
    content = 'messages', content_rowid = 'rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts (rowid, subject, from_name, from_email, snippet)
    VALUES (new.rowid, new.subject, new.from_name, new.from_email, new.snippet);
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts (messages_fts, rowid, subject, from_name, from_email, snippet)
    VALUES ('delete', old.rowid, old.subject, old.from_name, old.from_email, old.snippet);
    DELETE FROM bodies_fts WHERE rowid = old.rowid;
END;
CREATE TRIGGER messages_au AFTER UPDATE OF subject, from_name, from_email, snippet ON messages BEGIN
    INSERT INTO messages_fts (messages_fts, rowid, subject, from_name, from_email, snippet)
    VALUES ('delete', old.rowid, old.subject, old.from_name, old.from_email, old.snippet);
    INSERT INTO messages_fts (rowid, subject, from_name, from_email, snippet)
    VALUES (new.rowid, new.subject, new.from_name, new.from_email, new.snippet);
END;

-- Body text search: contentless (the text itself is only in the encrypted body cache).
CREATE VIRTUAL TABLE bodies_fts USING fts5 (
    body, content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);
"#,
    // 2: drafts and the outbox (undo send).
    r#"
CREATE TABLE drafts (
    id           TEXT PRIMARY KEY,
    account_id   TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL DEFAULT 'new',
    from_name    TEXT,
    from_email   TEXT NOT NULL,
    to_list      TEXT NOT NULL DEFAULT '',
    cc_list      TEXT NOT NULL DEFAULT '',
    bcc_list     TEXT NOT NULL DEFAULT '',
    subject      TEXT NOT NULL DEFAULT '',
    body         TEXT NOT NULL DEFAULT '',
    in_reply_to  TEXT,
    refs         TEXT NOT NULL DEFAULT '[]',
    source_id    TEXT,
    -- draft | queued | sending | failed
    state        TEXT NOT NULL DEFAULT 'draft',
    send_at      INTEGER,
    error        TEXT,
    updated_at   INTEGER NOT NULL
);
CREATE INDEX drafts_by_state ON drafts (state, send_at);
"#,
    // 3: the durable op log for mail actions (archive, delete, flags, moves).
    r#"
CREATE TABLE ops (
    id            INTEGER PRIMARY KEY,
    message_id    TEXT NOT NULL,
    account_id    TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    -- seen | flagged | move | expunge | restore (for the flag guard and grouping)
    kind          TEXT NOT NULL,
    action        TEXT NOT NULL,
    -- Where the message was when the action was taken.
    mailbox_id    TEXT NOT NULL,
    remote_name   TEXT NOT NULL,
    uid           INTEGER NOT NULL DEFAULT 0,
    remote_id     TEXT,
    header_id     TEXT,
    flags_before  INTEGER NOT NULL DEFAULT 0,
    -- pending | running | done | failed | cancelled
    state         TEXT NOT NULL DEFAULT 'pending',
    attempts      INTEGER NOT NULL DEFAULT 0,
    not_before    INTEGER NOT NULL DEFAULT 0,
    -- The folder a move landed in, once done (to undo it).
    dest          TEXT,
    error         TEXT,
    created_at    INTEGER NOT NULL
);
CREATE INDEX ops_by_state ON ops (state, not_before);
CREATE INDEX ops_by_message ON ops (message_id, state);
-- A message moved or deleted locally is hidden until the server catches up.
ALTER TABLE messages ADD COLUMN hidden_by INTEGER;
"#,
    // 4: incremental sync and backfill coverage.
    r#"
-- How many messages the server reported (EXISTS), for the coverage indicator.
ALTER TABLE mailboxes ADD COLUMN server_total INTEGER;
-- Set once backfill has reached the oldest message.
ALTER TABLE mailboxes ADD COLUMN backfill_done INTEGER NOT NULL DEFAULT 0;
-- A provider's opaque delta token (Microsoft Graph deltaLink, Resend cursor).
ALTER TABLE mailboxes ADD COLUMN sync_token TEXT;
"#,
    // 5: search over recipients too: the header index gains To/Cc (as "name email" text).
    r#"
DROP TRIGGER messages_ai;
DROP TRIGGER messages_ad;
DROP TRIGGER messages_au;
DROP TABLE messages_fts;
CREATE VIRTUAL TABLE messages_fts USING fts5 (
    subject, from_name, from_email, to_text, snippet,
    content = '',
    contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts (rowid, subject, from_name, from_email, to_text, snippet)
    VALUES (new.rowid, new.subject, new.from_name, new.from_email,
            (SELECT group_concat(coalesce(json_extract(value, '$.name'), '') || ' ' || json_extract(value, '$.email'), ' ')
             FROM (SELECT value FROM json_each(new.to_json) UNION ALL SELECT value FROM json_each(new.cc_json))),
            new.snippet);
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
    DELETE FROM messages_fts WHERE rowid = old.rowid;
    DELETE FROM bodies_fts WHERE rowid = old.rowid;
END;
CREATE TRIGGER messages_au AFTER UPDATE OF subject, from_name, from_email, to_json, cc_json, snippet ON messages BEGIN
    DELETE FROM messages_fts WHERE rowid = old.rowid;
    INSERT INTO messages_fts (rowid, subject, from_name, from_email, to_text, snippet)
    VALUES (new.rowid, new.subject, new.from_name, new.from_email,
            (SELECT group_concat(coalesce(json_extract(value, '$.name'), '') || ' ' || json_extract(value, '$.email'), ' ')
             FROM (SELECT value FROM json_each(new.to_json) UNION ALL SELECT value FROM json_each(new.cc_json))),
            new.snippet);
END;
INSERT INTO messages_fts (rowid, subject, from_name, from_email, to_text, snippet)
    SELECT rowid, subject, from_name, from_email,
           (SELECT group_concat(coalesce(json_extract(value, '$.name'), '') || ' ' || json_extract(value, '$.email'), ' ')
            FROM (SELECT value FROM json_each(to_json) UNION ALL SELECT value FROM json_each(cc_json))),
           snippet
    FROM messages;
"#,
    // 6: snooze. Local only; keyed by RFC 5322 Message-ID (stable across devices and folder moves)
    // so the vault can carry it later, with the local message id as a fallback.
    r#"
CREATE TABLE snoozes (
    key          TEXT PRIMARY KEY,
    account_id   TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id   TEXT,
    until        INTEGER NOT NULL,
    created_at   INTEGER NOT NULL
);
CREATE INDEX snoozes_by_until ON snoozes (until);
"#,
    // 7: account features (M3). A small key/value table for this device's vault state, cached
    // plan limits and preferences; Penmail's rules (the vault carries them between Macs).
    r#"
CREATE TABLE kv (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);
CREATE TABLE rules (
    id          TEXT PRIMARY KEY,
    -- pm_rules::Rule as JSON.
    body        TEXT NOT NULL,
    position    INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL
);
"#,
    // 8: incoming attachment metadata, encrypted attachment cache paths, and authentication results.
    r#"
CREATE TABLE attachments (
    message_id    TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    att_id        TEXT NOT NULL,
    filename      TEXT NOT NULL DEFAULT '',
    content_type  TEXT NOT NULL DEFAULT 'application/octet-stream',
    size          INTEGER NOT NULL DEFAULT 0,
    content_id    TEXT,
    is_inline     INTEGER NOT NULL DEFAULT 0,
    part_id       TEXT,
    cache_path    TEXT,
    position      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (message_id, att_id)
);
CREATE INDEX attachments_by_message ON attachments (message_id, position);
ALTER TABLE messages ADD COLUMN auth_results TEXT;
"#,
    // 9: compose extras (Package C): draft markdown + attachments, local contacts index derived
    // strictly from stored headers (never uploaded), and reusable Plus templates (vault-synced).
    r#"
ALTER TABLE drafts ADD COLUMN markdown INTEGER NOT NULL DEFAULT 0;
ALTER TABLE drafts ADD COLUMN attachments_json TEXT NOT NULL DEFAULT '[]';

CREATE TABLE contacts (
    account_id  TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    email       TEXT NOT NULL,
    name        TEXT,
    last_seen   INTEGER NOT NULL,
    msg_count   INTEGER NOT NULL DEFAULT 1,
    -- 24-element JSON array of UTC send-hour counts for incoming messages from this contact.
    hour_hist   TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (account_id, email)
);
CREATE INDEX contacts_by_last_seen ON contacts (last_seen DESC);
CREATE INDEX contacts_by_email ON contacts (email);

INSERT OR IGNORE INTO contacts (account_id, email, name, last_seen, msg_count)
SELECT account_id, lower(trim(from_email)), max(from_name), max(date), count(*)
FROM messages
WHERE from_email IS NOT NULL AND trim(from_email) <> ''
GROUP BY account_id, lower(trim(from_email));

CREATE TABLE templates (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    shortcut    TEXT NOT NULL,
    body        TEXT NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX templates_by_shortcut ON templates (shortcut);
"#,
];
