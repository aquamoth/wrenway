-- The state model: everything anyone set, as one JSON document in one row.
CREATE TABLE state (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    document TEXT NOT NULL
);

-- Observations: the devices the HAL has reported. Times are RFC 3339 text from the HAL's clock;
-- never use SQLite's own clock (CURRENT_TIMESTAMP and the like), which is the OS's.
CREATE TABLE seen_devices (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    ip_address TEXT,
    hostname   TEXT,
    first_seen TEXT NOT NULL,
    last_seen  TEXT NOT NULL
);

-- Each hardware address belongs to one device; a device may have used several.
CREATE TABLE seen_hardware_addresses (
    hardware_address TEXT PRIMARY KEY,
    device_id        INTEGER NOT NULL REFERENCES seen_devices (id)
);
