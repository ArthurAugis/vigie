-- Private website: only seen by its owner, and deleted with the account.
ALTER TABLE websites ADD COLUMN owner_id INTEGER REFERENCES users(id) ON DELETE CASCADE;
ALTER TABLE websites ADD COLUMN created_at INTEGER; -- NULL before version 0.3

CREATE VIEW private_services AS
    SELECT node_id || ':http:' || name AS id, owner_id FROM websites WHERE owner_id IS NOT NULL;

-- Services that each user follows on their own status page.
CREATE TABLE followed_services (
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    service_id TEXT NOT NULL REFERENCES monitored_services(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, service_id)
);
