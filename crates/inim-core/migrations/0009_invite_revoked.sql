-- INIM core schema, migration 9 (Phase 4 WP4 patch D3): a one-time
-- invitation its inviter revoked (`revoke_invitation`, ADR-005
-- "Implementation notes (patch D3)").
--
-- The invitation (`invite_out`, migration 4) is settled as an expiry is:
-- state `expired`, its secret gone, its `ik` off the enrollment
-- Destination's list, its pending requests and later ones answered
-- `expired` (the wire has no other answer). Only this row tells the owner
-- that it was revoked; it goes with the invitation.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).
CREATE TABLE invite_revoked (
    id          BLOB    PRIMARY KEY REFERENCES invite_out (id) ON DELETE CASCADE,
    revoked_at  INTEGER NOT NULL
) STRICT;
