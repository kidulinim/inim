-- INIM core schema, migration 1 (Phase 2: identity, settings, audit).
--
-- Applied by inim-core's migration runner inside one IMMEDIATE transaction
-- together with its schema_migrations row. Never edit a released migration:
-- the runner stores a SHA-256 of this text and refuses a database whose
-- recorded checksum differs (storage_integrity).
--
-- Table names stay clear of mdk-sqlite-storage 0.8.0 (groups, group_relays,
-- group_exporter_secrets, group_state_snapshots, messages, welcomes,
-- processed_messages, processed_welcomes, openmls_*, _refinery_*), so that
-- MLS state can share this file if ADR-007 decides so. Spec §9.1 lists a
-- table called `messages`; MDK already uses that name — ADR-007 must pick the
-- INIM name before Phase 3/5 creates it.
--
-- Later tables (§9.1: contacts, peer_auth, key_ring, invitations,
-- conversations, key_packages, outbox, inbox, group_event_log, revocations,
-- transit_policy, agent_permissions, approvals) arrive with the phase that
-- defines them, each as a new migration.

-- The user's own Nostr identity (§5.1). One row; the npub never changes.
-- secret_key is protected by SQLCipher (whole-file encryption, §9.3).
CREATE TABLE identity (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    secret_key  BLOB    NOT NULL CHECK (length(secret_key) = 32),
    public_key  BLOB    NOT NULL CHECK (length(public_key) = 32),
    origin      TEXT    NOT NULL CHECK (origin IN ('generated', 'imported')),
    created_at  INTEGER NOT NULL
) STRICT;

-- Profile settings that need the database (values are JSON text).
-- Settings needed while locked (unlock mode, lock timeout) live in the
-- profile header instead.
CREATE TABLE settings (
    key         TEXT    PRIMARY KEY,
    value       TEXT    NOT NULL CHECK (json_valid(value)),
    updated_at  INTEGER NOT NULL
) STRICT;

-- Security-relevant actions (§10.3 audit, §14.1). Never plaintext, secrets,
-- keys, invitation contents or contact lists: `detail` is a small JSON object
-- of non-secret facts (counts, modes, reasons).
CREATE TABLE audit_log (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    at       INTEGER NOT NULL,
    action   TEXT    NOT NULL,
    actor    TEXT    NOT NULL,
    outcome  TEXT    NOT NULL CHECK (outcome IN ('ok', 'refused', 'failed')),
    detail   TEXT    CHECK (detail IS NULL OR json_valid(detail))
) STRICT;

CREATE INDEX audit_log_at ON audit_log (at);
