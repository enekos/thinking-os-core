-- A capture or an older, unmarked checkbox can exist without an event.
CREATE TABLE proposals (
    id          INTEGER PRIMARY KEY,
    event_id    INTEGER UNIQUE REFERENCES events(id),
    day         TEXT NOT NULL CHECK (date(day) IS day),
    body        TEXT NOT NULL,
    done        INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0,1)),
    archived    INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0,1))
) STRICT;
CREATE INDEX proposals_by_day ON proposals(day DESC, id);
CREATE INDEX open_proposals ON proposals(day DESC, id) WHERE done=0 AND archived=0;

-- Preserve annotations, timeline lines and the exact pre-migration bytes.
CREATE TABLE inbox_imports (
    path        TEXT PRIMARY KEY,
    contents    BLOB NOT NULL
) STRICT;

PRAGMA user_version = 2;
