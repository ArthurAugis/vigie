-- Categories, order and default period of the personal status page, as JSON.
-- Those of the public page are in admin_config.
ALTER TABLE users ADD COLUMN status_layout TEXT;
