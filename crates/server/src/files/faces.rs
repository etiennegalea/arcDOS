use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use arcdos_filesystem::Root;
use rusqlite::{Connection, OptionalExtension, params};
use tokio::{
    sync::Mutex,
    task::{JoinHandle, spawn_blocking},
    time::{Instant, sleep},
};
use uuid::Uuid;

use super::{
    Error, Result,
    ai_client::{AiClient, AiError, FACE_DIMENSIONS, FaceScan, PET_DIMENSIONS},
    catalog::{Action, VISIBLE_ENTRY, record_change},
    index::{Job, PHOTO_EXTENSIONS, normalized_photo_people},
    processing::FACES_ALLOWED,
    progress::{FaceCounts, IndexingProgress, ScanWorkerStatus},
    semantic::{ImageRead, read_bounded_file},
    store::{Store, parse_id},
};

const MIN_FACE_SIMILARITY: f32 = 0.50;
const MIN_FACE_MARGIN: f32 = 0.08;
const MAX_GROUP_PROTOTYPES: i64 = 4096;
const MAX_SAVED_FACES: usize = 32;
const MODEL_POLL: Duration = Duration::from_secs(30);

pub(super) const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "avif", "pdf", "docx", "xlsx",
    "pptx", "odt", "ods", "odp", "mp4", "m4v", "mov", "webm", "mkv", "avi", "ogv", "mpeg", "mpg",
    "ts", "heic", "heif",
];

pub(super) fn supports_file(name: &str, kind: arcdos_filesystem::Kind) -> bool {
    kind == arcdos_filesystem::Kind::File
        && EXTENSIONS.contains(&super::index::file_extension(name, kind).as_str())
}

