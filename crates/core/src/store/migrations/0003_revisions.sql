-- History: one row per revision, from Activate on, which makes revision 1. The wizard's saves
-- before it are not revisions. Each row holds the whole state as anyone set it then (the state
-- document, as JSON), with when, who and a summary. AUTOINCREMENT, so that a number is never used
-- again, even once old revisions are deleted to make room.
CREATE TABLE revisions (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    -- When the change was applied: RFC 3339 text from the HAL's clock, never SQLite's own.
    made_at  TEXT NOT NULL,
    -- Who made it: the account, and the kind of client (web, agent or cli).
    account  TEXT NOT NULL,
    via      TEXT NOT NULL,
    summary  TEXT NOT NULL,
    document TEXT NOT NULL
);
