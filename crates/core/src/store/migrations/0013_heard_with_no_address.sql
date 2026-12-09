-- Observations: a switch or an access point may be found with no address (#207), heard on a box
-- port by its LLDP or by tagged frames the box drops, before it has an address on the LAN, or
-- without ever having one. `ip_address` may be null from now on. SQLite can't drop a column's
-- NOT NULL in place, so the table is made again, its rows and ids as they were, and its next id too.
CREATE TABLE seen_infrastructure_new (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    hardware_address  TEXT NOT NULL UNIQUE,
    kind              TEXT NOT NULL,
    ip_address        TEXT,
    name              TEXT,
    model             TEXT,
    first_seen        TEXT NOT NULL,
    last_seen         TEXT NOT NULL,
    radius_asked      TEXT,
    connected_unasked TEXT,
    generation        INTEGER NOT NULL DEFAULT 0,
    over_wifi         INTEGER NOT NULL DEFAULT 0
);
INSERT INTO seen_infrastructure_new
    (id, hardware_address, kind, ip_address, name, model, first_seen, last_seen, radius_asked,
     connected_unasked, generation, over_wifi)
SELECT id, hardware_address, kind, ip_address, name, model, first_seen, last_seen, radius_asked,
       connected_unasked, generation, over_wifi
FROM seen_infrastructure;
UPDATE sqlite_sequence
SET seq = (SELECT seq FROM sqlite_sequence WHERE name = 'seen_infrastructure')
WHERE name = 'seen_infrastructure_new'
  AND EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'seen_infrastructure');
DROP TABLE seen_infrastructure;
ALTER TABLE seen_infrastructure_new RENAME TO seen_infrastructure;
