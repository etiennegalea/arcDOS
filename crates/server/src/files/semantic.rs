use std::{
    collections::HashSet,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use arcdos_filesystem::{Entry, Kind, Root};
use arcdos_vector::{Chunk, EmbeddingReader, EmbeddingStore, ExactIndex, Match, Model, Snapshot};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use tokio::{
    sync::Semaphore,
    task::{JoinError, JoinHandle, spawn_blocking},
    time::{Instant, sleep},
};

use super::ai_client::{AiClient, AiError, EmbeddingModel, Embeddings, MAX_IMAGE_BYTES};
use super::catalog::{HAS_HIDDEN_LIVE_ENTRIES, VISIBLE_ENTRY};
use super::processing::INDEXING_ALLOWED;
use super::progress::IndexingProgress;
use super::store::revision;

const PAGE: usize = 64;
const CHUNK_CHARS: usize = 1024;
const MAX_CHUNKS: usize = 8;
// Nearest-neighbor ranking alone also returns unrelated documents. Apply an
// absolute relevance floor before rank fusion, including for a one-file corpus.
// Calibrated against the pinned MiniLM model; this is not a probability.
const SNAPSHOT_BUDGET: usize = 32 * 1024 * 1024;
const CHUNK_METADATA_BYTES: usize = 512;
const MODEL_POLL: Duration = Duration::from_secs(15);
const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(5);
const IMAGE_TOPICS: [(&str, &str); 16] = [
    ("airplane", "a photo of an airplane"),
    ("bicycle", "a photo of a bicycle"),
    ("bird", "a photo of a bird"),
    ("building", "a photo of a building"),
    ("car", "a photo of a car"),
    ("cat", "a photo of a cat"),
    ("document", "an image of a printed document"),
    ("dog", "a photo of a dog"),
    ("flower", "a photo of a flower"),
    ("food", "a photo of a meal"),
    ("kayak", "a photo of a kayak"),
    ("landscape", "a photo of a natural landscape"),
    ("person", "a photo of a person"),
    ("sailboat", "a photo of a sailboat"),
    ("screenshot", "a screenshot of a computer screen"),
    ("train", "a photo of a train"),
];
const IMAGE_TOPIC_MINIMUM: f32 = 0.23;
const IMAGE_TOPIC_MARGIN: f32 = 0.01;
// The map needs a stronger visual relationship than the search results graph.
const MAP_IMAGE_LINK_MINIMUM: f32 = 0.70;
type TopicVectors = Arc<[Vec<f32>]>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum EmbeddingKind {
    #[default]
    Text,
    Image,
}

impl EmbeddingKind {
    fn database(self) -> &'static str {
        match self {
            Self::Text => "semantic.db",
            Self::Image => "image-semantic.db",
        }
    }

    fn model_version(self) -> &'static str {
        match self {
            Self::Text => "text-prefix-8x1024-content-v2",
            Self::Image => "image-content-v1",
        }
    }

    fn minimum_similarity(self) -> f32 {
        match self {
            Self::Text => 0.30,
            Self::Image => 0.23,
        }
    }

    pub fn link_threshold(self) -> f32 {
        match self {
            Self::Text => 0.30,
            Self::Image => 0.55,
        }
    }
}

pub(super) fn image_extension(extension: &str) -> bool {
    matches!(
        extension,
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "avif"
    )
}

