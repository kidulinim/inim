-- INIM core schema, migration 7 (Phase 4 WP4 patch C2): transport offers
-- between members of a group who cannot reach each other (spec §6.6 Tier A,
-- ADR-005 `inim.transport.offer.v1`) and the new cards a lane migration owes
-- its peers (`inim.card.update.v1`, spec §6.5 "Destination migration").
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix); `offer_issued` and `offer_seen`
-- (migration 3) are rejoin offers of ADR-021, not these.

-- My offer to a member I cannot reach (one per member, whatever the
-- groups): the lane I place it in (my card in the offer names that lane),
-- and `key`, the private credential I will read its lane with, whose public
-- half is the offer's `k`. `sent_at` is the `created_at` of the last offer
-- sent (its app event id follows from it); it is sent again at `next_at`
-- until the member's own offer arrives. The row goes when the two offers
-- meet (a `peer_lane` row takes the keys) or when we share no group any
-- more.
CREATE TABLE group_offer_out (
    npub        BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    group_id    BLOB    NOT NULL,
    local_id    INTEGER NOT NULL REFERENCES local_dest (id),
    key         BLOB    NOT NULL CHECK (length(key) = 32),
    sent_at     INTEGER NOT NULL,
    attempts    INTEGER NOT NULL CHECK (attempts >= 1),
    next_at     INTEGER NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX group_offer_out_local ON group_offer_out (local_id);

-- A member's offer to me: `key` goes on my lane's client list and `card`
-- names its lane, once the offer is accepted (policy `auto`, or the user's
-- approval under `ask`) and my own offer to it exists. `refused`: the user
-- refused it; that member gets no offer from me and its offers are dropped.
CREATE TABLE group_offer_in (
    npub        BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    group_id    BLOB    NOT NULL,
    key         BLOB    NOT NULL CHECK (length(key) = 32),
    card        BLOB    NOT NULL,
    state       TEXT    NOT NULL CHECK (state IN ('pending', 'accepted', 'refused')),
    received_at INTEGER NOT NULL
) STRICT;

-- After a lane migration: the peers placed in that lane still to be sent
-- the lane's new card (in our 1:1 group, else in an offer). `created_at` is
-- the card's: a copy sent again after a crash is not newer and changes
-- nothing at the peer.
CREATE TABLE card_update_out (
    npub        BLOB    PRIMARY KEY REFERENCES peer_lane (npub) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL
) STRICT;
