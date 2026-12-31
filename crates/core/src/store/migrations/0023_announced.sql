-- Observations: the name each device last announced for itself on the network (#506), over mDNS, and what it is
-- by the services it announced ('tv', 'speaker' or 'printer'). Null until it is heard announcing one.
ALTER TABLE seen_devices ADD COLUMN announced_name TEXT;
ALTER TABLE seen_devices ADD COLUMN announced_kind TEXT;
