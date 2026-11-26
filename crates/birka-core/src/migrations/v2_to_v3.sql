ALTER TABLE issues RENAME TO issues_v2;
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
INSERT INTO issues (id, project_id, number, title, body, author, created_at, updated_at, revision)
    SELECT id, project_id, number, title, body, author, created_at, created_at, 1 FROM issues_v2;
DROP TABLE issues_v2;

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
