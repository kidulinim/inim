-- INIM core schema, migration 16 (Phase 6 patch P6.2b): the log of events. Its
-- events are in `events` (migration 14), each written by the node with what it
-- reports; here is what is to be known of the log itself.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

CREATE TABLE event_log (
    one      INTEGER PRIMARY KEY CHECK (one = 1),
    -- Names the log: a number is good for this one alone. A copy that is
    -- restored one day gets another.
    id       BLOB    NOT NULL CHECK (length(id) = 8),
    -- Events up to this number were dropped for their age, or for being too
    -- many. Others may be missing: a refused request takes its event along.
    dropped  INTEGER NOT NULL DEFAULT 0,
    -- 0: the node ended as it should. 1: it runs, or ended without a word.
    -- 2: the latter, that was said, and it has not run since.
    running  INTEGER NOT NULL DEFAULT 0 CHECK (running IN (0, 1, 2))
) STRICT;

INSERT INTO event_log (one, id) VALUES (1, randomblob(8));