pub(super) const SCHEMA: &str = r"
BEGIN IMMEDIATE;
CREATE TABLE face_scans (
    entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    model TEXT NOT NULL,
    digest BLOB
) WITHOUT ROWID;
CREATE TABLE face_groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT ''
) WITHOUT ROWID;
CREATE INDEX face_group_priority ON face_groups((name<>'') DESC, id);
CREATE TABLE photo_faces (
    ordinal INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    entry_id TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    model TEXT NOT NULL,
    group_id TEXT NOT NULL REFERENCES face_groups(id),
    left REAL NOT NULL, top REAL NOT NULL, right REAL NOT NULL, bottom REAL NOT NULL,
    embedding BLOB NOT NULL,
    hidden INTEGER NOT NULL DEFAULT 0,
    manual INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX photo_faces_entry ON photo_faces(entry_id, revision, ordinal);
CREATE INDEX photo_faces_group ON photo_faces(group_id, model, hidden, ordinal);
CREATE TRIGGER face_group_drop_empty AFTER DELETE ON photo_faces BEGIN
    DELETE FROM face_groups WHERE id=old.group_id
      AND NOT EXISTS (SELECT 1 FROM photo_faces WHERE group_id=old.group_id);
END;
PRAGMA user_version=10;
COMMIT;
";

pub(super) struct FaceScanner(JoinHandle<()>);

impl FaceScanner {
    pub fn start(
        root: Arc<Root>,
        store: Arc<Mutex<Store>>,
        worker: AiClient,
        progress: IndexingProgress,
    ) -> Self {
        progress.face_worker(ScanWorkerStatus::Checking);
        Self(tokio::spawn(async move {
            let mut last_model = String::new();
            let mut after = String::new();
            loop {
                match worker.face_model().await {
                    Ok(Some(model)) => {
                        if model != last_model {
                            after.clear();
                            last_model.clone_from(&model);
                        }
                        progress.face_model(
                            scan_model(&model, worker.face_max_file_bytes()),
                            worker.face_max_file_bytes(),
                        );
                        if let Err(error) =
                            scan(&root, &store, &worker, &model, &progress, &mut after).await
                        {
                            tracing::debug!(%error, "photo face scan will retry");
                            progress.face_active(false);
                            progress.face_counts(None);
                            sleep(Duration::from_secs(5)).await;
                        }
                    }
                    Ok(None) => {
                        progress.face_worker(ScanWorkerStatus::ModelsUnavailable);
                        sleep(MODEL_POLL).await;
                    }
                    Err(error) => {
                        tracing::debug!(%error, "face model is unavailable");
                        progress.face_worker(ScanWorkerStatus::Unavailable);
                        refresh_progress(&store, &progress).await;
                        sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        }))
    }
}

impl Drop for FaceScanner {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn scan_model(model: &str, max_file_bytes: u64) -> String {
    format!("{model}:scan-v1:{max_file_bytes}")
}

async fn refresh_progress(store: &Arc<Mutex<Store>>, progress: &IndexingProgress) {
    let snapshot = progress.face_snapshot();
    let Some(model) = snapshot.model else {
        return;
    };
    let guard = store.clone().lock_owned().await;
    let counts = spawn_blocking(move || guard.face_progress(&model, snapshot.max_file_bytes)).await;
    match counts {
        Ok(Ok(counts)) => progress.face_counts(Some(counts)),
        _ => progress.face_counts(None),
    }
}

async fn record_failure(
    store: &Arc<Mutex<Store>>,
    job: Job,
    model: String,
    reason: &str,
) -> Result<()> {
    let extension = super::index::file_extension(&job.path, arcdos_filesystem::Kind::File);
    let guard = store.clone().lock_owned().await;
    let recorded = spawn_blocking(move || guard.fail_face_scan(&job, &model))
        .await
        .map_err(|_| Error::Inconsistent)??;
    if recorded {
        tracing::warn!(%extension, %reason, "Face scan failed and will retry");
    }
    Ok(())
}

async fn infer_faces(
    worker: &AiClient,
    bytes: Vec<u8>,
    model: &str,
    extension: &str,
    store: &Arc<Mutex<Store>>,
    progress: &IndexingProgress,
) -> std::result::Result<FaceScan, AiError> {
    let inference = worker.embed_faces(bytes, model, extension);
    tokio::pin!(inference);
    loop {
        tokio::select! {
            result = &mut inference => return result,
            _ = sleep(Duration::from_secs(2)) => refresh_progress(store, progress).await,
        }
    }
}

async fn scan(
    root: &Arc<Root>,
    store: &Arc<Mutex<Store>>,
    worker: &AiClient,
    model: &str,
    progress: &IndexingProgress,
    after: &mut String,
) -> Result<()> {
    let scan_model = scan_model(model, worker.face_max_file_bytes());
    let deadline = Instant::now() + MODEL_POLL;
    let mut next_progress = Instant::now();
    while Instant::now() < deadline {
        if Instant::now() >= next_progress {
            refresh_progress(store, progress).await;
            next_progress = Instant::now() + Duration::from_secs(2);
        }
        let resume = after.clone();
        let model_key = scan_model.clone();
        let guard = store.clone().lock_owned().await;
        let max_file_bytes = worker.face_max_file_bytes();
        let job = spawn_blocking(move || guard.next_face_job(&resume, &model_key, max_file_bytes))
            .await
            .map_err(|_| Error::Inconsistent)??;
        let Some(job) = job else {
            progress.face_active(false);
            after.clear();
            sleep(Duration::from_secs(3)).await;
            continue;
        };
        after.clone_from(&job.id);
        progress.face_active(true);
        let source = root.clone();
        let limit = worker.face_max_file_bytes() - 1;
        let (job, image) = spawn_blocking(move || {
            let image = read_bounded_file(&source, &job.id, &job.path, &job.revision, limit);
            (job, image)
        })
        .await
        .map_err(|_| Error::Inconsistent)?;
        let image = match image {
            Ok(image) => image,
            Err(error) => {
                tracing::debug!(%error, "face source read will retry");
                record_failure(store, job, scan_model.clone(), "could not read source file")
                    .await?;
                continue;
            }
        };
        let (digest, detections, job) = match image {
            ImageRead::Stale => continue,
            ImageRead::Unsupported => {
                record_failure(
                    store,
                    job,
                    scan_model.clone(),
                    "source could not be opened for scanning",
                )
                .await?;
                continue;
            }
            ImageRead::Ready(bytes, digest) => {
                let guard = store.clone().lock_owned().await;
                let (job, current) = spawn_blocking(move || {
                    let current = guard.current_face_job(&job)?;
                    Ok::<_, Error>((job, current))
                })
                .await
                .map_err(|_| Error::Inconsistent)??;
                if !current {
                    continue;
                }
                let extension =
                    super::index::file_extension(&job.path, arcdos_filesystem::Kind::File);
                match infer_faces(worker, bytes, model, &extension, store, progress).await {
                    Ok(faces) => {
                        progress.face_worker(ScanWorkerStatus::Ready);
                        progress.face_active(true);
                        (Some(digest), faces, job)
                    }
                    Err(error) => {
                        // Advance the cursor so a failing image cannot starve the rest of the library.
                        tracing::debug!(%error, "face inference will retry");
                        if matches!(error, AiError::Unavailable) {
                            progress.face_worker(ScanWorkerStatus::Unavailable);
                        } else {
                            let reason = match error {
                                AiError::InvalidInput => {
                                    "worker could not decode the file within its limits"
                                }
                                _ => "invalid response from the face worker",
                            };
                            record_failure(store, job, scan_model.clone(), reason).await?;
                        }
                        sleep(Duration::from_secs(2)).await;
                        continue;
                    }
                }
            }
        };
        let model_key = scan_model.clone();
        let guard = store.clone().lock_owned().await;
        spawn_blocking(move || guard.save_face_scan(&job, &model_key, digest.as_ref(), detections))
            .await
            .map_err(|_| Error::Inconsistent)??;
        sleep(Duration::from_millis(100)).await;
    }
    progress.face_active(false);
    Ok(())
}

pub(super) fn next_job(
    conn: &Connection,
    after: &str,
    model: &str,
    max_file_bytes: u64,
) -> Result<Option<Job>> {
    let sql = format!(
        "SELECT e.id, e.path, s.revision
         FROM entries e JOIN search_state s ON s.entry_id=e.id
         LEFT JOIN face_scans scan ON scan.entry_id=e.id
         WHERE e.area=0 AND e.id>?1 AND s.entry_kind=1
           AND s.size_bytes>0 AND s.size_bytes<?4
           AND s.extension IN (SELECT value FROM json_each(?3))
           AND (scan.digest IS NULL OR scan.revision<>s.revision OR scan.model<>?2)
           AND ({FACES_ALLOWED})
         ORDER BY e.id LIMIT 1"
    );
    Ok(conn
        .prepare_cached(&sql)?
        .query_row(
            params![
                after,
                model,
                serde_json::to_string(EXTENSIONS)?,
                sql_size(max_file_bytes)?
            ],
            |row| {
                Ok(Job {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    revision: row.get(2)?,
                })
            },
        )
        .optional()?)
}

fn sql_size(bytes: u64) -> Result<i64> {
    i64::try_from(bytes).map_err(|_| Error::Inconsistent)
}

pub(super) fn progress(
    conn: &Connection,
    model: &str,
    max_file_bytes: u64,
    vault_unlocked: bool,
) -> Result<FaceCounts> {
    let sql = format!(
        "WITH candidates AS (
           SELECT CASE
                    WHEN s.extension NOT IN (SELECT value FROM json_each(?3)) THEN 'unsupported'
                    WHEN NOT ({FACES_ALLOWED}) THEN 'paused'
                    WHEN s.size_bytes=0 THEN 'empty'
                    WHEN s.size_bytes>=?2 THEN 'oversized'
                    ELSE 'eligible'
                  END AS eligibility,
                  (scan.revision=s.revision AND scan.model=?1 AND scan.digest IS NOT NULL) IS TRUE AS done,
                  (failure.revision=s.revision AND failure.model=?1) IS TRUE AS failed,
                  (SELECT count(*) FROM photo_faces f WHERE f.entry_id=e.id
                     AND f.revision=s.revision AND f.hidden=0 AND f.animal_type='') AS faces
           FROM entries e JOIN search_state s ON s.entry_id=e.id
           LEFT JOIN face_scans scan ON scan.entry_id=e.id
           LEFT JOIN face_scan_failures failure ON failure.entry_id=e.id
           WHERE e.area=0 AND s.entry_kind=1 AND s.size_bytes IS NOT NULL AND (?5 OR {VISIBLE_ENTRY})
             AND (s.extension IN (SELECT value FROM json_each(?3))
                  OR s.extension IN (SELECT value FROM json_each(?4)))
         )
         SELECT count(*) FILTER (WHERE eligibility='eligible' AND done),
                count(*) FILTER (WHERE eligibility='eligible' AND NOT done AND NOT failed),
                count(*) FILTER (WHERE eligibility='eligible' AND NOT done AND failed),
                coalesce(sum(CASE WHEN eligibility='eligible' AND done THEN faces ELSE 0 END),0),
                count(*) FILTER (WHERE eligibility='unsupported'),
                count(*) FILTER (WHERE eligibility='oversized'),
                count(*) FILTER (WHERE eligibility='empty'),
                count(*) FILTER (WHERE eligibility='paused')
         FROM candidates"
    );
    Ok(conn.prepare_cached(&sql)?.query_row(
        params![
            model,
            sql_size(max_file_bytes)?,
            serde_json::to_string(EXTENSIONS)?,
            serde_json::to_string(&PHOTO_EXTENSIONS)?,
            vault_unlocked,
        ],
        |row| {
            Ok(FaceCounts {
                processed: row.get::<_, i64>(0)? as u64,
                pending: row.get::<_, i64>(1)? as u64,
                failed: row.get::<_, i64>(2)? as u64,
                detected: row.get::<_, i64>(3)? as u64,
                unsupported: row.get::<_, i64>(4)? as u64,
                oversized: row.get::<_, i64>(5)? as u64,
                empty: row.get::<_, i64>(6)? as u64,
                paused: row.get::<_, i64>(7)? as u64,
            })
        },
    )?)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ScanStatus {
    Pending,
    Processed,
    Failed,
    Paused,
    Oversized,
    Empty,
    Unsupported,
}

pub(super) fn scan_status(
    conn: &Connection,
    file: &super::store::Resource,
    snapshot: &super::progress::FaceSnapshot,
) -> Result<ScanStatus> {
    if !supports_file(&file.name, file.entry.kind) {
        return Ok(ScanStatus::Unsupported);
    }
    if file.processing.face_matching_disabled {
        return Ok(ScanStatus::Paused);
    }
    if file.entry.size == 0 {
        return Ok(ScanStatus::Empty);
    }
    if snapshot.max_file_bytes > 0 && file.entry.size >= snapshot.max_file_bytes {
        return Ok(ScanStatus::Oversized);
    }
    let (done, failed): (bool, bool) = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM face_scans WHERE entry_id=?1 AND revision=?2 AND digest IS NOT NULL
                       AND (?3 IS NULL OR model=?3)),
                EXISTS(SELECT 1 FROM face_scan_failures WHERE entry_id=?1 AND revision=?2 AND model=?3)"
    )?.query_row(params![file.id, file.revision, snapshot.model], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(if done {
        ScanStatus::Processed
    } else if failed {
        ScanStatus::Failed
    } else {
        ScanStatus::Pending
    })
}

pub(super) fn fail(conn: &Connection, job: &Job, model: &str) -> Result<bool> {
    let changed = conn.execute(
        &format!(
            "INSERT INTO face_scan_failures (entry_id, revision, model)
         SELECT e.id, s.revision, ?4 FROM entries e JOIN search_state s ON s.entry_id=e.id
         WHERE e.id=?1 AND e.path=?2 AND s.revision=?3 AND e.area=0
           AND ({FACES_ALLOWED})
         ON CONFLICT(entry_id) DO UPDATE SET revision=excluded.revision, model=excluded.model
         WHERE face_scan_failures.revision<>excluded.revision OR face_scan_failures.model<>excluded.model"
        ),
        params![job.id, job.path, job.revision, model],
    )?;
    Ok(changed != 0)
}

#[derive(Clone)]
pub(super) struct Face {
    pub id: String,
    pub group_id: String,
    pub name: String,
    pub bounds: [f32; 4],
    pub hidden: bool,
    pub manual: bool,
    pub thumbnail: Vec<u8>,
    pub source_label: String,
    pub animal_type: String,
}

pub(super) type PhotoFaces = (Vec<Face>, Vec<(String, String)>, bool);

pub(super) fn animal_types(conn: &Connection, id: &str, revision: &str) -> Result<Vec<String>> {
    let types: Option<String> = conn
        .prepare_cached("SELECT animal_types FROM face_scans WHERE entry_id=?1 AND revision=?2")?
        .query_row(params![id, revision], |row| row.get(0))
        .optional()?;
    Ok(types
        .map(|json| serde_json::from_str(&json))
        .transpose()?
        .unwrap_or_default())
}

pub(super) enum Correction {
    Name(String, String),
    Move(String),
    Separate,
    Hidden(bool),
    Ungroup(String),
    Merge {
        groups: Vec<String>,
        name: String,
        target_group: String,
        expected_group: String,
    },
}

fn face_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<Face> {
    Ok(Face {
        id: row.get(0)?,
        group_id: row.get(1)?,
        name: row.get(2)?,
        bounds: [row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?],
        hidden: row.get(7)?,
        manual: row.get(8)?,
        thumbnail: row.get(9)?,
        source_label: row.get(10)?,
        animal_type: row.get(11)?,
    })
}

pub(super) fn list(conn: &Connection, id: &str, revision: &str) -> Result<Vec<Face>> {
    list_with_thumbnails(conn, id, revision, true)
}

pub(super) fn list_metadata(conn: &Connection, id: &str, revision: &str) -> Result<Vec<Face>> {
    list_with_thumbnails(conn, id, revision, false)
}

fn list_with_thumbnails(
    conn: &Connection,
    id: &str,
    revision: &str,
    thumbnails: bool,
) -> Result<Vec<Face>> {
    let mut statement = conn.prepare_cached(
        "SELECT f.id, f.group_id, g.name, f.left, f.top, f.right, f.bottom, f.hidden, f.manual,
           CASE WHEN ?3 THEN f.thumbnail ELSE X'' END, f.source_label, f.animal_type
         FROM photo_faces f JOIN face_groups g ON g.id=f.group_id
         WHERE f.entry_id=?1 AND f.revision=?2 ORDER BY f.top, f.left, f.ordinal",
    )?;
    Ok(statement
        .query_map(params![id, revision, thumbnails], face_record)?
        .collect::<rusqlite::Result<_>>()?)
}

fn new_group(conn: &Connection) -> Result<String> {
    let id = Uuid::new_v4().to_string();
    conn.execute("INSERT INTO face_groups (id) VALUES (?1)", [&id])?;
    Ok(id)
}

pub(super) fn correct(
    conn: &Connection,
    entry: &str,
    revision: &str,
    id: &str,
    correction: Correction,
    vault_unlocked: bool,
) -> Result<Face> {
    let id = parse_id(id)?;
    let tx = conn.unchecked_transaction()?;
    let mut face = list(&tx, entry, revision)?
        .into_iter()
        .find(|face| face.id == id)
        .ok_or(Error::NotFound)?;
    let pet = !face.animal_type.is_empty();
    match correction {
        Correction::Name(name, expected_group_id) => {
            if !expected_group_id.is_empty() && parse_id(&expected_group_id)? != face.group_id {
                return Err(Error::Conflict(
                    "face group changed. Reopen it before editing",
                ));
            }
            face.name = if name.trim().is_empty() {
                String::new()
            } else {
                normalized_photo_people(vec![name])?
                    .pop()
                    .ok_or(Error::Invalid("invalid name"))?
            };
            tx.execute(
                "UPDATE face_groups SET name=?2 WHERE id=?1",
                params![face.group_id, face.name],
            )?;
        }
        Correction::Move(group) => {
            let group = parse_id(&group)?;
            let sql = format!(
                "SELECT g.name FROM face_groups g WHERE g.id=?1 AND EXISTS (
                   SELECT 1 FROM photo_faces f JOIN entries e ON e.id=f.entry_id
                   JOIN search_state s ON s.entry_id=e.id
                   WHERE f.group_id=g.id AND e.area=0 AND f.revision=s.revision AND f.hidden=0
                     AND (?2 OR {VISIBLE_ENTRY}) AND (f.animal_type<>'')=?3
                 )"
            );
            let name = tx
                .query_row(&sql, params![&group, vault_unlocked, pet], |row| {
                    row.get::<_, String>(0)
                })
                .optional()?
                .ok_or(Error::NotFound)?;
            face.group_id = group;
            face.name = name;
            face.hidden = false;
        }
        Correction::Separate => {
            face.group_id = new_group(&tx)?;
            face.name.clear();
            face.hidden = false;
        }
        Correction::Hidden(hidden) => face.hidden = hidden,
        Correction::Ungroup(group) => {
            let group = parse_id(&group)?;
            if group != face.group_id || face.name.is_empty() {
                return Err(Error::Conflict(
                    "face group changed. Reopen it before editing",
                ));
            }
            let members = group_members(&tx, &[group], vault_unlocked, pet)?;
            regroup(&tx, &mut face, members, None)?;
            tx.commit()?;
            return Ok(face);
        }
        Correction::Merge {
            groups,
            name,
            target_group,
            expected_group,
        } => {
            if groups.is_empty() || groups.len() > MAX_GROUP_PROTOTYPES as usize {
                return Err(Error::Invalid("select between 1 and 4096 groups"));
            }
            let mut groups = groups
                .iter()
                .map(|group| parse_id(group))
                .collect::<Result<HashSet<_>>>()?;
            if parse_id(&expected_group)? != face.group_id || !groups.contains(&face.group_id) {
                return Err(Error::Conflict(
                    "face group changed. Reopen it before editing",
                ));
            }
            let destination = if target_group.is_empty() {
                if groups.len() < 2 || name.trim().is_empty() {
                    return Err(Error::Invalid(
                        "choose at least two distinct groups and a name",
                    ));
                }
                None
            } else {
                let target = parse_id(&target_group)?;
                if !name.trim().is_empty() || !groups.insert(target.clone()) {
                    return Err(Error::Invalid("choose a separate destination group"));
                }
                Some(target)
            };
            let groups: Vec<_> = groups.into_iter().collect();
            let members = group_members(&tx, &groups, vault_unlocked, pet)?;
            let visible_groups: HashSet<_> = members
                .iter()
                .filter(|member| !member.hidden)
                .map(|member| &member.group)
                .collect();
            if visible_groups.len() != groups.len() {
                return Err(Error::NotFound);
            }
            let (group, name) = match destination {
                Some(group) => {
                    let name = tx.query_row(
                        "SELECT name FROM face_groups WHERE id=?1",
                        [&group],
                        |row| row.get(0),
                    )?;
                    (group, name)
                }
                None => {
                    let name = normalized_photo_people(vec![name])?
                        .pop()
                        .ok_or(Error::Invalid("invalid name"))?;
                    let group = new_group(&tx)?;
                    tx.execute(
                        "UPDATE face_groups SET name=?2 WHERE id=?1",
                        params![group, name],
                    )?;
                    (group, name)
                }
            };
            regroup(&tx, &mut face, members, Some((&group, &name)))?;
            tx.execute(
                "DELETE FROM face_groups WHERE id IN (SELECT value FROM json_each(?1))
                 AND id<>?2 AND NOT EXISTS (SELECT 1 FROM photo_faces WHERE group_id=face_groups.id)",
                params![serde_json::to_string(&groups)?, group],
            )?;
            tx.commit()?;
            return Ok(face);
        }
    }
    face.manual = true;
    tx.execute(
        "UPDATE photo_faces SET group_id=?2, hidden=?3, manual=1 WHERE id=?1",
        params![id, face.group_id, face.hidden],
    )?;
    record_change(&tx, entry, Action::Modified)?;
    tx.commit()?;
    Ok(face)
}

struct GroupMember {
    id: String,
    entry: String,
    group: String,
    hidden: bool,
}

fn group_members(
    conn: &Connection,
    groups: &[String],
    vault_unlocked: bool,
    pet: bool,
) -> Result<Vec<GroupMember>> {
    let sql = format!(
        "SELECT f.id, f.entry_id, f.group_id, f.hidden FROM photo_faces f JOIN entries e ON e.id=f.entry_id
         JOIN search_state s ON s.entry_id=f.entry_id
         WHERE f.group_id IN (SELECT value FROM json_each(?1)) AND e.area=0 AND f.revision=s.revision
           AND (?2 OR {VISIBLE_ENTRY}) AND (f.animal_type<>'')=?3"
    );
    let mut statement = conn.prepare(&sql)?;
    Ok(statement
        .query_map(
            params![serde_json::to_string(groups)?, vault_unlocked, pet],
            |row| {
                Ok(GroupMember {
                    id: row.get(0)?,
                    entry: row.get(1)?,
                    group: row.get(2)?,
                    hidden: row.get(3)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn regroup(
    conn: &Connection,
    selected: &mut Face,
    members: Vec<GroupMember>,
    destination: Option<(&str, &str)>,
) -> Result<()> {
    if !members.iter().any(|member| member.id == selected.id) {
        return Err(Error::Conflict(
            "face group changed. Reopen it before editing",
        ));
    }

    let mut entries = HashSet::new();
    let mut update =
        conn.prepare_cached("UPDATE photo_faces SET group_id=?2, manual=1 WHERE id=?1")?;
    for member in members {
        let (group, name) = match destination {
            Some((group, name)) => (group.to_owned(), name),
            None => (new_group(conn)?, ""),
        };
        update.execute(params![member.id, group])?;
        if member.id == selected.id {
            selected.group_id = group;
            selected.name = name.to_owned();
            selected.manual = true;
        }
        entries.insert(member.entry);
    }
    for entry in entries {
        record_change(conn, &entry, Action::Modified)?;
    }
    Ok(())
}

type Prototype = (String, Vec<f32>);

fn prototypes(conn: &Connection, model: &str, entry: &str, pet: bool) -> Result<Vec<Prototype>> {
    // A public photo can only join a group represented by another public photo.
    let sql = format!(
        "WITH source AS (
           SELECT NOT ({VISIBLE_ENTRY}) AS hidden FROM entries e WHERE e.id=?2 AND e.area=0
         )
         SELECT g.id, sample.embedding
         FROM face_groups g JOIN photo_faces sample ON sample.ordinal IN (
           SELECT f.ordinal FROM photo_faces f
           JOIN entries e ON e.id=f.entry_id JOIN search_state s ON s.entry_id=e.id
           WHERE f.group_id=g.id AND f.model=?1 AND f.hidden=0 AND f.entry_id<>?2
             AND e.area=0 AND s.revision=f.revision
             AND ((SELECT hidden FROM source) OR ({VISIBLE_ENTRY}))
             AND (f.animal_type<>'')=?4 AND (NOT ?4 OR f.manual=1)
             AND length(f.embedding)>0
           ORDER BY f.manual DESC, f.ordinal LIMIT 4
         )
         ORDER BY (g.name<>'') DESC, g.id LIMIT ?3"
    );
    let mut query = conn.prepare_cached(&sql)?;
    let mut rows = query.query(params![model, entry, MAX_GROUP_PROTOTYPES, pet])?;
    let dimensions = if pet { PET_DIMENSIONS } else { FACE_DIMENSIONS };
    let mut groups = Vec::new();
    while let Some(row) = rows.next()? {
        let encoded: Vec<u8> = row.get(1)?;
        if encoded.len() != dimensions * size_of::<f32>() {
            return Err(Error::Inconsistent);
        }
        let vector = encoded
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect();
        groups.push((row.get(0)?, vector));
    }
    Ok(groups)
}

fn match_group<'a>(
    vector: &[f32],
    groups: &'a [Prototype],
    occupied: &HashSet<String>,
) -> Option<&'a str> {
    if vector.is_empty() {
        return None;
    }
    let mut scores = HashMap::<&str, f32>::new();
    for (id, prototype) in groups {
        if occupied.contains(id) {
            continue;
        }
        let score = vector
            .iter()
            .zip(prototype)
            .map(|(a, b)| a * b)
            .sum::<f32>();
        scores
            .entry(id)
            .and_modify(|best| *best = best.max(score))
            .or_insert(score);
    }
    let mut best = ("", f32::NEG_INFINITY);
    let mut second = f32::NEG_INFINITY;
    for (id, score) in scores {
        if score > best.1 {
            second = best.1;
            best = (id, score);
        } else {
            second = second.max(score);
        }
    }
    let (threshold, margin) = if vector.len() == PET_DIMENSIONS {
        (0.94, 0.04)
    } else {
        (MIN_FACE_SIMILARITY, MIN_FACE_MARGIN)
    };
    (best.1 >= threshold && best.1 - second >= margin).then_some(best.0)
}

pub(super) fn save(
    conn: &Connection,
    job: &Job,
    model: &str,
    digest: Option<&[u8; 32]>,
    scan: impl Into<FaceScan>,
) -> Result<()> {
    let FaceScan {
        faces: detections,
        animal_types,
        pets,
    } = scan.into();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM face_scan_failures WHERE entry_id=?1",
        [&job.id],
    )?;
    let previous_scan = tx
        .query_row(
            "SELECT revision, digest FROM face_scans WHERE entry_id=?1",
            [&job.id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<Vec<u8>>>(1)?)),
        )
        .optional()?;
    let mut previous = Vec::new();
    if digest.is_none() && detections.is_empty() && pets.is_empty() {
        // A lower size limit must not erase confirmed faces on unchanged content.
        tx.execute(
            "INSERT INTO face_scans (entry_id, revision, model, digest) VALUES (?1,?2,?3,NULL)
             ON CONFLICT(entry_id) DO UPDATE SET
               digest=CASE WHEN face_scans.revision=excluded.revision THEN face_scans.digest ELSE NULL END,
               animal_types=CASE WHEN face_scans.revision=excluded.revision THEN face_scans.animal_types ELSE '[]' END,
               revision=excluded.revision, model=excluded.model",
            params![job.id, job.revision, model],
        )?;
        tx.commit()?;
        return Ok(());
    }
    if let Some((revision, Some(old_digest))) = previous_scan
        && digest.is_some_and(|digest| digest.as_slice() == old_digest)
    {
        previous = list(&tx, &job.id, &revision)?;
    }
    let groups = if detections.is_empty() {
        Vec::new()
    } else {
        prototypes(&tx, model, &job.id, false)?
    };
    let pet_groups = if pets.iter().any(|pet| !pet.vector.is_empty()) {
        prototypes(&tx, model, &job.id, true)?
    } else {
        Vec::new()
    };
    let mut occupied: HashSet<_> = previous
        .iter()
        .filter(|face| face.manual && !face.hidden)
        .map(|face| face.group_id.clone())
        .collect();
    let mut retained = Vec::new();
    for detection in detections.into_iter().chain(pets) {
        let is_pet = !detection.animal_type.is_empty();
        let matched = previous
            .iter()
            .enumerate()
            .filter(|(_, face)| {
                face.source_label == detection.source_label && face.animal_type.is_empty() != is_pet
            })
            .map(|(index, face)| (index, overlap(face.bounds, detection.bounds)))
            .filter(|(_, score)| *score >= 0.65)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| previous.swap_remove(index));
        if retained.len() + previous.iter().filter(|face| face.manual).count() >= MAX_SAVED_FACES {
            continue;
        }
        let (id, group, hidden, manual) = match matched {
            Some(face) => (face.id, face.group_id, face.hidden, face.manual),
            None => {
                let prototypes = if is_pet { &pet_groups } else { &groups };
                let group = match match_group(&detection.vector, prototypes, &occupied) {
                    Some(group) => group.to_owned(),
                    None => new_group(&tx)?,
                };
                (Uuid::new_v4().to_string(), group, false, false)
            }
        };
        if !hidden {
            occupied.insert(group.clone());
        }
        let [left, top, right, bottom] = detection.bounds;
        let embedding: Vec<u8> = detection
            .vector
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        tx.execute(
            "INSERT INTO photo_faces (id, entry_id, revision, model, group_id, left, top, right, bottom, embedding, hidden, manual, thumbnail, source_label, animal_type)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
             ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, model=excluded.model,
               left=excluded.left, top=excluded.top, right=excluded.right, bottom=excluded.bottom, embedding=excluded.embedding,
               thumbnail=excluded.thumbnail, source_label=excluded.source_label, animal_type=excluded.animal_type",
            params![id, job.id, job.revision, model, group, left, top, right, bottom, embedding, hidden, manual, detection.thumbnail, detection.source_label, detection.animal_type],
        )?;
        retained.push(id);
    }
    // Keep confirmed regions on identical bytes, even if a newer detector misses them.
    for face in previous.into_iter().filter(|face| face.manual) {
        tx.execute(
            "UPDATE photo_faces SET revision=?2 WHERE id=?1",
            params![face.id, job.revision],
        )?;
        retained.push(face.id);
    }
    tx.execute(
        "DELETE FROM photo_faces WHERE entry_id=?1 AND id NOT IN (SELECT value FROM json_each(?2))",
        params![job.id, serde_json::to_string(&retained)?],
    )?;
    let digest = digest.map(<[u8; 32]>::as_slice);
    tx.execute(
        "INSERT INTO face_scans (entry_id, revision, model, digest, animal_types) VALUES (?1,?2,?3,?4,coalesce(?5,'[]'))
         ON CONFLICT(entry_id) DO UPDATE SET
           animal_types=coalesce(?5, CASE WHEN face_scans.digest=excluded.digest THEN face_scans.animal_types ELSE '[]' END),
           revision=excluded.revision, model=excluded.model, digest=excluded.digest",
        params![job.id, job.revision, model, digest, animal_types.as_ref().map(serde_json::to_string).transpose()?],
    )?;
    tx.commit()?;
    Ok(())
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let intersection =
        (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    intersection / ((a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - intersection)
}

#[cfg(test)]
mod tests {
    use super::super::ai_client::FaceEmbedding;
    use super::*;
    use crate::files::catalog::Catalog;

    fn fixture(conn: &Connection, label: &str) -> Job {
        let id = Uuid::new_v4().to_string();
        let path = format!("{label}.jpg");
        conn.execute(
            "INSERT INTO entries (id, area, path, identity, origin) VALUES (?1,0,?2,'{}',NULL)",
            params![id, path],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO search_state (entry_id, revision, indexed_revision, indexed_path, entry_kind, extension, size_bytes)
             VALUES (?1,'r1','r1',?2,1,'jpg',100)", params![id,path]
        ).unwrap();
        Job {
            id,
            path,
            revision: "r1".into(),
        }
    }

    fn detection(index: usize, left: f32) -> FaceEmbedding {
        let mut vector = vec![0.0; FACE_DIMENSIONS];
        vector[index] = 1.0;
        FaceEmbedding {
            bounds: [left, 0.1, left + 0.2, 0.4],
            vector,
            ..Default::default()
        }
    }

    #[test]
    fn groups_across_photos_and_preserves_a_split_on_model_upgrade() {
        let catalog = Catalog::open(std::path::Path::new(":memory:")).unwrap();
        let conn = catalog.connection();
        let a = fixture(conn, "first");
        let b = fixture(conn, "second");
        let c = fixture(conn, "group");
        save(conn, &a, "v1", Some(&[1; 32]), vec![detection(0, 0.1)]).unwrap();
        save(conn, &b, "v1", Some(&[2; 32]), vec![detection(0, 0.1)]).unwrap();
        save(
            conn,
            &c,
            "v1",
            Some(&[3; 32]),
            vec![detection(0, 0.1), detection(0, 0.5)],
        )
        .unwrap();
        let first = &list(conn, &a.id, "r1").unwrap()[0];
        let second = &list(conn, &b.id, "r1").unwrap()[0];
        let group = list(conn, &c.id, "r1").unwrap();
        assert_eq!(first.group_id, second.group_id);
        assert_eq!(group[0].group_id, first.group_id);
        assert_ne!(group[0].group_id, group[1].group_id);

        let split = correct(conn, &b.id, "r1", &second.id, Correction::Separate, false).unwrap();
        let named = correct(
            conn,
            &b.id,
            "r1",
            &split.id,
            Correction::Name("Maya".into(), String::new()),
            false,
        )
        .unwrap();
        assert_eq!(named.name, "Maya");
        save(conn, &b, "v2", Some(&[2; 32]), vec![detection(0, 0.11)]).unwrap();
        let updated = &list(conn, &b.id, "r1").unwrap()[0];
        assert_eq!(updated.id, split.id);
        assert_eq!(updated.group_id, split.group_id);
        assert_ne!(updated.group_id, first.group_id);
        assert!(updated.manual);

        save(conn, &b, "v2", Some(&[9; 32]), vec![detection(1, 0.1)]).unwrap();
        let replaced = list(conn, &b.id, "r1").unwrap();
        assert_eq!(replaced.len(), 1);
        assert_ne!(replaced[0].id, split.id);
        assert!(replaced[0].name.is_empty());
    }

    #[test]
    fn ungroups_current_faces_atomically_with_vault_visibility() {
        let catalog = Catalog::open(std::path::Path::new(":memory:")).unwrap();
        let conn = catalog.connection();
        let first = fixture(conn, "first");
        let second = fixture(conn, "second");
        let private = fixture(conn, "private");
        for (index, job) in [&first, &second, &private].into_iter().enumerate() {
            save(
                conn,
                job,
                "v1",
                Some(&[index as u8; 32]),
                vec![detection(0, 0.1)],
            )
            .unwrap();
        }
        let representative = list(conn, &first.id, "r1").unwrap().pop().unwrap();
        let group = representative.group_id;
        correct(
            conn,
            &first.id,
            "r1",
            &representative.id,
            Correction::Name("Maya".into(), group.clone()),
            false,
        )
        .unwrap();
        assert_eq!(list(conn, &second.id, "r1").unwrap()[0].group_id, group);
        assert_eq!(list(conn, &private.id, "r1").unwrap()[0].group_id, group);
        conn.execute("UPDATE entries SET hidden=1 WHERE id=?1", [&private.id])
            .unwrap();
        conn.execute(
            "UPDATE photo_faces SET hidden=1 WHERE entry_id=?1",
            [&second.id],
        )
        .unwrap();

        let split = correct(
            conn,
            &first.id,
            "r1",
            &representative.id,
            Correction::Ungroup(group.clone()),
            false,
        )
        .unwrap();
        let other = list(conn, &second.id, "r1").unwrap().pop().unwrap();
        assert_ne!(split.group_id, group);
        assert_ne!(other.group_id, group);
        assert_ne!(split.group_id, other.group_id);
        assert!(split.name.is_empty() && other.name.is_empty());
        assert!(split.manual && other.manual && other.hidden);
        let locked = list(conn, &private.id, "r1").unwrap().pop().unwrap();
        assert_eq!(locked.group_id, group);
        assert_eq!(locked.name, "Maya");
        assert!(matches!(
            correct(
                conn,
                &first.id,
                "r1",
                &representative.id,
                Correction::Name("Changed".into(), group),
                false,
            ),
            Err(Error::Conflict(_))
        ));
    }

    #[test]
    fn merges_named_and_unnamed_groups_without_moving_locked_members() {
        let catalog = Catalog::open(std::path::Path::new(":memory:")).unwrap();
        let conn = catalog.connection();
        let a = fixture(conn, "first");
        let b = fixture(conn, "second");
        let vault = fixture(conn, "private");
        save(conn, &a, "v1", Some(&[1; 32]), vec![detection(0, 0.1)]).unwrap();
        save(conn, &b, "v1", Some(&[2; 32]), vec![detection(1, 0.1)]).unwrap();
        save(
            conn,
            &vault,
            "v1",
            Some(&[3; 32]),
            vec![detection(0, 0.1), detection(2, 0.5)],
        )
        .unwrap();
        let first = list(conn, &a.id, "r1").unwrap().pop().unwrap();
        let second = list(conn, &b.id, "r1").unwrap().pop().unwrap();
        let locked = list(conn, &vault.id, "r1").unwrap();
        assert_eq!(locked[0].group_id, first.group_id);
        correct(
            conn,
            &a.id,
            "r1",
            &first.id,
            Correction::Name("Maya".into(), first.group_id.clone()),
            false,
        )
        .unwrap();
        conn.execute("UPDATE entries SET hidden=1 WHERE id=?1", [&vault.id])
            .unwrap();

        assert!(matches!(
            correct(
                conn,
                &a.id,
                "r1",
                &first.id,
                Correction::Merge {
                    groups: vec![first.group_id.clone(), locked[1].group_id.clone()],
                    name: "Merged".into(),
                    target_group: String::new(),
                    expected_group: first.group_id.clone(),
                },
                false
            ),
            Err(Error::NotFound)
        ));
        assert_eq!(list(conn, &a.id, "r1").unwrap()[0].group_id, first.group_id);

        let merged = correct(
            conn,
            &a.id,
            "r1",
            &first.id,
            Correction::Merge {
                groups: vec![first.group_id.clone(), second.group_id.clone()],
                name: "Maya".into(),
                target_group: String::new(),
                expected_group: first.group_id.clone(),
            },
            false,
        )
        .unwrap();
        let other = list(conn, &b.id, "r1").unwrap().pop().unwrap();
        assert_ne!(merged.group_id, first.group_id);
        assert_ne!(merged.group_id, second.group_id);
        assert_eq!(merged.group_id, other.group_id);
        assert_eq!(merged.name, "Maya");
        assert_eq!(other.name, "Maya");
        assert!(merged.manual && other.manual);
        assert_eq!(
            list(conn, &vault.id, "r1").unwrap()[0].group_id,
            first.group_id
        );
    }

    #[test]
    fn ambiguous_scores_leave_the_face_unmatched() {
        let groups = [
            ("one".into(), vec![1.0, 0.0]),
            ("two".into(), vec![0.96, 0.28]),
        ];
        let occupied = HashSet::new();
        assert_eq!(match_group(&[1.0, 0.0], &groups, &occupied), None);
        assert_eq!(match_group(&[0.0, 1.0], &groups, &occupied), None);
    }

    #[test]
    fn lowering_a_size_limit_does_not_remove_existing_corrections() {
        let catalog = Catalog::open(std::path::Path::new(":memory:")).unwrap();
        let conn = catalog.connection();
        let job = fixture(conn, "limit");
        save(conn, &job, "large", Some(&[1; 32]), vec![detection(0, 0.1)]).unwrap();
        let face = list(conn, &job.id, "r1").unwrap().pop().unwrap();
        correct(
            conn,
            &job.id,
            "r1",
            &face.id,
            Correction::Name("Maya".into(), String::new()),
            false,
        )
        .unwrap();
        save(conn, &job, "small", None, Vec::new()).unwrap();
        assert_eq!(list(conn, &job.id, "r1").unwrap()[0].name, "Maya");
        save(conn, &job, "large", Some(&[1; 32]), vec![detection(0, 0.1)]).unwrap();
        assert_eq!(list(conn, &job.id, "r1").unwrap()[0].id, face.id);
    }

    #[test]
    fn existing_group_merge_uses_each_confirmed_example_for_future_matches() {
        for animal_type in ["", "cat"] {
            let catalog = Catalog::open(std::path::Path::new(":memory:")).unwrap();
            let conn = catalog.connection();
            let exemplar = |file: &Job, index: usize| {
                let mut detection = detection(index, 0.1);
                detection.animal_type = animal_type.into();
                let scan = if animal_type.is_empty() {
                    vec![detection].into()
                } else {
                    detection.vector.resize(PET_DIMENSIONS, 0.0);
                    FaceScan {
                        pets: vec![detection],
                        ..Default::default()
                    }
                };
                save(conn, file, "v1", Some(&[1; 32]), scan).unwrap();
                list(conn, &file.id, &file.revision).unwrap().pop().unwrap()
            };
            let original = fixture(conn, "original");
            let destination = exemplar(&original, 0);
            correct(
                conn,
                &original.id,
                "r1",
                &destination.id,
                Correction::Name("Maya".into(), destination.group_id.clone()),
                true,
            )
            .unwrap();
            let first = fixture(conn, "first");
            let source = exemplar(&first, 1);
            let second = fixture(conn, "second");
            let other = exemplar(&second, 2);
            assert_ne!(source.group_id, destination.group_id);
            let moved = correct(
                conn,
                &first.id,
                "r1",
                &source.id,
                Correction::Merge {
                    groups: vec![source.group_id.clone(), other.group_id],
                    target_group: destination.group_id.clone(),
                    expected_group: source.group_id,
                    name: String::new(),
                },
                true,
            )
            .unwrap();
            assert_eq!(moved.group_id, destination.group_id);
            assert_eq!(moved.name, "Maya");
            assert!(moved.manual);
            let later = fixture(conn, "later");
            assert_eq!(exemplar(&later, 2).group_id, destination.group_id);
            let unmatched = fixture(conn, "unrelated");
            assert_ne!(exemplar(&unmatched, 3).group_id, destination.group_id);
        }
    }

    #[test]
    fn moving_to_a_vaulted_only_group_requires_unlocking() {
        let catalog = Catalog::open(std::path::Path::new(":memory:")).unwrap();
        let conn = catalog.connection();
        let public = fixture(conn, "public");
        let private = fixture(conn, "private");
        save(conn, &public, "v1", Some(&[1; 32]), vec![detection(0, 0.1)]).unwrap();
        save(
            conn,
            &private,
            "v1",
            Some(&[2; 32]),
            vec![detection(1, 0.1)],
        )
        .unwrap();
        conn.execute("UPDATE entries SET hidden=1 WHERE id=?1", [&private.id])
            .unwrap();
        let public_face = list(conn, &public.id, "r1").unwrap().pop().unwrap();
        let private_face = list(conn, &private.id, "r1").unwrap().pop().unwrap();
        assert!(matches!(
            correct(
                conn,
                &public.id,
                "r1",
                &public_face.id,
                Correction::Move(private_face.group_id.clone()),
                false,
            ),
            Err(Error::NotFound)
        ));
        let moved = correct(
            conn,
            &public.id,
            "r1",
            &public_face.id,
            Correction::Move(private_face.group_id.clone()),
            true,
        )
        .unwrap();
        assert_eq!(moved.group_id, private_face.group_id);
    }
}
