//! The SQLite metadata index: downloaded tracks, collections (albums/playlists) and the persisted
//! download queue.
use std::path::Path;

use dz_core::{AudioQuality, Id, Picture, Track};
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::error::{Error, Result};

pub(crate) const INDEX_FILE: &str = "index.sqlite3";

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE tracks (
    id INTEGER PRIMARY KEY,
    json TEXT NOT NULL,
    quality TEXT NOT NULL,
    size INTEGER NOT NULL,
    path TEXT NOT NULL,
    downloaded_at INTEGER NOT NULL,
    explicit INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE collections (
    kind TEXT NOT NULL,
    id INTEGER NOT NULL,
    title TEXT NOT NULL,
    picture TEXT NOT NULL,
    meta TEXT NOT NULL,
    quality TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    synced_at INTEGER NOT NULL,
    PRIMARY KEY (kind, id)
);
CREATE TABLE collection_tracks (
    kind TEXT NOT NULL,
    collection_id INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY (kind, collection_id, track_id),
    FOREIGN KEY (kind, collection_id) REFERENCES collections (kind, id) ON DELETE CASCADE
);
CREATE INDEX collection_tracks_by_track ON collection_tracks (track_id);
CREATE TABLE queue (
    track_id INTEGER PRIMARY KEY,
    seq INTEGER NOT NULL,
    json TEXT NOT NULL,
    quality TEXT NOT NULL,
    state TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    explicit INTEGER NOT NULL DEFAULT 0,
    est_bytes INTEGER NOT NULL DEFAULT 0
);
";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CollectionKind {
    Album,
    Playlist,
}

impl CollectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CollectionKind::Album => "album",
            CollectionKind::Playlist => "playlist",
        }
    }

    fn parse(s: &str) -> Result<Self> {
        match s {
            "album" => Ok(CollectionKind::Album),
            "playlist" => Ok(CollectionKind::Playlist),
            other => Err(Error::corrupt(format!(
                "unknown collection kind {other:?} in index"
            ))),
        }
    }
}

pub(crate) fn quality_str(q: AudioQuality) -> &'static str {
    q.api_format()
}

pub(crate) fn parse_quality(s: &str) -> Result<AudioQuality> {
    [
        AudioQuality::Mp3_128,
        AudioQuality::Mp3_320,
        AudioQuality::Flac,
    ]
    .into_iter()
    .find(|q| q.api_format() == s)
    .ok_or_else(|| Error::corrupt(format!("unknown quality {s:?} in index")))
}

pub(crate) struct TrackRow {
    pub track: Track,
    pub quality: AudioQuality,
    pub size: u64,
    /// Relative to the library root.
    pub path: String,
    pub downloaded_at: i64,
    pub explicit: bool,
}

pub(crate) struct CollectionRow {
    pub kind: CollectionKind,
    pub id: Id,
    pub title: String,
    pub picture: Picture,
    pub meta: String,
    pub quality: AudioQuality,
    pub created_at: i64,
    pub synced_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueState {
    Queued,
    Paused,
    Failed,
}

impl QueueState {
    fn as_str(self) -> &'static str {
        match self {
            QueueState::Queued => "queued",
            QueueState::Paused => "paused",
            QueueState::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "paused" => QueueState::Paused,
            "failed" => QueueState::Failed,
            _ => QueueState::Queued,
        }
    }
}

pub(crate) struct QueueRow {
    pub track: Track,
    pub quality: AudioQuality,
    pub seq: i64,
    pub state: QueueState,
    pub attempts: u32,
    pub error: Option<String>,
    pub explicit: bool,
    pub est_bytes: u64,
}

pub(crate) struct Index {
    conn: Connection,
}

