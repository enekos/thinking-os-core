CREATE TABLE pending_proposals (
    event_id  INTEGER PRIMARY KEY REFERENCES events(id),
    body      TEXT NOT NULL
) STRICT;

PRAGMA user_version = 1;
