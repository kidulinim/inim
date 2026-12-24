-- INIM core schema, migration 11 (Phase 5 patch 1): what became of every
-- message of mine at each of its recipients, and what still has to go to
-- the engine.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- An own row is written before the engine gets the message. 1: the engine
-- does not have it (it is new, or it has to be encrypted again), so the
-- node still has to hand it over, in the order of `seq`.
ALTER TABLE messages ADD COLUMN pending INTEGER NOT NULL DEFAULT 0
    CHECK (pending IN (0, 1));

CREATE INDEX messages_pending ON messages (group_id, seq) WHERE pending = 1;

-- Those the engine keeps queued are looked at after everything it does.
CREATE INDEX messages_queued ON messages (group_id) WHERE queued_intent IS NOT NULL;

-- Every message, commit and proposal this device made for a group, in the
-- order they were made. A message encrypted again has one row each time.
CREATE TABLE own_events (
    -- The id it goes out under.
    wire_id      BLOB    PRIMARY KEY CHECK (length(wire_id) = 32),
    group_id     BLOB    NOT NULL,
    -- 1, 2, 3 … in its group.
    no           INTEGER NOT NULL,
    -- The epoch it was made in.
    epoch        INTEGER NOT NULL,
    -- NULL for a commit or a proposal.
    app_event_id TEXT    CHECK (app_event_id IS NULL OR length(app_event_id) = 64),
    made_at      INTEGER NOT NULL,
    UNIQUE (group_id, no)
) STRICT, WITHOUT ROWID;

CREATE INDEX own_events_app ON own_events (group_id, app_event_id, no)
    WHERE app_event_id IS NOT NULL;

-- One row per own message and recipient. `waiting`: on its way, or to be
-- sent; `received`: the recipient holds it and has not read it yet;
-- `again`: the recipient could not read it, it is to be encrypted anew;
-- `delivered`: the recipient stored it; `failed`: it will not get it, for
-- `reason`.
CREATE TABLE delivery (
    group_id     BLOB    NOT NULL,
    app_event_id TEXT    NOT NULL,
    npub         BLOB    NOT NULL CHECK (length(npub) = 32),
    state        TEXT    NOT NULL CHECK (state IN
                     ('waiting', 'received', 'again', 'delivered', 'failed')),
    reason       TEXT    CHECK ((state = 'failed') = (reason IS NOT NULL)),
    -- How often it was encrypted because this recipient could not read it.
    again        INTEGER NOT NULL DEFAULT 0,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (group_id, app_event_id, npub)
) STRICT, WITHOUT ROWID;
