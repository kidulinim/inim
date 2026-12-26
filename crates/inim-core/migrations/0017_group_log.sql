-- INIM core schema, migration 17 (Phase 5 patch P5.4): what went through a
-- group, as it came, so that any member can give it to one that lacks it
-- (spec §6.8, ADR-021 item 14).
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

CREATE TABLE group_log (
    no       INTEGER PRIMARY KEY,
    group_id BLOB    NOT NULL,
    -- The frame id, the first 16 bytes of `wire_id`.
    id       BLOB    NOT NULL CHECK (length(id) = 16),
    wire_id  BLOB    NOT NULL CHECK (length(wire_id) = 32),
    -- 0: it was not opened (yet). 1: a message. 2: a change of the group, or
    -- the proposal of one.
    what     INTEGER NOT NULL CHECK (what IN (0, 1, 2)),
    -- The epoch it was made in, and 8 bytes that name the state the group
    -- was in there: two branches have the same epochs, not the same states.
    epoch    INTEGER,
    state    BLOB    CHECK (state IS NULL OR length(state) = 8),
    -- The engine's name for what somebody else sent; mine go by `wire_id`.
    content  BLOB    CHECK (content IS NULL OR length(content) = 32),
    -- As it came. NULL: it is known, and nobody gets it from here.
    body     BLOB,
    -- 0: it is mine and has not left for anybody.
    out      INTEGER NOT NULL DEFAULT 1 CHECK (out IN (0, 1)),
    at       INTEGER NOT NULL,
    CHECK ((what = 0) = (epoch IS NULL)),
    CHECK ((what = 0) = (state IS NULL)),
    UNIQUE (group_id, id)
) STRICT;

CREATE INDEX group_log_epoch ON group_log (group_id, epoch);
CREATE INDEX group_log_unopened ON group_log (group_id) WHERE what = 0;
CREATE INDEX group_log_inside ON group_log (group_id) WHERE out = 0;

-- Who was removed from a group or left it, and the first epoch without him.
CREATE TABLE group_left (
    group_id BLOB    NOT NULL,
    npub     BLOB    NOT NULL CHECK (length(npub) = 32),
    epoch    INTEGER NOT NULL,
    PRIMARY KEY (group_id, npub)
) STRICT, WITHOUT ROWID;

-- Members of a group whose copy of it and mine will not come together by
-- themselves. `split`: both went too far on branches of their own since
-- `common`; `behind`: I lack changes that nobody I reach has any more;
-- `removed`: they say I am not in the group.
CREATE TABLE group_rift (
    group_id BLOB    NOT NULL,
    npub     BLOB    NOT NULL CHECK (length(npub) = 32),
    kind     TEXT    NOT NULL CHECK (kind IN ('split', 'behind', 'removed')),
    -- The last epoch both were in the same state.
    common   INTEGER,
    -- My branch is the one the others should come to.
    leads    INTEGER NOT NULL CHECK (leads IN (0, 1)),
    at       INTEGER NOT NULL,
    PRIMARY KEY (group_id, npub)
) STRICT, WITHOUT ROWID;
