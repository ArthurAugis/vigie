CREATE TABLE users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT, -- never reused: sessions refer to it
    username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    totp_key      TEXT,                              -- hexadecimal, NULL without 2FA
    created_at    INTEGER NOT NULL
);

-- Websites added from the administration panel, probed by the agent of `node_id`.
CREATE TABLE websites (
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    name    TEXT NOT NULL,                           -- service "{node_id}:http:{name}"
    url     TEXT NOT NULL,
    PRIMARY KEY (node_id, name)
);
