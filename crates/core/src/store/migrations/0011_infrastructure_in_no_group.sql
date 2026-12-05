-- A switch or an access point is in no access group any more (#179): one trusted is in the
-- Infrastructure network, one nobody trusted yet has Untrusted's rules, and the Black hole is a
-- state of its own. The state document, and every revision's, kept each one's access group under
-- `group`: one in the Black hole gets `black_hole`, and `group` goes from every one.
UPDATE state SET document = json_set(document, '$.infrastructure',
    json((SELECT json_group_object(key, CASE json_extract(value, '$.group')
            WHEN 'black_hole' THEN json_set(json_remove(value, '$.group'), '$.black_hole', json('true'))
            ELSE json_remove(value, '$.group') END)
        FROM json_each(state.document, '$.infrastructure'))))
WHERE json_type(document, '$.infrastructure') = 'object';
UPDATE revisions SET document = json_set(document, '$.infrastructure',
    json((SELECT json_group_object(key, CASE json_extract(value, '$.group')
            WHEN 'black_hole' THEN json_set(json_remove(value, '$.group'), '$.black_hole', json('true'))
            ELSE json_remove(value, '$.group') END)
        FROM json_each(revisions.document, '$.infrastructure'))))
WHERE json_type(document, '$.infrastructure') = 'object';
