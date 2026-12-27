use std::{
    cell::Cell,
    collections::HashSet,
    fs::{self, DirBuilder, File},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::Arc,
};

use arcdos_filesystem::{Entry, Kind, Root, omitted_entry, validate_name};
use arcdos_transfers::{StageIdentity, UploadTarget};
use arcdos_vector::Match;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{
    Error, Result,
    ai_client::FaceScan,
    captions,
    catalog::{
        Action, Area, Catalog, Change, Identity, Intent, Location, Origin, Record, VISIBLE_ENTRY,
    },
    faces::{self, Correction, Face},
    index::{self, Document, Job, SearchFilter},
    processing::{self, State as ProcessingState},
    semantic::{Candidate, SearchEmbedding, image_extension},
};

const DEFAULT_PAGE_SIZE: usize = 100;
const MAX_PAGE_SIZE: usize = 500;
const MAX_TOKEN_BYTES: usize = 2048;
const MAX_REPLACEMENTS: usize = 100;
pub(super) const TEXT_EDIT_LIMIT: u64 = 128 * 1024;
const MAX_MERGE_DEPTH: usize = 256;

pub(super) struct Store {
    files: Arc<Root>,
    trash: Root,
    stage: Arc<Root>,
    uploads: Root,
    catalog: Catalog,
    vault_unlocked: Cell<bool>,
    _lock: File,
}

pub(super) struct Resource {
    pub id: String,
    pub parent_id: String,
    pub name: String,
    pub entry: Entry,
    pub revision: String,
    pub hidden: bool,
    pub processing: ProcessingState,
    location: Location,
    origin: Option<Origin>,
}

impl Resource {
    pub fn trashed(&self) -> bool {
        self.location.area == Area::Trash
    }
}

pub(super) struct Page {
    pub entries: Vec<Resource>,
    pub next: String,
    pub total: u64,
}

pub(super) struct SearchHit {
    pub entry: Resource,
    pub path: String,
    pub tags: Vec<String>,
    pub embedding: Option<SearchEmbedding>,
}

pub(super) struct VectorFile {
    pub hit: SearchHit,
    pub indexed: bool,
    pub content_hash: Option<Vec<u8>>,
    pub supports_image_topic: bool,
    pub image_topic_override: Option<String>,
    pub photo_people: Vec<String>,
    pub faces: Vec<Face>,
    pub animal_types: Vec<String>,
    pub capture_date: String,
}

pub(super) struct CopyJob {
    files: Arc<Root>,
    source: Resource,
    parent_id: String,
    parent_revision: String,
    replace_revision: String,
    name: String,
    stage: StagedCopy,
}

pub(super) struct PurgeJob {
    root: Arc<Root>,
    name: String,
    identity: Identity,
}

impl PurgeJob {
    pub fn step(&self) -> Result<bool> {
        match self.root.metadata(&self.name) {
            Ok(entry) if self.identity.matches_after_rename(&entry) => {}
            Ok(_) => return Err(Error::Stale),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(error.into()),
        }
        Ok(self.root.remove_tree_step(&self.name, 128)?)
    }
}

struct StagedCopy {
    root: Arc<Root>,
    name: String,
    cleanup: bool,
}

impl Drop for StagedCopy {
    fn drop(&mut self) {
        if self.cleanup {
            let _ = self.root.remove_file(&self.name);
        }
    }
}

impl CopyJob {
    pub fn copy(mut self) -> Result<Self> {
        let opened = self.files.copy_file(
            &self.source.location.path,
            &self.stage.root,
            &self.stage.name,
        )?;
        self.stage.cleanup = true;
        check_revision(&self.source.revision, &revision(&self.source.id, &opened))?;
        Ok(self)
    }
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    scope: String,
    revision: String,
    after: String,
}

struct VaultAccess<'a> {
    unlocked: &'a Cell<bool>,
    previous: bool,
}

impl Drop for VaultAccess<'_> {
    fn drop(&mut self) {
        self.unlocked.set(self.previous);
    }
}

impl Store {
    pub fn open(data: &Path) -> Result<Self> {
        require_directory(data)?;
        let files = data.join("files");
        make_directory(&files, 0o750)?;
        let state = data.join("state");
        private_directory(&state)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(state.join("filesystem.lock"))?;
        lock.try_lock()
            .map_err(|_| Error::Invalid("storage is already in use"))?;

        let stage = state.join("staging");
        let trash = state.join("trash");
        let uploads = state.join("transfers");
        for path in [&stage, &trash, &uploads] {
            private_directory(path)?;
        }
        let boundary = Root::open(data)?;
        for path in ["files", "state/staging", "state/trash", "state/transfers"] {
            boundary.metadata(path)?;
        }
        let store = Self {
            files: Arc::new(Root::open(&files)?),
            trash: Root::open(&trash)?,
            stage: Arc::new(Root::open(&stage)?),
            uploads: Root::open(&uploads)?,
            catalog: Catalog::open(&state.join("metadata.db"))?,
            vault_unlocked: Cell::new(true),
            _lock: lock,
        };
        boundary.sync_dir("state")?;
        boundary.sync_dir("")?;
        store.recover()?;
        store.clean_stage()?;
        Ok(store)
    }

    fn resource(
        &self,
        record: Record,
        entry: Entry,
        parent_id: String,
        hidden: bool,
    ) -> Result<Resource> {
        let processing = processing::state(self.catalog.connection(), &record.location)?;
        Ok(resource(record, entry, parent_id, hidden, processing))
    }

    pub fn set_processing_options(
        &self,
        id: &str,
        revision: &str,
        indexing: Option<bool>,
        faces: Option<bool>,
    ) -> Result<Resource> {
        if indexing.is_none() && faces.is_none() {
            return Err(Error::Invalid(
                "choose an indexing or face matching setting",
            ));
        }
        let entry = self.get(id)?;
        if entry.trashed() {
            return Err(Error::Invalid(
                "restore the item before changing processing",
            ));
        }
        check_revision(revision, &entry.revision)?;
        self.check_subtree_visibility(&entry)?;
        if indexing == Some(false) && entry.processing.indexing_disabled_by_parent {
            return Err(Error::Conflict("Indexing is disabled by a parent folder"));
        }
        if faces == Some(false) && entry.processing.face_matching_disabled_by_parent {
            return Err(Error::Conflict(
                "Face matching is disabled by a parent folder",
            ));
        }
        processing::set(
            self.catalog.connection(),
            &entry.id,
            &entry.location,
            indexing,
            faces,
        )?;
        self.get(&entry.id)
    }

    pub fn indexing_allowed(&self, job: &Job) -> Result<bool> {
        let Some(record) = self.catalog.by_id(&job.id)? else {
            return Ok(false);
        };
        Ok(record.location.area == Area::Files
            && !processing::state(self.catalog.connection(), &record.location)?.indexing_disabled)
    }

    pub fn vault_unlocked(&self) -> bool {
        self.vault_unlocked.get()
    }

    pub fn with_vault_access<T>(&self, unlocked: bool, operation: impl FnOnce(&Self) -> T) -> T {
        // FileApi holds the Store mutex for the full synchronous operation.
        // Indexing and recovery run without a client visibility scope.
        let _access = VaultAccess {
            unlocked: &self.vault_unlocked,
            previous: self.vault_unlocked.replace(unlocked),
        };
        operation(self)
    }

    fn check_visibility(&self, location: &Location) -> Result<bool> {
        let hidden = self.catalog.location_hidden(location)?;
        if hidden && !self.vault_unlocked() {
            return Err(Error::NotFound);
        }
        Ok(hidden)
    }

