-- INIM core schema, migration 14 (Phase 5 patch 2b): which 1:1 group is a
-- contact's conversation, and which was before it was added again; the events
-- of the node, written with what they report.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- The 1:1 group an enrollment made. `former`: the contact was added again
-- since; it is read and not written to (ADR-005, patch D10, note 5).
CREATE TABLE conversation (
    group_id     BLOB    PRIMARY KEY,
    npub         BLOB    NOT NULL CHECK (length(npub) = 32),
    former       INTEGER NOT NULL DEFAULT 0 CHECK (former IN (0, 1)),
    since        INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX conversation_present ON conversation (npub) WHERE former = 0;

-- What happened, in order: `seq` never goes back and is never given twice,
-- also not after rows were deleted. The node writes a row in the transaction
-- of the state it reports; the form (`type`, `body`) is given by who opened
-- the node (ADR-015 §10), and so is the time rows are kept.
CREATE TABLE events (
    seq           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Unix milliseconds.
    at            INTEGER NOT NULL,
    type          TEXT    NOT NULL,
    -- The group it is about.
    conversation  BLOB,
    -- What the row has to go with: a request that waits for a decision
    -- (its id, then who asks). Refused, it leaves nothing.
    subject       BLOB,
    body          TEXT    NOT NULL
) STRICT;

CREATE INDEX events_subject ON events (subject) WHERE subject IS NOT NULL;
