-- When the DHCP server first granted a device an address since it was first seen or, once forgotten, heard
-- again (#471): the open door lets in only one it hasn't. Null until then. Every device seen before this was
-- has had one, as far as anybody can tell.
ALTER TABLE seen_devices ADD COLUMN first_leased TEXT;
UPDATE seen_devices SET first_leased = first_seen;
