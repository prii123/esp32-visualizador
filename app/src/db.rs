//! Registro de sesiones y mensajes en SQLite.

use rusqlite::{params, Connection, Result};

use crate::history::History;
use crate::link::Event;

pub struct SessionInfo {
    pub id: i64,
    pub started_at: String,
    pub port: String,
    pub events: i64,
}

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

    /// Ultimas sesiones que recibieron datos de pines.
    pub fn sessions(&self) -> Result<Vec<SessionInfo>> {
        let mut query = self.conn.prepare(
            "SELECT s.id, strftime('%d/%m %H:%M', s.started_at, 'localtime'), s.port, count(*)
             FROM sessions s
             JOIN events e ON e.session_id = s.id AND e.direction = 'rx' AND e.pin IS NOT NULL
             GROUP BY s.id ORDER BY s.id DESC LIMIT 50",
        )?;
        let rows = query.query_map([], |r| {
            Ok(SessionInfo { id: r.get(0)?, started_at: r.get(1)?, port: r.get(2)?, events: r.get(3)? })
        })?;
        rows.collect()
    }

    /// Reconstruye las senales de una sesion a partir de los mensajes guardados.
    pub fn history(&self, session: i64) -> Result<History> {
        let mut query = self.conn.prepare(
            "SELECT raw FROM events
             WHERE session_id = ?1 AND direction = 'rx' AND pin IS NOT NULL ORDER BY id",
        )?;
        let mut history = History::default();
        for raw in query.query_map(params![session], |r| r.get::<_, String>(0))? {
            if let Ok(Event::Pin { pin, mode, value, mv, freq, duty, t }) = serde_json::from_str(&raw?) {
                history.push(t, pin, &mode, value, mv, freq, duty);
            }
        }
        // En una sesion antigua el tiempo no sigue corriendo.
        history.stop_at_last();
        Ok(history)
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
