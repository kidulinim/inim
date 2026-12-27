-- INIM core schema, migration 18 (Phase 6 patch P6.3a, ADR-015 §9): rights
-- that ask before anything is changed, and the calls that wait for a yes.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- 1: whatever changes something waits for a yes; what only reads does not.
ALTER TABLE agent_permissions ADD COLUMN ask INTEGER NOT NULL DEFAULT 0 CHECK (ask IN (0, 1));

-- A call of an agent that waits, or did. What others ask of the profile
-- (requests, transport offers) is the node's and is not here.
CREATE TABLE approvals (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    agent         BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    method        TEXT    NOT NULL,
    -- The right it needs: the capability and, of a text, the conversation as
    -- it was found when the agent asked.
    capability    TEXT    NOT NULL,
    conversation  BLOB,
    -- The contact whose npub names that conversation, if it is one's.
    peer          BLOB    CHECK (peer IS NULL OR length(peer) = 32),
    -- The call itself: its parameters. They go when it is settled.
    params        TEXT,
    -- The idempotency key of a text.
    key           TEXT,
    -- open: nobody has decided. running: the yes is there and it runs, or
    -- inimd died in between. allowed: the yes is there and the agent makes
    -- the call (an export). The others are settled.
    state         TEXT    NOT NULL CHECK (state IN ('open', 'running', 'allowed', 'done',
                                          'failed', 'unsure', 'rejected', 'withdrawn', 'expired')),
    -- What became of it, as JSON: ids and codes, never a text or a secret.
    outcome       TEXT,
    -- 'owner' or 'agent:<id>'.
    decided_by    TEXT,
    created_at    INTEGER NOT NULL,
    -- Until when it waits, or the yes is good.
    expires_at    INTEGER NOT NULL,
    settled_at    INTEGER,
    CHECK ((state IN ('open', 'running', 'allowed')) = (params IS NOT NULL)),
    CHECK ((params IS NULL) = (settled_at IS NOT NULL))
) STRICT;

CREATE INDEX approvals_agent ON approvals (agent, id);
CREATE INDEX approvals_live ON approvals (id) WHERE settled_at IS NULL;
