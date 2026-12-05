-- A forgotten device, switch or access point heard again is a new one under the id it had (#165),
-- so that a rollback to before the Forget brings it back as it was. Observations: how many times
-- each was heard again once someone forgot it (its generation); 0 for one never forgotten.
ALTER TABLE seen_devices ADD COLUMN generation INTEGER NOT NULL DEFAULT 0;
ALTER TABLE seen_infrastructure ADD COLUMN generation INTEGER NOT NULL DEFAULT 0;
-- The state document, and every revision's, kept the ids forgotten (#163) as a list. Each now says
-- which generation was forgotten: an object from id to generation, every one 0, since until now one
-- heard again took a new id and the forgotten one's row went.
UPDATE state SET document = json_set(document, '$.forgotten_devices',
    json((SELECT json_group_object(value, 0) FROM json_each(state.document, '$.forgotten_devices'))))
WHERE json_type(document, '$.forgotten_devices') = 'array';
UPDATE state SET document = json_set(document, '$.forgotten_infrastructure',
    json((SELECT json_group_object(value, 0) FROM json_each(state.document, '$.forgotten_infrastructure'))))
WHERE json_type(document, '$.forgotten_infrastructure') = 'array';
UPDATE revisions SET document = json_set(document, '$.forgotten_devices',
    json((SELECT json_group_object(value, 0) FROM json_each(revisions.document, '$.forgotten_devices'))))
WHERE json_type(document, '$.forgotten_devices') = 'array';
UPDATE revisions SET document = json_set(document, '$.forgotten_infrastructure',
    json((SELECT json_group_object(value, 0) FROM json_each(revisions.document, '$.forgotten_infrastructure'))))
WHERE json_type(document, '$.forgotten_infrastructure') = 'array';
