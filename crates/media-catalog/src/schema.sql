PRAGMA application_id = 0x43524d43;
PRAGMA user_version = 1;
CREATE TABLE files (
    root BLOB NOT NULL,
    path BLOB NOT NULL,
    stamp TEXT NOT NULL,
    identity BLOB,
    media TEXT,
    digest BLOB,
    PRIMARY KEY (root, path),
    CHECK ((identity IS NULL AND media IS NULL AND digest IS NULL)
        OR (identity IS NOT NULL AND length(identity) IN (32, 64)
            AND media IS NOT NULL AND digest IS NOT NULL AND length(digest) = 32))
) WITHOUT ROWID;
CREATE INDEX by_identity ON files(identity) WHERE identity IS NOT NULL;
-- On Unix an unmount can leave a readable empty directory at the former mountpoint.
CREATE TABLE mounts (root BLOB PRIMARY KEY, mount BLOB NOT NULL) WITHOUT ROWID;
