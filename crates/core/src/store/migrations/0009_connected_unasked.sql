-- Observations: when a device first connected (a new lease, or it came online) on each switch or
-- access point while it was trusted and had never asked the appliance's RADIUS server. RFC 3339 text
-- from the HAL's clock; NULL while none has. It is the evidence that the switch doesn't put devices
-- on their group's VLAN, the `no_group_vlan` anomaly (#159).
ALTER TABLE seen_infrastructure ADD COLUMN connected_unasked TEXT;
