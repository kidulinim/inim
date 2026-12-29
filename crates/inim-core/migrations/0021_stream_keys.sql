-- INIM core schema, migration 21 (E-13, the node's part): the keys of the
-- stream plane (spec §7.11 "Keys", ADR-026; docs/plans/e13-node.md).
--
-- One row for each contact, and for each member of a group that said its key
-- to me: mine for it, its for me, and what of mine is still to be said. No
-- reference to the contact: a key may come before its author is one. It goes
-- with the contact's access.
CREATE TABLE stream_key (
    npub          BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    -- my key for it, and its number
    seed          BLOB    CHECK (length(seed) = 32),
    number        INTEGER CHECK (number > 0),
    -- its key for me
    their_key     BLOB    CHECK (length(their_key) = 32),
    their_number  INTEGER CHECK (their_number > 0),
    -- the last message with my key: none (null), on its way (0), arrived (ms)
    told          INTEGER,
    group_id      BLOB,
    app_event_id  TEXT    CHECK (length(app_event_id) = 64),
    -- mine is to be said again; a new one is needed, above this number (0: no)
    again         INTEGER NOT NULL DEFAULT 0 CHECK (again IN (0, 1)),
    above         INTEGER NOT NULL DEFAULT 0,
    -- when that was done last (ms)
    said_again_at INTEGER,
    made_anew_at  INTEGER,
    -- how often mine was said by itself without an answer, and when last (ms)
    sought        INTEGER NOT NULL DEFAULT 0,
    sought_at     INTEGER,
    -- 1: its last HELLO did not name streams
    without       INTEGER NOT NULL DEFAULT 0 CHECK (without IN (0, 1)),
    CHECK ((seed IS NULL) = (number IS NULL)),
    CHECK ((their_key IS NULL) = (their_number IS NULL))
) STRICT, WITHOUT ROWID;
