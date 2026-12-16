CREATE TABLE events (
    id           INTEGER PRIMARY KEY,
    event_key    TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
    observed_at  TEXT NOT NULL CHECK (
        strftime('%Y-%m-%dT%H:%M:%SZ', observed_at) IS observed_at
    ),
    source       TEXT NOT NULL CHECK (source IN ('github_pr','github_issue','linear_issue')),
    kind         TEXT NOT NULL CHECK (kind IN (
        'pr.merged','pr.closed','pr.approved','pr.changes_requested',
        'pr.checks_red','pr.checks_green','pr.review_requested',
        'issue.assigned','issue.state_changed','issue.done',
        'issue.unblocked','issue.priority_raised','issue.commented'
    )),
    subject_id   TEXT NOT NULL CHECK (length(subject_id) > 0),
    scope_id     TEXT,
    title        TEXT NOT NULL,
    url          TEXT NOT NULL,
    detail       TEXT NOT NULL,
    CHECK ((source = 'github_pr') = (kind GLOB 'pr.*'))
) STRICT;

CREATE INDEX events_recent  ON events(observed_at DESC, id DESC);
CREATE INDEX events_kind    ON events(kind, observed_at DESC, id DESC);
CREATE INDEX events_subject ON events(subject_id, observed_at DESC, id DESC);

CREATE TABLE event_issues (
    event_id  INTEGER NOT NULL REFERENCES events(id),
    issue_id  TEXT NOT NULL CHECK (length(issue_id) > 0),
    evidence  TEXT NOT NULL CHECK (evidence IN
        ('github_reference','linear_attachment','title','branch')),
    state     TEXT,
    PRIMARY KEY (event_id, issue_id)
) STRICT;

CREATE INDEX issue_events ON event_issues(issue_id, event_id);

CREATE TABLE watch_state (
    slot           INTEGER PRIMARY KEY CHECK (slot = 1),
    snapshot_json  TEXT NOT NULL CHECK (json_valid(snapshot_json)),
    watch_pending  INTEGER NOT NULL CHECK (watch_pending IN (0,1)),
    issues_pending INTEGER NOT NULL CHECK (issues_pending IN (0,1))
) STRICT;

CREATE TABLE pending_proposals (
    event_id  INTEGER PRIMARY KEY REFERENCES events(id),
    body      TEXT NOT NULL
) STRICT;

PRAGMA user_version = 1;
