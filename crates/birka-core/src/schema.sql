CREATE TABLE projects (
    id   BLOB PRIMARY KEY NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE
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
    claimed_at   TEXT,
    UNIQUE (project_id, number)
);

CREATE TABLE comments (
    position INTEGER PRIMARY KEY,
    id       BLOB NOT NULL UNIQUE,
    issue_id BLOB NOT NULL REFERENCES issues(id),
    author   TEXT NOT NULL,
    at       TEXT NOT NULL,
    body     TEXT NOT NULL,
    standalone INTEGER NOT NULL CHECK (standalone IN (0, 1))
);
CREATE INDEX comments_by_issue ON comments(issue_id);

CREATE TABLE events (
    seq        INTEGER PRIMARY KEY,
    id         BLOB NOT NULL UNIQUE,
    project_id BLOB NOT NULL,
    at         TEXT NOT NULL,
    actor      TEXT NOT NULL,
    payload    TEXT NOT NULL
);
-- Within each Project the index is ordered by rowid (the Store sequence).
CREATE INDEX events_by_project ON events(project_id);
CREATE TRIGGER events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
