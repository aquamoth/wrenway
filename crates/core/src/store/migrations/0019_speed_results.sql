-- Observations: what the last speed test measured (#417), by what it measured: `internet`, or the id of
-- the switch or access point. As JSON.
CREATE TABLE speed_results (
    target TEXT PRIMARY KEY,
    result TEXT NOT NULL
);
