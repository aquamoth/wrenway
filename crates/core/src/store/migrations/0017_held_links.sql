-- Observations: the link the wiring last had to each adopted switch or access point, and to each in
-- the Black hole (#260, #259), by the item's id, as JSON. It places the item while it is offline, so
-- its port keeps its role while it is unplugged, after a restart too.
CREATE TABLE held_links (
    item TEXT PRIMARY KEY,
    link TEXT NOT NULL
);
