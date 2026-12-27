use std::{collections::HashSet, path::Path, time::SystemTime};

use arcdos_filesystem::{Entry, Kind};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Error, Result, faces, index, timestamp_parts};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Area {
    Files = 0,
    Trash = 1,
    Stage = 2,
    Uploads = 3,
}

impl Area {
    fn from_db(value: i64) -> rusqlite::Result<Self> {
        match value {
            0 => Ok(Self::Files),
            1 => Ok(Self::Trash),
            _ => Err(rusqlite::Error::IntegralValueOutOfRange(1, value)),
        }
    }

    fn indexed(self) -> bool {
        matches!(self, Self::Files | Self::Trash)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Location {
    pub area: Area,
    pub path: String,
}

impl Location {
    pub fn new(area: Area, path: impl Into<String>) -> Self {
        Self {
            area,
            path: path.into(),
        }
    }

    pub fn parent(&self) -> Self {
        Self::new(
            self.area,
            self.path.rsplit_once('/').map_or("", |(parent, _)| parent),
        )
    }

    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    pub fn child(&self, name: &str) -> Self {
        let path = if self.path.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.path)
        };
        Self::new(self.area, path)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Identity {
    dev: u64,
    ino: u64,
    birth: Option<(i64, i32)>,
    ctime: (i64, i64),
}

impl Identity {
    pub fn new(entry: &Entry) -> Self {
        Self {
            dev: entry.dev,
            ino: entry.ino,
            birth: entry.birth_time.map(timestamp_parts),
            ctime: (entry.ctime_sec, entry.ctime_nsec),
        }
    }

    pub fn matches(&self, entry: &Entry) -> bool {
        let actual = Self::new(entry);
        self.dev == actual.dev
            && self.ino == actual.ino
            && match (self.birth, actual.birth) {
                (Some(expected), Some(actual)) => expected == actual,
                (None, None) => self.ctime == actual.ctime,
                _ => false,
            }
    }

    pub fn matches_after_rename(&self, entry: &Entry) -> bool {
        let actual = Self::new(entry);
        self.dev == actual.dev && self.ino == actual.ino && self.birth == actual.birth
    }

    pub fn unchanged(&self, entry: &Entry) -> bool {
        self.matches(entry) && self.ctime == (entry.ctime_sec, entry.ctime_nsec)
    }
}

#[derive(Debug)]
pub(super) struct Record {
    pub id: String,
    pub location: Location,
    pub identity: Identity,
    pub origin: Option<Origin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Origin {
    pub parent_id: String,
    pub name: String,
    #[serde(default)]
    pub trashed_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) enum Action {
    Created = 1,
    Moved = 2,
    Copied = 3,
    Trashed = 4,
    Restored = 5,
    Uploaded = 6,
    Modified = 7,
    Removed = 8,
    VisibilityChanged = 9,
    // Private intent only. Both manual and automatic purges emit Removed.
    Purged = 10,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Intent {
    pub id: String,
    pub from: Location,
    pub to: Location,
    pub identity: Identity,
    pub action: Action,
    pub origin: Option<Origin>,
    pub upload_id: Option<String>,
    #[serde(default)]
    pub preserve_hidden: bool,
    #[serde(default)]
    pub preserve_processing: (bool, bool),
}

impl Intent {
    pub fn is_purge(&self) -> bool {
        matches!(self.action, Action::Removed | Action::Purged)
            && self.from.area == Area::Trash
            && self.to.area == Area::Stage
            && self.from.path == self.id
            && self.to.path.starts_with("purge-")
    }
}

pub(super) struct Change {
    pub sequence: u64,
    pub entry_id: String,
    pub kind: i32,
    pub seconds: i64,
    pub nanos: i32,
}

pub(super) struct Catalog(Connection);

// Shared by queries that page over entries using the alias `e`. Compare paths
// on component boundaries so hiding "photos" cannot hide "photos-backup".
pub(super) const VISIBLE_ENTRY: &str = "NOT EXISTS (SELECT 1 FROM entries h WHERE h.area=e.area
     AND (h.hidden OR h.trash_hidden)
     AND (h.path=e.path OR (e.path>=h.path||'/' AND e.path<h.path||'0')))";
pub(super) const HAS_HIDDEN_LIVE_ENTRIES: &str =
    "SELECT EXISTS(SELECT 1 FROM entries WHERE area=0 AND (hidden OR trash_hidden))";

const SCHEMA_V1: &str = r"
BEGIN;
CREATE TABLE entries (
    id TEXT PRIMARY KEY,
    area INTEGER NOT NULL CHECK (area IN (0, 1)),
    path TEXT NOT NULL,
    identity TEXT NOT NULL,
    origin TEXT,
    UNIQUE (area, path)
);
CREATE TABLE changes (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    entry_id TEXT NOT NULL,
    kind INTEGER NOT NULL,
    seconds INTEGER NOT NULL,
    nanos INTEGER NOT NULL
);
CREATE TABLE pending (
    slot INTEGER PRIMARY KEY CHECK (slot = 1),
    intent TEXT NOT NULL
);
CREATE TABLE published_uploads (
    upload_id TEXT PRIMARY KEY,
    entry_id TEXT NOT NULL
);
PRAGMA user_version=1;
COMMIT;
";

impl Catalog {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > 21 {
            return Err(Error::Inconsistent);
        }
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;",
        )?;
        if version == 0 {
            conn.execute_batch(SCHEMA_V1)?;
        }
        if version < 2 {
            conn.execute_batch(index::SCHEMA_V2)?;
        }
        if version < 3 {
            conn.execute_batch(index::SCHEMA_V3)?;
        }
        if version < 4 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE trash_retention (
                     entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
                     expires_at INTEGER NOT NULL
                 ) WITHOUT ROWID;
                 CREATE INDEX trash_retention_expiry ON trash_retention(expires_at);
                 CREATE TABLE purge_jobs (
                     stage_name TEXT PRIMARY KEY,
                     identity TEXT NOT NULL
                 ) WITHOUT ROWID;
                 INSERT INTO trash_retention
                   SELECT id, unixepoch()+2592000 FROM entries
                   WHERE area=1 AND path<>'' AND instr(path, '/')=0;
                 PRAGMA user_version=4;
                 COMMIT;",
            )?;
        }
        if version < 5 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE trash_retention ADD COLUMN retry_at INTEGER NOT NULL DEFAULT 0;
                 CREATE INDEX trash_retention_retry ON trash_retention(retry_at, expires_at, entry_id);
                 ALTER TABLE purge_jobs ADD COLUMN retry_at INTEGER NOT NULL DEFAULT 0;
                 CREATE INDEX purge_jobs_retry ON purge_jobs(retry_at, stage_name);
                 ALTER TABLE pending ADD COLUMN purge_rollback INTEGER NOT NULL DEFAULT 0;
                 PRAGMA user_version=5;
                 COMMIT;",
            )?;
        }
        if version < 6 {
            conn.execute_batch(index::SCHEMA_V6)?;
        }
        if version < 7 {
            conn.execute_batch(index::SCHEMA_V7)?;
        }
        if version < 8 {
            conn.execute_batch(index::SCHEMA_V8)?;
        }
        if version < 9 {
            conn.execute_batch(index::SCHEMA_V9)?;
        }
        if version < 10 {
            conn.execute_batch(faces::SCHEMA)?;
        }
        if version < 11 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE entries ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE entries ADD COLUMN trash_hidden INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE changes ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
                 CREATE INDEX entries_hidden ON entries(area, path) WHERE hidden OR trash_hidden;
                 CREATE INDEX changes_entry ON changes(entry_id);
                 CREATE INDEX changes_public_sequence ON changes(sequence) WHERE NOT hidden;
                 CREATE INDEX changes_visibility ON changes(sequence) WHERE kind=9;
                 PRAGMA user_version=11;
                 COMMIT;",
            )?;
        }
        if version < 12 {
            index::migrate_capture_dates(&conn)?;
        }
        if version < 13 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE search_state ADD COLUMN size_bytes INTEGER;
                 PRAGMA user_version=13;
                 COMMIT;",
            )?;
        }
        if version < 14 {
            if version == 13 {
                conn.execute_batch("PRAGMA secure_delete=ON;")?;
            }
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 DROP TABLE IF EXISTS thumbnails;
                 PRAGMA user_version=14;
                 COMMIT;",
            )?;
            if version == 13 {
                conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            }
        }
        if version < 15 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE photo_faces ADD COLUMN thumbnail BLOB NOT NULL DEFAULT X'';
                 ALTER TABLE photo_faces ADD COLUMN source_label TEXT NOT NULL DEFAULT '';
                 PRAGMA user_version=15;
                 COMMIT;",
            )?;
        }
        if version < 16 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE entries ADD COLUMN indexing_disabled INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE entries ADD COLUMN face_matching_disabled INTEGER NOT NULL DEFAULT 0;
                 CREATE INDEX entries_indexing_rules ON entries(area,path) WHERE indexing_disabled=1;
                 CREATE INDEX entries_face_rules ON entries(area,path) WHERE face_matching_disabled=1;
                 PRAGMA user_version=16;
                 COMMIT;",
            )?;
        }
        if version < 17 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE face_scan_failures (
                   entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
                   revision TEXT NOT NULL,
                   model TEXT NOT NULL
                 ) WITHOUT ROWID;
                 PRAGMA user_version=17;
                 COMMIT;",
            )?;
        }
        if version < 18 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE face_scans ADD COLUMN animal_types TEXT NOT NULL DEFAULT '[]';
                 PRAGMA user_version=18;
                 COMMIT;",
            )?;
        }
        if version < 19 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE image_captions (
                   entry_id TEXT NOT NULL UNIQUE REFERENCES entries(id) ON DELETE CASCADE,
                   revision TEXT NOT NULL,
                   model TEXT NOT NULL,
                   caption TEXT NOT NULL
                 );
                 CREATE VIRTUAL TABLE image_caption_search USING fts5(
                   caption, content='image_captions', tokenize='unicode61 remove_diacritics 2'
                 );
                 CREATE TRIGGER image_caption_insert AFTER INSERT ON image_captions BEGIN
                   INSERT INTO image_caption_search(rowid, caption) VALUES (new.rowid, new.caption);
                 END;
                 CREATE TRIGGER image_caption_update AFTER UPDATE ON image_captions BEGIN
                   INSERT INTO image_caption_search(image_caption_search, rowid, caption)
                     VALUES ('delete', old.rowid, old.caption);
                   INSERT INTO image_caption_search(rowid, caption) VALUES (new.rowid, new.caption);
                 END;
                 CREATE TRIGGER image_caption_delete AFTER DELETE ON image_captions BEGIN
                   INSERT INTO image_caption_search(image_caption_search, rowid, caption)
                     VALUES ('delete', old.rowid, old.caption);
                 END;
                 PRAGMA user_version=19;
                 COMMIT;",
            )?;
        }
        if version < 20 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE image_captions ADD COLUMN outcome INTEGER NOT NULL DEFAULT 0
                     CHECK(outcome IN (0, 1, 2));
                 DELETE FROM image_captions WHERE caption='';
                 PRAGMA user_version=20;
                 COMMIT;",
            )?;
        }
        if version < 21 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE photo_faces ADD COLUMN animal_type TEXT NOT NULL DEFAULT '';
                 PRAGMA user_version=21;
                 COMMIT;",
            )?;
        }
        Ok(Self(conn))
    }

    pub fn connection(&self) -> &Connection {
        &self.0
    }

    pub fn storage_file_types(&self, unlocked: bool) -> Result<Vec<(String, u64)>> {
        let sql = format!(
            "SELECT s.extension, SUM(CAST(s.size_bytes AS REAL)) AS bytes
             FROM search_state s JOIN entries e ON s.entry_id=e.id
             WHERE e.area=0 AND s.entry_kind=1 AND s.size_bytes>0 AND (?1 OR ({VISIBLE_ENTRY}))
             GROUP BY s.extension ORDER BY bytes DESC, s.extension LIMIT 127"
        );
        let mut query = self.0.prepare_cached(&sql)?;
        let rows = query.query_map([unlocked], |row| {
            Ok((row.get(0)?, row.get::<_, f64>(1)? as u64))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn explicitly_hidden(&self, id: &str) -> Result<bool> {
        Ok(self
            .0
            .query_row("SELECT hidden FROM entries WHERE id=?1", [id], |row| {
                row.get(0)
            })?)
    }

    pub fn location_hidden(&self, location: &Location) -> Result<bool> {
        location_hidden(&self.0, location)
    }

    pub fn has_hidden_descendant(&self, location: &Location) -> Result<bool> {
        has_hidden_descendant(&self.0, location)
    }

    pub fn has_hidden_live_entries(&self) -> Result<bool> {
        Ok(self
            .0
            .prepare_cached(HAS_HIDDEN_LIVE_ENTRIES)?
            .query_row([], |row| row.get(0))?)
    }

    pub fn hidden_children(&self, parent: &Location) -> Result<HashSet<String>> {
        let prefix = parent.child("").path;
        let mut query = self.0.prepare_cached(
            "SELECT substr(path,length(?2)+1) FROM entries
             WHERE area=?1 AND (hidden OR trash_hidden)
             AND (?2='' OR (path>=?2 AND path<?3))
             AND instr(substr(path,length(?2)+1), '/')=0",
        )?;
        let end = format!("{}0", parent.path);
        Ok(query
            .query_map(params![parent.area as i64, prefix, end], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn visibility_sequence(&self) -> Result<i64> {
        Ok(self
            .0
            .prepare_cached("SELECT coalesce(max(sequence),0) FROM changes WHERE kind=9")?
            .query_row([], |row| row.get(0))?)
    }

    pub fn set_entries_hidden(&self, ids: &[String], hidden: bool) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let mut changed = false;
        for id in ids {
            changed |= tx
                .prepare_cached("UPDATE entries SET hidden=?2 WHERE id=?1 AND hidden<>?2")?
                .execute(params![id, hidden])?
                != 0;
        }
        if changed {
            record_visibility_change(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn paths_after(&self, path: &str, limit: usize) -> Result<Vec<String>> {
        let mut statement = self.0.prepare_cached(
            "SELECT path FROM entries WHERE area=0 AND path>?1 ORDER BY path LIMIT ?2",
        )?;
        Ok(statement
            .query_map(params![path, limit as i64], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn remove_missing(&self, location: &Location) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        if let Some(record) = by_path(&tx, location)? {
            record_change(&tx, &record.id, Action::Removed)?;
        }
        delete_subtree(&tx, location)?;
        tx.commit()?;
        Ok(())
    }

    pub fn by_id(&self, id: &str) -> Result<Option<Record>> {
        let row = self
            .0
            .query_row(
                "SELECT id, area, path, identity, origin FROM entries WHERE id=?1",
                [id],
                decode_record,
            )
            .optional()?;
        row.transpose()
    }

    pub fn register(&self, location: &Location, entry: &Entry) -> Result<Record> {
        let tx = self.0.unchecked_transaction()?;
        let record = register(&tx, location, entry)?;
        tx.commit()?;
        Ok(record)
    }

    pub fn register_page(&self, entries: &[(Location, Entry)]) -> Result<Vec<Record>> {
        let tx = self.0.unchecked_transaction()?;
        let records = entries
            .iter()
            .map(|(location, entry)| register(&tx, location, entry))
            .collect::<Result<Vec<_>>>()?;
        tx.commit()?;
        Ok(records)
    }

    pub fn pending(&self) -> Result<Option<Intent>> {
        let value: Option<String> = self
            .0
            .query_row("SELECT intent FROM pending WHERE slot=1", [], |row| {
                row.get(0)
            })
            .optional()?;
        value
            .map(|text| serde_json::from_str(&text).map_err(Error::from))
            .transpose()
    }

    pub fn begin(&self, intent: &Intent) -> Result<()> {
        self.0.execute(
            "INSERT INTO pending (slot, intent) VALUES (1, ?1)",
            [serde_json::to_string(intent)?],
        )?;
        Ok(())
    }

    pub fn abort(&self) -> Result<()> {
        self.0.execute("DELETE FROM pending WHERE slot=1", [])?;
        Ok(())
    }

    pub fn purge_rollback(&self) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT purge_rollback FROM pending WHERE slot=1",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn begin_purge_rollback(&self) -> Result<()> {
        if self
            .0
            .execute("UPDATE pending SET purge_rollback=1 WHERE slot=1", [])?
            != 1
        {
            return Err(Error::Inconsistent);
        }
        Ok(())
    }

    pub fn finish_purge_rollback(&self, intent: &Intent, entry: &Entry) -> Result<()> {
        if !intent.is_purge() || !intent.identity.matches_after_rename(entry) {
            return Err(Error::Inconsistent);
        }
        let tx = self.0.unchecked_transaction()?;
        let rolling_back: bool = tx.query_row(
            "SELECT purge_rollback FROM pending WHERE slot=1",
            [],
            |row| row.get(0),
        )?;
        if !rolling_back {
            return Err(Error::Inconsistent);
        }
        let updated = tx.execute(
            "UPDATE entries SET identity=?1 WHERE id=?2 AND area=1 AND path=?3",
            params![
                serde_json::to_string(&Identity::new(entry))?,
                intent.id,
                intent.from.path
            ],
        )?;
        if updated != 1 {
            return Err(Error::Inconsistent);
        }
        tx.execute("DELETE FROM pending WHERE slot=1", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn finish(&self, intent: &Intent, entry: &Entry) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let source_hidden = location_hidden(&tx, &intent.from)?;
        if matches!(intent.action, Action::Removed | Action::Purged)
            && intent.to.area == Area::Stage
        {
            // Recheck the durable trash record and its purge authorization after staging.
            if !self.purge_allowed(intent, unix_seconds())? {
                return Err(Error::Conflict("rubbish-bin item has not expired"));
            }
            delete_subtree(&tx, &intent.from)?;
            tx.execute(
                "INSERT INTO purge_jobs (stage_name, identity) VALUES (?1, ?2)",
                params![
                    intent.to.path,
                    serde_json::to_string(&Identity::new(entry))?
                ],
            )?;
            record_change_with_visibility(&tx, &intent.id, Action::Removed, source_hidden)?;
            tx.execute("DELETE FROM pending WHERE slot=1", [])?;
            tx.commit()?;
            return Ok(());
        }
        let clear_hidden = matches!(intent.action, Action::Moved)
            && location_hidden(&tx, &intent.from.parent())?
            && !location_hidden(&tx, &intent.to.parent())?;
        delete_subtree(&tx, &intent.to)?;
        if intent.from.area.indexed() {
            tx.execute(
                "UPDATE entries SET area=?1, path=?2 || substr(path, length(?4)+1)
                 WHERE area=?3 AND (path=?4 OR (path>=?4||'/' AND path<?4||'0'))",
                params![
                    intent.to.area as i64,
                    intent.to.path,
                    intent.from.area as i64,
                    intent.from.path
                ],
            )?;
        }
        tx.execute(
            "INSERT INTO entries (id, area, path, identity, origin) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET area=excluded.area, path=excluded.path,
               identity=excluded.identity, origin=excluded.origin",
            params![
                intent.id,
                intent.to.area as i64,
                intent.to.path,
                serde_json::to_string(&Identity::new(entry))?,
                intent
                    .origin
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?
            ],
        )?;
        tx.execute(
            "UPDATE entries SET hidden=(hidden AND NOT ?2) OR ?4, trash_hidden=?3,
               indexing_disabled=indexing_disabled OR ?5,
               face_matching_disabled=face_matching_disabled OR ?6 WHERE id=?1",
            params![
                intent.id,
                clear_hidden,
                matches!(intent.action, Action::Trashed) && source_hidden,
                intent.preserve_hidden,
                intent.preserve_processing.0,
                intent.preserve_processing.1,
            ],
        )?;
        index::observe(&tx, &intent.id, &intent.to, entry)?;
        if matches!(intent.action, Action::Trashed) {
            let trashed_at = intent
                .origin
                .as_ref()
                .and_then(|origin| origin.trashed_at)
                .unwrap_or_else(unix_seconds);
            tx.execute(
                "INSERT INTO trash_retention (entry_id, expires_at) VALUES (?1, ?2)
                ON CONFLICT(entry_id) DO UPDATE SET expires_at=excluded.expires_at, retry_at=0",
                params![intent.id, trashed_at.saturating_add(30 * 24 * 60 * 60)],
            )?;
        } else if intent.to.area == Area::Files {
            tx.execute(
                "DELETE FROM trash_retention WHERE entry_id=?1",
                [&intent.id],
            )?;
        }
        let target_hidden = location_hidden(&tx, &intent.to)?;
        record_change_with_visibility(&tx, &intent.id, intent.action, target_hidden)?;
        if intent.from.area.indexed() && source_hidden != target_hidden {
            record_visibility_change(&tx)?;
        }
        if let Some(upload) = &intent.upload_id {
            tx.execute(
                "INSERT INTO published_uploads VALUES (?1, ?2)",
                params![upload, intent.id],
            )?;
        }
        tx.execute("DELETE FROM pending WHERE slot=1", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn published(&self, upload_id: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT entry_id FROM published_uploads WHERE upload_id=?1",
                [upload_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn changes(&self, after: u64, limit: usize, unlocked: bool) -> Result<Vec<Change>> {
        let after = i64::try_from(after).map_err(|_| Error::Invalid("invalid change sequence"))?;
        let mut query = if unlocked {
            self.0.prepare_cached(
                "SELECT sequence, entry_id, kind, seconds, nanos FROM changes
                 WHERE sequence>?1 ORDER BY sequence LIMIT ?2",
            )?
        } else {
            self.0.prepare_cached(&format!(
                "SELECT c.sequence, c.entry_id, c.kind, c.seconds, c.nanos
                 FROM changes c LEFT JOIN entries e ON e.id=c.entry_id
                 WHERE c.sequence>?1 AND NOT c.hidden AND ({VISIBLE_ENTRY})
                 ORDER BY c.sequence LIMIT ?2",
            ))?
        };
        let rows = query.query_map(params![after, limit as i64], |row| {
            let sequence: i64 = row.get(0)?;
            Ok(Change {
                sequence: u64::try_from(sequence)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, sequence))?,
                entry_id: row.get(1)?,
                kind: row.get(2)?,
                seconds: row.get(3)?,
                nanos: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn expired_trash(&self, now: i64, limit: usize) -> Result<Vec<Record>> {
        let mut query = self.0.prepare_cached(
            "SELECT e.id, e.area, e.path, e.identity, e.origin
             FROM trash_retention t JOIN entries e ON e.id=t.entry_id
             WHERE t.expires_at<=?1 AND t.retry_at<=?1 AND e.area=1 AND e.path=e.id
             ORDER BY t.retry_at, t.expires_at, e.id LIMIT ?2",
        )?;
        query
            .query_map(params![now, limit as i64], decode_record)?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .collect()
    }

    pub fn retry_trash(&self, id: &str, retry_at: i64) -> Result<()> {
        self.0.execute(
            "UPDATE trash_retention SET retry_at=?2 WHERE entry_id=?1",
            params![id, retry_at],
        )?;
        Ok(())
    }

    pub fn purge_jobs(&self, now: i64, limit: usize) -> Result<Vec<(String, Identity)>> {
        let mut query = self.0.prepare_cached(
            "SELECT stage_name, identity FROM purge_jobs WHERE retry_at<=?1
             ORDER BY retry_at, stage_name LIMIT ?2",
        )?;
        let rows = query
            .query_map(params![now, limit as i64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(name, identity)| Ok((name, serde_json::from_str(&identity)?)))
            .collect()
    }

    pub fn retry_purge(&self, name: &str, retry_at: i64) -> Result<()> {
        self.0.execute(
            "UPDATE purge_jobs SET retry_at=?2 WHERE stage_name=?1",
            params![name, retry_at],
        )?;
        Ok(())
    }

    pub fn has_purge_job(&self, name: &str) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM purge_jobs WHERE stage_name=?1)",
            [name],
            |row| row.get(0),
        )?)
    }

    pub fn finish_purge(&self, name: &str) -> Result<()> {
        self.0
            .execute("DELETE FROM purge_jobs WHERE stage_name=?1", [name])?;
        Ok(())
    }

    // Both the pre-rename and post-rename transactions call this deadline guard.
    // A move into private staging alone does not authorize permanent deletion.
    pub fn purge_allowed(&self, intent: &Intent, now: i64) -> Result<bool> {
        if !intent.is_purge() {
            return Ok(false);
        }
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM entries e JOIN trash_retention t ON t.entry_id=e.id
             WHERE e.id=?1 AND e.area=1 AND e.path=?2 AND (?4 OR t.expires_at<=?3))",
            params![
                intent.id,
                intent.from.path,
                now,
                matches!(intent.action, Action::Purged)
            ],
            |row| row.get(0),
        )?)
    }

    pub fn begin_purge(&self, intent: &Intent, now: i64) -> Result<bool> {
        let tx = self.0.unchecked_transaction()?;
        if !self.purge_allowed(intent, now)? {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO pending (slot, intent) VALUES (1, ?1)",
            [serde_json::to_string(intent)?],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

pub(super) fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}

fn by_path(conn: &Connection, location: &Location) -> Result<Option<Record>> {
    conn.query_row(
        "SELECT id, area, path, identity, origin FROM entries WHERE area=?1 AND path=?2",
        params![location.area as i64, location.path],
        decode_record,
    )
    .optional()?
    .transpose()
}

pub(super) fn record_change(conn: &Connection, id: &str, action: Action) -> Result<()> {
    let hidden = conn
        .prepare_cached(&format!(
            "SELECT NOT ({VISIBLE_ENTRY}) FROM entries e WHERE e.id=?1"
        ))?
        .query_row([id], |row| row.get::<_, bool>(0))
        .optional()?
        .unwrap_or(false);
    record_change_with_visibility(conn, id, action, hidden)
}

fn record_change_with_visibility(
    conn: &Connection,
    id: &str,
    action: Action,
    hidden: bool,
) -> Result<()> {
    let (seconds, nanos) = timestamp_parts(SystemTime::now());
    conn.execute(
        "INSERT INTO changes (entry_id, kind, seconds, nanos, hidden) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, action as i64, seconds, nanos, hidden],
    )?;
    Ok(())
}

fn record_visibility_change(conn: &Connection) -> Result<()> {
    if let Some(root) = by_path(conn, &Location::new(Area::Files, ""))? {
        record_change_with_visibility(conn, &root.id, Action::VisibilityChanged, false)?;
    }
    Ok(())
}

fn location_hidden(conn: &Connection, location: &Location) -> Result<bool> {
    if !location.area.indexed() {
        return Ok(false);
    }
    let mut query = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM entries WHERE area=?1 AND path=?2
         AND (hidden OR trash_hidden))",
    )?;
    let mut path = location.path.as_str();
    while !path.is_empty() {
        if query.query_row(params![location.area as i64, path], |row| row.get(0))? {
            return Ok(true);
        }
        path = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    }
    Ok(false)
}

fn has_hidden_descendant(conn: &Connection, location: &Location) -> Result<bool> {
    if !location.area.indexed() {
        return Ok(false);
    }
    if location.path.is_empty() {
        return Ok(conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM entries WHERE area=?1 AND (hidden OR trash_hidden))",
            )?
            .query_row([location.area as i64], |row| row.get(0))?);
    }
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM entries WHERE area=?1 AND (hidden OR trash_hidden)
             AND path>=?2||'/' AND path<?2||'0')",
        )?
        .query_row(params![location.area as i64, location.path], |row| {
            row.get(0)
        })?)
}

fn register(conn: &Connection, location: &Location, entry: &Entry) -> Result<Record> {
    let mut hidden = false;
    let mut processing_disabled = (false, false);
    if let Some(record) = by_path(conn, location)? {
        if record.identity.matches(entry) {
            if index::observe(conn, &record.id, location, entry)? && entry.kind == Kind::File {
                record_change(conn, &record.id, Action::Modified)?;
            }
            return Ok(record);
        }
        if location.area == Area::Trash {
            return Err(Error::Inconsistent);
        }
        if !location.path.is_empty() {
            record_change(conn, &record.id, Action::Removed)?;
        }
        (hidden, processing_disabled.0, processing_disabled.1) = conn.query_row(
            "SELECT hidden, indexing_disabled, face_matching_disabled FROM entries WHERE id=?1",
            [&record.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if location_hidden(conn, location)? {
            conn.execute(
                "UPDATE changes SET hidden=1 WHERE entry_id=?1",
                [&record.id],
            )?;
        }
        conn.execute(
            "DELETE FROM entries WHERE area=?1 AND path=?2",
            params![location.area as i64, location.path],
        )?;
    } else if location.area == Area::Trash && !location.path.contains('/') {
        return Err(Error::Inconsistent);
    }
    let record = Record {
        id: Uuid::new_v4().to_string(),
        location: location.clone(),
        identity: Identity::new(entry),
        origin: None,
    };
    conn.execute(
        "INSERT INTO entries (id, area, path, identity, hidden, indexing_disabled, face_matching_disabled) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            record.id,
            location.area as i64,
            location.path,
            serde_json::to_string(&record.identity)?,
            hidden,
            processing_disabled.0,
            processing_disabled.1,
        ],
    )?;
    if location.area == Area::Files && !location.path.is_empty() {
        index::observe(conn, &record.id, location, entry)?;
        record_change(conn, &record.id, Action::Created)?;
    }
    Ok(record)
}

fn delete_subtree(conn: &Connection, location: &Location) -> Result<()> {
    if location_hidden(conn, location)? || has_hidden_descendant(conn, location)? {
        conn.prepare_cached(&format!(
            "UPDATE changes SET hidden=1 WHERE entry_id IN (
               SELECT e.id FROM entries e WHERE e.area=?1
               AND (?2='' OR e.path=?2 OR (e.path>=?2||'/' AND e.path<?2||'0'))
               AND NOT ({VISIBLE_ENTRY})
             )",
        ))?
        .execute(params![location.area as i64, location.path])?;
    }
    if location.path.is_empty() {
        conn.execute("DELETE FROM entries WHERE area=?1", [location.area as i64])?;
    } else {
        conn.execute(
            "DELETE FROM entries WHERE area=?1 AND (path=?2 OR (path>=?2||'/' AND path<?2||'0'))",
            params![location.area as i64, location.path],
        )?;
    }
    Ok(())
}

fn decode_record(row: &Row<'_>) -> rusqlite::Result<Result<Record>> {
    let id: String = row.get(0)?;
    let area = Area::from_db(row.get(1)?)?;
    let path: String = row.get(2)?;
    let identity: String = row.get(3)?;
    let origin: Option<String> = row.get(4)?;
    Ok((|| {
        Ok(Record {
            id,
            location: Location { area, path },
            identity: serde_json::from_str(&identity)?,
            origin: origin.map(|json| serde_json::from_str(&json)).transpose()?,
        })
    })())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcdos_filesystem::Root;

    #[test]
    fn purge_deadline_guard_rejects_live_items_and_preexpiry_staging() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("fixture"), "synthetic").unwrap();
        let entry = Root::open(directory.path())
            .unwrap()
            .metadata("fixture")
            .unwrap();
        let catalog = Catalog::open(Path::new(":memory:")).unwrap();
        catalog
            .connection()
            .execute_batch(
                "INSERT INTO entries (id, area, path, identity, origin)
                 VALUES ('fixture', 1, 'fixture', '{}', '{}');
             INSERT INTO trash_retention (entry_id, expires_at) VALUES ('fixture', 100);",
            )
            .unwrap();
        let mut intent = Intent {
            id: "fixture".into(),
            from: Location::new(Area::Trash, "fixture"),
            to: Location::new(Area::Stage, "purge-fixture"),
            identity: Identity::new(&entry),
            action: Action::Removed,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        assert!(!catalog.purge_allowed(&intent, 99).unwrap());
        assert!(catalog.purge_allowed(&intent, 100).unwrap());
        assert!(catalog.purge_allowed(&intent, 101).unwrap());
        intent.from.area = Area::Files;
        assert!(!catalog.purge_allowed(&intent, 101).unwrap());
        intent.from.area = Area::Trash;
        catalog
            .connection()
            .execute("UPDATE entries SET area=0", [])
            .unwrap();
        assert!(!catalog.purge_allowed(&intent, 101).unwrap());
    }

    #[test]
    fn legacy_trash_receives_one_persisted_thirty_day_grace_period() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute_batch(index::SCHEMA_V2).unwrap();
        conn.execute_batch(index::SCHEMA_V3).unwrap();
        conn.execute(
            "INSERT INTO entries VALUES ('legacy', 1, 'legacy', '{}', ?1)",
            [r#"{"parent_id":"parent","name":"old.txt"}"#],
        )
        .unwrap();
        drop(conn);
        let now = unix_seconds();
        let catalog = Catalog::open(&path).unwrap();
        let expires: i64 = catalog
            .connection()
            .query_row("SELECT expires_at FROM trash_retention", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!((now + 30 * 24 * 60 * 60..=unix_seconds() + 30 * 24 * 60 * 60).contains(&expires));
        drop(catalog);
        let catalog = Catalog::open(&path).unwrap();
        assert_eq!(
            catalog
                .connection()
                .query_row("SELECT expires_at FROM trash_retention", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            expires
        );
    }

    #[test]
    fn retention_retry_migration_preserves_v4_deadlines_jobs_and_pending_intents() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.db");
        std::fs::write(directory.path().join("fixture"), "synthetic").unwrap();
        let entry = Root::open(directory.path())
            .unwrap()
            .metadata("fixture")
            .unwrap();
        let identity = serde_json::to_string(&Identity::new(&entry)).unwrap();
        let intent = Intent {
            id: "legacy".into(),
            from: Location::new(Area::Trash, "legacy"),
            to: Location::new(Area::Stage, "purge-pending"),
            identity: Identity::new(&entry),
            action: Action::Removed,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute_batch(index::SCHEMA_V2).unwrap();
        conn.execute_batch(index::SCHEMA_V3).unwrap();
        conn.execute_batch(
            "CREATE TABLE trash_retention (
                 entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
                 expires_at INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE INDEX trash_retention_expiry ON trash_retention(expires_at);
             CREATE TABLE purge_jobs (
                 stage_name TEXT PRIMARY KEY,
                 identity TEXT NOT NULL
             ) WITHOUT ROWID;
             PRAGMA user_version=4;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO entries VALUES ('legacy', 1, 'legacy', ?1, NULL)",
            [&identity],
        )
        .unwrap();
        conn.execute("INSERT INTO trash_retention VALUES ('legacy', 100)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO purge_jobs VALUES ('purge-existing', ?1)",
            [&identity],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO pending VALUES (1, ?1)",
            [serde_json::to_string(&intent).unwrap()],
        )
        .unwrap();
        drop(conn);

        let catalog = Catalog::open(&path).unwrap();
        assert_eq!(catalog.expired_trash(100, 8).unwrap()[0].id, "legacy");
        assert_eq!(catalog.purge_jobs(100, 8).unwrap()[0].0, "purge-existing");
        assert_eq!(catalog.pending().unwrap().unwrap().id, "legacy");
        assert!(!catalog.purge_rollback().unwrap());
        catalog.retry_trash("legacy", 160).unwrap();
        catalog.retry_purge("purge-existing", 160).unwrap();
        drop(catalog);

        let catalog = Catalog::open(&path).unwrap();
        assert!(catalog.expired_trash(159, 8).unwrap().is_empty());
        assert!(catalog.purge_jobs(159, 8).unwrap().is_empty());
        assert_eq!(catalog.expired_trash(160, 8).unwrap()[0].id, "legacy");
        assert_eq!(catalog.purge_jobs(160, 8).unwrap()[0].0, "purge-existing");
        assert_eq!(
            catalog
                .connection()
                .query_row("SELECT expires_at FROM trash_retention", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            100
        );
    }

    #[test]
    fn retention_due_retries_stay_behind_items_that_have_not_failed() {
        let catalog = Catalog::open(Path::new(":memory:")).unwrap();
        let identity = serde_json::to_string(&Identity {
            dev: 1,
            ino: 1,
            birth: None,
            ctime: (0, 0),
        })
        .unwrap();
        for (id, deadline, retry_at) in [("blocked", 1, 100), ("healthy", 2, 0)] {
            catalog
                .connection()
                .execute(
                    "INSERT INTO entries (id, area, path, identity) VALUES (?1, 1, ?1, ?2)",
                    params![id, identity],
                )
                .unwrap();
            catalog
                .connection()
                .execute(
                    "INSERT INTO trash_retention (entry_id, expires_at, retry_at) VALUES (?1, ?2, ?3)",
                    params![id, deadline, retry_at],
                )
                .unwrap();
        }
        assert_eq!(catalog.expired_trash(100, 1).unwrap()[0].id, "healthy");
    }

    #[test]
    fn retention_rollback_atomically_refreshes_identity_without_birth_times() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("fixture"), "synthetic").unwrap();
        let mut original = Root::open(directory.path())
            .unwrap()
            .metadata("fixture")
            .unwrap();
        // Model metadata from a filesystem without birth-time support, with
        // ctime changed by the staging and rollback renames.
        original.birth_time = None;
        original.ctime_sec = 10;
        let mut restored = original.clone();
        restored.ctime_sec = 20;
        let intent = Intent {
            id: "fixture".into(),
            from: Location::new(Area::Trash, "fixture"),
            to: Location::new(Area::Stage, "purge-fixture"),
            identity: Identity::new(&original),
            action: Action::Removed,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        let catalog = Catalog::open(Path::new(":memory:")).unwrap();
        catalog
            .connection()
            .execute(
                "INSERT INTO entries (id, area, path, identity) VALUES ('fixture', 1, 'fixture', ?1)",
                [serde_json::to_string(&intent.identity).unwrap()],
            )
            .unwrap();
        catalog
            .connection()
            .execute(
                "INSERT INTO trash_retention (entry_id, expires_at) VALUES ('fixture', 100)",
                [],
            )
            .unwrap();
        catalog.begin(&intent).unwrap();
        catalog.begin_purge_rollback().unwrap();
        catalog
            .connection()
            .execute_batch(
                "CREATE TEMP TRIGGER fail_rollback BEFORE DELETE ON pending
                 BEGIN SELECT RAISE(ABORT, 'synthetic rollback failure'); END;",
            )
            .unwrap();
        assert!(matches!(
            catalog.finish_purge_rollback(&intent, &restored),
            Err(Error::Catalog(_))
        ));
        assert!(
            catalog
                .by_id("fixture")
                .unwrap()
                .unwrap()
                .identity
                .matches(&original)
        );
        assert!(catalog.pending().unwrap().is_some());
        assert!(catalog.purge_rollback().unwrap());
        catalog
            .connection()
            .execute_batch("DROP TRIGGER fail_rollback")
            .unwrap();

        catalog.finish_purge_rollback(&intent, &restored).unwrap();
        let record = catalog.by_id("fixture").unwrap().unwrap();
        assert!(record.identity.matches(&restored));
        assert!(!record.identity.matches(&original));
        assert!(catalog.pending().unwrap().is_none());
        assert_eq!(catalog.expired_trash(100, 8).unwrap()[0].id, "fixture");
    }

    #[test]
    fn extraction_migration_preserves_existing_keyword_content_tags_and_ids() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("metadata.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute_batch(index::SCHEMA_V2).unwrap();
        conn.execute_batch(
            "INSERT INTO entries (id, area, path, identity) VALUES ('legacy', 0, 'report.pdf', '{}');
             INSERT INTO search_state (document_id, entry_id, revision, indexed_revision, indexed_path)
               VALUES (7, 'legacy', 'revision', 'revision', 'report.pdf');
             INSERT INTO file_search (rowid, name, path, tags, content, metadata)
               VALUES (7, 'report.pdf', 'report.pdf', 'archive', 'cedarharbor', 'file pdf');
             INSERT INTO file_tags VALUES ('legacy', 'archive');",
        ).unwrap();
        drop(conn);

        let catalog = Catalog::open(&db).unwrap();
        let conn = catalog.connection();
        assert_eq!(index::tags(conn, "legacy").unwrap(), ["archive"]);
        assert_eq!(
            index::candidates(
                conn,
                "cedarharbor",
                &index::SearchFilter::default(),
                1,
                true
            )
            .unwrap()[0]
                .id,
            "legacy"
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM extracted_passages", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        index::schedule_extraction(conn).unwrap();
        assert_eq!(index::jobs(conn, 1).unwrap()[0].id, "legacy");
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
                .unwrap(),
            21
        );
    }

    #[test]
    fn client_thumbnail_migration_removes_server_frames_and_preserves_storage_totals() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("metadata.db");
        let catalog = Catalog::open(&db).unwrap();
        catalog
            .connection()
            .execute_batch(
                "DROP TABLE image_captions;
                 DROP TABLE image_caption_search;
                 ALTER TABLE photo_faces DROP COLUMN animal_type;
                 ALTER TABLE photo_faces DROP COLUMN thumbnail;
                 ALTER TABLE photo_faces DROP COLUMN source_label;
                 CREATE TABLE thumbnails (cache_key TEXT NOT NULL UNIQUE, image BLOB NOT NULL);
             INSERT INTO thumbnails VALUES ('synthetic-frame', X'010203');
             INSERT INTO entries (id, area, path, identity) VALUES ('fixture', 0, 'old.jpg', '{}');
             INSERT INTO search_state (entry_id, revision, entry_kind, extension, size_bytes)
                VALUES ('fixture', 'rev', 1, 'jpg', 256);
             ALTER TABLE face_scans DROP COLUMN animal_types;
             DROP TABLE face_scan_failures;
                 DROP INDEX entries_indexing_rules;
                 DROP INDEX entries_face_rules;
                 ALTER TABLE entries DROP COLUMN indexing_disabled;
                 ALTER TABLE entries DROP COLUMN face_matching_disabled;
                 PRAGMA user_version=13;",
            )
            .unwrap();
        drop(catalog);

        let catalog = Catalog::open(&db).unwrap();
        let table_exists: bool = catalog
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='thumbnails')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!table_exists);
        assert_eq!(
            catalog.storage_file_types(false).unwrap(),
            [("jpg".into(), 256)]
        );
    }

    #[test]
    fn face_crop_migration_preserves_existing_groups_and_corrections() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("metadata.db");
        let catalog = Catalog::open(&db).unwrap();
        catalog.connection().execute_batch(
            "DROP TABLE image_captions;
             DROP TABLE image_caption_search;
             INSERT INTO entries (id, area, path, identity) VALUES ('source', 0, 'old.jpg', '{}');
             INSERT INTO face_groups (id, name) VALUES ('person', 'Maya');
             INSERT INTO photo_faces (id, entry_id, revision, model, group_id, left, top, right, bottom, embedding, manual)
               VALUES ('face', 'source', 'rev', 'model', 'person', .1, .1, .4, .4, X'00', 1);
             ALTER TABLE photo_faces DROP COLUMN animal_type;
                 ALTER TABLE photo_faces DROP COLUMN thumbnail;
             ALTER TABLE photo_faces DROP COLUMN source_label;
             ALTER TABLE face_scans DROP COLUMN animal_types;
             DROP TABLE face_scan_failures;
                 DROP INDEX entries_indexing_rules;
                 DROP INDEX entries_face_rules;
                 ALTER TABLE entries DROP COLUMN indexing_disabled;
                 ALTER TABLE entries DROP COLUMN face_matching_disabled;
                 PRAGMA user_version=14;"
        ).unwrap();
        drop(catalog);
        let catalog = Catalog::open(&db).unwrap();
        let faces = faces::list(catalog.connection(), "source", "rev").unwrap();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].id, "face");
        assert_eq!(faces[0].name, "Maya");
        assert!(faces[0].manual);
        assert!(faces[0].thumbnail.is_empty());
        assert!(faces[0].source_label.is_empty());
        drop(catalog);
        assert!(Catalog::open(&db).is_ok());
    }

    #[test]
    fn face_failure_migration_preserves_completed_scans_and_processing_rules() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.db");
        let catalog = Catalog::open(&path).unwrap();
        catalog
            .connection()
            .execute_batch(
                "DROP TABLE image_captions;
             DROP TABLE image_caption_search;
             INSERT INTO entries (id, area, path, identity, face_matching_disabled)
               VALUES ('fixture', 0, 'photo.jpg', '{}', 1);
             INSERT INTO face_scans (entry_id, revision, model, digest) VALUES ('fixture', 'revision', 'model', X'01');
             ALTER TABLE photo_faces DROP COLUMN animal_type;
             ALTER TABLE face_scans DROP COLUMN animal_types;
             DROP TABLE face_scan_failures;
             PRAGMA user_version=16;",
            )
            .unwrap();
        drop(catalog);
        let catalog = Catalog::open(&path).unwrap();
        assert_eq!(
            catalog
                .connection()
                .query_row("SELECT count(*) FROM face_scans", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            catalog
                .connection()
                .query_row("SELECT count(*) FROM face_scan_failures", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert!(
            super::super::processing::explicit(catalog.connection(), "fixture")
                .unwrap()
                .1
        );
        drop(catalog);
        assert!(Catalog::open(&path).is_ok());
    }

    #[test]
    fn capture_date_migration_requeues_existing_media_and_leaves_existing_content() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("metadata.db");
        let catalog = Catalog::open(&db).unwrap();
        catalog
            .connection()
            .execute_batch(
                "DROP TABLE image_captions;
                 DROP TABLE image_caption_search;
                 ALTER TABLE photo_faces DROP COLUMN animal_type;
                 ALTER TABLE photo_faces DROP COLUMN thumbnail;
                 ALTER TABLE photo_faces DROP COLUMN source_label;
                 ALTER TABLE search_state DROP COLUMN capture_date;
                 ALTER TABLE search_state DROP COLUMN size_bytes;
                 ALTER TABLE face_scans DROP COLUMN animal_types;
             DROP TABLE face_scan_failures;
                 DROP INDEX entries_indexing_rules;
                 DROP INDEX entries_face_rules;
                 ALTER TABLE entries DROP COLUMN indexing_disabled;
                 ALTER TABLE entries DROP COLUMN face_matching_disabled;
                 PRAGMA user_version=11;
                 INSERT INTO entries (id, area, path, identity) VALUES
                     ('existing-image', 0, 'old.jpg', '{}'),
                     ('existing-video', 0, 'old.mp4', '{}'),
                     ('existing-text', 0, 'old.txt', '{}'),
                     ('trashed-video', 1, 'trashed.mp4', '{}');
                 INSERT INTO search_state (
                     entry_id, revision, indexed_revision, indexed_path, entry_kind, extension
                 ) VALUES
                     ('existing-image', 'rev', 'rev', 'old.jpg', 1, 'jpg'),
                     ('existing-video', 'rev', 'rev', 'old.mp4', 1, 'mp4'),
                     ('existing-text', 'rev', 'rev', 'old.txt', 1, 'txt'),
                     ('trashed-video', 'rev', 'rev', 'trashed.mp4', 1, 'mp4');
                 INSERT INTO file_search (rowid, name, path, tags, content, metadata)
                     SELECT document_id, 'old.txt', 'old.txt', '', 'fixtureword', 'file txt'
                     FROM search_state WHERE entry_id='existing-text';",
            )
            .unwrap();
        drop(catalog);

        let catalog = Catalog::open(&db).unwrap();
        let conn = catalog.connection();
        let jobs = index::jobs(conn, 10).unwrap();
        assert_eq!(
            jobs.iter().map(|job| job.id.as_str()).collect::<Vec<_>>(),
            ["existing-image", "existing-video"]
        );
        assert_eq!(
            index::candidates(
                conn,
                "fixtureword",
                &index::SearchFilter::default(),
                1,
                true
            )
            .unwrap()[0]
                .id,
            "existing-text"
        );
    }

    #[test]
    fn migration_preserves_entry_ids_and_journal_then_enqueues_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("note.txt"), "fixture").unwrap();
        let entry = Root::open(directory.path())
            .unwrap()
            .metadata("note.txt")
            .unwrap();
        let db = directory.path().join("metadata.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute(
            "INSERT INTO entries (id, area, path, identity) VALUES ('legacy', 0, 'note.txt', ?1)",
            [serde_json::to_string(&Identity::new(&entry)).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO changes (entry_id, kind, seconds, nanos)
             VALUES ('legacy', ?1, 150, 0)",
            [Action::Uploaded as i64],
        )
        .unwrap();
        drop(conn);

        let catalog = Catalog::open(&db).unwrap();
        let location = Location::new(Area::Files, "note.txt");
        assert_eq!(catalog.register(&location, &entry).unwrap().id, "legacy");
        let jobs = index::jobs(catalog.connection(), 2).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, "legacy");
        let changes = catalog.changes(0, 10, true).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, Action::Uploaded as i32);
    }
}
