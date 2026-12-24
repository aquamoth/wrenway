-- What everything sent and received over time. Times are seconds since 1970 (UTC) for slots and
-- milliseconds for readings, by the HAL's clock.

-- What is counted, one row each: a hardware address in an access group (grp and address), an access
-- group (grp alone), a port of the appliance (port alone), or the whole home (none of them).
CREATE TABLE series (
    id INTEGER PRIMARY KEY,
    grp TEXT NOT NULL,
    address TEXT NOT NULL,
    port INTEGER NOT NULL,
    UNIQUE (grp, address, port)
);

-- How much a series carried in each slot of 5 minutes (300) and of an hour (3600), with the highest
-- speeds in it. One series' slots lie together, in order.
CREATE TABLE slots (
    seconds INTEGER NOT NULL,
    series INTEGER NOT NULL,
    start INTEGER NOT NULL,
    received INTEGER NOT NULL,
    sent INTEGER NOT NULL,
    peak_received_bps INTEGER NOT NULL,
    peak_sent_bps INTEGER NOT NULL,
    PRIMARY KEY (seconds, series, start)
) WITHOUT ROWID;

-- The HAL's counters as last read, for the difference to the next.
CREATE TABLE last_counters (
    grp TEXT NOT NULL,
    address TEXT NOT NULL,
    port INTEGER NOT NULL,
    received INTEGER NOT NULL,
    sent INTEGER NOT NULL,
    PRIMARY KEY (grp, address, port)
) WITHOUT ROWID;

-- When they were read, how long ago the box booted then, and which boot that was; how long after it the
-- counting began; and from when until when it went on before that boot, if it did.
CREATE TABLE last_reading (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    now INTEGER NOT NULL,
    since_boot INTEGER NOT NULL,
    boot TEXT NOT NULL,
    began INTEGER NOT NULL,
    earlier_from INTEGER,
    earlier_until INTEGER
);
