-- INIM core schema, migration 19 (Phase 6 patch P6.3b, ADR-015 §4): rights
-- for the conversations that came of an agent itself, and which these are.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- `scope` has one value more: `own`. A CHECK cannot be changed, so the table
-- is written anew; the numbers of the rights stay.
CREATE TABLE agent_permissions_new (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    agent         BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    capability    TEXT    NOT NULL,
    -- `own`: every conversation that came of the agent (`conversation_origin`).
    scope         TEXT    CHECK (scope IN ('conversation', 'all', 'own')),
    conversation  BLOB    CHECK ((scope IS 'conversation') = (conversation IS NOT NULL)),
    npub          BLOB    CHECK (npub IS NULL OR length(npub) = 32),
    created_at    INTEGER NOT NULL,
    -- NULL: as long as the token.
    expires_at    INTEGER,
    revoked_at    INTEGER,
    -- 1: whatever changes something waits for a yes; what only reads does not.
    ask           INTEGER NOT NULL DEFAULT 0 CHECK (ask IN (0, 1))
) STRICT;
INSERT INTO agent_permissions_new
       (id, agent, capability, scope, conversation, npub, created_at, expires_at, revoked_at, ask)
SELECT id, agent, capability, scope, conversation, npub, created_at, expires_at, revoked_at, ask
FROM agent_permissions;
DROP TABLE agent_permissions;
ALTER TABLE agent_permissions_new RENAME TO agent_permissions;
CREATE INDEX agent_permissions_agent ON agent_permissions (agent);

-- One kind more: a public link.
CREATE TABLE agent_made_new (
    kind    TEXT    NOT NULL CHECK (kind IN ('invite', 'request', 'search', 'link')),
    object  BLOB    NOT NULL,
    agent   BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    at      INTEGER NOT NULL,
    PRIMARY KEY (kind, object)
) STRICT;
INSERT INTO agent_made_new (kind, object, agent, at) SELECT kind, object, agent, at FROM agent_made;
DROP TABLE agent_made;
ALTER TABLE agent_made_new RENAME TO agent_made;

-- What is under way between an agent and a person: it looks for them
-- (`search`), has asked them (`request`), or they have come by its invitation
-- or its link (`claim`). A row goes when the two have a conversation and it is
-- written down whose, or when it has come to nothing: not when the node calls
-- the search found or the invitation used, for then there is only the contact.
CREATE TABLE agent_asked (
    kind    TEXT    NOT NULL CHECK (kind IN ('search', 'request', 'claim')),
    -- The invitation's; a search is one, for one person.
    id      BLOB    NOT NULL CHECK (length(id) = 16),
    npub    BLOB    NOT NULL CHECK (length(npub) = 32),
    agent   BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    -- Since when (Unix seconds).
    at      INTEGER NOT NULL,
    -- 1: meanwhile somebody else's way to that person was open, the owner's or
    -- another agent's. Then the conversation is the owner's.
    shared  INTEGER NOT NULL CHECK (shared IN (0, 1)),
    PRIMARY KEY (kind, id, npub)
) STRICT;

CREATE INDEX agent_asked_npub ON agent_asked (npub);

-- Of whom a contact's conversation came, decided once: whoever adds the
-- contact again makes another conversation. No row: not decided yet.
CREATE TABLE conversation_origin (
    group_id   BLOB    PRIMARY KEY,
    -- NULL: of no agent, so the owner's.
    agent      BLOB    REFERENCES agent_tokens (id) ON DELETE SET NULL,
    npub       BLOB    NOT NULL CHECK (length(npub) = 32),
    -- The enrollment that made it, as its events name it.
    invite_id  BLOB    CHECK (invite_id IS NULL OR length(invite_id) = 16),
    at         INTEGER NOT NULL
) STRICT;

CREATE INDEX conversation_origin_agent ON conversation_origin (agent) WHERE agent IS NOT NULL;

-- Contacts that are the owner's until the owner removes them: whoever brings
-- them again, their next conversation is the owner's too.
CREATE TABLE owners_contact (
    npub  BLOB  PRIMARY KEY CHECK (length(npub) = 32)
) STRICT;

-- What there is already is the owner's: how it came nobody can tell any more.
INSERT INTO owners_contact (npub) SELECT npub FROM peer_lane;
INSERT INTO conversation_origin (group_id, npub, at) SELECT group_id, npub, since FROM conversation;
