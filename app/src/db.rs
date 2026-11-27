//! Registro de sesiones y mensajes en SQLite.

use rusqlite::{params, Connection, Result};

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &str) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS sessions (
                 id         INTEGER PRIMARY KEY,
                 port       TEXT NOT NULL,
                 started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f', 'now'))
             );
             CREATE TABLE IF NOT EXISTS events (
                 id         INTEGER PRIMARY KEY,
                 session_id INTEGER NOT NULL REFERENCES sessions(id),
                 at         TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f', 'now')),
                 direction  TEXT NOT NULL CHECK (direction IN ('tx', 'rx')),
                 pin        INTEGER,
                 value      INTEGER,
                 raw        TEXT NOT NULL
             );",
        )?;
        Ok(Self { conn })
    }

    pub fn new_session(&self, port: &str) -> Result<i64> {
        self.conn
            .execute("INSERT INTO sessions (port) VALUES (?1)", params![port])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Guarda la linea tal cual y extrae pin y valor si los trae.
    pub fn log(&self, session: i64, direction: &str, raw: &str) -> Result<()> {
        let json: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO events (session_id, direction, pin, value, raw)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session, direction, json["pin"].as_i64(), json["value"].as_i64(), raw],
        )?;
        Ok(())
    }
}
