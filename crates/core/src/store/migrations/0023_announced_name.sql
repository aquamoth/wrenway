-- Observations: the name each device last announced for itself on the network (#506), over mDNS. Null until
-- it is heard announcing one.
ALTER TABLE seen_devices ADD COLUMN announced_name TEXT;