#[derive(Debug, thiserror::Error)]
pub(super) enum SemanticError {
    #[error("semantic index unavailable")]
    Unavailable,
    #[error("semantic search is busy")]
    Busy,
    #[error("embedding model changed")]
    ModelChanged,
    #[error(transparent)]
    Worker(#[from] AiError),
    #[error(transparent)]
    Catalog(#[from] rusqlite::Error),
    #[error(transparent)]
    Embeddings(#[from] arcdos_vector::Error),
    #[error(transparent)]
    Task(#[from] JoinError),
    #[error(transparent)]
    Storage(#[from] io::Error),
}

type Result<T> = std::result::Result<T, SemanticError>;
type Current = Arc<RwLock<Option<Arc<Published>>>>;

struct Published {
    model: String,
    dimensions: usize,
    index: Option<Snapshot<ExactIndex>>,
    topics: Option<TopicVectors>,
}

impl Published {
    fn rank(
        &self,
        state: &Path,
        query: &[f32],
        limit: usize,
        vault_unlocked: bool,
    ) -> Result<Vec<(Match, &[f32])>> {
        let index = self.index.as_ref().ok_or(SemanticError::Unavailable)?;
        let hidden = if vault_unlocked {
            HashSet::new()
        } else {
            hidden_snapshot_ids(state, index)?
        };
        if hidden.is_empty() {
            return Ok(index.search_with_vectors(query, limit)?);
        }
        Ok(index
            .search_with_vectors_where(query, limit, |source| !hidden.contains(&source.file_id))?)
    }
}

fn hidden_snapshot_ids(state: &Path, index: &Snapshot<ExactIndex>) -> Result<HashSet<String>> {
    // Load only IDs represented by the bounded snapshot, even if a large folder is hidden.
    let catalog = Connection::open_with_flags(
        state.join("metadata.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    catalog.busy_timeout(Duration::from_millis(250))?;
    if !catalog.query_row(HAS_HIDDEN_LIVE_ENTRIES, [], |row| row.get::<_, bool>(0))? {
        return Ok(HashSet::new());
    }
    let ids: HashSet<_> = index
        .sources()
        .map(|source| source.file_id.as_str())
        .collect();
    let encoded = serde_json::to_string(&ids).map_err(|_| SemanticError::Unavailable)?;
    let sql = format!(
        "SELECT e.id FROM json_each(?1) ids CROSS JOIN entries e
         WHERE e.id=ids.value AND e.area=0 AND NOT ({VISIBLE_ENTRY})"
    );
    let mut statement = catalog.prepare(&sql)?;
    Ok(statement
        .query_map([encoded], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[derive(Default)]
pub(super) struct Candidate {
    pub id: String,
    pub revision: String,
    pub content_hash: Option<Vec<u8>>,
    pub embedding: SearchEmbedding,
}

#[derive(Default)]
pub(super) struct SearchEmbedding {
    pub kind: EmbeddingKind,
    pub model_id: String,
    pub distance: f32,
    pub vector: Vec<f32>,
}

pub(super) struct SemanticIndex {
    worker: AiClient,
    kind: EmbeddingKind,
    current: Current,
    state: PathBuf,
    search_slot: Arc<Semaphore>,
    neighbors_slot: Arc<Semaphore>,
    task: JoinHandle<()>,
}

impl SemanticIndex {
    pub fn start(
        data_root: &Path,
        root: Arc<Root>,
        worker: AiClient,
        kind: EmbeddingKind,
        progress: IndexingProgress,
    ) -> Self {
        let current = Current::default();
        if kind == EmbeddingKind::Text {
            progress.semantic(kind, true, false);
        }
        let state = data_root.join("state");
        let task = tokio::spawn(run(
            state.clone(),
            root,
            worker.clone(),
            kind,
            current.clone(),
            progress,
        ));
        Self {
            worker,
            kind,
            current,
            state,
            search_slot: Arc::new(Semaphore::new(1)),
            neighbors_slot: Arc::new(Semaphore::new(1)),
            task,
        }
    }

    pub async fn candidates(
        &self,
        query: String,
        limit: usize,
        vault_unlocked: bool,
    ) -> Result<Vec<Candidate>> {
        let permit = self
            .search_slot
            .clone()
            .try_acquire_owned()
            .map_err(|_| SemanticError::Busy)?;
        let published = self
            .current
            .read()
            .map_err(|_| SemanticError::Unavailable)?
            .as_ref()
            .filter(|published| published.index.is_some())
            .cloned()
            .ok_or(SemanticError::Unavailable)?;
        let kind = self.kind;
        let state = self.state.clone();
        let embeddings = self.worker.embed(kind, &[query]).await?;
        if !same_model(&published.model, published.dimensions, &embeddings, 1) {
            return Err(SemanticError::ModelChanged);
        }
        spawn_blocking(move || {
            let _permit = permit;
            let mut seen = HashSet::new();
            let model_id = model_id(&published.model);
            Ok(published
                .rank(
                    &state,
                    &embeddings.vectors[0],
                    limit.clamp(1, 100),
                    vault_unlocked,
                )?
                .into_iter()
                .take_while(|(hit, _)| hit.distance <= 1.0 - kind.minimum_similarity())
                .filter_map(|(hit, vector)| {
                    let source = hit.source;
                    let (revision, content_hash) = match kind {
                        EmbeddingKind::Text => {
                            let (revision, hash) = source_identity(&source.revision)?;
                            (revision, Some(hash))
                        }
                        EmbeddingKind::Image => (source.revision.as_str(), None),
                    };
                    seen.insert(source.file_id.clone()).then(|| Candidate {
                        id: source.file_id,
                        revision: revision.to_owned(),
                        content_hash,
                        embedding: SearchEmbedding {
                            kind,
                            model_id: model_id.clone(),
                            distance: hit.distance,
                            vector: vector.to_vec(),
                        },
                    })
                })
                .collect())
        })
        .await?
    }

    pub fn vector_source(&self) -> Option<VectorSource> {
        let published = self.current.read().ok()?;
        self.source(published.as_ref()?).ok()
    }

    fn source(&self, published: &Published) -> Result<VectorSource> {
        Ok(VectorSource {
            model: Model::new(
                &published.model,
                self.kind.model_version(),
                published.dimensions,
            )?,
            model_id: model_id(&published.model),
            path: self.state.join(self.kind.database()),
            topics: published.topics.clone(),
        })
    }

    pub async fn image_neighbors(
        &self,
        id: String,
        revision: String,
        vault_unlocked: bool,
    ) -> Result<Vec<Match>> {
        let permit = self
            .neighbors_slot
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| SemanticError::Unavailable)?;
        let published = self
            .current
            .read()
            .map_err(|_| SemanticError::Unavailable)?
            .clone();
        let Some(published) = published.filter(|published| published.index.is_some()) else {
            return Ok(Vec::new());
        };
        let source = self.source(&published)?;
        let state = self.state.clone();
        spawn_blocking(move || {
            let _permit = permit;
            let Some(vector) = source.open()?.file_vector(&id, &revision, None)? else {
                return Ok(Vec::new());
            };
            Ok(published
                .rank(&state, &vector, 32, vault_unlocked)?
                .into_iter()
                .map(|(hit, _)| hit)
                .take_while(|hit| hit.distance <= 1.0 - MAP_IMAGE_LINK_MINIMUM)
                .filter(|hit| hit.source.file_id != id)
                .collect())
        })
        .await?
    }
}

pub(super) struct VectorSource {
    model: Model,
    model_id: String,
    path: PathBuf,
    topics: Option<TopicVectors>,
}

impl VectorSource {
    pub fn open(&self) -> Result<VectorReader<'_>> {
        Ok(VectorReader {
            source: self,
            embeddings: EmbeddingReader::open(&self.path)?,
        })
    }
}

pub(super) struct VectorReader<'a> {
    source: &'a VectorSource,
    embeddings: EmbeddingReader,
}

pub(super) struct FileVector {
    pub model_id: String,
    pub position: [f32; 3],
    pub image_topic: String,
}

impl VectorReader<'_> {
    pub fn file(
        &self,
        id: &str,
        revision: &str,
        hash: Option<&[u8]>,
    ) -> Result<Option<FileVector>> {
        Ok(self
            .file_vector(id, revision, hash)?
            .map(|vector| FileVector {
                model_id: self.source.model_id.clone(),
                position: project(&vector),
                image_topic: self
                    .source
                    .topics
                    .as_ref()
                    .and_then(|topics| image_topic(&vector, topics))
                    .unwrap_or_default()
                    .to_owned(),
            }))
    }

    fn file_vector(
        &self,
        id: &str,
        revision: &str,
        hash: Option<&[u8]>,
    ) -> Result<Option<Vec<f32>>> {
        let revision = hash.map_or_else(
            || revision.to_owned(),
            |hash| derived_revision(revision, hash),
        );
        Ok(self
            .embeddings
            .file_vector(&self.source.model, id, &revision)?)
    }
}

fn image_topic(vector: &[f32], prototypes: &[Vec<f32>]) -> Option<&'static str> {
    let mut best = ("", f32::NEG_INFINITY);
    let mut second = f32::NEG_INFINITY;
    for ((label, _), prototype) in IMAGE_TOPICS.iter().zip(prototypes) {
        let score = vector
            .iter()
            .zip(prototype)
            .map(|(a, b)| a * b)
            .sum::<f32>();
        if score > best.1 {
            second = best.1;
            best = (label, score);
        } else {
            second = second.max(score);
        }
    }
    (best.1 >= IMAGE_TOPIC_MINIMUM && best.1 - second >= IMAGE_TOPIC_MARGIN).then_some(best.0)
}

fn model_id(model: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(model.as_bytes()))
}

pub(super) fn project(vector: &[f32]) -> [f32; 3] {
    let mut point = [0.0; 3];
    for (index, &value) in vector.iter().enumerate() {
        // Fixed pseudo-random signs keep projection axes identical across requests.
        let mut bits = (index as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        bits ^= bits >> 31;
        for (axis, coordinate) in point.iter_mut().enumerate() {
            *coordinate += if bits & (1 << axis) == 0 {
                value
            } else {
                -value
            };
        }
    }
    point
}

impl Drop for SemanticIndex {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn run(
    state: PathBuf,
    root: Arc<Root>,
    worker: AiClient,
    kind: EmbeddingKind,
    current: Current,
    progress: IndexingProgress,
) {
    loop {
        match maintain(&state, &root, &worker, kind, &current, &progress).await {
            Ok(()) => sleep(MODEL_POLL).await,
            Err(error) => {
                progress.semantic_failed(kind);
                tracing::debug!(%error, ?kind, "semantic indexing will retry");
                sleep(RETRY).await;
            }
        }
    }
}

async fn maintain(
    state: &Path,
    root: &Arc<Root>,
    worker: &AiClient,
    kind: EmbeddingKind,
    current: &Current,
    progress: &IndexingProgress,
) -> Result<()> {
    let Some(mut model) = available_model(worker, kind, current, progress).await? else {
        return Ok(());
    };
    progress.semantic(kind, true, false);
    let mut db = open(state.to_path_buf(), &model, kind).await?;
    let mut topics = load_image_topics(worker, kind, &model).await;
    publish(&db, current, topics.clone()).await?;
    let mut health_at = Instant::now() + MODEL_POLL;
    let mut publish_at = Instant::now() + SNAPSHOT_INTERVAL;
    let mut dirty = false;
    // Keep retries visible until a complete subsequent pass has succeeded.
    // A failed job can sit behind the scan cursor, so a later empty page alone
    // must not report the index as complete.
    let mut pass_failed = false;
    let mut previous_pass_failed = false;
    let mut pass_generation = progress.document_generation();
    loop {
        if Instant::now() >= health_at {
            let Some(reported) = available_model(worker, kind, current, progress).await? else {
                return Ok(());
            };
            if reported != model {
                db = open(state.to_path_buf(), &reported, kind).await?;
                model = reported;
                topics = load_image_topics(worker, kind, &model).await;
                publish(&db, current, topics.clone()).await?;
                dirty = false;
                pass_failed = false;
                previous_pass_failed = false;
            } else if kind == EmbeddingKind::Image && topics.is_none() {
                topics = load_image_topics(worker, kind, &model).await;
                if topics.is_some() {
                    publish(&db, current, topics.clone()).await?;
                    dirty = false;
                }
            }
            health_at = Instant::now() + MODEL_POLL;
        }
        let generation = progress.document_generation();
        let (starting_pass, (job, pruned, idle)) =
            with_db(&db, |db| Ok((db.after.is_empty(), db.next()?))).await?;
        if starting_pass {
            pass_generation = generation;
        }
        let had_job = job.is_some();
        dirty |= pruned;
        let mut wait = if idle {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(150)
        };
        if let Some(job) = job {
            progress.semantic(kind, true, pass_failed || previous_pass_failed);
            match process_job(&db, root, worker, &model, job).await {
                Ok(changed) => dirty |= changed,
                Err(error @ SemanticError::ModelChanged) => return Err(error),
                Err(error) => {
                    pass_failed = true;
                    tracing::debug!(%error, ?kind, "file embedding will retry on the next scan");
                    wait = RETRY;
                }
            }
        }
        if dirty && Instant::now() >= publish_at {
            publish(&db, current, topics.clone()).await?;
            publish_at = Instant::now() + SNAPSHOT_INTERVAL;
            dirty = false;
        }
        if idle {
            previous_pass_failed = pass_failed;
            pass_failed = false;
        }
        let retrying = pass_failed || previous_pass_failed;
        if idle && !retrying {
            progress.semantic_pass_complete(kind, pass_generation);
        }
        progress.semantic(kind, had_job || dirty || retrying, retrying);
        sleep(wait).await;
    }
}

async fn available_model(
    worker: &AiClient,
    kind: EmbeddingKind,
    current: &Current,
    progress: &IndexingProgress,
) -> Result<Option<EmbeddingModel>> {
    let model = worker.health(kind).await?;
    if model.is_none() {
        *current.write().map_err(|_| SemanticError::Unavailable)? = None;
        progress.semantic_disabled(kind);
    }
    Ok(model)
}

fn same_model(model: &str, dimensions: usize, embeddings: &Embeddings, count: usize) -> bool {
    embeddings.model == model
        && embeddings.vectors.len() == count
        && embeddings
            .vectors
            .iter()
            .all(|vector| vector.len() == dimensions)
}

async fn load_image_topics(
    worker: &AiClient,
    kind: EmbeddingKind,
    model: &EmbeddingModel,
) -> Option<TopicVectors> {
    if kind != EmbeddingKind::Image {
        return None;
    }
    let prompts = IMAGE_TOPICS.map(|(_, prompt)| prompt.to_owned());
    let embeddings = worker.embed(kind, &prompts).await.ok()?;
    if !same_model(&model.model, model.dimensions, &embeddings, prompts.len()) {
        return None;
    }
    let mut vectors = embeddings.vectors;
    for vector in &mut vectors {
        let norm = vector
            .iter()
            .map(|value| f64::from(*value).powi(2))
            .sum::<f64>()
            .sqrt();
        for value in vector {
            *value = (f64::from(*value) / norm) as f32;
        }
    }
    Some(vectors.into())
}

async fn open(
    state: PathBuf,
    model: &EmbeddingModel,
    kind: EmbeddingKind,
) -> Result<Arc<Mutex<IndexDb>>> {
    let dimensions = model.dimensions;
    let model = model.model.clone();
    spawn_blocking(move || {
        Ok(Arc::new(Mutex::new(IndexDb::open(
            &state, model, dimensions, kind,
        )?)))
    })
    .await?
}

async fn with_db<T: Send + 'static>(
    db: &Arc<Mutex<IndexDb>>,
    operation: impl FnOnce(&mut IndexDb) -> Result<T> + Send + 'static,
) -> Result<T> {
    let db = db.clone();
    spawn_blocking(move || {
        let mut db = db.lock().map_err(|_| SemanticError::Unavailable)?;
        operation(&mut db)
    })
    .await?
}

async fn publish(
    db: &Arc<Mutex<IndexDb>>,
    current: &Current,
    topics: Option<TopicVectors>,
) -> Result<()> {
    let current = current.clone();
    with_db(db, move |db| {
        let mut snapshot = db.snapshot()?;
        snapshot.topics = topics;
        *current.write().map_err(|_| SemanticError::Unavailable)? = Some(Arc::new(snapshot));
        Ok(())
    })
    .await
}

struct Job {
    id: String,
    path: String,
    revision: String,
    content_hash: Option<Vec<u8>>,
    texts: Vec<String>,
    image_hash: Option<[u8; 32]>,
}

impl Job {
    fn embedding_revision(&self) -> String {
        self.content_hash.as_ref().map_or_else(
            || self.revision.clone(),
            |hash| derived_revision(&self.revision, hash),
        )
    }
}

async fn process_job(
    db: &Arc<Mutex<IndexDb>>,
    root: &Arc<Root>,
    worker: &AiClient,
    model: &EmbeddingModel,
    job: Job,
) -> Result<bool> {
    if job.content_hash.is_some() {
        let Some(job) = current_job(db, job).await? else {
            return Ok(false);
        };
        let embeddings = worker.embed(EmbeddingKind::Text, &job.texts).await?;
        if !same_model(&model.model, model.dimensions, &embeddings, job.texts.len()) {
            return Err(SemanticError::ModelChanged);
        }
        return with_db(db, move |db| db.save(job, embeddings.vectors)).await;
    }

    let read_root = root.clone();
    let (job, bytes) = spawn_blocking(move || {
        let bytes = read_image(&read_root, &job.id, &job.path, &job.revision)?;
        Ok::<_, io::Error>((job, bytes))
    })
    .await??;
    let (job, embeddings) = match bytes {
        ImageRead::Stale => return Ok(false),
        ImageRead::Unsupported => (job, None),
        ImageRead::Ready(bytes, digest) => {
            let Some(mut job) = current_job(db, job).await? else {
                return Ok(false);
            };
            job.image_hash = Some(digest);
            (job, worker.embed_image(bytes).await?)
        }
    };
    if embeddings
        .as_ref()
        .is_some_and(|result| !same_model(&model.model, model.dimensions, result, 1))
    {
        return Err(SemanticError::ModelChanged);
    }
    let root = root.clone();
    with_db(db, move |db| {
        if !root
            .metadata(&job.path)
            .is_ok_and(|entry| revision(&job.id, &entry) == job.revision)
        {
            return Ok(false);
        }
        match embeddings {
            Some(result) => db.save(job, result.vectors),
            None if db.is_current(&job)? => {
                db.reject_image(&job)?;
                db.embeddings.remove_file(&job.id)?;
                Ok(true)
            }
            None => Ok(false),
        }
    })
    .await
}

async fn current_job(db: &Arc<Mutex<IndexDb>>, job: Job) -> Result<Option<Job>> {
    with_db(db, move |db| Ok(db.is_current(&job)?.then_some(job))).await
}

pub(super) enum ImageRead {
    Stale,
    Unsupported,
    Ready(Vec<u8>, [u8; 32]),
}

pub(super) fn read_image(
    root: &Root,
    id: &str,
    path: &str,
    expected: &str,
) -> io::Result<ImageRead> {
    read_bounded_file(root, id, path, expected, MAX_IMAGE_BYTES)
}

pub(super) fn read_bounded_file(
    root: &Root,
    id: &str,
    path: &str,
    expected: &str,
    limit: u64,
) -> io::Result<ImageRead> {
    let before = match root.metadata(path) {
        Ok(entry) => entry,
        Err(error) if arcdos_filesystem::omitted_entry(&error) => return Ok(ImageRead::Stale),
        Err(error) => return Err(error),
    };
    if before.kind != Kind::File || revision(id, &before) != expected {
        return Ok(ImageRead::Stale);
    }
    if !(1..=limit).contains(&before.size) {
        return Ok(ImageRead::Unsupported);
    }
    let file = match root.open_file(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return Ok(ImageRead::Unsupported);
        }
        Err(error) if arcdos_filesystem::omitted_entry(&error) => return Ok(ImageRead::Stale),
        Err(error) => return Err(error),
    };
    if Entry::from_file(&file)? != before {
        return Ok(ImageRead::Stale);
    }
    let mut bytes = Vec::new();
    (&file).take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != before.size || Entry::from_file(&file)? != before {
        return Ok(ImageRead::Stale);
    }
    let digest = Sha256::digest(&bytes).into();
    Ok(ImageRead::Ready(bytes, digest))
}

// Derived text can change after an extractor upgrade without changing the source
// file. Keep that identity private to embeddings; file API hits retain the live
// filesystem revision used by the normal authorization/revision checks.
fn derived_revision(revision: &str, content_hash: &[u8]) -> String {
    format!("{revision}:{}", URL_SAFE_NO_PAD.encode(content_hash))
}

fn source_identity(revision: &str) -> Option<(&str, Vec<u8>)> {
    let (source, encoded_hash) = revision.split_once(':')?;
    let content_hash = URL_SAFE_NO_PAD.decode(encoded_hash).ok()?;
    (content_hash.len() == 32).then_some((source, content_hash))
}

struct IndexDb {
    catalog: Connection,
    embeddings: EmbeddingStore,
    model_key: String,
    model: Model,
    dimensions: usize,
    kind: EmbeddingKind,
    after: String,
    prune_after: String,
}

impl IndexDb {
    fn open(
        state: &Path,
        model_key: String,
        dimensions: usize,
        kind: EmbeddingKind,
    ) -> Result<Self> {
        let model = Model::new(&model_key, kind.model_version(), dimensions)?;
        let mode = match kind {
            EmbeddingKind::Text => OpenFlags::SQLITE_OPEN_READ_ONLY,
            EmbeddingKind::Image => OpenFlags::SQLITE_OPEN_READ_WRITE,
        };
        let catalog = Connection::open_with_flags(
            state.join("metadata.db"),
            mode | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        catalog.busy_timeout(Duration::from_millis(250))?;
        Ok(Self {
            catalog,
            embeddings: EmbeddingStore::open(&state.join(kind.database()))?,
            model_key,
            model,
            dimensions,
            kind,
            after: String::new(),
            prune_after: String::new(),
        })
    }

    fn next(&mut self) -> Result<(Option<Job>, bool, bool)> {
        let pruned = self.prune()?;
        let sql = format!(
            "SELECT s.entry_id, s.revision,
                    (e.area=0 AND e.path=s.indexed_path AND s.indexed_revision=s.revision
                     AND ({INDEXING_ALLOWED})) IS TRUE,
                    s.content_sha256, e.path, s.extension
             FROM search_state s JOIN entries e ON e.id=s.entry_id
             WHERE s.entry_id>?1 ORDER BY s.entry_id LIMIT ?2"
        );
        let mut page = self.catalog.prepare_cached(&sql)?;
        let mut rows = page.query(params![self.after, PAGE as i64])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            self.after = row.get(0)?;
            if !row.get::<_, bool>(2)? {
                continue;
            }
            let content_hash: Option<Vec<u8>> = row.get(3)?;
            if content_hash.as_ref().is_some_and(|hash| hash.len() != 32) {
                return Err(SemanticError::Unavailable);
            }
            let eligible = match self.kind {
                EmbeddingKind::Text => content_hash.is_some(),
                EmbeddingKind::Image => {
                    content_hash.is_none() && image_extension(&row.get::<_, String>(5)?)
                }
            };
            if !eligible {
                continue;
            }
            let mut job = Job {
                id: self.after.clone(),
                path: row.get(4)?,
                revision: row.get(1)?,
                content_hash,
                texts: Vec::new(),
                image_hash: None,
            };
            if self
                .embeddings
                .file_revision(&self.model, &job.id)?
                .as_deref()
                == Some(job.embedding_revision().as_str())
            {
                continue;
            }
            if self.kind == EmbeddingKind::Image {
                let rejected = self.catalog.prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM rejected_images WHERE entry_id=?1 AND revision=?2 AND model=?3)"
                )?.query_row(params![job.id, job.revision, self.rejection_model()], |row| row.get::<_, bool>(0))?;
                if !rejected {
                    return Ok((Some(job), pruned, false));
                }
                continue;
            }
            let text: Option<String> = self
                .catalog
                .prepare_cached(
                    "SELECT substr(f.content, 1, ?3)
                 FROM search_state s JOIN file_search f ON f.rowid=s.document_id
                 WHERE s.entry_id=?1 AND s.indexed_revision=?2 AND s.content_sha256=?4",
                )?
                .query_row(
                    params![
                        job.id,
                        job.revision,
                        (CHUNK_CHARS * MAX_CHUNKS) as i64,
                        job.content_hash
                    ],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(text) = text else { continue };
            job.texts = chunks(&text);
            if !job.texts.is_empty() {
                return Ok((Some(job), pruned, false));
            }
        }
        if count < PAGE {
            self.after.clear();
        }
        Ok((None, pruned, count < PAGE))
    }

    fn is_current(&self, job: &Job) -> Result<bool> {
        let sql = format!(
            "SELECT EXISTS (
               SELECT 1 FROM search_state s JOIN entries e ON e.id=s.entry_id
               WHERE s.entry_id=?1 AND e.area=0 AND e.path=s.indexed_path AND e.path=?4
                 AND s.revision=?2 AND s.indexed_revision=?2 AND s.content_sha256 IS ?3
                 AND ({INDEXING_ALLOWED})
             )"
        );
        Ok(self.catalog.prepare_cached(&sql)?.query_row(
            params![job.id, job.revision, job.content_hash, job.path],
            |row| row.get(0),
        )?)
    }

    fn rejection_model(&self) -> String {
        format!("{}:{}", self.model_key, self.kind.model_version())
    }

    fn reject_image(&self, job: &Job) -> Result<()> {
        self.catalog.execute(
            "INSERT INTO rejected_images (entry_id, revision, model)
             SELECT s.entry_id, s.revision, ?3 FROM search_state s JOIN entries e ON e.id=s.entry_id
             WHERE s.entry_id=?1 AND s.revision=?2 AND s.indexed_revision=?2
               AND e.area=0 AND e.path=?4 AND e.path=s.indexed_path
             ON CONFLICT(entry_id) DO UPDATE SET revision=excluded.revision, model=excluded.model",
            params![job.id, job.revision, self.rejection_model(), job.path],
        )?;
        Ok(())
    }

    fn save(&mut self, job: Job, vectors: Vec<Vec<f32>>) -> Result<bool> {
        if !self.is_current(&job)? {
            return Ok(false);
        }
        let hashes: Vec<[u8; 32]> = match job.image_hash {
            Some(hash) => vec![hash],
            None => job
                .texts
                .iter()
                .map(|text| Sha256::digest(text.as_bytes()).into())
                .collect(),
        };
        let chunks: Vec<_> = hashes
            .iter()
            .zip(&vectors)
            .enumerate()
            .map(|(position, (hash, vector))| Chunk {
                position: position as u32,
                content_hash: *hash,
                embedding: vector,
            })
            .collect();
        self.embeddings
            .replace_file(&self.model, &job.id, &job.embedding_revision(), &chunks)?;
        Ok(true)
    }

    fn prune(&mut self) -> Result<bool> {
        let ids = self.embeddings.file_ids_after(&self.prune_after, PAGE)?;
        let sql = match self.kind {
            EmbeddingKind::Text => {
                "SELECT EXISTS (
                SELECT 1 FROM entries e LEFT JOIN search_state s ON s.entry_id=e.id
                WHERE e.id=?1 AND e.area=0
                  AND NOT (s.indexed_revision=s.revision AND s.content_sha256 IS NULL) IS TRUE
             )"
            }
            EmbeddingKind::Image => {
                "SELECT CASE WHEN s.indexed_revision=s.revision AND s.indexed_path=e.path
                             THEN s.extension ELSE NULL END
                 FROM entries e LEFT JOIN search_state s ON s.entry_id=e.id
                 WHERE e.id=?1 AND e.area=0"
            }
        };
        let mut query = self.catalog.prepare_cached(sql)?;
        let mut changed = false;
        for id in &ids {
            let keep = match self.kind {
                EmbeddingKind::Text => query.query_row([id], |row| row.get::<_, bool>(0))?,
                EmbeddingKind::Image => query
                    .query_row([id], |row| row.get::<_, Option<String>>(0))
                    .optional()?
                    .is_some_and(|extension| extension.as_deref().is_none_or(image_extension)),
            };
            if !keep {
                self.embeddings.remove_file(id)?;
                changed = true;
            }
        }
        self.prune_after = if ids.len() == PAGE {
            ids.into_iter().last().unwrap_or_default()
        } else {
            String::new()
        };
        Ok(changed)
    }

    fn snapshot(&mut self) -> Result<Published> {
        let limit = SNAPSHOT_BUDGET / (self.dimensions * size_of::<f32>() + CHUNK_METADATA_BYTES);
        let index = self.embeddings.rebuild_bounded(
            &self.model,
            ExactIndex::new(self.dimensions)?,
            limit,
        )?;
        Ok(Published {
            model: self.model_key.clone(),
            dimensions: self.dimensions,
            index: index.filter(|index| !index.is_empty()),
            topics: None,
        })
    }
}

fn chunks(mut text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    for _ in 0..MAX_CHUNKS {
        if text.is_empty() {
            break;
        }
        let end = text
            .char_indices()
            .nth(CHUNK_CHARS)
            .map_or(text.len(), |(offset, _)| offset);
        let (head, tail) = text.split_at(end);
        let head = head.trim();
        if !head.is_empty() {
            chunks.push(head.to_owned());
        }
        text = tail;
    }
    chunks
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::files::{index::Document, store::Store};

    #[test]
    fn hidden_snapshot_sources_do_not_use_the_visible_result_limit() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        let state = data.path().join("state");
        let mut db = IndexDb::open(&state, "test-model".into(), 2, EmbeddingKind::Image).unwrap();
        let mut files = Vec::new();
        for (name, embedding) in [("private.jpg", [1.0, 0.0]), ("public.jpg", [0.8, 0.6])] {
            fs::write(data.path().join("files").join(name), "synthetic").unwrap();
            let file = store.get_path("", &[name.to_owned()]).unwrap();
            db.embeddings
                .replace_file(
                    &db.model,
                    &file.id,
                    &file.revision,
                    &[Chunk {
                        position: 0,
                        content_hash: [1; 32],
                        embedding: &embedding,
                    }],
                )
                .unwrap();
            files.push(file.id);
        }
        let snapshot = db.snapshot().unwrap();
        store.set_entries_hidden(&files[..1], true).unwrap();
        let unlocked = snapshot.rank(&state, &[1.0, 0.0], 1, true).unwrap();
        assert_eq!(unlocked[0].0.source.file_id, files[0]);
        let locked = snapshot.rank(&state, &[1.0, 0.0], 1, false).unwrap();
        assert_eq!(locked[0].0.source.file_id, files[1]);
    }

