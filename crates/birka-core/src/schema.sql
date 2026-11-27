CREATE TABLE projects (
    id   BLOB PRIMARY KEY NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE
);

CREATE TABLE labels (
    project_id  BLOB NOT NULL REFERENCES projects(id),
    name_key    TEXT NOT NULL,
    name        TEXT NOT NULL,
    color       TEXT,
    description TEXT,
    PRIMARY KEY (project_id, name_key)
);

-- Bindings are local to this machine and are never replayed from events.
-- `repo` is the Git common directory and `path` the subtree inside it ('' for
-- the root). Outside a repository, `repo` is empty and `path` is absolute.
CREATE TABLE bindings (
    repo       BLOB NOT NULL,
    path       BLOB NOT NULL,
    project_id BLOB NOT NULL REFERENCES projects(id),
    PRIMARY KEY (repo, path)
);

CREATE TABLE issues (
    id         BLOB PRIMARY KEY NOT NULL,
    project_id BLOB NOT NULL REFERENCES projects(id),
    number     INTEGER NOT NULL CHECK (number > 0),
    title      TEXT NOT NULL,
    body       TEXT NOT NULL,
    author     TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    revision   INTEGER NOT NULL CHECK (revision > 0),
    close_reason TEXT CHECK (close_reason IN ('completed', 'not_planned')),
    closed_at    TEXT,
    assignee     TEXT,
    assignee_prefix_len INTEGER,
    claimed_at   TEXT,
    parent_id    BLOB REFERENCES issues(id),
    position     INTEGER,
    CHECK ((parent_id IS NULL) = (position IS NULL)),
    CHECK (position > 0),
    UNIQUE (project_id, number),
    UNIQUE (project_id, id)
);
CREATE INDEX children_by_position ON issues(parent_id, position);

CREATE TABLE issue_blockers (
    issue_id   BLOB NOT NULL REFERENCES issues(id),
    blocker_id BLOB NOT NULL REFERENCES issues(id),
    PRIMARY KEY (issue_id, blocker_id),
    CHECK (issue_id != blocker_id)
);

CREATE VIEW blocker_states AS
    SELECT edge.issue_id, b.id, b.number, b.close_reason IS NULL AS is_open
    FROM issue_blockers edge JOIN issues b ON b.id = edge.blocker_id;

CREATE TABLE issue_labels (
    project_id BLOB NOT NULL,
    issue_id   BLOB NOT NULL,
    name_key   TEXT NOT NULL,
    PRIMARY KEY (issue_id, name_key),
    FOREIGN KEY (project_id, issue_id) REFERENCES issues(project_id, id),
    FOREIGN KEY (project_id, name_key) REFERENCES labels(project_id, name_key)
        ON UPDATE CASCADE ON DELETE CASCADE
);
CREATE INDEX issue_labels_by_label ON issue_labels(project_id, name_key);

CREATE TABLE external_refs (
    issue_id BLOB NOT NULL REFERENCES issues(id),
    system   TEXT NOT NULL,
    key      TEXT NOT NULL,
    url      TEXT,
    -- Additional imported links can point to shared objects such as a remote blocker.
    related_only INTEGER NOT NULL DEFAULT 0 CHECK (related_only IN (0, 1)),
    PRIMARY KEY (issue_id, system, key)
);
CREATE INDEX external_refs_by_key ON external_refs(system, key, issue_id);

CREATE TABLE comments (
    position INTEGER PRIMARY KEY,
    id       BLOB NOT NULL UNIQUE,
    issue_id BLOB NOT NULL REFERENCES issues(id),
    author   TEXT NOT NULL,
    author_prefix_len INTEGER,
    at       TEXT NOT NULL,
    body     TEXT NOT NULL,
    standalone INTEGER NOT NULL CHECK (standalone IN (0, 1))
);
CREATE INDEX comments_by_issue ON comments(issue_id);

CREATE TABLE events (
    seq        INTEGER PRIMARY KEY,
    id         BLOB NOT NULL UNIQUE,
    project_id BLOB NOT NULL,
    -- StoreTime in event.rs: UTC with milliseconds. Projections copy it into every other time.
    at         TEXT NOT NULL CHECK (at GLOB '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]T[0-2][0-9]:[0-5][0-9]:[0-6][0-9].[0-9][0-9][0-9]Z'),
    actor      TEXT NOT NULL,
    actor_prefix_len INTEGER,
    payload    TEXT NOT NULL,
    -- Event::issue_id of the payload, so one Issue's history is read without decoding the log.
    issue_id   BLOB
);
-- Within each Project or Issue the index is ordered by rowid (the Store sequence).
CREATE INDEX events_by_project ON events(project_id);
CREATE INDEX events_by_issue ON events(issue_id) WHERE issue_id IS NOT NULL;
CREATE TRIGGER events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
