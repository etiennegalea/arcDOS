use std::{
    borrow::Cow,
    collections::HashSet,
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use arcdos_filesystem::{Entry, Kind, Root};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::{
    Error, Result, capture_date,
    catalog::{Area, Location, VISIBLE_ENTRY},
    extract_client::{self, ExtractClient, Passage},
    processing::{self, INDEXING_ALLOWED},
    store::revision,
};

const TEXT_LIMIT: u64 = 256 * 1024;
const MAX_QUERY_CHARS: usize = 256;
const MAX_QUERY_TERMS: usize = 12;
const MAX_TAGS: usize = 24;
const MAX_TAG_CHARS: usize = 48;
pub(super) const PHOTO_EXTENSIONS: [&str; 14] = [
    "avif", "bmp", "gif", "heic", "heif", "ico", "jpeg", "jpg", "jxl", "png", "svg", "tif", "tiff",
    "webp",
];

// SQLite preserves CROSS JOIN order. Start at the ready queue so LIMIT stops
// the ordered index scan without walking and sorting the live catalog.
fn ready_jobs_sql() -> String {
    format!(
        "SELECT j.entry_id, e.path, s.revision
    FROM index_jobs j CROSS JOIN entries e CROSS JOIN search_state s
    WHERE j.ready_at <= ?1 AND e.area=0 AND e.id=j.entry_id AND s.entry_id=j.entry_id
      AND ({INDEXING_ALLOWED})
    ORDER BY j.ready_at, j.entry_id LIMIT ?2"
    )
}

pub(super) const SCHEMA_V2: &str = r"
BEGIN IMMEDIATE;
CREATE TABLE search_state (
    document_id INTEGER PRIMARY KEY,
    entry_id TEXT NOT NULL UNIQUE REFERENCES entries(id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    indexed_revision TEXT,
    indexed_path TEXT,
    content_sha256 BLOB
);
CREATE TABLE index_jobs (
    entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    attempts INTEGER NOT NULL DEFAULT 0,
    ready_at INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE INDEX index_jobs_ready ON index_jobs(ready_at, entry_id);
CREATE TABLE file_tags (
    entry_id TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    PRIMARY KEY (entry_id, tag)
) WITHOUT ROWID;
CREATE VIRTUAL TABLE file_search USING fts5(
    name, path, tags, content, metadata,
    tokenize = 'unicode61 remove_diacritics 2', prefix = '2 3'
);
CREATE TRIGGER search_drop_document AFTER DELETE ON search_state BEGIN
    DELETE FROM file_search WHERE rowid = old.document_id;
END;
CREATE TRIGGER search_move_document AFTER UPDATE OF area, path ON entries
WHEN old.area <> new.area OR old.path <> new.path
BEGIN
    DELETE FROM file_search
    WHERE new.area <> 0 AND rowid = (
        SELECT document_id FROM search_state WHERE entry_id = new.id
    );
    DELETE FROM index_jobs WHERE entry_id = new.id AND new.area <> 0;
    INSERT INTO index_jobs (entry_id)
    SELECT new.id WHERE new.area = 0 AND new.path <> ''
    ON CONFLICT(entry_id) DO UPDATE SET ready_at = 0, attempts = 0;
END;
PRAGMA user_version=2;
COMMIT;
";

pub(super) const SCHEMA_V3: &str = r"
BEGIN IMMEDIATE;
ALTER TABLE search_state ADD COLUMN extraction_version TEXT;
CREATE TABLE extracted_passages (
    document_id INTEGER NOT NULL REFERENCES search_state(document_id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    location TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (document_id, ordinal)
) WITHOUT ROWID;
CREATE TRIGGER search_trash_passages AFTER UPDATE OF area ON entries
WHEN new.area <> 0 BEGIN
    DELETE FROM extracted_passages WHERE document_id = (
        SELECT document_id FROM search_state WHERE entry_id=new.id
    );
END;
PRAGMA user_version=3;
COMMIT;
";

pub(super) const SCHEMA_V6: &str = r"
BEGIN IMMEDIATE;
ALTER TABLE search_state ADD COLUMN entry_kind INTEGER;
ALTER TABLE search_state ADD COLUMN extension TEXT NOT NULL DEFAULT '';
ALTER TABLE search_state ADD COLUMN modified_seconds INTEGER;
PRAGMA user_version=6;
COMMIT;
";

pub(super) const SCHEMA_V7: &str = r"
BEGIN IMMEDIATE;
CREATE TABLE rejected_images (
    entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    model TEXT NOT NULL
) WITHOUT ROWID;
PRAGMA user_version=7;
COMMIT;
";

pub(super) const SCHEMA_V8: &str = r"
BEGIN IMMEDIATE;
CREATE TABLE image_topic_overrides (
    entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    topic TEXT NOT NULL
) WITHOUT ROWID;
PRAGMA user_version=8;
COMMIT;
";

pub(super) const SCHEMA_V9: &str = r"
BEGIN IMMEDIATE;
CREATE TABLE photo_people (
    entry_id TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    PRIMARY KEY (entry_id, name)
) WITHOUT ROWID;
PRAGMA user_version=9;
COMMIT;
";

pub(super) fn migrate_capture_dates(conn: &Connection) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "ALTER TABLE search_state ADD COLUMN capture_date TEXT;
         PRAGMA user_version=12;",
    )?;
    tx.execute(
        "INSERT INTO index_jobs (entry_id)
         SELECT e.id FROM entries e JOIN search_state s ON s.entry_id=e.id
         WHERE e.area=0 AND s.entry_kind=1 AND s.extension IN (SELECT value FROM json_each(?1))
         ON CONFLICT(entry_id) DO NOTHING",
        [serde_json::to_string(capture_date::EXTENSIONS)?],
    )?;
    tx.commit()?;
    Ok(())
}

#[derive(Default)]
pub(super) struct SearchFilter {
    pub folder_prefix: String,
    pub kind: Option<i64>,
    pub extensions: Vec<String>,
    pub tags: Vec<String>,
    pub modified_from: Option<i64>,
    pub modified_before: Option<i64>,
}

impl SearchFilter {
    pub fn is_empty(&self) -> bool {
        self.folder_prefix.is_empty()
            && self.kind.is_none()
            && self.extensions.is_empty()
            && self.tags.is_empty()
            && self.modified_from.is_none()
            && self.modified_before.is_none()
    }

    pub fn matches(&self, path: &str, name: &str, entry: &Entry, tags: &[String]) -> bool {
        path.starts_with(&self.folder_prefix)
            && self.kind.is_none_or(|kind| kind == entry_kind(entry.kind))
            && (self.extensions.is_empty()
                || self.extensions.contains(&file_extension(name, entry.kind)))
            && self.tags.iter().all(|tag| tags.contains(tag))
            && self
                .modified_from
                .is_none_or(|from| entry.mtime_sec >= from)
            && self
                .modified_before
                .is_none_or(|before| entry.mtime_sec < before)
    }
}

fn entry_kind(kind: Kind) -> i64 {
    match kind {
        Kind::File => 1,
        Kind::Directory => 2,
    }
}

pub(super) fn file_extension(name: &str, kind: Kind) -> String {
    if kind == Kind::Directory {
        return String::new();
    }
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

#[derive(Clone)]
pub(super) struct Job {
    pub id: String,
    pub path: String,
    pub revision: String,
}

pub(super) struct Document {
    name: String,
    content: String,
    metadata: String,
    content_hash: Option<[u8; 32]>,
    passages: Vec<Passage>,
    extraction_version: Option<&'static str>,
    capture_date: Option<String>,
    pub retry: bool,
}

impl Document {
    pub fn read(root: &Root, job: &Job, extractor: Option<&ExtractClient>) -> Result<Option<Self>> {
        let before = root.metadata(&job.path)?;
        if revision(&job.id, &before) != job.revision {
            return Ok(None);
        }
        let location = Location::new(Area::Files, &job.path);
        let name = location.name().to_owned();
        let extension = Path::new(&name)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("");
        let mut content = String::new();
        let mut content_hash = None;
        let mut passages = Vec::new();
        let mut extraction_version = None;
        let mut capture_date = None;
        let mut retry = false;
        let kind = match before.kind {
            Kind::Directory => "folder directory",
            Kind::File => {
                if before.size <= TEXT_LIMIT && text_extension(extension) {
                    let file = root.open_file(&job.path);
                    match file {
                        Ok(mut file) => {
                            if Entry::from_file(&file)? != before {
                                return Ok(None);
                            }
                            let mut bytes = Vec::new();
                            (&mut file).take(TEXT_LIMIT + 1).read_to_end(&mut bytes)?;
                            if Entry::from_file(&file)? != before
                                || bytes.len() as u64 != before.size
                            {
                                return Ok(None);
                            }
                            if !bytes.contains(&0)
                                && let Ok(text) = String::from_utf8(bytes)
                            {
                                content_hash = Some(Sha256::digest(text.as_bytes()).into());
                                content = if text.is_ascii() {
                                    text
                                } else {
                                    text.nfc().collect()
                                };
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
                        Err(error) => return Err(error.into()),
                    }
                } else if let Some(media_extension) = capture_date::EXTENSIONS
                    .iter()
                    .find(|media_extension| extension.eq_ignore_ascii_case(media_extension))
                {
                    match root.open_file(&job.path) {
                        Ok(mut file) => {
                            if Entry::from_file(&file)? != before {
                                return Ok(None);
                            }
                            capture_date = capture_date::capture_date(&mut file, media_extension);
                            if Entry::from_file(&file)? != before {
                                return Ok(None);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
                        Err(error) => return Err(error.into()),
                    }
                } else if let Some(extractor) = extractor
                    && let Some(format) = extract_client::format(&name)
                {
                    extraction_version = Some(extract_client::VERSION);
                    let file = (before.size <= extract_client::INPUT_LIMIT)
                        .then(|| root.open_file(&job.path))
                        .transpose();
                    let file = match file {
                        Ok(file) => file,
                        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                            extraction_version = None;
                            retry = true;
                            None
                        }
                        Err(error) => return Err(error.into()),
                    };
                    if let Some(mut file) = file {
                        if Entry::from_file(&file)? != before {
                            return Ok(None);
                        }
                        let mut bytes = Vec::new();
                        (&mut file)
                            .take(extract_client::INPUT_LIMIT + 1)
                            .read_to_end(&mut bytes)?;
                        if Entry::from_file(&file)? != before || bytes.len() as u64 != before.size {
                            return Ok(None);
                        }
                        match extractor.extract(format, bytes) {
                            Ok(Some(extracted)) => {
                                passages = extracted.passages;
                                content = passages
                                    .iter()
                                    .map(|p| p.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                content = nfc(&content).into_owned();
                                // Separator overhead is bounded too. Keep every stored passage consistent
                                // with the indexed content rather than silently truncating a document.
                                if content.len() > TEXT_LIMIT as usize {
                                    content.clear();
                                    passages.clear();
                                } else {
                                    if !content.is_empty() {
                                        content_hash =
                                            Some(Sha256::digest(content.as_bytes()).into());
                                    }
                                }
                            }
                            Ok(None) => {}
                            Err(error) => {
                                tracing::debug!(%error, "document extraction will retry");
                                extraction_version = None;
                                retry = true;
                            }
                        }
                        if Entry::from_file(&file)? != before {
                            return Ok(None);
                        }
                    }
                }
                "file"
            }
        };
        let metadata = format!("{kind} {extension}");
        Ok(Some(Self {
            name,
            content,
            metadata,
            content_hash,
            passages,
            extraction_version,
            capture_date,
            retry,
        }))
    }
}

pub(super) fn schedule_extraction(conn: &Connection) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO index_jobs (entry_id)
         SELECT e.id FROM entries e JOIN search_state s ON s.entry_id=e.id
         WHERE e.area=0 AND ({VISIBLE_ENTRY}) AND ({INDEXING_ALLOWED}) AND (s.extraction_version IS NULL OR s.extraction_version<>?1)
           AND (lower(e.path) GLOB '*.pdf' OR lower(e.path) GLOB '*.docx' OR lower(e.path) GLOB '*.xlsx')
         ON CONFLICT(entry_id) DO NOTHING"),
        [extract_client::VERSION],
    )?;
    Ok(())
}

fn text_extension(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "markdown"
            | "rst"
            | "log"
            | "csv"
            | "tsv"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "js"
            | "ts"
            | "rs"
            | "go"
            | "py"
            | "sh"
            | "sql"
            | "ini"
    )
}

pub(super) fn observe(
    conn: &Connection,
    id: &str,
    location: &Location,
    entry: &Entry,
) -> Result<bool> {
    if location.area != Area::Files || location.path.is_empty() {
        return Ok(false);
    }
    let disabled = processing::state(conn, location)?.indexing_disabled;
    let current = revision(id, entry);
    let extension = file_extension(location.name(), entry.kind);
    let previous: Option<(String, bool, bool)> = conn
        .query_row(
            "SELECT revision, entry_kind IS NOT NULL AND extension=?2 AND size_bytes IS NOT NULL,
                (indexed_revision=revision AND indexed_path=?3) IS TRUE
                  OR EXISTS (SELECT 1 FROM index_jobs WHERE entry_id=?1)
             FROM search_state WHERE entry_id=?1",
            params![id, extension, location.path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let same_revision = previous
        .as_ref()
        .is_some_and(|(revision, _, _)| *revision == current);
    if !disabled
        && same_revision
        && previous
            .as_ref()
            .is_some_and(|(_, metadata_current, scheduled_or_indexed)| {
                *metadata_current && *scheduled_or_indexed
            })
    {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO search_state (entry_id, revision, entry_kind, extension, modified_seconds, size_bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(entry_id) DO UPDATE SET revision=excluded.revision,
           entry_kind=excluded.entry_kind, extension=excluded.extension,
           modified_seconds=excluded.modified_seconds, size_bytes=excluded.size_bytes",
        params![
            id,
            current,
            entry_kind(entry.kind),
            extension,
            entry.mtime_sec,
            i64::try_from(entry.size).unwrap_or(i64::MAX),
        ],
    )?;
    if disabled {
        processing::pause_index(conn, id)?;
        return Ok(previous.is_some() && !same_revision);
    }
    if same_revision {
        // Requeue files moved out of a paused tree, and metadata backfills.
        if previous.as_ref().is_some_and(|(_, _, ready)| !ready)
            || capture_date::EXTENSIONS.contains(&extension.as_str())
        {
            conn.execute(
                "INSERT INTO index_jobs (entry_id) VALUES (?1) ON CONFLICT(entry_id) DO NOTHING",
                [id],
            )?;
        }
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO index_jobs (entry_id) VALUES (?1)
         ON CONFLICT(entry_id) DO UPDATE SET ready_at=0, attempts=0",
        [id],
    )?;
    Ok(previous.is_some())
}

pub(super) fn jobs(conn: &Connection, limit: usize) -> Result<Vec<Job>> {
    let mut query = conn.prepare_cached(&ready_jobs_sql())?;
    Ok(query
        .query_map(params![now(), limit as i64], |row| {
            Ok(Job {
                id: row.get(0)?,
                path: row.get(1)?,
                revision: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(super) fn progress(conn: &Connection, vault_unlocked: bool) -> Result<(u64, u64, bool)> {
    let sql = format!(
        "SELECT count(*), coalesce(sum(j.entry_id IS NOT NULL OR
                s.indexed_revision IS NULL OR s.indexed_revision<>s.revision OR
                s.indexed_path IS NULL OR s.indexed_path<>e.path), 0),
                coalesce(sum(j.entry_id IS NOT NULL AND j.ready_at<=?1), 0)
         FROM search_state s JOIN entries e ON e.id=s.entry_id
         LEFT JOIN index_jobs j ON j.entry_id=s.entry_id
         WHERE e.area=0 AND e.path<>'' AND (?2 OR {VISIBLE_ENTRY}) AND ({INDEXING_ALLOWED})"
    );
    let (total, pending, ready): (i64, i64, i64) =
        conn.query_row(&sql, params![now(), vault_unlocked], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    Ok((total as u64, pending as u64, pending > 0 && ready == 0))
}

pub(super) fn retry(conn: &Connection, job: &Job) -> Result<()> {
    conn.execute(
        "UPDATE index_jobs
         SET ready_at=?2 + min(60, 1 << attempts), attempts=min(6, attempts + 1)
         WHERE entry_id=?1 AND EXISTS (
           SELECT 1 FROM search_state s JOIN entries e ON e.id=s.entry_id
           WHERE s.entry_id=?1 AND e.area=0 AND e.path=?3 AND s.revision=?4
         )",
        params![job.id, now(), job.path, job.revision],
    )?;
    Ok(())
}

pub(super) fn write_batch(conn: &Connection, documents: &[(Job, Document)]) -> Result<()> {
    if documents.is_empty() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    {
        let find_sql = format!("SELECT s.document_id, s.indexed_revision=?3 AND s.indexed_path=?2, t.topic
             FROM search_state s JOIN entries e ON e.id=s.entry_id
             LEFT JOIN image_topic_overrides t ON t.entry_id=e.id
             WHERE s.entry_id=?1 AND e.area=0 AND e.path=?2 AND s.revision=?3 AND ({INDEXING_ALLOWED})");
        let mut find_document = tx.prepare_cached(&find_sql)?;
        let mut replace_document = tx.prepare_cached(
            "INSERT OR REPLACE INTO file_search (rowid, name, path, tags, content, metadata)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        let mut mark_indexed = tx.prepare_cached(
            "UPDATE search_state SET indexed_revision=?2, indexed_path=?3, content_sha256=?4, extraction_version=?5, capture_date=?6
             WHERE document_id=?1",
        )?;
        let mut remove_job = tx.prepare_cached("DELETE FROM index_jobs WHERE entry_id=?1")?;
        let mut remove_passages =
            tx.prepare_cached("DELETE FROM extracted_passages WHERE document_id=?1")?;
        let mut insert_passage =
            tx.prepare_cached("INSERT INTO extracted_passages VALUES (?1, ?2, ?3, ?4)")?;
        for (job, document) in documents {
            let current: Option<(i64, Option<bool>, Option<String>)> = find_document
                .query_row(params![job.id, job.path, job.revision], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .optional()?;
            let Some((rowid, indexed, topic)) = current else {
                continue;
            };
            if document.retry && indexed == Some(true) {
                continue;
            }
            let tags = tags(&tx, &job.id)?.join(" ");
            let extension = file_extension(&document.name, Kind::File);
            let metadata = if PHOTO_EXTENSIONS.contains(&extension.as_str()) {
                let topic = topic
                    .as_deref()
                    .filter(|_| super::semantic::image_extension(&extension));
                photo_metadata(&document.metadata, topic, &photo_people(&tx, &job.id)?)
            } else {
                Cow::Borrowed(document.metadata.as_str())
            };
            replace_document.execute(params![
                rowid,
                nfc(&document.name).as_ref(),
                nfc(&job.path).as_ref(),
                nfc(&tags).as_ref(),
                document.content,
                nfc(&metadata).as_ref()
            ])?;
            mark_indexed.execute(params![
                rowid,
                job.revision,
                job.path,
                document.content_hash.as_ref().map(|hash| hash.as_slice()),
                document.extraction_version,
                document.capture_date,
            ])?;
            remove_passages.execute([rowid])?;
            for (ordinal, passage) in document.passages.iter().enumerate() {
                insert_passage.execute(params![
                    rowid,
                    ordinal as i64,
                    passage.location,
                    passage.text
                ])?;
            }
            if !document.retry {
                remove_job.execute([&job.id])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn search_expression(query: &str) -> Result<String> {
    if query.chars().take(MAX_QUERY_CHARS + 1).count() > MAX_QUERY_CHARS {
        return Err(Error::Invalid("search query is too long"));
    }
    let query = nfc(query);
    let mut terms = query
        .split(|ch: char| !ch.is_alphanumeric() && !is_combining_mark(ch))
        .filter(|term| term.chars().any(char::is_alphanumeric));
    let expression = terms
        .by_ref()
        .take(MAX_QUERY_TERMS)
        .map(|term| {
            let suffix = if term.chars().nth(1).is_some() {
                "*"
            } else {
                ""
            };
            format!("\"{term}\"{suffix}")
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    if terms.next().is_some() {
        return Err(Error::Invalid("search query has too many terms"));
    }
    Ok(expression)
}

pub(super) fn candidates(
    conn: &Connection,
    expression: &str,
    filters: &SearchFilter,
    count: usize,
    vault_unlocked: bool,
) -> Result<Vec<Job>> {
    if expression.is_empty() && filters.is_empty() {
        return Ok(Vec::new());
    }
    let extensions = serde_json::to_string(&filters.extensions)?;
    let tags = serde_json::to_string(&filters.tags)?;
    let query = |source: &str, keyword: &str, order: &str| -> Result<Vec<Job>> {
        let sql = format!(
        "SELECT e.id, e.path, s.revision FROM {source}
         WHERE e.area=0 {keyword}
           AND (?9 OR {VISIBLE_ENTRY})
           AND (?3='' OR instr(e.path, ?3)=1)
           AND (?4 IS NULL OR s.entry_kind=?4)
           AND (?5='[]' OR s.extension IN (SELECT value FROM json_each(?5)))
           AND NOT EXISTS (
               SELECT 1 FROM json_each(?6) requested
               WHERE NOT EXISTS (SELECT 1 FROM file_tags WHERE entry_id=e.id AND tag=requested.value)
           )
           AND (?7 IS NULL OR s.modified_seconds>=?7)
           AND (?8 IS NULL OR s.modified_seconds<?8)
         ORDER BY {order} LIMIT ?2"
    );
        let mut statement = conn.prepare_cached(&sql)?;
        Ok(statement
            .query_map(
                params![
                    expression,
                    count as i64,
                    filters.folder_prefix,
                    filters.kind,
                    extensions,
                    tags,
                    filters.modified_from,
                    filters.modified_before,
                    vault_unlocked,
                ],
                |row| {
                    Ok(Job {
                        id: row.get(0)?,
                        path: row.get(1)?,
                        revision: row.get(2)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    };
    if expression.is_empty() {
        return query(
            "entries e JOIN search_state s ON s.entry_id=e.id",
            "",
            "e.path",
        );
    }
    let mut files = query(
        "file_search JOIN search_state s ON s.document_id=file_search.rowid JOIN entries e ON e.id=s.entry_id",
        "AND file_search MATCH ?1 AND e.path=s.indexed_path AND s.indexed_revision=s.revision
         AND rank MATCH 'bm25(9.0, 4.0, 6.0, 1.0, 1.0)'",
        "rank",
    )?;
    let remaining = count.saturating_sub(files.len());
    if remaining > 0 {
        let known: HashSet<_> = files.iter().map(|job| job.id.clone()).collect();
        let caption_matches = query(
            "image_caption_search JOIN image_captions c ON c.rowid=image_caption_search.rowid
             JOIN search_state s ON s.entry_id=c.entry_id AND s.revision=c.revision
             JOIN entries e ON e.id=s.entry_id",
            "AND image_caption_search MATCH ?1 AND e.path=s.indexed_path AND s.indexed_revision=s.revision",
            "image_caption_search.rank",
        )?;
        files.extend(
            caption_matches
                .into_iter()
                .filter(|job| !known.contains(&job.id))
                .take(remaining),
        );
    }
    Ok(files)
}

pub(super) fn normalized_extensions(mut extensions: Vec<String>) -> Result<Vec<String>> {
    if extensions.len() > 40
        || extensions.iter().any(|extension| {
            extension.is_empty()
                || extension.len() > 24
                || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
    {
        return Err(Error::Invalid("invalid search extensions"));
    }
    for extension in &mut extensions {
        extension.make_ascii_lowercase();
    }
    extensions.sort_unstable();
    extensions.dedup();
    Ok(extensions)
}

pub(super) fn tags(conn: &Connection, id: &str) -> Result<Vec<String>> {
    let mut statement =
        conn.prepare_cached("SELECT tag FROM file_tags WHERE entry_id=?1 ORDER BY tag")?;
    Ok(statement
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(super) fn normalized_tags(input: Vec<String>) -> Result<Vec<String>> {
    if input.len() > MAX_TAGS {
        return Err(Error::Invalid("too many tags"));
    }
    let mut tags = input
        .into_iter()
        .map(|tag| {
            let tag = tag.trim();
            if tag.is_empty()
                || tag.chars().take(MAX_TAG_CHARS + 1).count() > MAX_TAG_CHARS
                || tag.chars().any(char::is_control)
            {
                return Err(Error::Invalid("invalid tag"));
            }
            Ok(tag.to_owned())
        })
        .collect::<Result<Vec<_>>>()?;
    tags.sort_unstable();
    tags.dedup();
    Ok(tags)
}

pub(super) fn replace_tags(conn: &Connection, id: &str, tags: &[String]) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    if self::tags(&tx, id)? == tags {
        return Ok(());
    }
    tx.execute("DELETE FROM file_tags WHERE entry_id=?1", [id])?;
    for tag in tags {
        tx.execute("INSERT INTO file_tags VALUES (?1, ?2)", params![id, tag])?;
    }
    tx.execute(
        "UPDATE file_search SET tags=?2
         WHERE rowid=(SELECT document_id FROM search_state WHERE entry_id=?1)",
        params![id, nfc(&tags.join(" ")).as_ref()],
    )?;
    super::catalog::record_change(&tx, id, super::catalog::Action::Modified)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn normalized_image_topic(input: &str) -> Result<String> {
    let topic = input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let topic = nfc(&topic).into_owned();
    if input.chars().any(char::is_control)
        || topic.chars().count() > MAX_TAG_CHARS
        || (!topic.is_empty() && !topic.chars().any(char::is_alphanumeric))
    {
        return Err(Error::Invalid("invalid image topic"));
    }
    Ok(topic)
}

pub(super) fn replace_image_topics(
    conn: &Connection,
    images: &[(String, String)],
    topic: Option<&str>,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    for (id, extension) in images {
        let changed = match topic {
            Some(topic) => tx.execute(
                "INSERT INTO image_topic_overrides VALUES (?1, ?2)
                 ON CONFLICT(entry_id) DO UPDATE SET topic=excluded.topic WHERE topic<>excluded.topic",
                params![id, topic],
            )?,
            None => tx.execute("DELETE FROM image_topic_overrides WHERE entry_id=?1", [id])?,
        };
        if changed != 0 {
            refresh_photo_metadata(&tx, id, extension, topic, &photo_people(&tx, id)?)?;
            super::catalog::record_change(&tx, id, super::catalog::Action::Modified)?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn photo_people(conn: &Connection, id: &str) -> Result<Vec<String>> {
    let mut statement =
        conn.prepare_cached("SELECT name FROM photo_people WHERE entry_id=?1 ORDER BY name")?;
    Ok(statement
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn normalized_photo_people(people: Vec<String>) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    Ok(normalized_tags(people)?
        .into_iter()
        .map(|name| nfc(&name).into_owned())
        .filter(|name| seen.insert(name.to_lowercase()))
        .collect())
}

pub(super) fn replace_photo_people(
    conn: &Connection,
    id: &str,
    extension: &str,
    people: &[String],
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    if photo_people(&tx, id)? == people {
        return Ok(());
    }
    tx.execute("DELETE FROM photo_people WHERE entry_id=?1", [id])?;
    for name in people {
        tx.execute(
            "INSERT INTO photo_people VALUES (?1, ?2)",
            params![id, name],
        )?;
    }
    let topic: Option<String> = tx
        .query_row(
            "SELECT topic FROM image_topic_overrides WHERE entry_id=?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let topic = topic
        .as_deref()
        .filter(|_| super::semantic::image_extension(extension));
    refresh_photo_metadata(&tx, id, extension, topic, people)?;
    super::catalog::record_change(&tx, id, super::catalog::Action::Modified)?;
    tx.commit()?;
    Ok(())
}

fn refresh_photo_metadata(
    conn: &Connection,
    id: &str,
    extension: &str,
    topic: Option<&str>,
    people: &[String],
) -> Result<()> {
    let metadata = format!("file {extension}");
    conn.execute(
        "UPDATE file_search SET metadata=?2
         WHERE rowid=(SELECT document_id FROM search_state WHERE entry_id=?1)",
        params![id, photo_metadata(&metadata, topic, people).as_ref()],
    )?;
    Ok(())
}

fn photo_metadata<'a>(metadata: &'a str, topic: Option<&str>, people: &[String]) -> Cow<'a, str> {
    let topic = topic.filter(|topic| !topic.is_empty());
    if topic.is_none() && people.is_empty() {
        return Cow::Borrowed(metadata);
    }
    let mut indexed = metadata.to_owned();
    for value in topic.into_iter().chain(people.iter().map(String::as_str)) {
        indexed.push(' ');
        indexed.push_str(value);
    }
    Cow::Owned(indexed)
}

pub(super) fn rebuild(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         DELETE FROM file_search;
         DELETE FROM extracted_passages;
         UPDATE search_state SET indexed_revision=NULL, indexed_path=NULL, content_sha256=NULL,
             extraction_version=NULL, capture_date=NULL;
         INSERT INTO index_jobs (entry_id) SELECT id FROM entries WHERE area=0 AND path<>''
         ON CONFLICT(entry_id) DO UPDATE SET ready_at=0, attempts=0;
         COMMIT;",
    )?;
    Ok(())
}

fn nfc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

#[cfg(test)]
#[path = "extract_tests.rs"]
mod extract_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::catalog::Catalog;

    #[test]
    fn ready_jobs_use_the_ordered_queue_and_skip_future_and_trashed_entries() {
        let catalog = Catalog::open(Path::new(":memory:")).unwrap();
        let conn = catalog.connection();
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", ready_jobs_sql()))
            .unwrap()
            .query_map(params![0, 24], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(plan[0].contains("index_jobs_ready"), "{plan:?}");
        assert!(
            !plan.iter().any(|step| step.contains("TEMP B-TREE")),
            "{plan:?}"
        );
        for (id, area, ready) in [
            ("later", 0, 0),
            ("first", 0, -1),
            ("third", 0, 1),
            ("trash", 1, -2),
            ("future", 0, i64::MAX),
        ] {
            conn.execute(
                "INSERT INTO entries (id, area, path, identity) VALUES (?1, ?2, ?1, '{}')",
                params![id, area],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO search_state (entry_id, revision) VALUES (?1, 'revision')",
                [id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO index_jobs (entry_id, ready_at) VALUES (?1, ?2)",
                params![id, ready],
            )
            .unwrap();
        }
        let selected: Vec<_> = jobs(conn, 2)
            .unwrap()
            .into_iter()
            .map(|job| job.id)
            .collect();
        assert_eq!(selected, ["first", "later"]);
    }
}