    #[test]
    fn vaulted_entries_are_embedded_and_filtered_from_locked_search() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        fs::create_dir(data.path().join("files/private")).unwrap();
        fs::write(data.path().join("files/private/notes.txt"), "orchard").unwrap();
        let folder = store.get_path("", &["private".to_owned()]).unwrap();
        store.observe_path("private/notes.txt").unwrap();
        let batch = store
            .index_jobs(10)
            .unwrap()
            .into_iter()
            .map(|job| {
                let text = Document::read(&store.files_root(), &job, None).unwrap();
                (job, text)
            })
            .collect();
        store.write_index_batch(batch).unwrap();
        let mut db = IndexDb::open(
            &data.path().join("state"),
            "test-model".to_owned(),
            2,
            EmbeddingKind::Text,
        )
        .unwrap();
        let selected = db.next().unwrap().0.unwrap();
        store
            .set_entries_hidden(std::slice::from_ref(&folder.id), true)
            .unwrap();
        assert!(db.is_current(&selected).unwrap());
        db.after.clear();
        let hidden = db.next().unwrap().0.unwrap();
        assert_eq!(hidden.texts, ["orchard"]);
        let id = hidden.id.clone();
        assert!(db.save(hidden, vec![vec![1.0, 0.0]]).unwrap());
        let state = data.path().join("state");
        let snapshot = db.snapshot().unwrap();
        assert_eq!(
            snapshot.rank(&state, &[1.0, 0.0], 1, true).unwrap()[0]
                .0
                .source
                .file_id,
            id
        );
        assert!(
            snapshot
                .rank(&state, &[1.0, 0.0], 1, false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn paused_indexing_discards_inflight_embeddings_and_keeps_cached_vectors() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        fs::write(data.path().join("files/note.txt"), "orchard").unwrap();
        store.observe_path("note.txt").unwrap();
        let job = store.index_jobs(1).unwrap().pop().unwrap();
        let id = job.id.clone();
        let revision = job.revision.clone();
        let document = Document::read(&store.files_root(), &job, None).unwrap();
        store.write_index_batch(vec![(job, document)]).unwrap();
        let mut db = IndexDb::open(
            &data.path().join("state"),
            "test-model".into(),
            2,
            EmbeddingKind::Text,
        )
        .unwrap();
        let selected = db.next().unwrap().0.unwrap();
        store
            .set_processing_options(&id, &revision, Some(true), None)
            .unwrap();
        assert!(!db.is_current(&selected).unwrap());
        assert!(!db.save(selected, vec![vec![1.0, 0.0]]).unwrap());
        db.after.clear();
        assert!(db.next().unwrap().0.is_none());
        store
            .set_processing_options(&id, &revision, Some(false), None)
            .unwrap();
        db.after.clear();
        let selected = db.next().unwrap().0.unwrap();
        assert!(db.save(selected, vec![vec![1.0, 0.0]]).unwrap());
        store
            .set_processing_options(&id, &revision, Some(true), None)
            .unwrap();
        db.after.clear();
        assert!(db.next().unwrap().0.is_none());
        assert!(
            db.embeddings
                .file_revision(&db.model, &id)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            store
                .search("orchard", &super::super::index::SearchFilter::default(), 10)
                .unwrap()
                .0
                .len(),
            1
        );
    }

    #[test]
    fn resumes_indexing_and_discards_stale_work() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        let file = data.path().join("files/notes.txt");
        let state = data.path().join("state");
        fs::write(&file, "orchard").unwrap();
        let index_document = || {
            store.observe_path("notes.txt").unwrap();
            let job = store.index_jobs(1).unwrap().pop().unwrap();
            let text = Document::read(&store.files_root(), &job, None)
                .unwrap()
                .unwrap();
            store.write_index_batch(vec![(job, Some(text))]).unwrap();
        };
        index_document();

        let mut db =
            IndexDb::open(&state, "test-model".to_owned(), 2, EmbeddingKind::Text).unwrap();
        let first = db.next().unwrap().0.unwrap();
        assert_eq!(first.texts, ["orchard"]);
        let id = first.id.clone();
        let first_revision = first.revision.clone();
        assert!(db.save(first, vec![vec![1.0, 0.0]]).unwrap());
        drop(db);

        let mut db =
            IndexDb::open(&state, "test-model".to_owned(), 2, EmbeddingKind::Text).unwrap();
        assert!(db.next().unwrap().0.is_none());
        assert!(
            db.embeddings
                .rebuild_bounded(&db.model, ExactIndex::new(2).unwrap(), 0)
                .unwrap()
                .is_none()
        );
        let snapshot = db.snapshot().unwrap();
        let hit = snapshot
            .index
            .unwrap()
            .search(&[1.0, 0.0], 1)
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(hit.source.file_id, id);
        assert_eq!(
            source_identity(&hit.source.revision).unwrap().0,
            first_revision
        );
        let hits = store
            .semantic_hits(vec![Candidate {
                id: id.clone(),
                revision: first_revision.clone(),
                content_hash: Some(Sha256::digest(b"orchard").to_vec()),
                ..Default::default()
            }])
            .unwrap();
        assert_eq!(hits[0].path, "notes.txt");

        fs::write(&file, "changed during embedding").unwrap();
        index_document();
        let job = db.next().unwrap().0.unwrap();
        fs::write(&file, "changed again during embedding").unwrap();
        index_document();
        assert!(!db.save(job, vec![vec![1.0, 0.0]]).unwrap());
        assert!(
            store
                .semantic_hits(vec![Candidate {
                    id: id.clone(),
                    revision: first_revision,
                    content_hash: Some(Sha256::digest(b"orchard").to_vec()),
                    ..Default::default()
                }])
                .unwrap()
                .is_empty()
        );
        db.after.clear();
        let replacement = db.next().unwrap().0.unwrap();
        assert!(db.save(replacement, vec![vec![0.0, 1.0]]).unwrap());

        fs::remove_file(file).unwrap();
        store.observe_path("notes.txt").unwrap();
        assert!(db.next().unwrap().1);
        assert!(db.embeddings.file_ids_after("", 10).unwrap().is_empty());
    }

