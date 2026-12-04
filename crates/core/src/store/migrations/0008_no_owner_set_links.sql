-- Links are only what the appliance works out (#160): nobody confirms one or sets one by hand any
-- more. The links the owner confirmed or set by hand (#149) were kept in the state document, under
-- `links`, and in every revision's: they are dropped from each, and the rest of it stays as it was.
UPDATE state SET document = json_remove(document, '$.links') WHERE json_type(document, '$.links') IS NOT NULL;
UPDATE revisions SET document = json_remove(document, '$.links') WHERE json_type(document, '$.links') IS NOT NULL;
