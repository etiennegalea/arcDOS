use std::{path::Path, sync::Arc, time::Duration};

use arcdos_filesystem::Root;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use tokio::{
    task::{JoinHandle, spawn_blocking},
    time::{Instant, sleep},
};

use super::{
    ai_client::{AiClient, AiError, MAX_IMAGE_BYTES},
    catalog::VISIBLE_ENTRY,
    index::{Job, PHOTO_EXTENSIONS},
    processing::INDEXING_ALLOWED,
    progress::{CaptionCounts, IndexingProgress, ScanWorkerStatus},
    semantic::{ImageRead, SemanticError, read_image},
    store::revision,
};

const SUPPORTED: &str =
    "s.extension IN ('jpg','jpeg','png','webp','gif','bmp','tif','tiff','avif')";
const INDEXED: &str = "e.path=s.indexed_path AND s.indexed_revision=s.revision";
const POLL: Duration = Duration::from_secs(15);
type Result<T> = std::result::Result<T, SemanticError>;

#[repr(i64)]
enum Outcome {
    Processed = 0,
    Skipped = 1,
    Failed = 2,
}

pub(super) struct CaptionScanner(JoinHandle<()>);

impl CaptionScanner {
    pub fn start(
        data_root: &Path,
        root: Arc<Root>,
        worker: AiClient,
        progress: IndexingProgress,
    ) -> Self {
        let path = data_root.join("state/metadata.db");
        progress.caption_worker(ScanWorkerStatus::Checking, None);
        Self(tokio::spawn(async move {
            tokio::join!(
                run(&path, root, worker, &progress),
                refresh_counts(&path, &progress),
            );
        }))
    }
}

