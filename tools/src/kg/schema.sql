-- A source can be empty, absent or older than the last build. Keep duplicates
-- and extraction order until the ontology resolves competing statements.
CREATE TABLE sources (
    name TEXT PRIMARY KEY,
    extracted_at TEXT NOT NULL
) STRICT;

CREATE TABLE raw_nodes (
    source TEXT NOT NULL REFERENCES sources(name) ON DELETE CASCADE,
    id TEXT NOT NULL, type TEXT NOT NULL, title TEXT NOT NULL, summary TEXT NOT NULL,
    status TEXT NOT NULL, state TEXT NOT NULL, updated TEXT NOT NULL,
    path TEXT NOT NULL, url TEXT NOT NULL
) STRICT;
CREATE INDEX raw_nodes_source ON raw_nodes(source);

CREATE TABLE raw_edges (
    source TEXT NOT NULL REFERENCES sources(name) ON DELETE CASCADE,
    src TEXT NOT NULL, rel TEXT NOT NULL, dst TEXT NOT NULL,
    since TEXT NOT NULL, prov TEXT NOT NULL, conf REAL NOT NULL, evidence TEXT NOT NULL
) STRICT;
CREATE INDEX raw_edges_source ON raw_edges(source);

CREATE TABLE nodes (
    id TEXT PRIMARY KEY, type TEXT NOT NULL, title TEXT NOT NULL, summary TEXT NOT NULL,
    status TEXT NOT NULL, state TEXT NOT NULL, updated TEXT NOT NULL,
    path TEXT NOT NULL, url TEXT NOT NULL
) STRICT;
CREATE INDEX nodes_type ON nodes(type, id);

CREATE TABLE edges (
    src TEXT NOT NULL REFERENCES nodes(id),
    rel TEXT NOT NULL,
    dst TEXT NOT NULL REFERENCES nodes(id),
    since TEXT NOT NULL, prov TEXT NOT NULL, conf REAL NOT NULL, evidence TEXT NOT NULL,
    PRIMARY KEY(src, rel, dst)
) STRICT;
CREATE INDEX inbound ON edges(dst, rel, src);
CREATE INDEX relations ON edges(rel, src, dst);

CREATE VIEW wiki_nodes AS SELECT * FROM nodes WHERE path GLOB '*.md' AND path NOT GLOB '/*';
CREATE VIEW wiki_edges AS SELECT * FROM edges WHERE prov IN ('page','legacy');

CREATE TABLE rejected (
    src TEXT NOT NULL, rel TEXT NOT NULL, dst TEXT NOT NULL,
    since TEXT NOT NULL, prov TEXT NOT NULL, conf REAL NOT NULL, evidence TEXT NOT NULL,
    reason TEXT NOT NULL
) STRICT;
CREATE TABLE exemplars_held (
    id TEXT PRIMARY KEY, project TEXT NOT NULL, reason TEXT NOT NULL
) STRICT;
CREATE TABLE publication (
    slot INTEGER PRIMARY KEY CHECK(slot=1), revision TEXT NOT NULL
) STRICT;
PRAGMA user_version = 1;
