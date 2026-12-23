use std::{
    fs,
    os::unix::fs::symlink,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::Path,
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{net::TcpListener, task::JoinHandle};

use super::{Document, Job, search_expression};
use crate::files::{
    extract_client::ExtractClient, observer::Observer, progress::IndexingProgress, store::Store,
};

const TOKEN: &str = "fixture-extraction-token-0000000000000000";
const SOURCE: &[u8] = b"synthetic binary document fixture";

struct Fixture {
    data: TempDir,
    store: Store,
    conn: Connection,
}

impl Fixture {
    fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).unwrap();
        let conn = Connection::open(data.path().join("state/metadata.db")).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        Self { data, store, conn }
    }

    fn add(&self, name: &str) -> Job {
        fs::write(self.data.path().join("files").join(name), SOURCE).unwrap();
        self.store.observe_path(name).unwrap();
        self.job(name)
    }

    fn job(&self, name: &str) -> Job {
        self.conn
            .query_row(
                "SELECT e.id, e.path, s.revision FROM entries e
                 JOIN search_state s ON s.entry_id=e.id WHERE e.area=0 AND e.path=?1",
                [name],
                |row| {
                    Ok(Job {
                        id: row.get(0)?,
                        path: row.get(1)?,
                        revision: row.get(2)?,
                    })
                },
            )
            .unwrap()
    }

    fn metadata_only(&self) {
        let documents = self
            .store
            .index_jobs(24)
            .unwrap()
            .into_iter()
            .map(|job| {
                let document = Document::read(&self.store.files_root(), &job, None).unwrap();
                (job, document)
            })
            .collect();
        self.store.write_index_batch(documents).unwrap();
    }

    fn hit_count(&self, query: &str) -> usize {
        self.store
            .search(&search_expression(query).unwrap(), &Default::default(), 10)
            .unwrap()
            .0
            .len()
    }

    fn pending_count(&self) -> i64 {
        self.conn
            .query_row("SELECT count(*) FROM index_jobs", [], |row| row.get(0))
            .unwrap()
    }

    fn passage_count(&self) -> i64 {
        self.conn
            .query_row("SELECT count(*) FROM extracted_passages", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    async fn read(&self, job: Job, client: Arc<ExtractClient>) -> (Job, Option<Document>) {
        let root = self.store.files_root();
        tokio::task::spawn_blocking(move || {
            let document = Document::read(&root, &job, Some(&client)).unwrap();
            (job, document)
        })
        .await
        .unwrap()
    }
}

struct FakeWorker {
    origin: String,
    service: JoinHandle<()>,
    status: Arc<AtomicU16>,
    calls: Arc<AtomicUsize>,
    rewrite: Arc<Mutex<Option<PathBuf>>>,
    output: Arc<Mutex<Option<Value>>>,
}

impl FakeWorker {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let status = Arc::new(AtomicU16::new(200));
        let calls = Arc::new(AtomicUsize::new(0));
        let rewrite: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
        let output: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let handler_status = status.clone();
        let handler_calls = calls.clone();
        let handler_rewrite = rewrite.clone();
        let handler_output = output.clone();
        let app = Router::new().route(
            "/v1/extract/{format}",
            post(
                move |Path(format): Path<String>, headers: HeaderMap, bytes: Bytes| {
                    let status = handler_status.clone();
                    let calls = handler_calls.clone();
                    let rewrite = handler_rewrite.clone();
                    let output = handler_output.clone();
                    async move {
                        assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {TOKEN}"));
                        assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
                        assert_eq!(headers[header::CONTENT_LENGTH], SOURCE.len().to_string());
                        assert_eq!(bytes.as_ref(), SOURCE);
                        calls.fetch_add(1, Ordering::SeqCst);
                        if let Some(path) = rewrite.lock().unwrap().take() {
                            fs::write(path, b"changed document while extraction is running")
                                .unwrap();
                        }
                        let (location, text) = match format.as_str() {
                            "pdf" => ("page:1", "quasar navigation manual"),
                            "docx" => ("paragraph:1", "nebula maintenance handbook"),
                            "xlsx" => (
                                "sheet:Budget!A1:C2",
                                "category amount currency comet 42 EUR",
                            ),
                            _ => panic!("unexpected document format"),
                        };
                        (
                            StatusCode::from_u16(status.load(Ordering::SeqCst)).unwrap(),
                            Json(output.lock().unwrap().clone().unwrap_or_else(|| {
                                json!({"version":"extract-v1", "passages":[{
                                    "location":location, "text":text
                                }]})
                            })),
                        )
                            .into_response()
                    }
                },
            ),
        );
        let service = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            origin,
            service,
            status,
            calls,
            rewrite,
            output,
        }
    }

    fn client(&self) -> Arc<ExtractClient> {
        Arc::new(ExtractClient::new(&self.origin, TOKEN).unwrap())
    }
}

