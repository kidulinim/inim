-- INIM core schema, migration 10 (Phase 4 WP4 patch D10): the request box
-- (ADR-024): the people I look for by npub, where my requests lie in their
-- boxes, the requests found in mine, and when I read it; contacts that ask
-- to be added again.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- A person I look for. The invitation in the request is an ordinary row of
-- `invite_out` (migration 4, policy `auto_accept`) that only `npub` may use.
-- `open`: looked for; `found`: the person answered (or became a contact
-- another way); `expired`: the term is over; `withdrawn`: by me, or replaced
-- by a newer request to the same person.
CREATE TABLE box_search (
    id           BLOB    PRIMARY KEY REFERENCES invite_out (id) ON DELETE CASCADE,
    npub         BLOB    NOT NULL CHECK (length(npub) = 32),
    -- The signed request (secret: it holds the invitation's `ik`), sealed
    -- anew for every cell; NULL once the search is over.
    request      BLOB    CHECK ((state = 'open') = (request IS NOT NULL)),
    created_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    state        TEXT    NOT NULL CHECK (state IN ('open', 'found', 'expired', 'withdrawn')),
    -- What the floodfills made of it.
    health       TEXT    NOT NULL CHECK (health IN ('placing', 'kept', 'today_only', 'blocked')),
    -- The UTC day its places were last looked after.
    checked_day  INTEGER,
    -- Until when the short record is kept up (ms).
    live_until   INTEGER NOT NULL,
    -- Its cells are still to be taken out of the boxes.
    to_wipe      INTEGER NOT NULL CHECK (to_wipe IN (0, 1)),
    updated_at   INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX box_search_open ON box_search (npub) WHERE state = 'open';

-- Where a cell of a request lies: written before the record leaves, so that
-- it is found again and taken out after a crash.
CREATE TABLE box_cell (
    id    BLOB    NOT NULL REFERENCES box_search (id) ON DELETE CASCADE,
    day   INTEGER NOT NULL,
    copy  INTEGER NOT NULL CHECK (copy BETWEEN 0 AND 3),
    slot  INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 255),
    cell  BLOB    NOT NULL CHECK (length(cell) = 1283),
    PRIMARY KEY (id, day, copy)
) STRICT;

-- Requests found in my box, one per seeker and id, kept until their term so
-- that one I rejected or used does not come up again: `pending` (waits for
-- my decision), `rejected`, `used` (its invitation is in `invite_in`). The
-- request itself (keys, name, note) only while it is pending.
CREATE TABLE box_request (
    npub         BLOB    NOT NULL CHECK (length(npub) = 32),
    id           BLOB    NOT NULL CHECK (length(id) = 16),
    request      BLOB    CHECK ((state = 'pending') = (request IS NOT NULL)),
    created_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    state        TEXT    NOT NULL CHECK (state IN ('pending', 'rejected', 'used')),
    received_at  INTEGER NOT NULL,
    PRIMARY KEY (npub, id)
) STRICT;

-- When requests entered the queue in the last hour (the limit of 20 per
-- hour, as for a link).
CREATE TABLE box_arrival (
    at  INTEGER NOT NULL
) STRICT;

-- Whether I read my box, and when I last did (one row). No row: `off`.
CREATE TABLE box_reading (
    one       INTEGER PRIMARY KEY CHECK (one = 1),
    mode      TEXT    NOT NULL CHECK (mode IN ('off', 'daily', 'hourly')),
    -- The time of the last reading a floodfill answered (ms).
    read_at   INTEGER
) STRICT;

-- A contact of mine that lost me and asks again, through a link or a
-- one-time invitation (one that lies in my box is in `box_request`): the
-- newest such request, one per person. Kept apart from `invite_claim` and
-- `link_request`: the row of the enrollment that made the contact stays
-- until I agree. `request` NULL: decided, or over; none written at or before
-- `created_at` asks again.
CREATE TABLE asked_again (
    npub         BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    created_at   INTEGER NOT NULL,
    link         INTEGER CHECK (link IN (0, 1)),
    id           BLOB    CHECK (length(id) = 16),
    request      BLOB,
    received_at  INTEGER NOT NULL,
    CHECK ((request IS NULL) = (id IS NULL) AND (id IS NULL) = (link IS NULL))
) STRICT;

-- The groups I already shared with a person when the enrollment with it
-- under way began: none of them is that enrollment's group after a crash.
CREATE TABLE group_before (
    npub      BLOB NOT NULL CHECK (length(npub) = 32),
    group_id  BLOB NOT NULL,
    PRIMARY KEY (npub, group_id)
) STRICT;
