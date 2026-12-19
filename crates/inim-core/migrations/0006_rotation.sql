-- INIM core schema, migration 6 (Phase 4 WP4 patch C1): credential
-- rotation (ADR-005 step 10 as amended by ADR-025 "Capacity of a lane"),
-- one row per contact and direction.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- `out`: I replace my credential for the peer's lane by a key I made (the
-- enrollment's bootstrap credential, whose private half crossed the
-- network): `key` holds the new private half until the peer confirms, then
-- the credential in `peer_lane` takes it and `key` becomes NULL.
-- `in`: the peer replaces its client key on my lane: `key` is the new
-- public half, already the `client_key` of `peer_lane` and on my lane's
-- client list from `wait_version` on; the confirmation goes out after E3
-- for that version. `seq` 0 with `expired`: the peer's bootstrap key left
-- my lane's list unrotated at its expiry; a later rotation (seq >= 1)
-- puts its new key on the list.
CREATE TABLE rotation (
    npub          BLOB    NOT NULL REFERENCES peer_lane (npub) ON DELETE CASCADE,
    dir           TEXT    NOT NULL CHECK (dir IN ('out', 'in')),
    seq           INTEGER NOT NULL CHECK (seq >= 0),
    key           BLOB    CHECK (key IS NULL OR length(key) = 32),
    -- The 1:1 group the rotation travels in.
    group_id      BLOB,
    -- in: the client-list version of my lane that holds the new key.
    wait_version  INTEGER,
    -- out: when the new key was sent (the created_at of its app event,
    -- which is sent again after a restart if it was never stored).
    sent_at       INTEGER,
    -- out: sent -> done; in: waiting (for E3) -> confirmed, or expired.
    state         TEXT    NOT NULL
                  CHECK (state IN ('sent', 'done', 'waiting', 'confirmed', 'expired')),
    -- out: the holder was told that the bootstrap window ended unrotated.
    overdue       INTEGER NOT NULL DEFAULT 0 CHECK (overdue IN (0, 1)),
    started_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    PRIMARY KEY (npub, dir),
    CHECK ((dir = 'out') = (state IN ('sent', 'done')))
) STRICT;

-- INIM app payloads received inside MLS that change transport state
-- (`inim.transport.rotate.v1`; later `inim.card.update.v1`,
-- `inim.transport.offer.v1`): stored when the engine's event is projected,
-- handled afterwards and deleted once handled, so that a crash in between
-- loses none (handling is idempotent).
CREATE TABLE app_inbox (
    group_id      BLOB    NOT NULL,
    app_event_id  TEXT    NOT NULL CHECK (length(app_event_id) = 64),
    author        BLOB    NOT NULL CHECK (length(author) = 32),
    d_tag         TEXT    NOT NULL,
    content       TEXT    NOT NULL,
    received_at   INTEGER NOT NULL,
    PRIMARY KEY (group_id, app_event_id)
) STRICT;
