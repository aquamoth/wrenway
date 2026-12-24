-- The images of the floor plans, by the SHA-256 of what is kept.
CREATE TABLE images (
    hash TEXT PRIMARY KEY,
    bytes BLOB NOT NULL,
    media_type TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    -- When it was uploaded, in seconds since 1970; NULL while nobody could tell the time.
    uploaded_at INTEGER
) STRICT;

-- The plans and the places, as the owner arranged them last, in JSON. One row at most.
CREATE TABLE arrangement (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    spec TEXT NOT NULL
) STRICT;
