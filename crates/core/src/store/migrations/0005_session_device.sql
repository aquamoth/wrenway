-- The device each session was started on, as the appliance told it by the request's source address;
-- null when it couldn't tell. A takeover of setup ends the sessions of the device that drove it.
ALTER TABLE sessions ADD COLUMN device TEXT;
