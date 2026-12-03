-- Observations: when each switch or access point last asked the appliance's RADIUS server, from the
-- address it was found at. RFC 3339 text from the HAL's clock; NULL while it never has. One that
-- has shows it does RADIUS, so a device moved there gets a RADIUS Disconnect.
ALTER TABLE seen_infrastructure ADD COLUMN radius_asked TEXT;
