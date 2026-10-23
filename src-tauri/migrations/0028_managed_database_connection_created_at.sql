-- Existing rows have no trustworthy creation timestamp; retain NULL for them.
ALTER TABLE managed_database_connections ADD COLUMN created_at TEXT;
