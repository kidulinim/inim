-- INIM core schema, migration 12 (Phase 5 patch 2): own changes of groups
-- wait their turn among the messages, over restarts; members that hold no
-- copy of a group; what the node looks for without reading everything.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- One row per change this device was asked for, or needs itself.
--
-- `gathering`: KeyPackages are fetched (`change_members`); `queued`: it waits
-- for its turn; `engine`: the engine keeps it (`intent`) until the group has
-- settled; `sent`: made, on its way as `wire_id`, applied when the first
-- member has it; `applied`; `failed`, for `reason`.
CREATE TABLE changes (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- NULL: a group to be founded.
    group_id     BLOB,
    -- `refresh`: new keys for this device's leaf, made by the node itself.
    kind         TEXT    NOT NULL CHECK (kind IN
                     ('found', 'invite', 'remove', 'rename', 'refresh')),
    name         TEXT,
    -- 1: the node made it by itself (a refresh, a second invitation).
    auto         INTEGER NOT NULL DEFAULT 0 CHECK (auto IN (0, 1)),
    -- Its turn: after the own messages up to this row of `messages`, before
    -- the later ones; among the changes by `place`.
    after_seq    INTEGER,
    place        INTEGER UNIQUE,
    state        TEXT    NOT NULL CHECK (state IN
                     ('gathering', 'queued', 'engine', 'sent', 'applied', 'failed')),
    reason       TEXT    CHECK ((state = 'failed') = (reason IS NOT NULL)),
    intent       BLOB,
    wire_id      BLOB    CHECK (wire_id IS NULL OR length(wire_id) = 32),
    -- The groups there were before a founding: whichever is new after a
    -- crash is the one.
    known        BLOB,
    made_at      INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
) STRICT;

CREATE INDEX changes_open ON changes (group_id, place)
    WHERE state IN ('gathering', 'queued', 'engine', 'sent');
CREATE INDEX changes_wire ON changes (wire_id) WHERE wire_id IS NOT NULL;

-- Whom a change is about.
CREATE TABLE change_members (
    change_id    INTEGER NOT NULL REFERENCES changes (id) ON DELETE CASCADE,
    npub         BLOB    NOT NULL CHECK (length(npub) = 32),
    -- 1: it becomes an admin of the group.
    admin        INTEGER NOT NULL DEFAULT 0 CHECK (admin IN (0, 1)),
    -- Its KeyPackage, once it is here.
    kp           BLOB,
    PRIMARY KEY (change_id, npub)
) STRICT, WITHOUT ROWID;

-- Members that could not join from the invitation they got: nothing of the
-- group is sent to them before they have a new one.
CREATE TABLE without_copy (
    group_id     BLOB    NOT NULL,
    npub         BLOB    NOT NULL CHECK (length(npub) = 32),
    since        INTEGER NOT NULL,
    PRIMARY KEY (group_id, npub)
) STRICT, WITHOUT ROWID;

-- When an invitation made with this KeyPackage came that was not taken at
-- once (an offer to join anew, or one of no use): it is given out no more,
-- and kept until the offer is answered or it runs out.
ALTER TABLE kp_issued ADD COLUMN offered_at INTEGER;

-- What is still owed, by recipient.
CREATE INDEX delivery_open ON delivery (group_id, npub)
    WHERE state IN ('waiting', 'received', 'again');

-- How many messages this device made in an epoch.
CREATE INDEX own_events_epoch ON own_events (group_id, epoch, made_at)
    WHERE app_event_id IS NOT NULL;

-- Rows a change of branch may concern.
CREATE INDEX messages_epoch ON messages (group_id, epoch);
