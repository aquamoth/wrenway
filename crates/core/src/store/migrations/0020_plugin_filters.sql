-- What a plugin last said the router is to refuse some access groups (#383), as JSON: kept here, so that
-- it holds while the plugin doesn't run, and from the router's start on. Null for a plugin that said none.
ALTER TABLE plugins ADD COLUMN filter TEXT;