    #[test]
    fn reindexes_changed_extraction_and_rejects_stale_vectors_without_source_changes() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        let state = data.path().join("state");
        fs::write(
            data.path().join("files/report.pdf"),
            "synthetic parser fixture",
        )
        .unwrap();
        store.observe_path("report.pdf").unwrap();
        let job = store.index_jobs(1).unwrap().pop().unwrap();
        let id = job.id.clone();
        let revision = job.revision.clone();
        let document = Document::read(&store.files_root(), &job, None)
            .unwrap()
            .unwrap();
        store
            .write_index_batch(vec![(job, Some(document))])
            .unwrap();

        // Simulate extractor upgrades publishing new derived text while leaving
        // the source PDF, opaque ID, and filesystem revision untouched.
        let mut catalog = Connection::open(state.join("metadata.db")).unwrap();
        let mut publish_text = |text: &str| {
            let tx = catalog.transaction().unwrap();
            tx.execute(
                "UPDATE file_search SET content=?2
                 WHERE rowid=(SELECT document_id FROM search_state WHERE entry_id=?1)",
                params![id, text],
            )
            .unwrap();
            tx.execute(
                "UPDATE search_state SET content_sha256=?2 WHERE entry_id=?1",
                params![id, &Sha256::digest(text.as_bytes())[..]],
            )
            .unwrap();
            tx.commit().unwrap();
        };
        publish_text("original extracted orchard");
        let mut db =
            IndexDb::open(&state, "test-model".to_owned(), 2, EmbeddingKind::Text).unwrap();
        let first = db.next().unwrap().0.unwrap();
        assert_eq!(first.revision, revision);
        assert!(db.save(first, vec![vec![1.0, 0.0]]).unwrap());
        let old_snapshot = db.snapshot().unwrap();
        let old_hit = old_snapshot
            .index
            .unwrap()
            .search(&[1.0, 0.0], 1)
            .unwrap()
            .pop()
            .unwrap();
        let (old_revision, old_hash) = source_identity(&old_hit.source.revision).unwrap();
        assert_eq!(old_revision, revision);

