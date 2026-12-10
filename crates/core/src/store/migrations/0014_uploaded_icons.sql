-- Uploaded icons (#225): each image of one's own a device's or an access group's icon may be, as the
-- PNG the core encoded itself, by the SHA-256 of that PNG in lowercase hex. Apart from the state
-- documents, which name one as `upload:<hash>`, so a revision stays small. An image is kept while the
-- current state or any revision names it; the configuration file carries this table with the rest.
CREATE TABLE icons (
    hash    TEXT PRIMARY KEY,
    png     BLOB NOT NULL,
    -- When it was uploaded: RFC 3339 text from the HAL's clock, never SQLite's own; null when no HAL
    -- had told the time. One nobody names is removed an hour after it, or at the core's next start.
    kept_at TEXT
);
