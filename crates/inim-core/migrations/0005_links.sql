-- INIM core schema, migration 5 (Phase 4 WP4 patch B2): public contact
-- links with their request queue and hourly limit, the blocklist by npub,
-- and revocations of contacts' access (ADR-005 "Protocol — public contact
-- link"; spec §6.5, §7.9 B.5).
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- My public contact links. The Invitation (mode link) carries `lk`, public
-- by design; `lk_pub` is the link Destination's only client key while the
-- link is active (and while a revoked link answers an accepted request).
-- A revoked or expired link keeps its Destination's keys until its last
-- queued request is decided or expires; then the `local_dest` row goes and
-- `local_id` becomes NULL.
CREATE TABLE link_out (
    link_id     BLOB    PRIMARY KEY CHECK (length(link_id) = 16),
    local_id    INTEGER REFERENCES local_dest (id) ON DELETE SET NULL,
    lk_pub      BLOB    NOT NULL UNIQUE CHECK (length(lk_pub) = 32),
    invitation  BLOB    NOT NULL,
    -- Set by the owner; NULL: no expiry (the default).
    expires_at  INTEGER,
    state       TEXT    NOT NULL CHECK (state IN ('active', 'revoked', 'expired')),
    created_at  INTEGER NOT NULL,
    ended_at    INTEGER
) STRICT;

-- The request queue of each link, one row per requester npub (a newer
-- request replaces the older one). States as `invite_claim`'s: pending
-- (queued, waiting for the owner's decision), accepted, delivered,
-- welcomed, established, failed. The request body (card, keys, KeyPackage,
-- name, note) is deleted on reject, block and expiry.
CREATE TABLE link_request (
    link_id      BLOB    NOT NULL REFERENCES link_out (link_id) ON DELETE CASCADE,
    requester    BLOB    NOT NULL CHECK (length(requester) = 32),
    request      BLOB    NOT NULL,
    state        TEXT    NOT NULL CHECK (state IN ('pending', 'accepted', 'delivered',
                         'welcomed', 'established', 'failed')),
    response     BLOB,
    resp_frame   BLOB    CHECK (resp_frame IS NULL OR length(resp_frame) = 16),
    lane_id      INTEGER REFERENCES local_dest (id) ON DELETE SET NULL,
    wait_version INTEGER,
    group_id     BLOB,
    received_at  INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (link_id, requester)
) STRICT;

CREATE INDEX link_request_requester ON link_request (requester);

-- When requests entered a link's queue in the last hour (the limit of 20
-- per hour counts arrivals, not what is still queued).
CREATE TABLE link_arrival (
    link_id  BLOB    NOT NULL REFERENCES link_out (link_id) ON DELETE CASCADE,
    at       INTEGER NOT NULL
) STRICT;

CREATE INDEX link_arrival_link ON link_arrival (link_id, at);

-- The profile's blocklist: only the npub is kept (ADR-005).
CREATE TABLE blocklist (
    npub        BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    blocked_at  INTEGER NOT NULL
) STRICT;

-- Revocations of a contact's access to my lane (spec §7.9 B): persisted so
-- that a restart never resurrects the access (B.5), with the parts of the
-- typed result (B.7, ADR-025): the allowlist version without the contact's
-- statics and its answer (E4), the credential cleared (E9), the client-list
-- version without its key and its confirmation (E3), the sessions the
-- router closed (E4 + E9). `applied` = E4 and E9; `router_confirmed` =
-- applied and E3; `failed` = an E8 for one of its actions.
CREATE TABLE revocations (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    npub               BLOB    NOT NULL CHECK (length(npub) = 32),
    local_id           INTEGER NOT NULL,
    remote_hash        BLOB    NOT NULL CHECK (length(remote_hash) = 32),
    allowlist_version  INTEGER NOT NULL,
    clients_version    INTEGER NOT NULL,
    allowlist_applied  INTEGER NOT NULL CHECK (allowlist_applied IN (0, 1)),
    cleared            INTEGER NOT NULL CHECK (cleared IN (0, 1)),
    republished        INTEGER NOT NULL CHECK (republished IN (0, 1)),
    sessions_closed    INTEGER NOT NULL CHECK (sessions_closed >= 0),
    state              TEXT    NOT NULL CHECK (state IN ('pending', 'applied',
                               'router_confirmed', 'failed')),
    at                 INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL
) STRICT;

CREATE INDEX revocations_npub ON revocations (npub);
