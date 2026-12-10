-- The access groups owners create (#222) are numbered 1, 2, … in the order they are made, and a
-- number is never used again once its group is deleted, not even after a rollback to before it was
-- made. This row keeps the highest number any state saved in this store gave a group; every save
-- raises it, and nothing lowers it. No row: none was ever made.
CREATE TABLE own_groups (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    last INTEGER NOT NULL
);