        publish_text("replacement extracted harbor");
        // A previously published snapshot cannot pass file-hit validation after
        // the derived content changes, even though its source revision is live.
        assert!(
            store
                .semantic_hits(vec![Candidate {
                    id: id.clone(),
                    revision: old_revision.to_owned(),
                    content_hash: Some(old_hash),
                    ..Default::default()
                }])
                .unwrap()
                .is_empty()
        );
        db.after.clear();
        let replacement = db.next().unwrap().0.unwrap();
        assert_eq!(replacement.texts, ["replacement extracted harbor"]);
        assert_eq!(replacement.revision, revision);

        publish_text("newest extracted meadow");
        // An embedding operation started before another extraction completed
        // cannot commit vectors for the old text under the same file revision.
        assert!(!db.save(replacement, vec![vec![0.0, 1.0]]).unwrap());
        db.after.clear();
        let latest = db.next().unwrap().0.unwrap();
        assert_eq!(latest.texts, ["newest extracted meadow"]);
        assert!(db.save(latest, vec![vec![0.0, 1.0]]).unwrap());
        let hit = db
            .snapshot()
            .unwrap()
            .index
            .unwrap()
            .search(&[0.0, 1.0], 1)
            .unwrap()
            .pop()
            .unwrap();
        let (source, content_hash) = source_identity(&hit.source.revision).unwrap();
        let hits = store
            .semantic_hits(vec![Candidate {
                id,
                revision: source.to_owned(),
                content_hash: Some(content_hash),
                ..Default::default()
            }])
            .unwrap();
        assert_eq!(hits[0].entry.revision, revision);

        drop(db);
        let mut resumed =
            IndexDb::open(&state, "test-model".to_owned(), 2, EmbeddingKind::Text).unwrap();
        assert!(resumed.next().unwrap().0.is_none());
    }

    #[test]
    fn chunks_bound_unicode_text_at_scalar_boundaries() {
        let text = "🦀".repeat(CHUNK_CHARS * MAX_CHUNKS + 1);
        let chunks = chunks(&text);
        assert_eq!(chunks.len(), MAX_CHUNKS);
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.chars().count() == CHUNK_CHARS)
        );
        assert!(super::chunks(" \n\t ").is_empty());
    }
}
