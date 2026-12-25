-- INIM core schema, migration 15 (Phase 6 patch P6.2a, ADR-015 §11): a text is
-- sent once, however often a program asks for it, and an agent takes back only
-- what it wrote itself.
--
-- Names stay clear of the engine's tables and of "transport", "mls",
-- "fanout" (row P1 of the Phase 3 matrix).

-- What an idempotency key was used for, and by whom: `owner` or `agent:<id>`,
-- as in `audit_log`. The row is there before the node gets the message, and
-- stays for seven days.
CREATE TABLE text_keys (
    actor         TEXT    NOT NULL,
    key           TEXT    NOT NULL,
    conversation  BLOB    NOT NULL,
    -- The contact whose conversation it was, if it was one: the npub names it
    -- too.
    peer          BLOB    CHECK (peer IS NULL OR length(peer) = 32),
    -- The message's app event id.
    message       BLOB    NOT NULL CHECK (length(message) = 32),
    -- SHA-256 of the text; NULL once the message was taken back and forgotten.
    text_hash     BLOB    CHECK (text_hash IS NULL OR length(text_hash) = 32),
    -- 1: somebody asked for the message again, or took it back. The node had
    -- it for certain, and never gets it a second time.
    taken         INTEGER NOT NULL DEFAULT 0 CHECK (taken IN (0, 1)),
    at            INTEGER NOT NULL,
    PRIMARY KEY (actor, key)
) STRICT;

CREATE INDEX text_keys_message ON text_keys (message);
CREATE INDEX text_keys_at ON text_keys (at);

-- Which agent wrote a message of this profile, by its app event id. A message
-- of this profile that is not here is the owner's.
CREATE TABLE agent_texts (
    message  BLOB    PRIMARY KEY CHECK (length(message) = 32),
    agent    BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    at       INTEGER NOT NULL
) STRICT;
