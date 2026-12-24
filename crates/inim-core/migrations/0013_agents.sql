-- INIM core schema, migration 13 (Phase 6 patch P6.1, ADR-015): agents, what
-- each may do, and what each made.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- A program with a token of its own. The token is `inim-agent-v1.<id>.<secret>`;
-- the secret is not here, only its SHA-256 with the id. A row is never
-- deleted: the audit log names agents by id.
CREATE TABLE agent_tokens (
    id             BLOB    PRIMARY KEY CHECK (length(id) = 8),
    name           TEXT    NOT NULL,
    secret_hash    BLOB    NOT NULL CHECK (length(secret_hash) = 32),
    -- Texts a minute, over all conversations.
    sends_per_min  INTEGER NOT NULL CHECK (sends_per_min BETWEEN 1 AND 600),
    created_at     INTEGER NOT NULL,
    expires_at     INTEGER NOT NULL,
    revoked_at     INTEGER
) STRICT;

CREATE UNIQUE INDEX agent_tokens_name ON agent_tokens (name) WHERE revoked_at IS NULL;

-- One right: a capability of spec §10.3, for `read` and `send` with a
-- conversation or for all of them (`scope`; NULL for the other capabilities).
-- `npub`: whose 1:1 conversation it was when it was given, for display; the
-- right is for the conversation, not for the person.
CREATE TABLE agent_permissions (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    agent         BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    capability    TEXT    NOT NULL,
    scope         TEXT    CHECK (scope IN ('conversation', 'all')),
    conversation  BLOB    CHECK ((scope IS 'conversation') = (conversation IS NOT NULL)),
    npub          BLOB    CHECK (npub IS NULL OR length(npub) = 32),
    created_at    INTEGER NOT NULL,
    -- NULL: as long as the token.
    expires_at    INTEGER,
    revoked_at    INTEGER
) STRICT;

CREATE INDEX agent_permissions_agent ON agent_permissions (agent);

-- What an agent made and may therefore see and change without the right to
-- manage contacts: an invitation or a search by its id, a request of mine on
-- somebody's invitation by its id and that person's npub.
CREATE TABLE agent_made (
    kind    TEXT    NOT NULL CHECK (kind IN ('invite', 'request', 'search')),
    object  BLOB    NOT NULL,
    agent   BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    at      INTEGER NOT NULL,
    PRIMARY KEY (kind, object)
) STRICT;

-- The log of one actor, for keeping the last rows of an agent.
CREATE INDEX audit_log_actor ON audit_log (actor, id);