fn track_row(row: &Row<'_>) -> Result<TrackRow> {
    let json: String = row.get("json")?;
    let quality: String = row.get("quality")?;
    Ok(TrackRow {
        track: serde_json::from_str(&json)?,
        quality: parse_quality(&quality)?,
        size: row.get::<_, i64>("size")? as u64,
        path: row.get("path")?,
        downloaded_at: row.get("downloaded_at")?,
        explicit: row.get::<_, i64>("explicit")? != 0,
    })
}

fn collection_row(row: &Row<'_>) -> Result<CollectionRow> {
    let kind: String = row.get("kind")?;
    let picture: String = row.get("picture")?;
    let quality: String = row.get("quality")?;
    Ok(CollectionRow {
        kind: CollectionKind::parse(&kind)?,
        id: row.get::<_, i64>("id")? as u64,
        title: row.get("title")?,
        picture: serde_json::from_str(&picture)?,
        meta: row.get("meta")?,
        quality: parse_quality(&quality)?,
        created_at: row.get("created_at")?,
        synced_at: row.get("synced_at")?,
    })
}

fn queue_row(row: &Row<'_>) -> Result<QueueRow> {
    let json: String = row.get("json")?;
    let quality: String = row.get("quality")?;
    let state: String = row.get("state")?;
    Ok(QueueRow {
        track: serde_json::from_str(&json)?,
        quality: parse_quality(&quality)?,
        seq: row.get("seq")?,
        state: QueueState::parse(&state),
        attempts: row.get::<_, i64>("attempts")? as u32,
        error: row.get("error")?,
        explicit: row.get::<_, i64>("explicit")? != 0,
        est_bytes: row.get::<_, i64>("est_bytes")? as u64,
    })
}

// SQLite integers are signed 64-bit; Deezer ids and sizes fit comfortably.
fn id_sql(id: Id) -> i64 {
    id as i64
}

impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => {
                conn.execute_batch(&format!(
                    "BEGIN; {SCHEMA} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
                ))?;
            }
            SCHEMA_VERSION => {}
            other => {
                return Err(Error::corrupt(format!(
                    "offline index has schema version {other}, this build supports {SCHEMA_VERSION}"
                )))
            }
        }
        Ok(Self { conn })
    }

    /// Runs `f` in a transaction; rolls back when it fails.
    pub fn transaction<T>(&self, f: impl FnOnce(&Index) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        // The connection is only borrowed immutably by `f`, which cannot nest transactions.
        let this: &Index = self;
        match f(this) {
            Ok(v) => {
                this.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = this.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Writes a consistent copy of the whole index to `dest` (which must not exist).
    pub fn copy_to(&self, dest: &Path) -> Result<()> {
        self.conn
            .execute("VACUUM INTO ?1", [dest.to_string_lossy().as_ref()])?;
        Ok(())
    }

    // ---- tracks ----

    pub fn upsert_track(&self, t: &TrackRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO tracks (id, json, quality, size, path, downloaded_at, explicit)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET json = ?2, quality = ?3, size = ?4, path = ?5,
                 downloaded_at = ?6, explicit = MAX(explicit, ?7)",
            params![
                id_sql(t.track.id),
                serde_json::to_string(&t.track)?,
                quality_str(t.quality),
                t.size as i64,
                t.path,
                t.downloaded_at,
                i64::from(t.explicit)
            ],
        )?;
        Ok(())
    }

    pub fn track(&self, id: Id) -> Result<Option<TrackRow>> {
        self.conn
            .query_row("SELECT * FROM tracks WHERE id = ?1", [id_sql(id)], |r| {
                Ok(track_row(r))
            })
            .optional()?
            .transpose()
    }

    pub fn tracks(&self) -> Result<Vec<TrackRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM tracks ORDER BY downloaded_at DESC, id")?;
        let rows = stmt.query_map([], |r| Ok(track_row(r)))?;
        rows.map(|r| r?).collect()
    }

    pub fn is_downloaded(&self, id: Id) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM tracks WHERE id = ?1", [id_sql(id)], |_| {
                Ok(())
            })
            .optional()?
            .is_some())
    }

    pub fn delete_track(&self, id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM tracks WHERE id = ?1", [id_sql(id)])?;
        Ok(())
    }

    pub fn set_explicit(&self, id: Id, explicit: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE tracks SET explicit = ?2 WHERE id = ?1",
            params![id_sql(id), i64::from(explicit)],
        )?;
        Ok(())
    }

    pub fn tracks_bytes(&self) -> Result<u64> {
        let n: i64 = self
            .conn
            .query_row("SELECT COALESCE(SUM(size), 0) FROM tracks", [], |r| {
                r.get(0)
            })?;
        Ok(n as u64)
    }

    /// Tracks nobody asked for directly and no collection holds any more.
    pub fn orphan_tracks(&self) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM tracks WHERE explicit = 0
             AND id NOT IN (SELECT track_id FROM collection_tracks)",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows
            .map(|r| r.map(|v| v as u64))
            .collect::<Result<_, _>>()?)
    }

    /// Whether some collection holds the track.
    pub fn is_referenced(&self, id: Id) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM collection_tracks WHERE track_id = ?1 LIMIT 1",
                [id_sql(id)],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    // ---- collections ----

    pub fn upsert_collection(&self, c: &CollectionRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO collections (kind, id, title, picture, meta, quality, created_at, synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(kind, id) DO UPDATE SET title = ?3, picture = ?4, meta = ?5,
                 quality = ?6, synced_at = ?8",
            params![
                c.kind.as_str(),
                id_sql(c.id),
                c.title,
                serde_json::to_string(&c.picture)?,
                c.meta,
                quality_str(c.quality),
                c.created_at,
                c.synced_at
            ],
        )?;
        Ok(())
    }

    pub fn collection(&self, kind: CollectionKind, id: Id) -> Result<Option<CollectionRow>> {
        self.conn
            .query_row(
                "SELECT * FROM collections WHERE kind = ?1 AND id = ?2",
                params![kind.as_str(), id_sql(id)],
                |r| Ok(collection_row(r)),
            )
            .optional()?
            .transpose()
    }

    pub fn collections(&self, kind: Option<CollectionKind>) -> Result<Vec<CollectionRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT * FROM collections WHERE (?1 IS NULL OR kind = ?1) ORDER BY created_at DESC, title",
        )?;
        let rows = stmt.query_map([kind.map(CollectionKind::as_str)], |r| {
            Ok(collection_row(r))
        })?;
        rows.map(|r| r?).collect()
    }

    pub fn delete_collection(&self, kind: CollectionKind, id: Id) -> Result<()> {
        self.conn.execute(
            "DELETE FROM collections WHERE kind = ?1 AND id = ?2",
            params![kind.as_str(), id_sql(id)],
        )?;
        Ok(())
    }

    /// Member track ids in collection order.
    pub fn members(&self, kind: CollectionKind, id: Id) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id FROM collection_tracks WHERE kind = ?1 AND collection_id = ?2 ORDER BY position",
        )?;
        let rows = stmt.query_map(params![kind.as_str(), id_sql(id)], |r| r.get::<_, i64>(0))?;
        Ok(rows
            .map(|r| r.map(|v| v as u64))
            .collect::<Result<_, _>>()?)
    }

    pub fn set_members(&self, kind: CollectionKind, id: Id, tracks: &[Id]) -> Result<()> {
        self.conn.execute(
            "DELETE FROM collection_tracks WHERE kind = ?1 AND collection_id = ?2",
            params![kind.as_str(), id_sql(id)],
        )?;
        let mut stmt = self.conn.prepare(
            "INSERT INTO collection_tracks (kind, collection_id, track_id, position) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (pos, t) in tracks.iter().enumerate() {
            stmt.execute(params![kind.as_str(), id_sql(id), id_sql(*t), pos as i64])?;
        }
        Ok(())
    }

    pub fn collections_of_track(&self, track: Id) -> Result<Vec<(CollectionKind, Id)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT kind, collection_id FROM collection_tracks WHERE track_id = ?1")?;
        let rows = stmt.query_map([id_sql(track)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        rows.map(|r| {
            let (k, id) = r?;
            Ok((CollectionKind::parse(&k)?, id as u64))
        })
        .collect()
    }

    /// (members, downloaded members, failed members) of a collection.
    pub fn collection_counts(&self, kind: CollectionKind, id: Id) -> Result<(usize, usize, usize)> {
        let n = |sql: &str| -> Result<usize> {
            let v: i64 = self
                .conn
                .query_row(sql, params![kind.as_str(), id_sql(id)], |r| r.get(0))?;
            Ok(v as usize)
        };
        Ok((
            n("SELECT COUNT(*) FROM collection_tracks WHERE kind = ?1 AND collection_id = ?2")?,
            n(
                "SELECT COUNT(*) FROM collection_tracks ct JOIN tracks t ON t.id = ct.track_id
               WHERE ct.kind = ?1 AND ct.collection_id = ?2",
            )?,
            n(
                "SELECT COUNT(*) FROM collection_tracks ct JOIN queue q ON q.track_id = ct.track_id
               WHERE ct.kind = ?1 AND ct.collection_id = ?2 AND q.state = 'failed'",
            )?,
        ))
    }

    pub fn collection_bytes(&self, kind: CollectionKind, id: Id) -> Result<u64> {
        let v: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(t.size), 0) FROM collection_tracks ct JOIN tracks t ON t.id = ct.track_id
             WHERE ct.kind = ?1 AND ct.collection_id = ?2",
            params![kind.as_str(), id_sql(id)],
            |r| r.get(0),
        )?;
        Ok(v as u64)
    }

    // ---- queue ----

    pub fn next_seq(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COALESCE(MAX(seq), 0) + 1 FROM queue", [], |r| {
                r.get(0)
            })?)
    }

    pub fn queue_insert(&self, q: &QueueRow) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO queue (track_id, seq, json, quality, state, attempts, error, explicit, est_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id_sql(q.track.id),
                q.seq,
                serde_json::to_string(&q.track)?,
                quality_str(q.quality),
                q.state.as_str(),
                q.attempts,
                q.error,
                i64::from(q.explicit),
                q.est_bytes as i64
            ],
        )?;
        Ok(())
    }

    pub fn queue_get(&self, id: Id) -> Result<Option<QueueRow>> {
        self.conn
            .query_row(
                "SELECT * FROM queue WHERE track_id = ?1",
                [id_sql(id)],
                |r| Ok(queue_row(r)),
            )
            .optional()?
            .transpose()
    }

    pub fn queue_all(&self) -> Result<Vec<QueueRow>> {
        let mut stmt = self.conn.prepare("SELECT * FROM queue ORDER BY seq")?;
        let rows = stmt.query_map([], |r| Ok(queue_row(r)))?;
        rows.map(|r| r?).collect()
    }

    pub fn queue_update(
        &self,
        id: Id,
        state: QueueState,
        attempts: u32,
        error: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE queue SET state = ?2, attempts = ?3, error = ?4 WHERE track_id = ?1",
            params![id_sql(id), state.as_str(), attempts, error],
        )?;
        Ok(())
    }

    pub fn queue_set_explicit(&self, id: Id) -> Result<()> {
        self.conn.execute(
            "UPDATE queue SET explicit = 1 WHERE track_id = ?1",
            [id_sql(id)],
        )?;
        Ok(())
    }

    pub fn queue_delete(&self, id: Id) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM queue WHERE track_id = ?1", [id_sql(id)])?
            > 0)
    }

    /// Estimated size of everything still to download (failed and paused entries excluded).
    pub fn queue_pending_bytes(&self) -> Result<u64> {
        let v: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(est_bytes), 0) FROM queue WHERE state = 'queued'",
            [],
            |r| r.get(0),
        )?;
        Ok(v as u64)
    }
}
