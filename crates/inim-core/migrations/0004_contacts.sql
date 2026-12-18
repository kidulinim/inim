-- INIM core schema, migration 4 (Phase 4 WP4 patch B1): the profile's local
-- Destinations with every key, the versions of their client lists and
-- allowlists, the lanes and credentials of contacts, and one-time
-- invitations on both sides (ADR-025 "Persistence", ADR-005 "State
-- machines", ADR-023).
--
-- Every key in these tables is created by the core and written in the same
-- transaction as the contact state that needs it (ADR-025 decision 1); the
-- transport holds them in memory only. Client lists, allowlists and
-- credentials are not stored as lists: each entry lives in the row it
-- belongs to (a contact, an invitation, a claim, an imported invitation), so
-- an entry and its reason are written and deleted together, and the node
-- derives the desired state of each Destination from these rows.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- Local Destinations (ADR-025 `LocalId`): lanes (ADR-023), the enrollment
-- Destination of one-time invitations, public-link Destinations (patch B2).
-- AUTOINCREMENT: an id is never reused within a profile, also after a row is
-- deleted (a closed Destination's keys are deleted with its row, §9.3).
CREATE TABLE local_dest (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    role              TEXT    NOT NULL CHECK (role IN ('lane', 'enrollment', 'link')),
    lane              INTEGER CHECK ((role = 'lane') = (lane IS NOT NULL)
                                     AND (lane IS NULL OR lane BETWEEN 1 AND 8)),
    link_id           BLOB    CHECK ((role = 'link') = (link_id IS NOT NULL)
                                     AND (link_id IS NULL OR length(link_id) = 16)),
    -- DestKeys: the Ed25519 seed, the identity's X25519 key, the padding
    -- block, the LeaseSet encryption key of type 4 (§9.3).
    seed              BLOB    NOT NULL CHECK (length(seed) = 32),
    crypto            BLOB    NOT NULL CHECK (length(crypto) = 32),
    padding           BLOB    NOT NULL CHECK (length(padding) = 32),
    ls_key            BLOB    NOT NULL CHECK (length(ls_key) = 32),
    dest_hash         BLOB    NOT NULL UNIQUE CHECK (length(dest_hash) = 32),
    -- A3 and A4: each grows by one with every change of the list.
    clients_version   INTEGER NOT NULL CHECK (clients_version >= 1),
    allowlist_version INTEGER NOT NULL CHECK (allowlist_version >= 1),
    created_at        INTEGER NOT NULL,
    -- The enrollment Destination: when it closes (10 min after its last
    -- invitation settled); NULL while an invitation is open.
    close_at          INTEGER
) STRICT;

CREATE UNIQUE INDEX local_dest_lane ON local_dest (lane) WHERE lane IS NOT NULL;
CREATE UNIQUE INDEX local_dest_enrollment ON local_dest (role) WHERE role = 'enrollment';

-- The lane and the keys of a contact made by enrollment (ADR-023 item 2,
-- ADR-025 "Capacity of a lane"): one row per peer_auth row with keys.
-- Phase 3 peers authorized by hash alone have none and use lane 1.
CREATE TABLE peer_lane (
    npub             BLOB    PRIMARY KEY REFERENCES peer_auth (npub) ON DELETE CASCADE,
    -- My lane the peer is placed in: it reaches me there, I reach it from there.
    local_id         INTEGER NOT NULL REFERENCES local_dest (id),
    -- The peer's card as received (signed): its lane's Destination and
    -- ecies_static_pub[] (the A5 remote and the allowlist entry).
    card             BLOB    NOT NULL,
    -- The public key on my lane's client list for this peer (one key).
    client_key       BLOB    NOT NULL UNIQUE CHECK (length(client_key) = 32),
    -- The private key I read the peer's lane LeaseSet with (A5).
    credential       BLOB    NOT NULL CHECK (length(credential) = 32),
    -- Until when a bootstrap key of this contact is valid (ADR-005 step 10;
    -- enforced with rotation, patch C).
    bootstrap_until  INTEGER,
    -- The enrollment: invitation id, inviter, and whether I invited
    -- (ADR-005 step 9: the SAS).
    invite_id        BLOB    CHECK (invite_id IS NULL OR length(invite_id) = 16),
    inviter          BLOB    CHECK (inviter IS NULL OR length(inviter) = 32),
    placed_at        INTEGER NOT NULL
) STRICT;

CREATE INDEX peer_lane_local ON peer_lane (local_id);

-- One-time invitations I created (inviter side; ADR-005 "Inviter, one-time").
-- The Invitation holds the secret `ik` until consumed or expired: deleted
-- (NULL) when the invitation settles. `ik_pub` is on the enrollment
-- Destination's client list while the invitation is unsettled.
CREATE TABLE invite_out (
    id           BLOB    PRIMARY KEY CHECK (length(id) = 16),
    local_id     INTEGER REFERENCES local_dest (id) ON DELETE SET NULL,
    ik_pub       BLOB    NOT NULL UNIQUE CHECK (length(ik_pub) = 32),
    invitation   BLOB,
    policy       TEXT    NOT NULL CHECK (policy IN ('ask', 'auto_accept')),
    expires_at   INTEGER NOT NULL,
    state        TEXT    NOT NULL CHECK (state IN ('outstanding', 'consumed', 'expired')),
    consumed_by  BLOB    CHECK (consumed_by IS NULL OR length(consumed_by) = 32),
    -- When it settled: expired, or its accepted response was delivered.
    settled_at   INTEGER,
    created_at   INTEGER NOT NULL
) STRICT;

-- Requests that arrived for one of my invitations, one per requester npub
-- (ADR-005: idempotent by (id, requester npub)). The request body as
-- received carries the requester's card, kBA_pub, kAB_priv (my credential
-- for its lane), its KeyPackage, name and note: deleted on reject. States:
-- pending (`ask`), accepted (placed, response waits for the lane's E3),
-- answered (a `consumed` or `expired` answer), delivered (the accepted
-- response acknowledged), welcomed (the 1:1 group created), established
-- (its Welcome delivered), closed (an answer no longer retried), failed (the
-- accepted response never acknowledged: rolled back).
CREATE TABLE invite_claim (
    id           BLOB    NOT NULL REFERENCES invite_out (id) ON DELETE CASCADE,
    claimant     BLOB    NOT NULL CHECK (length(claimant) = 32),
    request      BLOB    NOT NULL,
    state        TEXT    NOT NULL CHECK (state IN ('pending', 'accepted', 'answered',
                         'delivered', 'welcomed', 'established', 'closed', 'failed')),
    -- The signed ENROLL_RESP body, sent unchanged on every attempt.
    response     BLOB,
    resp_frame   BLOB    CHECK (resp_frame IS NULL OR length(resp_frame) = 16),
    -- The lane and the client-list version that must be verified (E3)
    -- before an accepted response leaves (ADR-025 decision 4).
    lane_id      INTEGER REFERENCES local_dest (id) ON DELETE SET NULL,
    wait_version INTEGER,
    group_id     BLOB,
    received_at  INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (id, claimant)
) STRICT;

-- One-time invitations I used (invitee side; ADR-005 "Invitee"). The
-- Invitation's `k` is my credential for the enrollment Destination; the
-- inviter is placed in my lane `local_id` from the moment I send the
-- request (its bootstrap key `kab_pub` takes a slot of that lane).
CREATE TABLE invite_in (
    id           BLOB    NOT NULL CHECK (length(id) = 16),
    inviter      BLOB    NOT NULL CHECK (length(inviter) = 32),
    invitation   BLOB    NOT NULL,
    local_id     INTEGER NOT NULL REFERENCES local_dest (id),
    kab_pub      BLOB    NOT NULL UNIQUE CHECK (length(kab_pub) = 32),
    kba_priv     BLOB    NOT NULL CHECK (length(kba_priv) = 32),
    kp_ref       BLOB    NOT NULL CHECK (length(kp_ref) = 32),
    kp           BLOB    NOT NULL,
    -- The signed ENROLL_REQ body and its frame id, sent unchanged on every
    -- attempt and after a restart.
    request      BLOB    NOT NULL,
    req_frame    BLOB    NOT NULL CHECK (length(req_frame) = 16),
    state        TEXT    NOT NULL CHECK (state IN ('requested', 'acknowledged', 'accepted',
                         'established', 'consumed', 'expired', 'rejected')),
    -- The bootstrap expiry: the invitation's expiry + 1 h. An unanswered
    -- request ends `rejected` then.
    until        INTEGER NOT NULL,
    -- The enrollment Destination is still in my lane's allowlist and key
    -- ring (until established, failed or `until`).
    enroll_open  INTEGER NOT NULL CHECK (enroll_open IN (0, 1)),
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (id, inviter)
) STRICT;