impl Drop for CaptionScanner {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn run(path: &Path, root: Arc<Root>, worker: AiClient, progress: &IndexingProgress) {
    let mut model = None;
    let mut available = false;
    let mut health_at = Instant::now();
    let mut after = String::new();
    loop {
        if Instant::now() >= health_at {
            match worker.caption_model().await {
                Ok(reported) => {
                    if reported != model {
                        after.clear();
                        model = reported;
                    }
                    available = model.is_some();
                    let status = if available {
                        ScanWorkerStatus::Ready
                    } else {
                        ScanWorkerStatus::ModelsUnavailable
                    };
                    progress.caption_worker(status, model.as_deref());
                }
                Err(_) => {
                    available = false;
                    progress.caption_worker(ScanWorkerStatus::Unavailable, None);
                }
            }
            health_at = Instant::now() + POLL;
        }
        let Some(model) = model.as_deref().filter(|_| available) else {
            sleep(POLL).await;
            continue;
        };
        let page_after = after.clone();
        let job_model = model.to_owned();
        let next = catalog(path, move |conn| next_job(conn, &page_after, &job_model)).await;
        match next {
            Ok(Some(job)) => {
                after.clone_from(&job.id);
                progress.caption_active(true);
                let result = process(path, &root, &worker, model, job).await;
                progress.caption_active(false);
                if let Err(error) = result {
                    tracing::debug!(%error, "image caption will retry");
                    sleep(Duration::from_secs(2)).await;
                }
            }
            Ok(None) => {
                after.clear();
                sleep(Duration::from_secs(5)).await;
            }
            Err(error) => {
                tracing::debug!(%error, "image caption scan will retry");
                sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

async fn refresh_counts(path: &Path, progress: &IndexingProgress) {
    loop {
        if let Some(model) = progress.caption_snapshot().model {
            let query_model = model.clone();
            let counts = catalog(path, move |conn| Ok(counts(conn, &query_model, true)?)).await;
            progress.caption_counts(&model, counts.ok());
        }
        sleep(Duration::from_secs(2)).await;
    }
}

async fn catalog<T: Send + 'static>(
    path: &Path,
    operation: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    let path = path.to_owned();
    spawn_blocking(move || {
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        conn.busy_timeout(Duration::from_millis(250))?;
        operation(&mut conn)
    })
    .await?
}

fn next_job(conn: &Connection, after: &str, model: &str) -> Result<Option<Job>> {
    let sql = format!(
        "SELECT e.id, e.path, s.revision FROM search_state s JOIN entries e ON e.id=s.entry_id
         LEFT JOIN image_captions c ON c.entry_id=e.id
         WHERE e.id>?1 AND e.area=0 AND s.entry_kind=1 AND ({INDEXED}) AND ({SUPPORTED})
           AND ({INDEXING_ALLOWED}) AND s.size_bytes BETWEEN 1 AND ?3
           AND (c.entry_id IS NULL OR c.revision<>s.revision OR c.model<>?2)
         ORDER BY e.id LIMIT 1"
    );
    Ok(conn
        .query_row(&sql, params![after, model, MAX_IMAGE_BYTES as i64], |row| {
            Ok(Job {
                id: row.get(0)?,
                path: row.get(1)?,
                revision: row.get(2)?,
            })
        })
        .optional()?)
}

pub(super) fn counts(
    conn: &Connection,
    model: &str,
    vault_unlocked: bool,
) -> rusqlite::Result<CaptionCounts> {
    let sql = format!(
        "WITH candidates AS (
           SELECT CASE
                    WHEN NOT ({SUPPORTED}) OR NOT ({INDEXING_ALLOWED})
                         OR s.size_bytes=0 OR s.size_bytes>?3 THEN 1
                    ELSE c.outcome
                  END AS outcome
           FROM search_state s JOIN entries e ON e.id=s.entry_id
           LEFT JOIN image_captions c ON c.entry_id=e.id AND c.revision=s.revision AND c.model=?1
           WHERE e.area=0 AND s.entry_kind=1 AND (?4 OR {VISIBLE_ENTRY})
             AND s.extension IN (SELECT value FROM json_each(?2))
         )
         SELECT count(*) FILTER (WHERE outcome=0), count(*) FILTER (WHERE outcome IS NULL),
                count(*) FILTER (WHERE outcome=1), count(*) FILTER (WHERE outcome=2)
         FROM candidates"
    );
    conn.prepare_cached(&sql)?.query_row(
        params![
            model,
            serde_json::json!(PHOTO_EXTENSIONS).to_string(),
            MAX_IMAGE_BYTES as i64,
            vault_unlocked
        ],
        |row| {
            Ok(CaptionCounts {
                processed: row.get::<_, i64>(0)? as u64,
                pending: row.get::<_, i64>(1)? as u64,
                skipped: row.get::<_, i64>(2)? as u64,
                failed: row.get::<_, i64>(3)? as u64,
            })
        },
    )
}

fn is_current(conn: &Connection, job: &Job) -> Result<bool> {
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM search_state s JOIN entries e ON e.id=s.entry_id
          WHERE e.id=?1 AND e.path=?2 AND s.revision=?3 AND e.area=0 AND ({INDEXED})
            AND ({INDEXING_ALLOWED}))"
    );
    Ok(
        conn.query_row(&sql, params![job.id, job.path, job.revision], |row| {
            row.get(0)
        })?,
    )
}

async fn process(
    path: &Path,
    root: &Arc<Root>,
    worker: &AiClient,
    model: &str,
    job: Job,
) -> Result<()> {
    let source = root.clone();
    let (job, image) = spawn_blocking(move || {
        let image = read_image(&source, &job.id, &job.path, &job.revision)?;
        Ok::<_, std::io::Error>((job, image))
    })
    .await??;
    let (outcome, caption) = match image {
        ImageRead::Stale => return Ok(()),
        ImageRead::Unsupported => (Outcome::Skipped, String::new()),
        ImageRead::Ready(bytes, _) => {
            let check = job.clone();
            if !catalog(path, move |conn| is_current(conn, &check)).await? {
                return Ok(());
            }
            match worker.caption_image(bytes, model).await {
                Ok(Some(caption)) => (Outcome::Processed, caption),
                Ok(None) => (Outcome::Skipped, String::new()),
                Err(AiError::InvalidInput) => (Outcome::Failed, String::new()),
                Err(error) => return Err(error.into()),
            }
        }
    };
    let root = root.clone();
    let model = model.to_owned();
    catalog(path, move |conn| {
        let tx = conn.transaction()?;
        if is_current(&tx, &job)? && root.metadata(&job.path)
            .is_ok_and(|entry| revision(&job.id, &entry) == job.revision)
        {
            tx.execute(
                "INSERT INTO image_captions(entry_id,revision,model,caption,outcome) VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(entry_id) DO UPDATE SET revision=excluded.revision, model=excluded.model,
                   caption=excluded.caption, outcome=excluded.outcome",
                params![job.id, job.revision, model, caption, outcome as i64],
            )?;
            tx.commit()?;
        }
        Ok(())
    }).await
}
