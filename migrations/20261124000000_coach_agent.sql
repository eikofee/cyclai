-- Journal du coach : l'historique des messages du jour (`motd`, copie de chaque
-- note publiée) et les notes que l'agent se laisse d'un jour à l'autre (`memo`).
CREATE TABLE coach_journal (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    kind       TEXT NOT NULL CHECK (kind IN ('motd', 'memo')),
    text       TEXT NOT NULL,
    author     TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_coach_journal_created ON coach_journal(created_at);

-- Objectifs : courses et échéances que la planification doit viser.
CREATE TABLE events (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    date       TEXT NOT NULL,                              -- YYYY-MM-DD
    name       TEXT NOT NULL,
    kind       TEXT NOT NULL DEFAULT 'course',             -- course | cyclosportive | voyage | test | autre
    priority   TEXT NOT NULL DEFAULT 'B' CHECK (priority IN ('A', 'B', 'C')),
    notes      TEXT,
    source     TEXT NOT NULL DEFAULT 'manual',             -- manual | api
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_events_date ON events(date);

-- Propositions de FTP d'un agent ; seul l'utilisateur les applique (dashboard).
CREATE TABLE ftp_proposals (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    ftp_watts    INTEGER NOT NULL,
    previous_ftp INTEGER NOT NULL,
    rationale    TEXT NOT NULL,
    author       TEXT,
    status       TEXT NOT NULL DEFAULT 'proposed' CHECK (status IN ('proposed', 'accepted', 'rejected', 'superseded')),
    created_at   TEXT NOT NULL DEFAULT (datetime('now')),
    decided_at   TEXT
);
