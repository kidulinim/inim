-- INIM core schema, migration 2 (Phase 3: the I2P binding over the engine).
--
-- Store of record (ADR-007 D, refined in docs/plans/p3-binding.md §7): MLS
-- state, frozen fanouts (the outbox) and inbound transport records live in
-- the engine database. This file keeps what belongs to the application.
-- None of these tables holds MLS state or transport records.

-- Authorized peers (spec §9.1 `peer_auth`, §7.6): the npub (x-only key, 32
-- bytes) and the I2P Destination hash its frames come from. Phase 3 tests
-- insert rows directly; Phase 4 fills it through Enrollment and adds the
-- credential labels. A frame from any other Destination is dropped before
-- parsing.
CREATE TABLE peer_auth (
    npub        BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    dest_hash   BLOB    NOT NULL UNIQUE CHECK (length(dest_hash) = 32),
    state       TEXT    NOT NULL CHECK (state IN ('active', 'blocked')),
    added_at    INTEGER NOT NULL
) STRICT;

-- KeyPackages issued to a peer over KP_FETCH (spec §6.4, p3-binding §5).
-- One row per request id; a repeated request id gets the same KeyPackage,
-- and a peer holds at most two unconsumed ones (several requests can name
-- the same kp_ref). Never published.
CREATE TABLE kp_issued (
    peer         BLOB    NOT NULL REFERENCES peer_auth (npub),
    request_id   BLOB    NOT NULL CHECK (length(request_id) = 16),
    kp_ref       BLOB    NOT NULL CHECK (length(kp_ref) = 32),
    kp           BLOB    NOT NULL,
    not_after    INTEGER NOT NULL,
    issued_at    INTEGER NOT NULL,
    consumed_at  INTEGER,
    PRIMARY KEY (peer, request_id)
) STRICT;

CREATE INDEX kp_issued_ref ON kp_issued (kp_ref);

-- Marmot app payloads of the user's conversations: delivered to this device
-- (direction 'in', projected from the engine's MessageReceived) or sent by it
-- ('out'). The engine keeps transport records only for convergence and
-- releases them; this is the history. message_id is the engine's id of the
-- MLS message (SHA-256 of the MLS bytes, as in its MessageReceived event;
-- NULL for own rows); app_event_id the Marmot app event id, unique per
-- group, so a re-sent logical message is stored once.
CREATE TABLE messages (
    seq           INTEGER PRIMARY KEY AUTOINCREMENT,
    message_id    BLOB    UNIQUE CHECK (message_id IS NULL OR length(message_id) = 32),
    group_id      BLOB    NOT NULL,
    app_event_id  TEXT    NOT NULL CHECK (length(app_event_id) = 64),
    author        BLOB    NOT NULL CHECK (length(author) = 32),
    direction     TEXT    NOT NULL CHECK (direction IN ('in', 'out')),
    kind          INTEGER NOT NULL,
    created_at    INTEGER NOT NULL,
    epoch         INTEGER,
    payload       BLOB    NOT NULL,
    state         TEXT    NOT NULL CHECK (state IN ('delivered', 'sent', 'invalidated')),
    -- Own rows: the transport id the message went out under (the engine
    -- names an own message by it, e.g. in AppMessageInvalidated), or, while
    -- the engine holds the send queued, the queued intent's id.
    wire_id       BLOB    UNIQUE CHECK (wire_id IS NULL OR length(wire_id) = 32),
    queued_intent BLOB,
    stored_at     INTEGER NOT NULL,
    UNIQUE (group_id, app_event_id)
) STRICT;

CREATE INDEX messages_group ON messages (group_id, seq);

-- Newest valid profile (NIP-01 kind 0, spec §5.4) per npub, the signed event
-- JSON as received. Self-declared: shown marked unverified.
CREATE TABLE profiles (
    npub         BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    event_json   TEXT    NOT NULL CHECK (json_valid(event_json)),
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
) STRICT;

-- Local names for contacts, never shared (§5.4).
CREATE TABLE petnames (
    npub         BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    petname      TEXT    NOT NULL CHECK (length(petname) BETWEEN 1 AND 64),
    updated_at   INTEGER NOT NULL
) STRICT;
