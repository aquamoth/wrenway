-- A revision the appliance makes by itself, such as the revert of a change nobody confirmed, has no
-- author: its account and via are null. SQLite can't drop NOT NULL from a column, so the table is
-- built again with the same rows and the same numbers. Renaming it keeps its place in
-- sqlite_sequence, so the next revision is numbered after the last one, as before.
CREATE TABLE revisions_new (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    -- When the change was applied: RFC 3339 text from the HAL's clock, never SQLite's own.
    made_at  TEXT NOT NULL,
    -- Who made it: the account, and the kind of client (web, agent or cli). Both null when the
    -- appliance made it by itself.
    account  TEXT,
    via      TEXT,
    summary  TEXT NOT NULL,
    document TEXT NOT NULL
);
INSERT INTO revisions_new (id, made_at, account, via, summary, document)
    SELECT id, made_at, account, via, summary, document FROM revisions;
DROP TABLE revisions;
ALTER TABLE revisions_new RENAME TO revisions;

-- The confirm window, while one is open: one row of its own, and none while no window is open. A
-- risky change opens it: the change is applied at once and saved as a revision, and every revision
-- after `reverts_to` (the last confirmed one) is pending. A confirm deletes the row and keeps them; a
-- revert saves the state of `reverts_to` as a new revision and deletes the row in one transaction.
-- A row still here when the core starts is reverted then, so the appliance always comes back in a
-- confirmed state.
CREATE TABLE confirm_window (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    reverts_to INTEGER NOT NULL REFERENCES revisions (id),
    -- When it reverts unless confirmed: RFC 3339 text from the HAL's clock.
    deadline   TEXT NOT NULL
);
