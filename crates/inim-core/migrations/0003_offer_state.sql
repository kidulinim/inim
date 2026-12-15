-- INIM core schema, migration 3 (D07 results finding 9a; ADR-021 item 9):
-- the state of rejoin offers, carried by OFFER_STATE frames.

-- Welcomes of this device's invites, each with the commit it came from. The
-- offer is `current` while that commit is on the selected branch and
-- `withdrawn` while it is not; `seq` grows on every change. The invitee
-- holds the Welcome as a rejoin offer when it already had a copy of the
-- group (MDK invitation recovery); the author cannot tell, so it tracks
-- every Welcome it sends.
CREATE TABLE offer_issued (
    welcome_id  BLOB    PRIMARY KEY CHECK (length(welcome_id) = 32),
    group_id    BLOB    NOT NULL,
    invitee     BLOB    NOT NULL CHECK (length(invitee) = 32),
    commit_id   BLOB    NOT NULL CHECK (length(commit_id) = 32),
    seq         INTEGER NOT NULL CHECK (seq >= 0),
    state       TEXT    NOT NULL CHECK (state IN ('current', 'withdrawn')),
    updated_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX offer_issued_group ON offer_issued (group_id);

-- The newest state each author told this device about a Welcome it sent us
-- (highest seq wins; a Welcome with no row is `current`, seq 0).
CREATE TABLE offer_seen (
    welcome_id  BLOB    PRIMARY KEY CHECK (length(welcome_id) = 32),
    author      BLOB    NOT NULL CHECK (length(author) = 32),
    seq         INTEGER NOT NULL CHECK (seq >= 0),
    state       TEXT    NOT NULL CHECK (state IN ('current', 'withdrawn')),
    updated_at  INTEGER NOT NULL
) STRICT;
