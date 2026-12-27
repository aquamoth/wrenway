-- Observations: whether a switch or an access point was found from Activate on (#487). Only such a one
-- waits for the owner's trust though a cable reaches it; one found during setup is trusted from the
-- moment it is found. 0 for every item found before this, so what is trusted stays trusted.
ALTER TABLE seen_infrastructure ADD COLUMN found_after_activate INTEGER NOT NULL DEFAULT 0;
