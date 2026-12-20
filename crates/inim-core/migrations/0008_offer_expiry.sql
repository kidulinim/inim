-- INIM core schema, migration 8 (Phase 4 WP4 patch C2b): the end of an
-- unanswered transport offer (spec §6.6 Tier A, ADR-005 "Implementation
-- notes (patch C2)" note 8).
--
-- An offer of mine (`group_offer_out`, migration 7) that got no answer
-- `OFFER_LIFETIME_S` (14 days) after the first one expires: its row goes,
-- with the lane slot it held and its private key, and the member is listed
-- here. It gets no new offer from me while it is listed. It leaves the list
-- when I make it a fresh offer: its own offer reached me, or the user
-- accepted its held offer.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).
CREATE TABLE group_offer_expired (
    npub        BLOB    PRIMARY KEY CHECK (length(npub) = 32),
    expired_at  INTEGER NOT NULL
) STRICT;
