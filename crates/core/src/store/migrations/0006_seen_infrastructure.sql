-- Observations: the switches and access points a scan found, each by its hardware address. Times
-- are RFC 3339 text from the HAL's clock. What people set for one (a name, its access group, trust)
-- goes in the state document, not here.
CREATE TABLE seen_infrastructure (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    hardware_address TEXT NOT NULL UNIQUE,
    -- `switch` or `access_point`, as the scan told it.
    kind             TEXT NOT NULL,
    ip_address       TEXT NOT NULL,
    -- sysName and the first line of sysDescr, as it answered them.
    name             TEXT,
    model            TEXT,
    first_seen       TEXT NOT NULL,
    last_seen        TEXT NOT NULL
);