    fn check_subtree_visibility(&self, entry: &Resource) -> Result<()> {
        if !self.vault_unlocked()
            && entry.entry.kind == Kind::Directory
            && self.catalog.has_hidden_descendant(&entry.location)?
        {
            return Err(Error::Conflict("Unlock the vault to change this folder"));
        }
        Ok(())
    }

    pub fn set_entries_hidden(&self, ids: &[String], hidden: bool) -> Result<()> {
        if !self.vault_unlocked() {
            return Err(Error::Forbidden);
        }
        if !(1..=500).contains(&ids.len()) {
            return Err(Error::Invalid("select one to 500 items"));
        }
        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            let entry = self.get(id)?;
            if entry.trashed() || entry.location.path.is_empty() {
                return Err(Error::Invalid("select files or folders in the drive"));
            }
            entries.push(entry.id);
        }
        self.catalog.set_entries_hidden(&entries, hidden)
    }

    pub fn get(&self, id: &str) -> Result<Resource> {
        if id.is_empty() {
            let location = Location::new(Area::Files, "");
            let entry = self.metadata(&location)?;
            return self.resource(
                self.catalog.register(&location, &entry)?,
                entry,
                String::new(),
                false,
            );
        }
        let id = parse_id(id)?;
        let record = self.catalog.by_id(&id)?.ok_or(Error::NotFound)?;
        let hidden = self.check_visibility(&record.location)?;
        let entry = self.metadata(&record.location)?;
        if !record.identity.matches(&entry) {
            return Err(Error::Stale);
        }
        let parent_id = if record.location.path.is_empty() || record.origin.is_some() {
            String::new()
        } else {
            let parent = record.location.parent();
            self.catalog.register(&parent, &self.metadata(&parent)?)?.id
        };
        self.resource(record, entry, parent_id, hidden)
    }

    pub fn get_path(&self, id: &str, path: &[String]) -> Result<Resource> {
        let mut current = self.get(id)?;
        for name in path {
            validate_name(name)?;
            if current.trashed() || current.entry.kind != Kind::Directory {
                return Err(Error::NotFound);
            }
            let location = current.location.child(name);
            let hidden = self.check_visibility(&location)?;
            let entry = self.metadata(&location)?;
            let record = self.catalog.register(&location, &entry)?;
            current = self.resource(record, entry, current.id, hidden)?;
        }
        Ok(current)
    }

    pub fn list(&self, id: &str, size: u32, token: &str) -> Result<Page> {
        let parent = self.directory(id)?;
        self.list_at(&parent.location, &parent.id, &parent.revision, size, token)
    }

    pub fn list_trash(&self, size: u32, token: &str) -> Result<Page> {
        let location = Location::new(Area::Trash, "");
        let revision = revision("", &self.metadata(&location)?);
        self.list_at(&location, "", &revision, size, token)
    }

    fn list_at(
        &self,
        location: &Location,
        parent_id: &str,
        dir_revision: &str,
        size: u32,
        token: &str,
    ) -> Result<Page> {
        let limit = page_limit(size)?;
        // Visibility decisions change page membership without touching the
        // filesystem directory revision used by mutation preconditions.
        let token_revision = format!(
            "{dir_revision}:{}:{}",
            self.vault_unlocked(),
            self.catalog.visibility_sequence()?
        );
        let cursor = decode_cursor(token, parent_id, &token_revision)?;
        let excluded = if self.vault_unlocked() {
            HashSet::new()
        } else {
            self.catalog.hidden_children(location)?
        };
        let (mut entries, total) = self.root(location.area).list_counted_where(
            &location.path,
            cursor.as_ref().map(|cursor| cursor.after.as_str()),
            limit + 1,
            |name| !excluded.contains(name),
        )?;
        if revision(parent_id, &self.metadata(location)?) != dir_revision {
            return Err(Error::Stale);
        }
        let next = if entries.len() > limit {
            entries.truncate(limit);
            let cursor = Cursor {
                scope: parent_id.to_owned(),
                revision: token_revision,
                after: entries[limit - 1].name.clone(),
            };
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor)?)
        } else {
            String::new()
        };
        let page: Vec<_> = entries
            .into_iter()
            .map(|named| (location.child(&named.name), named.entry))
            .collect();
        let entries = self
            .catalog
            .register_page(&page)?
            .into_iter()
            .zip(page)
            .map(|(record, (_, entry))| {
                let hidden = self.check_visibility(&record.location)?;
                self.resource(record, entry, parent_id.to_owned(), hidden)
            })
            .collect::<Result<_>>()?;
        Ok(Page {
            entries,
            next,
            total,
        })
    }

    pub fn changes(&self, after: u64, size: u32) -> Result<Vec<Change>> {
        self.catalog
            .changes(after, page_limit(size)?, self.vault_unlocked())
    }

    pub fn search_folder_prefix(&self, folder_id: &str) -> Result<String> {
        if folder_id.is_empty() {
            return Ok(String::new());
        }
        let folder = self.directory(folder_id)?;
        if folder.trashed() {
            return Err(Error::Invalid("search folder is in the trash"));
        }
        Ok(folder.location.child("").path)
    }

    pub fn search(
        &self,
        expression: &str,
        filters: &SearchFilter,
        limit: usize,
    ) -> Result<(Vec<SearchHit>, bool)> {
        let candidates = index::candidates(
            self.catalog.connection(),
            expression,
            filters,
            4 * (limit + 1),
            self.vault_unlocked(),
        )?;
        let mut hits = Vec::new();
        for candidate in candidates {
            let Some(entry) =
                self.current_search_entry(&candidate.id, Some(&candidate.revision))?
            else {
                continue;
            };
            if entry.location.path != candidate.path {
                continue;
            }
            if hits.len() == limit {
                return Ok((hits, true));
            }
            hits.push(self.search_hit(entry)?);
        }
        Ok((hits, false))
    }

    pub fn semantic_hits(&self, candidates: Vec<Candidate>) -> Result<Vec<SearchHit>> {
        let mut hits = Vec::new();
        for candidate in candidates {
            if let Some(entry) = self.current_indexed_entry(
                &candidate.id,
                &candidate.revision,
                candidate.content_hash.as_deref(),
            )? {
                let mut hit = self.search_hit(entry)?;
                hit.embedding = Some(candidate.embedding);
                hits.push(hit);
            }
        }
        Ok(hits)
    }

    pub fn current_image_neighbors(
        &self,
        id: &str,
        revision: &str,
        matches: Vec<Match>,
    ) -> Result<Vec<Match>> {
        if matches.is_empty() || !self.has_current_image(id, revision)? {
            return Ok(Vec::new());
        }
        let mut neighbors = Vec::new();
        for hit in matches {
            if self
                .current_indexed_entry(&hit.source.file_id, &hit.source.revision, None)?
                .is_some()
            {
                neighbors.push(hit);
                if neighbors.len() == 5 {
                    break;
                }
            }
        }
        Ok(neighbors)
    }

    pub fn has_current_image(&self, id: &str, revision: &str) -> Result<bool> {
        Ok(self.current_indexed_entry(id, revision, None)?.is_some())
    }

    fn current_indexed_entry(
        &self,
        id: &str,
        revision: &str,
        hash: Option<&[u8]>,
    ) -> Result<Option<Resource>> {
        let Some(entry) = self.current_search_entry(id, Some(revision))? else {
            return Ok(None);
        };
        let current = self
            .catalog
            .connection()
            .prepare_cached(
                "SELECT EXISTS (
                SELECT 1 FROM search_state WHERE entry_id=?1 AND revision=?2
                AND indexed_revision=?2 AND indexed_path=?3 AND content_sha256 IS ?4
            )",
            )?
            .query_row(
                rusqlite::params![id, revision, entry.location.path, hash],
                |row| row.get::<_, bool>(0),
            )?;
        Ok(current.then_some(entry))
    }

    pub fn vector_files(
        &self,
        token: &str,
        photos_only: bool,
        include_videos: bool,
    ) -> Result<(Vec<VectorFile>, String)> {
        const PAGE_SIZE: usize = 128;
        const VIDEO_EXTENSIONS: [&str; 9] = [
            "avi", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "ogv", "webm",
        ];
        let after = if token.is_empty() {
            String::new()
        } else {
            parse_id(token)?
        };
        let sql = format!(
            "SELECT e.id,
                    CASE WHEN s.indexed_path=e.path AND s.indexed_revision=s.revision
                         THEN s.revision END,
                    s.content_sha256, t.topic, CASE WHEN ?3 THEN s.capture_date END
             FROM entries e LEFT JOIN search_state s ON e.id=s.entry_id
             LEFT JOIN image_topic_overrides t ON t.entry_id=e.id
             WHERE e.id>?1 AND e.area=0 AND e.path!=''
               AND (NOT ?3 OR s.entry_kind=1 AND s.extension IN (SELECT value FROM json_each(?4)))
               AND (?5 OR {VISIBLE_ENTRY})
             ORDER BY e.id LIMIT ?2"
        );
        let mut query = self.catalog.connection().prepare_cached(&sql)?;
        let mut extensions = index::PHOTO_EXTENSIONS.to_vec();
        if include_videos {
            extensions.extend(VIDEO_EXTENSIONS);
        }
        let extensions = serde_json::to_string(&extensions)?;
        let mut rows = query.query(rusqlite::params![
            after,
            PAGE_SIZE as i64 + 1,
            photos_only,
            extensions,
            self.vault_unlocked(),
        ])?;
        let mut candidates = Vec::new();
        while let Some(row) = rows.next()? {
            candidates.push((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ));
        }
        let has_next = candidates.len() > PAGE_SIZE;
        candidates.truncate(PAGE_SIZE);
        let next = if has_next {
            candidates
                .last()
                .map(|(id, ..)| id.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut files = Vec::new();
        for (id, indexed_revision, content_hash, override_topic, capture_date) in candidates {
            if let Some(entry) = self.current_search_entry(&id, None)?
                && entry.entry.kind == Kind::File
            {
                let extension = index::file_extension(&entry.name, Kind::File);
                let photo = index::PHOTO_EXTENSIONS.contains(&extension.as_str());
                if photos_only
                    && !(photo || include_videos && VIDEO_EXTENSIONS.contains(&extension.as_str()))
                {
                    continue;
                }
                let supports_image_topic = image_extension(&extension);
                let photo_people = if photos_only && photo {
                    index::photo_people(self.catalog.connection(), &entry.id)?
                } else {
                    Vec::new()
                };
                let faces = if photos_only && faces::supports_file(&entry.name, entry.entry.kind) {
                    faces::list_metadata(self.catalog.connection(), &entry.id, &entry.revision)?
                } else {
                    Vec::new()
                };
                let indexed = indexed_revision.as_deref() == Some(entry.revision.as_str());
                let animal_types =
                    if photos_only && faces::supports_file(&entry.name, entry.entry.kind) {
                        faces::animal_types(self.catalog.connection(), &entry.id, &entry.revision)?
                    } else {
                        Vec::new()
                    };
                files.push(VectorFile {
                    indexed,
                    content_hash,
                    supports_image_topic,
                    image_topic_override: override_topic.filter(|_| supports_image_topic),
                    photo_people,
                    faces,
                    animal_types,
                    capture_date: capture_date.filter(|_| indexed).unwrap_or_default(),
                    hit: self.search_hit(entry)?,
                });
            }
        }
        Ok((files, next))
    }

    fn current_search_entry(&self, id: &str, revision: Option<&str>) -> Result<Option<Resource>> {
        match self.get(id) {
            Ok(entry) if !entry.trashed() && revision.is_none_or(|rev| entry.revision == rev) => {
                Ok(Some(entry))
            }
            Ok(_) | Err(Error::NotFound | Error::Stale | Error::Forbidden) => Ok(None),
            Err(Error::Storage(error)) if omitted_entry(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn search_hit(&self, entry: Resource) -> Result<SearchHit> {
        Ok(SearchHit {
            tags: index::tags(self.catalog.connection(), &entry.id)?,
            path: entry.location.path.clone(),
            entry,
            embedding: None,
        })
    }

    pub fn set_tags(&self, id: &str, expected: &str, tags: Vec<String>) -> Result<Vec<String>> {
        let entry = self.live_entry(id, expected)?;
        let tags = index::normalized_tags(tags)?;
        index::replace_tags(self.catalog.connection(), &entry.id, &tags)?;
        Ok(tags)
    }

    pub fn set_image_topics(
        &self,
        targets: Vec<(String, String)>,
        topic: Option<String>,
    ) -> Result<Option<String>> {
        if !(1..=32).contains(&targets.len()) {
            return Err(Error::Invalid("select one to 32 images"));
        }
        let topic = topic
            .as_deref()
            .map(index::normalized_image_topic)
            .transpose()?;
        let mut seen = HashSet::with_capacity(targets.len());
        let mut images = Vec::with_capacity(targets.len());
        for (id, expected_revision) in targets {
            let entry = self.live_entry(&id, &expected_revision)?;
            let extension = index::file_extension(&entry.name, entry.entry.kind);
            if !image_extension(&extension) {
                return Err(Error::Invalid(
                    "image topics require supported raster files",
                ));
            }
            if !seen.insert(entry.id.clone()) {
                return Err(Error::Invalid("each image may appear once"));
            }
            images.push((entry.id, extension));
        }
        index::replace_image_topics(self.catalog.connection(), &images, topic.as_deref())?;
        Ok(topic)
    }

    pub fn set_photo_people(
        &self,
        id: &str,
        expected: &str,
        people: Vec<String>,
    ) -> Result<Vec<String>> {
        let entry = self.live_entry(id, expected)?;
        let extension = index::file_extension(&entry.name, entry.entry.kind);
        if !index::PHOTO_EXTENSIONS.contains(&extension.as_str()) {
            return Err(Error::Invalid("people labels require a photo"));
        }
        let people = index::normalized_photo_people(people)?;
        index::replace_photo_people(self.catalog.connection(), &entry.id, &extension, &people)?;
        Ok(people)
    }

    pub fn next_face_job(
        &self,
        after: &str,
        model: &str,
        max_file_bytes: u64,
    ) -> Result<Option<Job>> {
        faces::next_job(self.catalog.connection(), after, model, max_file_bytes)
    }

    pub fn face_progress(
        &self,
        model: &str,
        max_file_bytes: u64,
    ) -> Result<super::progress::FaceCounts> {
        faces::progress(
            self.catalog.connection(),
            model,
            max_file_bytes,
            self.vault_unlocked(),
        )
    }

    pub fn caption_progress(&self, model: &str) -> Result<super::progress::CaptionCounts> {
        Ok(captions::counts(
            self.catalog.connection(),
            model,
            self.vault_unlocked(),
        )?)
    }

    pub fn fail_face_scan(&self, job: &Job, model: &str) -> Result<bool> {
        faces::fail(self.catalog.connection(), job, model)
    }

    pub fn current_face_job(&self, job: &Job) -> Result<bool> {
        self.with_vault_access(true, |store| {
            let current = store.current_search_entry(&job.id, Some(&job.revision))?;
            Ok(current.is_some_and(|entry| {
                entry.location.path == job.path && !entry.processing.face_matching_disabled
            }))
        })
    }

    pub fn save_face_scan(
        &self,
        job: &Job,
        model: &str,
        digest: Option<&[u8; 32]>,
        detections: impl Into<FaceScan>,
    ) -> Result<()> {
        if self.current_face_job(job)? {
            faces::save(self.catalog.connection(), job, model, digest, detections)?;
        }
        Ok(())
    }

    pub fn photo_faces(
        &self,
        id: &str,
        revision: &str,
        omit_groups: bool,
        pets_only: bool,
    ) -> Result<faces::PhotoFaces> {
        let entry = self.live_entry(id, revision)?;
        if entry.entry.kind != Kind::File {
            return Err(Error::Invalid("face details require a file"));
        }
        let conn = self.catalog.connection();
        let mut faces = faces::list(conn, &entry.id, &entry.revision)?;
        faces.retain(|face| face.animal_type.is_empty() != pets_only);
        let scanned = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM face_scans WHERE entry_id=?1 AND revision=?2)",
            rusqlite::params![entry.id, entry.revision],
            |row| row.get(0),
        )?;
        if omit_groups {
            return Ok((faces, Vec::new(), scanned));
        }
        let sql = format!(
            "SELECT g.id, g.name, f.entry_id, f.revision FROM face_groups g
             JOIN photo_faces f ON f.group_id=g.id
             JOIN entries e ON e.id=f.entry_id JOIN search_state s ON s.entry_id=e.id
             WHERE e.area=0 AND f.revision=s.revision AND f.hidden=0
               AND (?1 OR {VISIBLE_ENTRY}) AND (f.animal_type<>'')=?2
             ORDER BY (g.name<>'') DESC, g.id, f.ordinal LIMIT 16384"
        );
        let mut query = conn.prepare(&sql)?;
        let candidates =
            query.query_map(rusqlite::params![self.vault_unlocked(), pets_only], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
        let mut groups = Vec::new();
        let mut seen = HashSet::new();
        for candidate in candidates {
            let (id, name, entry_id, revision) = candidate?;
            if seen.contains(&id)
                || self
                    .current_search_entry(&entry_id, Some(&revision))?
                    .is_none()
            {
                continue;
            }
            seen.insert(id.clone());
            groups.push((id, name));
            if groups.len() == 4096 {
                break;
            }
        }
        Ok((faces, groups, scanned))
    }

    pub fn face_scan_status(
        &self,
        id: &str,
        revision: &str,
        snapshot: &super::progress::FaceSnapshot,
    ) -> Result<faces::ScanStatus> {
        let entry = self.live_entry(id, revision)?;
        faces::scan_status(self.catalog.connection(), &entry, snapshot)
    }

    pub fn correct_photo_face(
        &self,
        id: &str,
        revision: &str,
        face: &str,
        change: Correction,
    ) -> Result<Face> {
        let entry = self.live_entry(id, revision)?;
        if !faces::supports_file(&entry.name, entry.entry.kind) {
            return Err(Error::Invalid(
                "face corrections require a supported image, document, or video",
            ));
        }
        faces::correct(
            self.catalog.connection(),
            &entry.id,
            &entry.revision,
            face,
            change,
            self.vault_unlocked(),
        )
    }

    pub fn files_root(&self) -> Arc<Root> {
        self.files.clone()
    }

    pub fn observe_path(&self, path: &str) -> Result<Option<Kind>> {
        let location = Location::new(Area::Files, path);
        match self.files.metadata(path) {
            Ok(entry) => {
                self.catalog.register(&location, &entry)?;
                Ok(Some(entry.kind))
            }
            Err(error) if absent_from_catalog(&error) && !path.is_empty() => {
                self.catalog.remove_missing(&location)?;
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn observe_batch(&self, paths: &[String]) -> Result<Vec<String>> {
        let mut batch = Vec::with_capacity(paths.len());
        let mut directories = Vec::new();
        for path in paths {
            match self.files.metadata(path) {
                Ok(entry) => {
                    if entry.kind == Kind::Directory {
                        directories.push(path.clone());
                    }
                    batch.push((Location::new(Area::Files, path), entry));
                }
                Err(error)
                    if omitted_entry(&error) || error.kind() == io::ErrorKind::InvalidInput => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.catalog.register_page(&batch)?;
        Ok(directories)
    }

    pub fn prune_index(&self, after: &str, limit: usize) -> Result<Option<String>> {
        let paths = self.catalog.paths_after(after, limit)?;
        for path in &paths {
            if let Err(error) = self.files.metadata(path) {
                if absent_from_catalog(&error) || error.kind() == io::ErrorKind::InvalidInput {
                    self.catalog
                        .remove_missing(&Location::new(Area::Files, path))?;
                } else if error.kind() != io::ErrorKind::PermissionDenied {
                    return Err(error.into());
                }
            }
        }
        Ok(paths.into_iter().last())
    }

    pub fn index_jobs(&self, limit: usize) -> Result<Vec<Job>> {
        index::jobs(self.catalog.connection(), limit)
    }

    pub fn schedule_extraction(&self) -> Result<()> {
        index::schedule_extraction(self.catalog.connection())
    }

    pub fn indexing_progress(&self) -> Result<(u64, u64, bool)> {
        index::progress(self.catalog.connection(), true)
    }

    pub fn visible_indexing_progress(&self) -> Result<Option<(u64, u64, bool)>> {
        if self.catalog.has_hidden_live_entries()? {
            return index::progress(self.catalog.connection(), false).map(Some);
        }
        Ok(None)
    }

    pub fn write_index_batch(&self, documents: Vec<(Job, Option<Document>)>) -> Result<()> {
        let mut ready = Vec::with_capacity(documents.len());
        let mut retry = Vec::new();
        for (job, document) in documents {
            if !self.indexing_allowed(&job)? {
                continue;
            }
            if let Some(document) = document
                && self
                    .files
                    .metadata(&job.path)
                    .is_ok_and(|entry| revision(&job.id, &entry) == job.revision)
            {
                if document.retry {
                    retry.push(Job {
                        id: job.id.clone(),
                        path: job.path.clone(),
                        revision: job.revision.clone(),
                    });
                }
                ready.push((job, document));
            } else {
                retry.push(job);
            }
        }
        index::write_batch(self.catalog.connection(), &ready)?;
        for job in retry {
            self.retry_index(&job)?;
        }
        Ok(())
    }

    fn retry_index(&self, job: &Job) -> Result<()> {
        if let Err(error) = self.observe_path(&job.path) {
            tracing::debug!(%error, "could not reobserve file for search");
        }
        index::retry(self.catalog.connection(), job)
    }

    pub fn rebuild_search(&self) -> Result<()> {
        index::rebuild(self.catalog.connection())
    }

    pub fn create_directory(
        &self,
        parent_id: &str,
        name: &str,
        expected_parent: &str,
    ) -> Result<Resource> {
        let parent = self.live_parent(parent_id, expected_parent)?;
        validate_name(name)?;
        let target = parent.location.child(name);
        self.check_visibility(&target)?;
        if let Some(entry) = self.optional_metadata(&target)? {
            if entry.kind != Kind::Directory {
                return Err(Error::Exists);
            }
            return self.get_path(&parent.id, &[name.to_owned()]);
        }
        let id = new_id();
        let stage = Location::new(Area::Stage, &id);
        self.stage.create_dir(&stage.path)?;
        self.publish_staged(id, stage, target, Action::Created, "")
    }

    pub fn move_entry(
        &self,
        id: &str,
        expected: &str,
        parent_id: &str,
        name: &str,
        expected_parent: &str,
        replace_revisions: &[String],
    ) -> Result<Resource> {
        let source = self.live_entry(id, expected)?;
        let parent = self.live_parent(parent_id, expected_parent)?;
        validate_name(name)?;
        let target = parent.location.child(name);
        if source.location.path == target.path {
            return Ok(source);
        }
        if parent
            .location
            .path
            .strip_prefix(&source.location.path)
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('/'))
        {
            return Err(Error::Invalid("cannot move a directory into itself"));
        }
        self.relocate(source, target, Action::Moved, replace_revisions)
    }

    pub fn plan_copy(
        &self,
        id: &str,
        expected: &str,
        parent_id: &str,
        name: &str,
        expected_parent: &str,
        replace_revision: &str,
    ) -> Result<CopyJob> {
        let source = self.live_entry(id, expected)?;
        let parent = self.live_parent(parent_id, expected_parent)?;
        validate_name(name)?;
        if source.entry.kind != Kind::File {
            return Err(Error::Invalid("copy requires a regular file"));
        }
        let target = parent.location.child(name);
        if source.location.path == target.path {
            return Err(Error::Conflict(
                "choose a different destination for the copy",
            ));
        }
        self.check_file_target(&target, replace_revision)?;
        Ok(CopyJob {
            files: self.files.clone(),
            source,
            parent_id: parent.id,
            parent_revision: expected_parent.to_owned(),
            replace_revision: replace_revision.to_owned(),
            name: name.to_owned(),
            stage: StagedCopy {
                root: self.stage.clone(),
                name: new_id(),
                cleanup: false,
            },
        })
    }

    pub fn finish_copy(&self, mut job: CopyJob) -> Result<Resource> {
        self.live_entry(&job.source.id, &job.source.revision)?;
        let parent = self.live_parent(&job.parent_id, &job.parent_revision)?;
        let target = parent.location.child(&job.name);
        self.check_file_target(&target, &job.replace_revision)?;
        let id = job.stage.name.clone();
        let stage = Location::new(Area::Stage, &id);
        // Once an intent can refer to this stage, recovery owns its lifecycle.
        job.stage.cleanup = false;
        self.publish_staged(id, stage, target, Action::Copied, &job.replace_revision)
    }

    pub fn trash(&self, id: &str, expected: &str) -> Result<Resource> {
        let source = self.live_entry(id, expected)?;
        self.check_subtree_visibility(&source)?;
        self.trash_resource(source)
    }

    fn trash_resource(&self, source: Resource) -> Result<Resource> {
        let slot = Location::new(Area::Trash, &source.id);
        self.mutate(Intent {
            id: source.id,
            from: source.location,
            to: slot,
            identity: Identity::new(&source.entry),
            action: Action::Trashed,
            origin: Some(Origin {
                parent_id: source.parent_id,
                name: source.name,
                trashed_at: Some(super::catalog::unix_seconds()),
            }),
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        })
    }

    pub fn restore(
        &self,
        id: &str,
        expected: &str,
        replace_revisions: &[String],
    ) -> Result<Resource> {
        let source = self.get(id)?;
        check_revision(expected, &source.revision)?;
        let origin = source
            .origin
            .as_ref()
            .ok_or(Error::Invalid("entry is not a trash item"))?;
        let parent = self.directory(&origin.parent_id)?;
        if parent.trashed() {
            return Err(Error::Conflict("restore the original parent first"));
        }
        let target = parent.location.child(&origin.name);
        self.relocate(source, target, Action::Restored, replace_revisions)
    }

    fn relocate(
        &self,
        source: Resource,
        target: Location,
        action: Action,
        approved: &[String],
    ) -> Result<Resource> {
        self.check_subtree_visibility(&source)?;
        if source.location.area == target.area
            && source
                .location
                .path
                .strip_prefix(&target.path)
                .is_some_and(|suffix| suffix.starts_with('/'))
        {
            return Err(Error::Invalid("cannot merge a directory with its ancestor"));
        }
        let mut conflicts = Vec::new();
        self.collect_replacements(
            &source.location,
            source.entry.kind,
            &target,
            0,
            &mut conflicts,
        )?;
        if conflicts
            .iter()
            .any(|(_, revision)| !approved.contains(revision))
        {
            return Err(Error::ReplacementRequired(conflicts));
        }
        if approved.len() != conflicts.len() {
            return Err(Error::Stale);
        }
        self.move_or_merge(source, target, action, approved)
    }

    fn collect_replacements(
        &self,
        source: &Location,
        kind: Kind,
        target: &Location,
        depth: usize,
        conflicts: &mut Vec<(String, String)>,
    ) -> Result<()> {
        self.check_visibility(source)?;
        self.check_visibility(target)?;
        let Some(existing) = self.optional_metadata(target)? else {
            return Ok(());
        };
        match (kind, existing.kind) {
            (Kind::File, Kind::File) => {
                if conflicts.len() == MAX_REPLACEMENTS {
                    return Err(Error::Conflict(
                        "move or restore smaller groups to review the file replacements",
                    ));
                }
                let record = self.catalog.register(target, &existing)?;
                conflicts.push((target.path.clone(), revision(&record.id, &existing)));
            }
            (Kind::Directory, Kind::Directory) => {
                if depth == MAX_MERGE_DEPTH {
                    return Err(Error::Conflict("folder merge exceeds maximum depth"));
                }
                let mut after = None;
                loop {
                    let page = self.root(source.area).list(
                        &source.path,
                        after.as_deref(),
                        MAX_PAGE_SIZE,
                    )?;
                    if page.is_empty() {
                        break;
                    }
                    after = page.last().map(|child| child.name.clone());
                    for child in page {
                        self.collect_replacements(
                            &source.child(&child.name),
                            child.entry.kind,
                            &target.child(&child.name),
                            depth + 1,
                            conflicts,
                        )?;
                    }
                }
            }
            _ => return Err(Error::Exists),
        }
        Ok(())
    }

    fn move_or_merge(
        &self,
        source: Resource,
        target: Location,
        action: Action,
        approved: &[String],
    ) -> Result<Resource> {
        let mut replace_revision = String::new();
        if let Some(existing) = self.optional_metadata(&target)? {
            match (source.entry.kind, existing.kind) {
                (Kind::Directory, Kind::Directory) => {
                    let destination = self.catalog.register(&target, &existing)?;
                    let root = self.root(source.location.area);
                    let identity = Identity::new(&source.entry);
                    if !identity.unchanged(&self.metadata(&source.location)?) {
                        return Err(Error::Stale);
                    }
                    let mut after = None;
                    loop {
                        let page =
                            root.list(&source.location.path, after.as_deref(), MAX_PAGE_SIZE)?;
                        if page.is_empty() {
                            break;
                        }
                        after = page.last().map(|child| child.name.clone());
                        for child in page {
                            let location = source.location.child(&child.name);
                            let hidden = self.check_visibility(&location)?;
                            let record = self.catalog.register(&location, &child.entry)?;
                            let item =
                                self.resource(record, child.entry, source.id.clone(), hidden)?;
                            self.move_or_merge(item, target.child(&child.name), action, approved)?;
                        }
                    }
                    // This only removes an empty folder. External or unsupported
                    // children left behind keep the source directory in place.
                    if !identity.matches_after_rename(&self.metadata(&source.location)?) {
                        return Err(Error::Stale);
                    }
                    root.remove_dir(&source.location.path).map_err(|error| {
                        if error.kind() == io::ErrorKind::DirectoryNotEmpty {
                            Error::Conflict(
                                "remaining entries prevented removal of the source folder",
                            )
                        } else {
                            error.into()
                        }
                    })?;
                    self.sync_parent(&source.location)?;
                    self.catalog.remove_missing(&source.location)?;
                    return self.get(&destination.id);
                }
                (Kind::File, Kind::File) => {
                    let record = self.catalog.register(&target, &existing)?;
                    replace_revision = revision(&record.id, &existing);
                    if !approved.contains(&replace_revision) {
                        return Err(Error::Stale);
                    }
                }
                _ => return Err(Error::Exists),
            }
        }
        self.publish(
            Intent {
                id: source.id,
                from: source.location,
                to: target,
                identity: Identity::new(&source.entry),
                action,
                origin: None,
                upload_id: None,
                preserve_hidden: false,
                preserve_processing: (false, false),
            },
            &replace_revision,
        )
    }

    fn check_file_target(&self, target: &Location, approved: &str) -> Result<Option<Resource>> {
        self.check_visibility(target)?;
        let Some(existing) = self.optional_metadata(target)? else {
            return Ok(None);
        };
        if existing.kind != Kind::File {
            return Err(Error::Exists);
        }
        let record = self.catalog.register(target, &existing)?;
        let existing = self.get(&record.id)?;
        if approved != existing.revision {
            return Err(Error::ReplacementRequired(vec![(
                target.path.clone(),
                existing.revision,
            )]));
        }
        Ok(Some(existing))
    }

    fn publish(&self, intent: Intent, approved: &str) -> Result<Resource> {
        self.check_visibility(&intent.to)?;
        if !approved.is_empty()
            && let Some(existing) = self.check_file_target(&intent.to, approved)?
        {
            let source = self.metadata(&intent.from)?;
            if !intent.identity.unchanged(&source) || source.kind != Kind::File {
                return Err(Error::Stale);
            }
            if source.ino == existing.entry.ino && source.dev == existing.entry.dev {
                return Err(Error::Conflict(
                    "source and destination refer to the same file",
                ));
            }
            // Both moves use the durable mutation journal, and NOREPLACE keeps
            // an external writer's new file safe if it occupies the name.
            self.trash_resource(existing)?;
        }
        self.mutate(intent)
    }

    pub fn delete_trash_entry(&self, id: &str, expected: &str) -> Result<()> {
        let source = self.get(id)?;
        check_revision(expected, &source.revision)?;
        if !source.trashed() || source.location.path != source.id || source.origin.is_none() {
            return Err(Error::Invalid("select a rubbish-bin item"));
        }
        self.check_subtree_visibility(&source)?;
        let intent = Intent {
            id: source.id,
            from: source.location,
            to: Location::new(Area::Stage, format!("purge-{}", new_id())),
            identity: Identity::new(&source.entry),
            action: Action::Purged,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        if !self
            .catalog
            .begin_purge(&intent, super::catalog::unix_seconds())?
        {
            return Err(Error::Stale);
        }
        let renamed = self
            .trash
            .rename(&intent.from.path, &self.stage, &intent.to.path);
        self.recover()?;
        renamed?;
        Ok(())
    }

    pub fn prepare_expired_trash(&self, now: i64) -> Result<bool> {
        // Expiry is derived from the durable trash timestamp, never source mtime.
        // A bounded batch of renames releases the Store lock before tree removal.
        let expired = self.catalog.expired_trash(now, 8)?;
        let more = expired.len() == 8;
        for record in expired {
            let entry = match self.optional_metadata(&record.location) {
                Ok(Some(entry)) => entry,
                Ok(None) => {
                    self.catalog.remove_missing(&record.location)?;
                    continue;
                }
                Err(error) => {
                    self.catalog
                        .retry_trash(&record.id, now.saturating_add(60))?;
                    tracing::warn!(id = %record.id, %error, "rubbish-bin item expiry will retry");
                    continue;
                }
            };
            if !record.identity.matches(&entry) {
                self.catalog
                    .retry_trash(&record.id, now.saturating_add(60))?;
                tracing::warn!(id = %record.id, "changed rubbish-bin item expiry will retry");
                continue;
            }
            let intent = Intent {
                id: record.id,
                from: record.location,
                to: Location::new(Area::Stage, format!("purge-{}", new_id())),
                identity: Identity::new(&entry),
                action: Action::Removed,
                origin: None,
                upload_id: None,
                preserve_hidden: false,
                preserve_processing: (false, false),
            };
            if !self.catalog.begin_purge(&intent, now)? {
                continue;
            }
            if let Err(error) = self
                .trash
                .rename(&intent.from.path, &self.stage, &intent.to.path)
            {
                self.recover()?;
                self.catalog
                    .retry_trash(&intent.id, now.saturating_add(60))?;
                tracing::warn!(id = %intent.id, %error, "rubbish-bin item staging will retry");
                continue;
            }
            self.recover()?;
        }
        Ok(more)
    }

    pub fn next_purge_job(&self) -> Result<Option<PurgeJob>> {
        Ok(self
            .catalog
            .purge_jobs(super::catalog::unix_seconds(), 1)?
            .into_iter()
            .next()
            .map(|(name, identity)| PurgeJob {
                root: self.stage.clone(),
                name,
                identity,
            }))
    }

    pub fn retry_purge_job(&self, job: &PurgeJob) -> Result<()> {
        self.catalog
            .retry_purge(&job.name, super::catalog::unix_seconds().saturating_add(60))
    }

    pub fn finish_purge_job(&self, job: &PurgeJob) -> Result<()> {
        match self.stage.metadata(&job.name) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.stage.sync_dir("")?;
                self.catalog.finish_purge(&job.name)
            }
            Err(error) => Err(error.into()),
            Ok(_) => Err(Error::Conflict("rubbish-bin cleanup is incomplete")),
        }
    }

    pub fn upload_target(
        &self,
        parent_id: &str,
        name: &str,
        expected: &str,
        replace_revision: &str,
    ) -> Result<UploadTarget> {
        let parent = self.live_parent(parent_id, expected)?;
        validate_name(name)?;
        self.check_file_target(&parent.location.child(name), replace_revision)?;
        Ok(UploadTarget {
            parent_id: parent.id,
            name: name.to_owned(),
            parent_revision: expected.to_owned(),
            replace_revision: replace_revision.to_owned(),
        })
    }

    pub fn authorize_upload_target(&self, target: &UploadTarget) -> Result<()> {
        let parent = self.directory(&target.parent_id)?;
        self.check_visibility(&parent.location.child(&target.name))?;
        Ok(())
    }

    pub fn committed_upload(&self, id: &str) -> Result<Option<Resource>> {
        self.catalog
            .published(id)?
            .map(|entry_id| self.get(&entry_id))
            .transpose()
    }

    pub fn publish_upload(
        &self,
        id: &str,
        target: &UploadTarget,
        expected_parent: &str,
        staging_name: &str,
        verified: &StageIdentity,
        replace_revision: &str,
    ) -> Result<Resource> {
        if let Some(entry) = self.committed_upload(id)? {
            return Ok(entry);
        }
        let parent = self.live_parent(&target.parent_id, expected_parent)?;
        validate_name(&target.name)?;
        validate_name(staging_name)?;
        let from = Location::new(Area::Uploads, staging_name);
        let entry = self.metadata(&from)?;
        if entry.dev != verified.dev
            || entry.ino != verified.ino
            || entry.size != verified.size
            || entry.mtime_sec != verified.mtime_secs
            || entry.mtime_nsec != verified.mtime_nsecs
        {
            return Err(Error::Stale);
        }
        let to = parent.location.child(&target.name);
        self.check_file_target(&to, replace_revision)?;
        self.publish(
            Intent {
                id: new_id(),
                from,
                to,
                identity: Identity::new(&entry),
                action: Action::Uploaded,
                origin: None,
                upload_id: Some(id.to_owned()),
                preserve_hidden: false,
                preserve_processing: (false, false),
            },
            replace_revision,
        )
    }

    pub fn download(&self, id: &str) -> Result<(File, Resource)> {
        let entry = self.get(id)?;
        if entry.trashed() || entry.entry.kind != Kind::File {
            return Err(Error::NotFound);
        }
        let file = self.files.open_file(&entry.location.path)?;
        let opened = Entry::from_file(&file)?;
        check_revision(&entry.revision, &revision(&entry.id, &opened))?;
        Ok((file, entry))
    }

    pub fn save_text(&self, id: &str, expected: &str, text: &str) -> Result<Resource> {
        let (original, resource) = self.download(id)?;
        check_revision(expected, &resource.revision)?;
        if text.len() as u64 > TEXT_EDIT_LIMIT
            || resource.entry.size > TEXT_EDIT_LIMIT
            || text.contains('\0')
        {
            return Err(Error::Invalid(
                "editing requires a UTF-8 text file up to 128 KiB",
            ));
        }
        let mut previous = String::new();
        original
            .take(TEXT_EDIT_LIMIT + 1)
            .read_to_string(&mut previous)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::InvalidData {
                    Error::Invalid("editing requires UTF-8 text")
                } else {
                    error.into()
                }
            })?;
        if previous.contains('\0') || previous.len() as u64 > TEXT_EDIT_LIMIT {
            return Err(Error::Invalid(
                "editing requires a UTF-8 text file up to 128 KiB",
            ));
        }
        self.live_entry(id, expected)?;
        if previous == text {
            return Ok(resource);
        }
        let id = new_id();
        let mut staged = StagedCopy {
            root: self.stage.clone(),
            name: id.clone(),
            cleanup: false,
        };
        let mut file = self.stage.create_file(&id)?;
        staged.cleanup = true;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        self.stage.sync_dir("")?;
        let from = Location::new(Area::Stage, &id);
        let identity = Identity::new(&self.metadata(&from)?);
        let current = self.live_entry(&resource.id, expected)?;
        let preserve_hidden = self.catalog.explicitly_hidden(&current.id)?;
        let preserve_processing = processing::explicit(self.catalog.connection(), &current.id)?;
        self.trash_resource(current)?;
        let result = self.mutate(Intent {
            id,
            from,
            to: resource.location,
            identity,
            action: Action::Modified,
            origin: None,
            upload_id: None,
            preserve_hidden,
            preserve_processing,
        });
        if result.is_err() && self.catalog.pending()?.is_some() {
            staged.cleanup = false;
        }
        result
    }

    pub fn storage_file_types(&self) -> Result<Vec<(String, u64)>> {
        self.catalog.storage_file_types(self.vault_unlocked())
    }

    fn directory(&self, id: &str) -> Result<Resource> {
        let entry = self.get(id)?;
        if entry.entry.kind != Kind::Directory {
            return Err(Error::Invalid("parent must be a directory"));
        }
        Ok(entry)
    }

    fn live_parent(&self, id: &str, expected: &str) -> Result<Resource> {
        let parent = self.directory(id)?;
        if parent.trashed() {
            return Err(Error::Conflict("parent is in the trash"));
        }
        check_revision(expected, &parent.revision)?;
        Ok(parent)
    }

    fn live_entry(&self, id: &str, expected: &str) -> Result<Resource> {
        let entry = self.get(id)?;
        if entry.trashed() || entry.location.path.is_empty() {
            return Err(Error::Conflict("entry cannot be changed"));
        }
        check_revision(expected, &entry.revision)?;
        Ok(entry)
    }

    fn publish_staged(
        &self,
        id: String,
        stage: Location,
        to: Location,
        action: Action,
        replace_revision: &str,
    ) -> Result<Resource> {
        let entry = self.metadata(&stage)?;
        self.stage.sync_dir("")?;
        let intent = Intent {
            id,
            from: stage,
            to,
            identity: Identity::new(&entry),
            action,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        self.publish(intent, replace_revision)
    }

    fn mutate(&self, intent: Intent) -> Result<Resource> {
        if !intent.identity.unchanged(&self.metadata(&intent.from)?) {
            return Err(Error::Stale);
        }
        self.catalog.begin(&intent)?;
        let source = self.root(intent.from.area);
        let destination = self.root(intent.to.area);
        if let Err(error) = source.rename(&intent.from.path, destination, &intent.to.path) {
            self.recover()?;
            return Err(error.into());
        }
        self.recover()?;
        self.get(&intent.id)
    }

    pub fn recover(&self) -> Result<()> {
        let Some(intent) = self.catalog.pending()? else {
            return Ok(());
        };
        if self.catalog.purge_rollback()? {
            return self.recover_purge_rollback(&intent);
        }
        if let Some(entry) = self.optional_metadata(&intent.from)? {
            if !intent.identity.matches(&entry) {
                return Err(Error::Inconsistent);
            }
            self.catalog.abort()?;
            if intent.from.area == Area::Stage {
                self.remove_staged(&intent.from.path, entry.kind)?;
            }
            return Ok(());
        }
        let entry = self
            .optional_metadata(&intent.to)?
            .filter(|entry| intent.identity.matches_after_rename(entry))
            .ok_or(Error::Inconsistent)?;
        if intent.is_purge()
            && !self
                .catalog
                .purge_allowed(&intent, super::catalog::unix_seconds())?
        {
            // A backwards clock adjustment must not shorten retention. Put an
            // unexpired staged item back before exposing normal operation again.
            self.catalog.begin_purge_rollback()?;
            return self.recover_purge_rollback(&intent);
        }
        self.sync_parent(&intent.from)?;
        self.sync_parent(&intent.to)?;
        self.catalog.finish(&intent, &entry)?;
        Ok(())
    }

    fn recover_purge_rollback(&self, intent: &Intent) -> Result<()> {
        if !intent.is_purge() {
            return Err(Error::Inconsistent);
        }
        let entry = match self.optional_metadata(&intent.from)? {
            Some(entry) => {
                if self.optional_metadata(&intent.to)?.is_some() {
                    return Err(Error::Inconsistent);
                }
                entry
            }
            None => {
                let staged = self.metadata(&intent.to)?;
                if !intent.identity.matches_after_rename(&staged) {
                    return Err(Error::Inconsistent);
                }
                self.stage
                    .rename(&intent.to.path, &self.trash, &intent.from.path)?;
                self.metadata(&intent.from)?
            }
        };
        // The durable rollback phase permits rename-induced ctime changes even
        // without birth times. Refresh identity and clear the intent atomically.
        if !intent.identity.matches_after_rename(&entry) {
            return Err(Error::Inconsistent);
        }
        self.sync_parent(&intent.from)?;
        self.sync_parent(&intent.to)?;
        self.catalog.finish_purge_rollback(intent, &entry)
    }

    fn clean_stage(&self) -> Result<()> {
        let mut after = None;
        loop {
            let entries = self.stage.list("", after.as_deref(), MAX_PAGE_SIZE)?;
            if entries.is_empty() {
                break;
            }
            after = entries.last().map(|entry| entry.name.clone());
            for named in entries {
                if self.catalog.has_purge_job(&named.name)? {
                    continue;
                }
                self.remove_staged(&named.name, named.entry.kind)?;
            }
        }
        Ok(())
    }

    fn remove_staged(&self, path: &str, kind: Kind) -> Result<()> {
        match kind {
            Kind::Directory => self.stage.remove_dir(path)?,
            Kind::File => self.stage.remove_file(path)?,
        }
        Ok(())
    }

    fn root(&self, area: Area) -> &Root {
        match area {
            Area::Files => &self.files,
            Area::Trash => &self.trash,
            Area::Stage => &self.stage,
            Area::Uploads => &self.uploads,
        }
    }

    fn metadata(&self, location: &Location) -> Result<Entry> {
        Ok(self.root(location.area).metadata(&location.path)?)
    }

    fn optional_metadata(&self, location: &Location) -> Result<Option<Entry>> {
        match self.metadata(location) {
            Ok(entry) => Ok(Some(entry)),
            Err(Error::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn sync_parent(&self, location: &Location) -> Result<()> {
        self.root(location.area).sync_dir(&location.parent().path)?;
        Ok(())
    }
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

fn absent_from_catalog(error: &io::Error) -> bool {
    omitted_entry(error)
        && (error.kind() != io::ErrorKind::PermissionDenied || error.raw_os_error().is_none())
}

pub(super) fn parse_id(id: &str) -> Result<String> {
    Uuid::try_parse(id)
        .map(|id| id.to_string())
        .map_err(|_| Error::Invalid("invalid resource ID"))
}

fn resource(
    record: Record,
    entry: Entry,
    parent_id: String,
    hidden: bool,
    processing: ProcessingState,
) -> Resource {
    let name = record.origin.as_ref().map_or_else(
        || record.location.name().to_owned(),
        |origin| origin.name.clone(),
    );
    Resource {
        revision: revision(&record.id, &entry),
        id: record.id,
        parent_id,
        name,
        entry,
        hidden,
        processing,
        location: record.location,
        origin: record.origin,
    }
}

pub(super) fn revision(id: &str, entry: &Entry) -> String {
    let mut hash = Sha256::new();
    hash.update(id.as_bytes());
    for value in [entry.dev, entry.ino, entry.size] {
        hash.update(value.to_le_bytes());
    }
    for value in [
        entry.mtime_sec,
        entry.mtime_nsec,
        entry.ctime_sec,
        entry.ctime_nsec,
    ] {
        hash.update(value.to_le_bytes());
    }
    URL_SAFE_NO_PAD.encode(hash.finalize())
}

fn check_revision(expected: &str, current: &str) -> Result<()> {
    if expected.is_empty() {
        return Err(Error::Invalid("a revision precondition is required"));
    }
    if expected != current {
        return Err(Error::Stale);
    }
    Ok(())
}

fn page_limit(size: u32) -> Result<usize> {
    match size as usize {
        0 => Ok(DEFAULT_PAGE_SIZE),
        size if size <= MAX_PAGE_SIZE => Ok(size),
        _ => Err(Error::Invalid("page size exceeds 500")),
    }
}

fn decode_cursor(token: &str, scope: &str, revision: &str) -> Result<Option<Cursor>> {
    if token.is_empty() {
        return Ok(None);
    }
    let invalid = || Error::Invalid("invalid page token");
    if token.len() > MAX_TOKEN_BYTES {
        return Err(invalid());
    }
    let decoded = URL_SAFE_NO_PAD.decode(token).map_err(|_| invalid())?;
    let cursor: Cursor = serde_json::from_slice(&decoded).map_err(|_| invalid())?;
    if cursor.scope != scope {
        return Err(invalid());
    }
    validate_name(&cursor.after).map_err(|_| invalid())?;
    if cursor.revision != revision {
        return Err(Error::Stale);
    }
    Ok(Some(cursor))
}

fn require_directory(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err(Error::Invalid("storage directory must be a real directory"));
    }
    Ok(metadata)
}

fn make_directory(path: &Path, mode: u32) -> Result<fs::Metadata> {
    match DirBuilder::new().mode(mode).create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    require_directory(path)
}

fn private_directory(path: &Path) -> Result<()> {
    let metadata = make_directory(path, 0o700)?;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(Error::Invalid("storage state directories must be private"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod retention_tests;

#[cfg(test)]
#[path = "vault_tests.rs"]
mod vault_tests;

#[cfg(test)]
#[path = "processing_tests.rs"]
mod processing_tests;

#[cfg(test)]
#[path = "face_progress_tests.rs"]
mod face_progress_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_batch_rolls_back_on_failure_and_rechecks_extracted_revisions() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        for name in ["first.txt", "second.txt"] {
            fs::write(
                data.path().join("files").join(name),
                "original batch content",
            )
            .unwrap();
            store.observe_path(name).unwrap();
        }
        let read_batch = || {
            store
                .index_jobs(24)
                .unwrap()
                .into_iter()
                .map(|job| {
                    let document = Document::read(&store.files_root(), &job, None).unwrap();
                    (job, document)
                })
                .collect()
        };
        let conn = store.catalog.connection();
        conn.execute_batch(
            "CREATE TEMP TRIGGER fail_dequeue BEFORE DELETE ON index_jobs
             WHEN old.entry_id=(SELECT max(entry_id) FROM index_jobs)
             BEGIN SELECT RAISE(ABORT, 'synthetic batch failure'); END;",
        )
        .unwrap();
        assert!(store.write_index_batch(read_batch()).is_err());
        let count: i64 = conn
            .query_row("SELECT count(*) FROM file_search", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(store.index_jobs(24).unwrap().len(), 2);
        conn.execute_batch("DROP TRIGGER fail_dequeue").unwrap();

        let batch: Vec<_> = read_batch();
        let changed_path = batch[1].0.path.clone();
        let old_revision = batch[1].0.revision.clone();
        fs::write(
            data.path().join("files").join(&changed_path),
            "replacement batch content after extraction",
        )
        .unwrap();
        store.write_index_batch(batch).unwrap();
        let original = index::search_expression("original").unwrap();
        assert_eq!(
            store
                .search(&original, &SearchFilter::default(), 10)
                .unwrap()
                .0
                .len(),
            1
        );
        let pending = store.index_jobs(24).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].path, changed_path);
        assert_ne!(pending[0].revision, old_revision);
        store.write_index_batch(read_batch()).unwrap();
        let replacement = index::search_expression("replacement").unwrap();
        assert_eq!(
            store
                .search(&replacement, &SearchFilter::default(), 10)
                .unwrap()
                .0
                .len(),
            1
        );
        assert!(store.index_jobs(24).unwrap().is_empty());
    }

    #[test]
    fn recovers_a_rename_that_reached_disk_before_the_catalog() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        fs::write(data.path().join("files/before"), b"example").unwrap();
        let root = store.get("").unwrap();
        let before = store.list(&root.id, 1, "").unwrap().entries.remove(0);
        let intent = Intent {
            id: before.id.clone(),
            from: before.location,
            to: Location::new(Area::Files, "after"),
            identity: Identity::new(&before.entry),
            action: Action::Moved,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        store.catalog.begin(&intent).unwrap();
        store.files.rename("before", &store.files, "after").unwrap();
        drop(store);

        let store = Store::open(data.path()).unwrap();
        assert_eq!(store.get(&before.id).unwrap().name, "after");
        let events = store.changes(0, 10).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, Action::Created as i32);
        assert_eq!(events[1].kind, Action::Moved as i32);
        assert_eq!(events[1].entry_id, before.id);
        store.recover().unwrap();
        assert_eq!(store.changes(0, 10).unwrap().len(), 2);
    }
}
