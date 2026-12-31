-- What a phone and the access points heard of each other at one place on a plan (#421).
CREATE TABLE measurements (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    plan TEXT NOT NULL,
    -- Parts of the plan's image, 0 to 1, as a place's.
    x REAL NOT NULL,
    y REAL NOT NULL,
    -- In seconds since 1970; NULL while nobody could tell the time.
    measured_at INTEGER,
    -- Each signal, in JSON.
    signals TEXT NOT NULL
) STRICT;
