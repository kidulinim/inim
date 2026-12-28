-- INIM core schema, migration 20 (Phase 5 patch P5.5): what the user has read
-- and whom that is told; a contact that is to be added again when it says yes.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- When the recipient said that the message was read (seconds). Its `state`
-- stays `delivered`.
ALTER TABLE delivery ADD COLUMN read_at INTEGER;

-- How far the user has read a group: everything that came up to this place of
-- `messages`. What there was before this migration counts as read.
CREATE TABLE read_to (
    group_id     BLOB    PRIMARY KEY,
    seq          INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

INSERT INTO read_to (group_id, seq)
    SELECT group_id, max(seq) FROM messages GROUP BY group_id;

-- Messages of an author that were read and that the author is to be told of:
-- those after `after`, up to `upto`. No row: nothing is to be told.
CREATE TABLE read_untold (
    author       BLOB    NOT NULL CHECK (length(author) = 32),
    group_id     BLOB    NOT NULL,
    after        INTEGER NOT NULL,
    upto         INTEGER NOT NULL,
    PRIMARY KEY (author, group_id)
) STRICT, WITHOUT ROWID;

-- The receipt on its way to a contact, a message of our conversation. There
-- is one at a time.
CREATE TABLE read_receipt (
    npub         BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    group_id     BLOB    NOT NULL,
    app_event_id TEXT    NOT NULL CHECK (length(app_event_id) = 64)
) STRICT, WITHOUT ROWID;

-- Contacts for whom it is otherwise than for all (`settings`,
-- `read_receipts`).
CREATE TABLE read_policy (
    npub         BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    told         INTEGER NOT NULL CHECK (told IN (0, 1))
) STRICT, WITHOUT ROWID;

-- INIM's own payloads, for the receipts among them that are old.
CREATE INDEX messages_service ON messages (stored_at) WHERE kind = 30078;

-- Messages of mine that are being taken back: whatever stops the node in the
-- middle of it, the next start finishes it. `gone`: when it was begun nobody
-- had the message, and none of it had left.
CREATE TABLE withdrawing (
    group_id     BLOB    NOT NULL,
    app_event_id TEXT    NOT NULL CHECK (length(app_event_id) = 64),
    gone         INTEGER NOT NULL CHECK (gone IN (0, 1)),
    PRIMARY KEY (group_id, app_event_id)
) STRICT, WITHOUT ROWID;

-- 1: the user agreed that whom the request goes to may take the place of the
-- contact it is already. It is used up by the next contact made of it.
ALTER TABLE invite_in ADD COLUMN again INTEGER NOT NULL DEFAULT 0 CHECK (again IN (0, 1));
ALTER TABLE box_search ADD COLUMN again INTEGER NOT NULL DEFAULT 0 CHECK (again IN (0, 1));
