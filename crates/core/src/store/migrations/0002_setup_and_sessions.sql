-- The wizard's place, as one JSON document in one row of its own. It is not in the state document:
-- a revision doesn't hold it, and history starts at Activate.
CREATE TABLE setup (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    document TEXT NOT NULL
);

-- Who is signed in: one row per session. Only a hash of each session's token is kept, so a copy of
-- the store signs nobody in. Sessions are not in a revision either: a rollback never signs anyone out.
CREATE TABLE sessions (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash TEXT NOT NULL UNIQUE,
    account    TEXT NOT NULL
);
