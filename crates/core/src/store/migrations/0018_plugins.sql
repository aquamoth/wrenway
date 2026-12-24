-- What the router keeps of plugins outside the state (#368), so that no rollback changes it
-- (docs/design/plugins.md).

-- A preference and two marks, by the plugin's id; what is on the disk is the HAL's to say.
CREATE TABLE plugins (
    id TEXT PRIMARY KEY,
    -- The last version that passed its trial here, or was installed: which one runs, if it is there.
    version TEXT,
    -- The version whose trial failed: only a newer one is offered.
    failed TEXT,
    -- Whether Remove was asked and the plugin's files and data aren't erased yet.
    erase INTEGER NOT NULL DEFAULT 0
);

-- The numbers that only grow: the serial of the newest plugin index accepted, and of the last plugins
-- area handed to the HAL, 0 before the first.
CREATE TABLE plugin_serials (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    plugin_index INTEGER NOT NULL DEFAULT 0,
    area INTEGER NOT NULL DEFAULT 0
);
INSERT INTO plugin_serials (id) VALUES (1);
