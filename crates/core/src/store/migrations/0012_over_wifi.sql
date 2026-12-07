-- Observations: whether the wiring ever had a switch's or an access point's way up from the box pass
-- over an access point's Wi-Fi (#203): it is an extender, or behind one. Only such a one waits for the
-- owner's trust; one reached by cable is trusted from the moment it is found. 0 for every item found
-- before, which the next wiring sets where it finds one so.
ALTER TABLE seen_infrastructure ADD COLUMN over_wifi INTEGER NOT NULL DEFAULT 0;