impl Drop for FakeWorker {
    fn drop(&mut self) {
        self.service.abort();
    }
}

#[tokio::test]
async fn backfills_existing_documents_preserving_ids_tags_and_passage_locations() {
    let worker = FakeWorker::start().await;
    let fixture = Fixture::new();
    let files = [
        ("flight.PDF", "quasar", "page:1"),
        ("manual.docx", "nebula", "paragraph:1"),
        ("budget.xlsx", "comet", "sheet:Budget!A1:C2"),
    ];
    let ids: Vec<_> = files
        .iter()
        .map(|(name, _, _)| fixture.add(name).id)
        .collect();
    fixture.metadata_only();
    let first = fixture.store.get(&ids[0]).unwrap();
    fixture
        .store
        .set_tags(&first.id, &first.revision, vec!["astronomy".into()])
        .unwrap();
    assert_eq!(fixture.hit_count("astronomy"), 1);
    assert_eq!(fixture.hit_count("quasar"), 0);
    assert_eq!(fixture.pending_count(), 0);

    fixture.store.schedule_extraction().unwrap();
    assert_eq!(fixture.pending_count(), 3);
    let client = worker.client();
    for (index, (name, word, location)) in files.iter().enumerate() {
        let job = fixture.job(name);
        assert_eq!(job.id, ids[index]);
        let result = fixture.read(job, client.clone()).await;
        fixture.store.write_index_batch(vec![result]).unwrap();
        assert_eq!(fixture.hit_count(word), 1);
        let stored: (String, String, i64) = fixture
            .conn
            .query_row(
                "SELECT p.location, s.extraction_version, length(s.content_sha256)
             FROM extracted_passages p JOIN search_state s ON s.document_id=p.document_id
             WHERE s.entry_id=?1",
                [&ids[index]],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(stored, (location.to_string(), "extract-v1".into(), 32));
    }
    assert_eq!(fixture.hit_count("astronomy quasar"), 1);
    assert_eq!(fixture.passage_count(), 3);
    assert_eq!(worker.calls.load(Ordering::SeqCst), 3);
    fixture.store.schedule_extraction().unwrap();
    assert_eq!(fixture.pending_count(), 0);
}

#[tokio::test]
async fn observer_backfills_vaulted_documents_and_only_exposes_text_when_unlocked() {
    let worker = FakeWorker::start().await;
    let fixture = Fixture::new();
    let job = fixture.add("private.pdf");
    fixture.metadata_only();
    fixture.store.set_entries_hidden(&[job.id], true).unwrap();
    let store = Arc::new(tokio::sync::Mutex::new(fixture.store));
    let observer = Observer::start(
        fixture.data.path().join("files"),
        store.clone(),
        Some(ExtractClient::new(&worker.origin, TOKEN).unwrap()),
        IndexingProgress::new(),
    )
    .unwrap();
    let query = search_expression("quasar").unwrap();
    let indexed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            {
                let store = store.lock().await;
                let count = |store: &Store| {
                    store
                        .search(&query, &Default::default(), 10)
                        .unwrap()
                        .0
                        .len()
                };
                if count(&store) == 1 {
                    assert_eq!(store.with_vault_access(false, count), 0);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    tokio::task::spawn_blocking(move || drop(observer))
        .await
        .unwrap();
    indexed.expect("extracted text should be indexed while the document is vaulted");
    assert_eq!(worker.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn outage_preserves_metadata_and_durable_retry_recovers_but_rejections_finish() {
    let worker = FakeWorker::start().await;
    worker.status.store(503, Ordering::SeqCst);
    let fixture = Fixture::new();
    let id = fixture.add("reference.pdf").id;
    fixture.metadata_only();
    fixture.store.schedule_extraction().unwrap();
    let result = fixture
        .read(fixture.job("reference.pdf"), worker.client())
        .await;
    assert!(result.1.as_ref().unwrap().retry);
    fixture.store.write_index_batch(vec![result]).unwrap();
    assert_eq!(fixture.store.get(&id).unwrap().name, "reference.pdf");
    assert_eq!(fixture.hit_count("reference"), 1);
    assert_eq!(fixture.hit_count("quasar"), 0);
    assert_eq!(fixture.pending_count(), 1);
    assert_eq!(fixture.passage_count(), 0);
    let attempts: i64 = fixture
        .conn
        .query_row(
            "SELECT attempts FROM index_jobs WHERE entry_id=?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(attempts, 1);

    worker.status.store(200, Ordering::SeqCst);
    // A restarted server gets a fresh client; the durable job survives independently.
    fixture
        .conn
        .execute("UPDATE index_jobs SET ready_at=0", [])
        .unwrap();
    let job = fixture.store.index_jobs(1).unwrap().pop().unwrap();
    let result = fixture.read(job, worker.client()).await;
    fixture.store.write_index_batch(vec![result]).unwrap();
    assert_eq!(fixture.hit_count("quasar"), 1);
    assert_eq!(fixture.pending_count(), 0);
    assert_eq!(fixture.passage_count(), 1);

    worker.status.store(422, Ordering::SeqCst);
    let rejected = fixture.add("encrypted.pdf");
    let result = fixture.read(rejected, worker.client()).await;
    assert!(!result.1.as_ref().unwrap().retry);
    fixture.store.write_index_batch(vec![result]).unwrap();
    assert_eq!(fixture.hit_count("encrypted"), 1);
    fixture.store.schedule_extraction().unwrap();
    assert_eq!(fixture.pending_count(), 0);
    assert_eq!(fixture.passage_count(), 1);
}

#[tokio::test]
async fn changed_documents_discard_worker_results_and_symlinks_never_reach_the_worker() {
    let worker = FakeWorker::start().await;
    let fixture = Fixture::new();
    let job = fixture.add("changing.pdf");
    let source = fixture.data.path().join("files/changing.pdf");
    *worker.rewrite.lock().unwrap() = Some(source.clone());
    let result = fixture.read(job, worker.client()).await;
    assert!(result.1.is_none());
    fixture.store.write_index_batch(vec![result]).unwrap();
    assert_eq!(fixture.hit_count("quasar"), 0);
    assert_eq!(fixture.passage_count(), 0);
    assert_eq!(fixture.pending_count(), 1);

    let outside = fixture.data.path().join("private.pdf");
    fs::write(&outside, b"private fixture outside the shared-files root").unwrap();
    let job = fixture.job("changing.pdf");
    fs::remove_file(&source).unwrap();
    symlink(outside, source).unwrap();
    let root = fixture.store.files_root();
    let client = worker.client();
    let result = tokio::task::spawn_blocking(move || Document::read(&root, &job, Some(&client)))
        .await
        .unwrap();
    assert!(result.is_err() || result.unwrap().is_none());
    assert_eq!(worker.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.passage_count(), 0);
}

#[tokio::test]
async fn invalid_worker_outputs_never_publish_content_or_remove_retry_jobs() {
    let worker = FakeWorker::start().await;
    let fixture = Fixture::new();
    fixture.add("reference.pdf");
    fixture.metadata_only();
    fixture.store.schedule_extraction().unwrap();
    let invalid_outputs = [
        json!({"version":"unrecognized-v2", "passages":[]}),
        json!({"version":"extract-v1", "passages":vec![
            json!({"location":"page:1", "text":"quasar"}); 4097
        ]}),
        json!({"version":"extract-v1", "passages":[{
            "location":"page:1", "text":"x".repeat(256 * 1024 + 1)
        }]}),
        json!({"version":"extract-v1", "passages":[{
            "location":"page:1\nforged", "text":"quasar"
        }]}),
    ];
    for output in invalid_outputs {
        *worker.output.lock().unwrap() = Some(output);
        let result = fixture
            .read(fixture.job("reference.pdf"), worker.client())
            .await;
        assert!(result.1.as_ref().unwrap().retry);
        fixture.store.write_index_batch(vec![result]).unwrap();
        assert_eq!(fixture.hit_count("reference"), 1);
        assert_eq!(fixture.hit_count("quasar"), 0);
        assert_eq!(fixture.passage_count(), 0);
        assert_eq!(fixture.pending_count(), 1);
    }
    assert_eq!(worker.calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn trash_and_external_deletion_remove_private_passages_and_search_results() {
    let worker = FakeWorker::start().await;
    let fixture = Fixture::new();
    let job = fixture.add("reference.pdf");
    let id = job.id.clone();
    let result = fixture.read(job, worker.client()).await;
    fixture.store.write_index_batch(vec![result]).unwrap();
    assert_eq!(fixture.passage_count(), 1);
    assert_eq!(fixture.hit_count("quasar"), 1);

    let source = fixture.store.get(&id).unwrap();
    fixture.store.trash(&id, &source.revision).unwrap();
    assert_eq!(fixture.passage_count(), 0);
    assert_eq!(fixture.hit_count("quasar"), 0);
    assert_eq!(fixture.pending_count(), 0);

    let job = fixture.add("removed.pdf");
    let result = fixture.read(job, worker.client()).await;
    fixture.store.write_index_batch(vec![result]).unwrap();
    assert_eq!(fixture.passage_count(), 1);
    fs::remove_file(fixture.data.path().join("files/removed.pdf")).unwrap();
    fixture.store.observe_path("removed.pdf").unwrap();
    assert_eq!(fixture.passage_count(), 0);
    assert_eq!(fixture.hit_count("quasar"), 0);
}
