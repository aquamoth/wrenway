-- Observations: what each device sent that tells which operating system it likely runs (#224): what
-- its DHCP client sent when it last asked (its vendor class, and the options it asked for as their
-- codes in its order, comma-separated), and the User-Agent of the browser someone last signed in from
-- on it. Null for every device seen before, until it next asks or someone next signs in from it.
ALTER TABLE seen_devices ADD COLUMN vendor_class TEXT;
ALTER TABLE seen_devices ADD COLUMN parameter_request_list TEXT;
ALTER TABLE seen_devices ADD COLUMN user_agent TEXT;
