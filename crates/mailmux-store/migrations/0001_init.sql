-- Mailmux initial schema.
--
-- Isolation: every per-user table has row-level security keyed on the
-- transaction-local setting `mailmux.user_id`. The application role must not
-- be a superuser (superusers bypass RLS). Use Store::user_tx() for all
-- per-user access; a missing setting matches no rows (fail closed).
-- Store::system_tx() sets `mailmux.system` for cross-user background jobs
-- (sync scheduler); it must never be reachable from a request handler.
--
-- Extensions (vector, unaccent, pg_trgm) must be created by a superuser
-- before migrations run; see deploy/postgres-init.sql.

CREATE TABLE users (
    id              uuid PRIMARY KEY,
    email           text NOT NULL UNIQUE,
    display_name    text NOT NULL DEFAULT '',
    password_hash   text,
    totp_secret_enc bytea,
    role            text NOT NULL DEFAULT 'user' CHECK (role IN ('admin', 'user')),
    wrapped_dek     bytea NOT NULL,
    disabled        boolean NOT NULL DEFAULT false,
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE sessions (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash  bytea NOT NULL UNIQUE,
    device_name text NOT NULL DEFAULT '',
    created_at  timestamptz NOT NULL DEFAULT now(),
    last_seen   timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    revoked     boolean NOT NULL DEFAULT false
);
CREATE INDEX sessions_user ON sessions(user_id);

CREATE TABLE audit_log (
    id         bigserial PRIMARY KEY,
    user_id    uuid REFERENCES users(id) ON DELETE SET NULL,
    actor      text NOT NULL,           -- 'user', 'admin', 'agent:<id>', 'system'
    action     text NOT NULL,
    detail     jsonb NOT NULL DEFAULT '{}',
    ip         text,
    at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_log_user_at ON audit_log(user_id, at DESC);

CREATE TABLE accounts (
    id              uuid PRIMARY KEY,
    user_id         uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider        text NOT NULL,
    email           text NOT NULL,
    display_name    text NOT NULL DEFAULT '',
    config_enc      bytea NOT NULL,          -- provider config incl. credentials, encrypted with user DEK
    status          text NOT NULL DEFAULT 'active'
                    CHECK (status IN ('active', 'needs_reauth', 'degraded', 'disabled')),
    status_detail   text,
    sync_cursor     jsonb,
    import_done     boolean NOT NULL DEFAULT false,
    import_progress jsonb NOT NULL DEFAULT '{}',
    last_sync_at    timestamptz,
    color           text,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX accounts_user ON accounts(user_id);

CREATE TABLE mailboxes (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    remote_id  text NOT NULL,
    name       text NOT NULL,
    role       text NOT NULL,
    delimiter  text,
    selectable boolean NOT NULL DEFAULT true,
    UNIQUE (account_id, remote_id)
);

-- Raw messages, content-addressed per user (ciphertext differs per user DEK).
CREATE TABLE blobs (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    hash       text NOT NULL,       -- sha256 of plaintext raw message
    size       bigint NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, hash)
);

CREATE TABLE threads (
    id            uuid PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    subject       text NOT NULL DEFAULT '',
    last_date     timestamptz,
    muted         boolean NOT NULL DEFAULT false,
    snoozed_until timestamptz
);
CREATE INDEX threads_user_last ON threads(user_id, last_date DESC);

-- One logical message per (user, Message-ID). The same message held in
-- several folders or accounts is one row with many copies.
CREATE TABLE messages (
    id                 uuid PRIMARY KEY,
    user_id            uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id         uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    thread_id          uuid REFERENCES threads(id) ON DELETE SET NULL,
    blob_hash          text NOT NULL,
    message_id_hdr     text,
    in_reply_to        text[] NOT NULL DEFAULT '{}',
    references_hdr     text[] NOT NULL DEFAULT '{}',
    subject            text NOT NULL DEFAULT '',
    normalized_subject text NOT NULL DEFAULT '',
    from_addr          text NOT NULL DEFAULT '',
    from_name          text NOT NULL DEFAULT '',
    to_addrs           text[] NOT NULL DEFAULT '{}',
    cc_addrs           text[] NOT NULL DEFAULT '{}',
    bcc_addrs          text[] NOT NULL DEFAULT '{}',
    date               timestamptz,
    size               bigint NOT NULL DEFAULT 0,
    snippet            text NOT NULL DEFAULT '',
    has_attachments    boolean NOT NULL DEFAULT false,
    attachment_names   text[] NOT NULL DEFAULT '{}',
    is_seen            boolean NOT NULL DEFAULT false,
    is_flagged         boolean NOT NULL DEFAULT false,
    is_answered        boolean NOT NULL DEFAULT false,
    is_draft           boolean NOT NULL DEFAULT false,
    keywords           text[] NOT NULL DEFAULT '{}',
    search_tsv         tsvector,
    created_at         timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (user_id, blob_hash) REFERENCES blobs(user_id, hash)
);
CREATE UNIQUE INDEX messages_user_msgid ON messages(user_id, message_id_hdr) WHERE message_id_hdr IS NOT NULL;
CREATE INDEX messages_user_date ON messages(user_id, date DESC);
CREATE INDEX messages_thread ON messages(thread_id);
CREATE INDEX messages_tsv ON messages USING gin(search_tsv);
CREATE INDEX messages_from_trgm ON messages USING gin(from_addr gin_trgm_ops);

-- Where a message physically lives at a provider.
CREATE TABLE message_copies (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    remote_id  text NOT NULL,
    message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    PRIMARY KEY (account_id, remote_id)
);
CREATE INDEX message_copies_message ON message_copies(message_id);

CREATE TABLE message_mailboxes (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    mailbox_id uuid NOT NULL REFERENCES mailboxes(id) ON DELETE CASCADE,
    PRIMARY KEY (message_id, mailbox_id)
);
CREATE INDEX message_mailboxes_mailbox ON message_mailboxes(mailbox_id);

-- Overlay labels for providers that cannot store them.
CREATE TABLE labels (
    id      uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name    text NOT NULL,
    color   text,
    UNIQUE (user_id, name)
);

CREATE TABLE message_labels (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    label_id   uuid NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
    PRIMARY KEY (message_id, label_id)
);

-- Manual thread split/merge decisions, replayed by the threading engine.
CREATE TABLE thread_overrides (
    id           uuid PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind         text NOT NULL CHECK (kind IN ('together', 'apart')),
    message_a    uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    message_b    uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    created_at   timestamptz NOT NULL DEFAULT now()
);

-- Monotonic change feed for client catch-up (change cursor).
CREATE TABLE changes (
    seq        bigserial PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    entity     text NOT NULL,    -- 'message', 'thread', 'account', 'mailbox', 'label'
    entity_id  uuid NOT NULL,
    op         text NOT NULL,    -- 'upsert', 'delete'
    at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX changes_user_seq ON changes(user_id, seq);

-- Row-level security on every per-user table.
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['accounts','mailboxes','blobs','threads','messages','message_copies',
                             'message_mailboxes','labels','message_labels','thread_overrides','changes']
    LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format($p$CREATE POLICY user_isolation ON %I
            USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')
            WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')$p$, t);
    END LOOP;
END $$;
