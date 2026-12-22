use std::{
    cell::Cell,
    collections::{BTreeSet, VecDeque},
    io,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use arcdos_filesystem::{Kind, Root, omitted_entry};
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::Mutex;

use super::{
    Result,
    catalog::unix_seconds,
    extract_client::{self, ExtractClient},
    index::Document,
    progress::IndexingProgress,
    store::Store,
};

const RECONCILE_INTERVAL: Duration = Duration::from_secs(120);
const IDLE_TICK: Duration = Duration::from_millis(250);
const PAGE: usize = 128;
const INDEX_BATCH: usize = 24;
const EVENT_BUFFER: usize = 128;

pub(super) struct Observer {
    stop: Arc<AtomicBool>,
    wake: SyncSender<Vec<PathBuf>>,
    thread: Option<JoinHandle<()>>,
}

impl Observer {
    pub fn start(
        path: PathBuf,
        store: Arc<Mutex<Store>>,
        extractor: Option<ExtractClient>,
        progress: IndexingProgress,
    ) -> io::Result<Self> {
        let (wake, events) = mpsc::sync_channel(EVENT_BUFFER);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker_wake = wake.clone();
        let thread = thread::Builder::new().name("arcdos-index".into()).spawn(move || {
            let overflow = Arc::new(AtomicBool::new(false));
            let _watcher = match watcher(&path, worker_wake, overflow.clone()) {
                Ok(watcher) => Some(watcher),
                Err(error) => {
                    tracing::warn!(%error, "filesystem notifications unavailable; using reconciliation");
                    None
                }
            };
            let root = store.blocking_lock().files_root();
            Worker { path, store, root, events, stop: worker_stop, overflow, extractor,
                progress, next_progress: Cell::new(Instant::now()) }.run();
        })?;
        Ok(Self {
            stop,
            wake,
            thread: Some(thread),
        })
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake.try_send(Vec::new());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watcher(
    path: &Path,
    events: SyncSender<Vec<PathBuf>>,
    overflow: Arc<AtomicBool>,
) -> notify::Result<RecommendedWatcher> {
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<notify::Event>| match event {
            Ok(event) if matches!(event.kind, EventKind::Access(_)) => {}
            Ok(event) if !event.need_rescan() && !event.paths.is_empty() => {
                if events.try_send(event.paths).is_err() {
                    overflow.store(true, Ordering::Release);
                }
            }
            _ => {
                overflow.store(true, Ordering::Release);
            }
        },
        Config::default().with_follow_symlinks(false),
    )?;
    watcher.watch(path, RecursiveMode::Recursive)?;
    Ok(watcher)
}

struct Worker {
    path: PathBuf,
    store: Arc<Mutex<Store>>,
    root: Arc<Root>,
    events: Receiver<Vec<PathBuf>>,
    stop: Arc<AtomicBool>,
    overflow: Arc<AtomicBool>,
    extractor: Option<ExtractClient>,
    progress: IndexingProgress,
    next_progress: Cell<Instant>,
}

impl Worker {
    fn run(&self) {
        if self.extractor.is_some() {
            tracing::info!(
                version = extract_client::VERSION,
                "Document content extraction enabled"
            );
        }
        let mut next_scan = Instant::now();
        let mut pending = Vec::new();
        let mut next_retention = Instant::now();
        let mut next_cleanup = Instant::now();
        let mut purge_job = None;
        while !self.stopping() {
            if Instant::now() >= next_retention {
                let delay =
                    match self.with_store(|store| store.prepare_expired_trash(unix_seconds())) {
                        Ok(true) => Duration::from_secs(1),
                        Ok(false) => Duration::from_secs(60),
                        Err(error) => {
                            tracing::warn!(%error, "rubbish-bin retention will retry");
                            Duration::from_secs(60)
                        }
                    };
                next_retention = Instant::now() + delay;
            }
            if Instant::now() >= next_cleanup {
                if purge_job.is_none() {
                    match self.with_store(Store::next_purge_job) {
                        Ok(job) => purge_job = job,
                        Err(error) => {
                            tracing::warn!(%error, "rubbish-bin cleanup queue will retry");
                            next_cleanup = Instant::now() + Duration::from_secs(60);
                        }
                    }
                }
                if let Some(job) = &purge_job {
                    // This bounded physical cleanup intentionally runs without
                    // holding Store's mutex, preserving live file operations.
                    match job.step() {
                        Ok(true) => {
                            if let Err(error) = self.with_store(|store| store.finish_purge_job(job))
                            {
                                tracing::warn!(%error, "rubbish-bin cleanup completion will retry");
                                next_cleanup = Instant::now() + Duration::from_secs(60);
                            }
                            purge_job = None;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            tracing::warn!(%error, "rubbish-bin cleanup will retry");
                            if let Err(error) = self.with_store(|store| store.retry_purge_job(job))
                            {
                                tracing::warn!(%error, "rubbish-bin cleanup queue will retry");
                                next_cleanup = Instant::now() + Duration::from_secs(60);
                            }
                            purge_job = None;
                        }
                    }
                }
            }
            if self.overflow.swap(false, Ordering::AcqRel) || Instant::now() >= next_scan {
                self.progress.scanning(true);
                let mut backfill_pending = false;
                if self.extractor.is_some() {
                    match self.with_store(Store::schedule_extraction) {
                        Ok(()) => {
                            self.progress.backfill_failed(false);
                        }
                        Err(error) => {
                            backfill_pending = true;
                            self.progress.backfill_failed(true);
                            tracing::warn!(%error, "document extraction backfill will retry");
                        }
                    }
                }
                let interval = match self.reconcile() {
                    Ok(()) => {
                        self.progress.observer_failed(false);
                        RECONCILE_INTERVAL
                    }
                    Err(error) => {
                        self.progress.observer_failed(true);
                        tracing::warn!(%error, "search reconciliation will retry");
                        Duration::from_secs(5)
                    }
                };
                self.refresh_progress(true);
                self.progress.scanning(false);
                next_scan = Instant::now()
                    + if backfill_pending {
                        Duration::from_secs(5)
                    } else {
                        interval
                    };
            }
            pending.extend(self.events.try_iter().take(EVENT_BUFFER).flatten());
            self.apply_events(pending.drain(..));
            let work = match self.index_batch() {
                Ok(work) => {
                    self.progress.index_failed(false);
                    work
                }
                Err(error) => {
                    self.progress.index_failed(true);
                    tracing::warn!(%error, "search indexing will retry");
                    false
                }
            };
            self.refresh_progress(false);
            if !work
                && purge_job.is_none()
                && let Ok(paths) = self.events.recv_timeout(IDLE_TICK)
            {
                pending = paths;
            }
        }
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn refresh_progress(&self, force: bool) {
        let now = Instant::now();
        if !force && now < self.next_progress.get() {
            return;
        }
        self.next_progress.set(now + Duration::from_secs(1));
        match self.with_store(Store::indexing_progress) {
            Ok((total, pending, waiting)) => {
                self.progress.documents(total, pending, waiting);
                self.progress.counter_failed(false);
            }
            Err(error) => {
                self.progress.counter_failed(true);
                tracing::debug!(%error, "indexing progress will refresh later");
            }
        }
    }

    fn with_store<T>(&self, operation: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        let store = self.store.blocking_lock();
        store.recover()?;
        operation(&store)
    }

    fn write_index(&self, documents: Vec<(super::index::Job, Option<Document>)>) -> Result<()> {
        let changed = documents
            .iter()
            .any(|(_, document)| document.as_ref().is_some_and(|doc| !doc.retry));
        self.with_store(|store| store.write_index_batch(documents))?;
        if changed {
            self.progress.document_committed();
        }
        Ok(())
    }

    fn apply_events(&self, paths: impl Iterator<Item = PathBuf>) {
        let paths: BTreeSet<_> = paths
            .filter_map(|path| {
                let path = path.strip_prefix(&self.path).ok()?;
                if !path
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
                {
                    return None;
                }
                path.to_str().map(str::to_owned)
            })
            .collect();
        for path in paths {
            if self.stopping() {
                break;
            }
            let observed = self.with_store(|store| store.observe_path(&path));
            let result = match observed {
                Ok(Some(Kind::Directory)) => {
                    self.progress.scanning(true);
                    let result = self.scan_tree(path);
                    self.progress.scanning(false);
                    result
                }
                Ok(_) => Ok(()),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                tracing::debug!(%error, "filesystem notification could not be reconciled");
            }
        }
    }

    fn reconcile(&self) -> Result<()> {
        self.scan_tree(String::new())?;
        let mut after = String::new();
        while !self.stopping() {
            let Some(next) = self.with_store(|store| store.prune_index(&after, PAGE))? else {
                break;
            };
            after = next;
        }
        Ok(())
    }

    fn scan_tree(&self, first: String) -> Result<()> {
        let mut directories = VecDeque::from([first]);
        let mut paths = Vec::with_capacity(PAGE);
        while let Some(directory) = directories.pop_front() {
            if self.stopping() {
                break;
            }
            let location = super::catalog::Location::new(super::catalog::Area::Files, &directory);
            let scan = self.root.scan(&directory, |child| {
                if self.stopping() {
                    return Ok(false);
                }
                paths.push(location.child(&child.name).path);
                if paths.len() == PAGE {
                    directories.extend(
                        self.with_store(|store| store.observe_batch(&paths))
                            .map_err(io::Error::other)?,
                    );
                    paths.clear();
                    self.refresh_progress(false);
                }
                Ok(true)
            });
            if let Err(error) = scan
                && !omitted_entry(&error)
            {
                return Err(error.into());
            }
            if !paths.is_empty() && !self.stopping() {
                directories.extend(self.with_store(|store| store.observe_batch(&paths))?);
                paths.clear();
                self.refresh_progress(false);
            }
        }
        Ok(())
    }

    fn index_batch(&self) -> Result<bool> {
        let jobs = self.with_store(|store| store.index_jobs(INDEX_BATCH))?;
        let work = jobs.len() == INDEX_BATCH;
        let mut documents = Vec::with_capacity(jobs.len());
        for job in jobs {
            if self.stopping() {
                break;
            }
            if !self.with_store(|store| store.indexing_allowed(&job))? {
                continue;
            }
            let binary = self.extractor.is_some()
                && extract_client::format(&job.path).is_some()
                && self.with_store(|store| {
                    Ok(store.get(&job.id).is_ok_and(|entry| {
                        !entry.hidden && !entry.trashed() && entry.revision == job.revision
                    }))
                })?;
            if binary && !documents.is_empty() {
                self.write_index(std::mem::take(&mut documents))?;
            }
            if binary {
                self.refresh_progress(self.progress.snapshot().pending_items == 0);
            }
            let extractor = self.extractor.as_ref().filter(|_| binary);
            let document = Document::read(&self.root, &job, extractor).ok().flatten();
            documents.push((job, document));
            // Return to watcher/reconciliation work after each potentially slow parser call.
            if binary {
                self.write_index(documents)?;
                return Ok(true);
            }
        }
        if !documents.is_empty() {
            self.write_index(documents)?;
        }
        Ok(work)
    }
}
