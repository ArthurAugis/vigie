-- Timestamps in Unix seconds.

CREATE TABLE nodes (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    hostname     TEXT NOT NULL,
    os_info      TEXT NOT NULL,
    status       TEXT NOT NULL DEFAULT 'offline', -- online | degraded | offline
    last_seen_at INTEGER NOT NULL,
    created_at   INTEGER NOT NULL
);

CREATE TABLE metrics_history (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    node_id          TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    ts               INTEGER NOT NULL,
    cpu_percent      REAL NOT NULL,
    ram_used_bytes   INTEGER NOT NULL,
    ram_total_bytes  INTEGER NOT NULL,
    disk_used_bytes  INTEGER NOT NULL,
    disk_total_bytes INTEGER NOT NULL,
    net_rx_bytes     INTEGER NOT NULL, -- bytes per second
    net_tx_bytes     INTEGER NOT NULL
);
CREATE INDEX idx_metrics_node_ts ON metrics_history(node_id, ts);

CREATE TABLE monitored_services (
    id           TEXT PRIMARY KEY,            -- "{node_id}:{kind}:{raw_id}"
    node_id      TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL,               -- docker | pterodactyl | pm2 | http
    name         TEXT NOT NULL,
    status       TEXT NOT NULL,               -- running | stopped | errored
    is_public    INTEGER NOT NULL DEFAULT 0,  -- 1 = shown on the public page
    public_label TEXT,
    meta_json    TEXT NOT NULL DEFAULT '{}',
    updated_at   INTEGER NOT NULL             -- last status change
);

CREATE TABLE incidents (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    service_id  TEXT REFERENCES monitored_services(id) ON DELETE SET NULL, -- NULL = the whole node
    node_id     TEXT REFERENCES nodes(id) ON DELETE CASCADE,
    severity    TEXT NOT NULL,                -- warning | critical (outage)
    title       TEXT NOT NULL,
    details     TEXT,
    started_at  INTEGER NOT NULL,
    resolved_at INTEGER                       -- NULL while the incident is active
);

CREATE TABLE admin_config (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
