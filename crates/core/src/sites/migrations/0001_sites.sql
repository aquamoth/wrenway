-- How much each device used each site on each day. Nothing finer is kept: no page, no time of day.
CREATE TABLE used (
    -- The day in the appliance's time zone, such as 2030-01-31.
    day TEXT NOT NULL,
    -- The access group the device was in, and its hardware address.
    grp TEXT NOT NULL,
    address TEXT NOT NULL,
    -- A well-known service's id, such as youtube, or a domain, such as example.com. Empty for everything
    -- that got no site of its own.
    site TEXT NOT NULL,
    -- One of the service's domains, for that domain's part of its bytes; empty for the whole site's row.
    domain TEXT NOT NULL,
    -- How many minutes it was used in: naught for a domain, and for what got no site.
    minutes INTEGER NOT NULL,
    received INTEGER NOT NULL,
    sent INTEGER NOT NULL,
    PRIMARY KEY (day, grp, address, site, domain)
) STRICT, WITHOUT ROWID;
