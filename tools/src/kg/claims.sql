-- Only user-maintained data goes into this small, version-controlled file.
CREATE TABLE claims (
    page TEXT NOT NULL,
    field TEXT NOT NULL,
    relation TEXT NOT NULL,
    target TEXT NOT NULL,
    UNIQUE (page,field,relation,target)
) STRICT;
CREATE UNIQUE INDEX single_value ON claims(page,field)
    WHERE field IN ('project','task','issue','commit','parent','why');
CREATE TABLE services (
    id TEXT PRIMARY KEY, title TEXT NOT NULL, summary TEXT NOT NULL
) STRICT;
PRAGMA user_version=1;
