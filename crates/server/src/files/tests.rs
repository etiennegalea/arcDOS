use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use arcdos_protocol::proto::arcdos::search::v1::{
    CaptionWorkerStatus, GetIndexingStatusRequest, GetIndexingStatusResponse, SearchFilesRequest,
    SearchFilesResponse,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use buffa::Message;
use sha2::{Digest, Sha256};

use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    http::{HeaderMap, Request, StatusCode, header},
    routing::{get, post},
};
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::net::TcpListener;
use tower::ServiceExt;

use super::{ai_client::AiClient, router_with_worker};
use crate::auth::{Access, router};

const AI_TOKEN: &str = "fixture-embedding-worker-token-00000000000";
const FILE_TOKEN: &str = "fixture-file-access-token-000000000000000";
const SEARCH: &str = "/arcdos.search.v1.SearchService/SearchFiles";
const INDEXING_STATUS: &str = "/arcdos.search.v1.SearchService/GetIndexingStatus";
const VECTOR_FILES: &str = "/arcdos.search.v1.SearchService/ListVectorFiles";
const IMAGE_NEIGHBORS: &str = "/arcdos.search.v1.SearchService/GetImageNeighbors";
const UPDATE_FACE: &str = "/arcdos.search.v1.SearchService/UpdatePhotoFace";
const GET_FACES: &str = "/arcdos.search.v1.SearchService/GetPhotoFaces";

async fn wait_for_face_progress(
    app: &Router,
    check: impl Fn(&arcdos_protocol::proto::arcdos::search::v1::FaceScanningProgress) -> bool,
) -> arcdos_protocol::proto::arcdos::search::v1::FaceScanningProgress {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let snapshot = indexing_snapshot(app).await;
            if snapshot.face_scanning.is_set() && check(&snapshot.face_scanning) {
                return snapshot.face_scanning.into_option().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("face progress should catch up")
}

#[tokio::test]
async fn face_progress_tracks_existing_files_new_uploads_failure_recovery_and_worker_outages() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let invalid = Arc::new(AtomicBool::new(true));
    let offline = Arc::new(AtomicBool::new(false));
    let invalid_request = invalid.clone();
    let offline_request = offline.clone();
    let offline_health = offline.clone();
    let fake = Router::new()
        .route("/healthz", get(move || {
            let offline = offline_health.clone();
            async move {
                if offline.load(Ordering::Acquire) {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                }
                (StatusCode::OK, Json(json!({"ready":true,"embedding":{"model":"words","dimensions":2},
                    "face_embedding":{"model":"faces@1","dimensions":128}})))
            }
        }))
        .route("/v1/embed-faces", post(move |data: Bytes| {
            let invalid = invalid_request.clone();
            let offline = offline_request.clone();
            async move {
                if offline.load(Ordering::Acquire) {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                }
                if data.as_ref() == b"invalid" && invalid.load(Ordering::Acquire) {
                    return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error":"unsupported"})));
                }
                let mut vector = vec![0.0; 128];
                vector[0] = 1.0;
                (StatusCode::OK, Json(json!({"model":"faces@1","faces":[{"bounds":[0.1,0.2,0.3,0.5],"vector":vector}]})))
            }
        }));
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let files = data.join("files");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("existing.jpg"), "person").unwrap();
    fs::write(files.join("broken.pdf"), "invalid").unwrap();
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let access = Access::development(&web, &data, &token_file).unwrap();
    let app = router(
        router_with_worker(&web, &data, Some(worker)).unwrap(),
        access,
    );
    wait_for_face_progress(&app, |p| {
        p.counts_ready && p.processed_files == 1 && p.failed_files == 1 && p.detected_faces == 1
    })
    .await;
    // Metadata registration mirrors an upload commit; status polling cannot schedule it.
    fs::write(files.join("new.mp4"), "person").unwrap();
    let (status, _) = search_rpc_json(
        &app,
        "/arcdos.files.v1.FileService/GetEntry",
        json!({"path":["new.mp4"]}),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    wait_for_face_progress(&app, |p| {
        p.processed_files == 2 && p.failed_files == 1 && p.detected_faces == 2
    })
    .await;
    invalid.store(false, Ordering::Release);
    wait_for_face_progress(&app, |p| {
        p.processed_files == 3
            && p.failed_files == 0
            && p.pending_files == 0
            && p.detected_faces == 3
    })
    .await;
    // An unavailable worker leaves new files pending instead of blaming each file.
    offline.store(true, Ordering::Release);
    fs::write(files.join("outage.jpg"), "person").unwrap();
    search_rpc_json(
        &app,
        "/arcdos.files.v1.FileService/GetEntry",
        json!({"path":["outage.jpg"]}),
        true,
    )
    .await;
    wait_for_face_progress(&app, |p| {
        p.worker_status.to_i32() == 4 && p.pending_files == 1 && p.failed_files == 0
    })
    .await;
    offline.store(false, Ordering::Release);
    wait_for_face_progress(&app, |p| {
        p.worker_status.to_i32() == 3
            && p.processed_files == 4
            && p.pending_files == 0
            && p.detected_faces == 4
    })
    .await;
    // A locked caller must not see a cached count from before a visibility change.
    let catalog = rusqlite::Connection::open(data.join("state/metadata.db")).unwrap();
    catalog
        .execute(
            "UPDATE entries SET hidden=1 WHERE area=0 AND path='existing.jpg'",
            [],
        )
        .unwrap();
    let locked = indexing_snapshot(&app).await;
    assert_eq!(locked.face_scanning.processed_files, 3);
    assert_eq!(locked.face_scanning.detected_faces, 3);
    service.abort();
}

async fn indexing_status(app: &Router, token: Option<&str>) -> (StatusCode, Vec<u8>) {
    let mut request = Request::post(INDEXING_STATUS)
        .header(header::CONTENT_TYPE, "application/proto")
        .header("connect-protocol-version", "1");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(
            request
                .body(Body::from(
                    GetIndexingStatusRequest::default().encode_to_vec(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, body.to_vec())
}

async fn indexing_snapshot(app: &Router) -> GetIndexingStatusResponse {
    let (status, body) = indexing_status(app, Some(FILE_TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    GetIndexingStatusResponse::decode_from_slice(&body).unwrap()
}

async fn wait_for_indexed_items(app: &Router, expected: u64) -> GetIndexingStatusResponse {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let progress = indexing_snapshot(app).await;
            assert!(progress.completed_items <= progress.total_items);
            assert!(progress.pending_items <= progress.total_items);
            if !progress.scanning
                && progress.pending_items == 0
                && progress.total_items == expected
                && progress.completed_items == expected
                && !progress.semantic_active
                && !progress.retrying
            {
                return progress;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .expect("expected background indexing to publish a completed snapshot")
}

#[tokio::test]
async fn indexing_status_is_authenticated_read_only_and_tracks_background_updates() {
    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    fs::create_dir_all(data.join("files")).unwrap();
    fs::write(data.join("files/first.txt"), "synthetic orchard notes").unwrap();
    fs::write(data.join("files/second.txt"), "synthetic laboratory notes").unwrap();
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let access = Access::development(&web, &data, &token_file).unwrap();
    let app = router(router_with_worker(&web, &data, None).unwrap(), access);

    for token in [None, Some("wrong-fixture-file-token-0000000000000000")] {
        assert_eq!(
            indexing_status(&app, token).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let initial = indexing_snapshot(&app).await;
    assert!(initial.completed_items <= initial.total_items);
    assert!(initial.pending_items <= initial.total_items);
    assert!(!initial.semantic_active);
    assert_eq!(initial.face_scanning.worker_status.to_i32(), 1);
    assert!(!initial.face_scanning.counts_ready);
    let completed = wait_for_indexed_items(&app, 2).await;

    let response = app
        .clone()
        .oneshot(
            Request::post(INDEXING_STATUS)
                .header(header::CONTENT_TYPE, "application/json")
                .header("connect-protocol-version", "1")
                .header(header::AUTHORIZATION, format!("Bearer {FILE_TOKEN}"))
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    assert_eq!(json["totalItems"], "2");
    assert_eq!(json["completedItems"], "2");

    let catalog = rusqlite::Connection::open_with_flags(
        data.join("state/metadata.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let journal_size = || {
        catalog
            .query_row("SELECT count(*) FROM changes", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    let changes_before_polling = journal_size();
    for _ in 0..8 {
        let progress = indexing_snapshot(&app).await;
        assert_eq!(progress.total_items, completed.total_items);
        assert_eq!(progress.completed_items, completed.completed_items);
        assert_eq!(progress.pending_items, 0);
    }
    assert_eq!(journal_size(), changes_before_polling);
    assert_eq!(
        fs::read_to_string(data.join("files/first.txt")).unwrap(),
        "synthetic orchard notes"
    );

    fs::write(
        data.join("files/third.txt"),
        "new synthetic telescope notes",
    )
    .unwrap();
    wait_for_indexed_items(&app, 3).await;
}

async fn file_rpc(app: &Router, procedure: &str, payload: Value) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::post(format!("/arcdos.files.v1.FileService/{procedure}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header("connect-protocol-version", "1")
                .header(header::AUTHORIZATION, format!("Bearer {FILE_TOKEN}"))
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{procedure}");
    serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap()
}

#[tokio::test]
async fn listing_totals_cover_all_eligible_items_across_pages_and_the_rubbish_bin() {
    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    let files = data.join("files");
    fs::create_dir_all(files.join("nested")).unwrap();
    for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
        fs::write(files.join(name), "synthetic listing fixture").unwrap();
    }
    fs::write(files.join("nested/child.txt"), "nested synthetic fixture").unwrap();
    let outside = fixture.path().join("outside.txt");
    fs::write(&outside, "outside configured storage").unwrap();
    std::os::unix::fs::symlink(&outside, files.join("omitted-link.txt")).unwrap();
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let access = Access::development(&web, &data, &token_file).unwrap();
    let app = router(router_with_worker(&web, &data, None).unwrap(), access);

    let empty_bin = file_rpc(&app, "ListTrash", json!({"pageSize":1})).await;
    assert_eq!(empty_bin["totalEntries"], "0");
    let mut entries = Vec::new();
    let mut page_token = String::new();
    loop {
        let response = file_rpc(
            &app,
            "ListEntries",
            json!({"pageSize":1, "pageToken":page_token}),
        )
        .await;
        assert_eq!(response["totalEntries"], "4");
        let page = response["entries"].as_array().unwrap();
        assert_eq!(page.len(), 1);
        entries.extend(page.iter().cloned());
        page_token = response["nextPageToken"]
            .as_str()
            .unwrap_or_default()
            .into();
        if page_token.is_empty() {
            break;
        }
    }
    assert_eq!(entries.len(), 4);
    assert!(
        !entries
            .iter()
            .any(|entry| entry["name"] == "omitted-link.txt")
    );
    let nested = entries
        .iter()
        .find(|entry| entry["name"] == "nested")
        .unwrap();
    let child_page = file_rpc(
        &app,
        "ListEntries",
        json!({"parentId":nested["entryId"], "pageSize":1}),
    )
    .await;
    assert_eq!(child_page["totalEntries"], "1");

    for name in ["alpha.txt", "beta.txt"] {
        let entry = entries.iter().find(|entry| entry["name"] == name).unwrap();
        file_rpc(
            &app,
            "TrashEntry",
            json!({"entryId":entry["entryId"], "expectedRevision":entry["revision"]}),
        )
        .await;
    }
    let first_bin_page = file_rpc(&app, "ListTrash", json!({"pageSize":1})).await;
    assert_eq!(first_bin_page["totalEntries"], "2");
    assert_eq!(first_bin_page["entries"].as_array().unwrap().len(), 1);
    let next = first_bin_page["nextPageToken"].as_str().unwrap();
    assert!(!next.is_empty());
    let second_bin_page =
        file_rpc(&app, "ListTrash", json!({"pageSize":1, "pageToken":next})).await;
    assert_eq!(second_bin_page["totalEntries"], "2");
    assert_eq!(second_bin_page["entries"].as_array().unwrap().len(), 1);
    assert!(
        second_bin_page["nextPageToken"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
    );
    let remaining = file_rpc(&app, "ListEntries", json!({"pageSize":1})).await;
    assert_eq!(remaining["totalEntries"], "2");
}

async fn search(app: &Router, query: &str, authorized: bool) -> (StatusCode, Value) {
    search_with_mode(app, query, authorized, None).await
}

async fn search_with_mode(
    app: &Router,
    query: &str,
    authorized: bool,
    semantic_enabled: Option<bool>,
) -> (StatusCode, Value) {
    let mut payload = json!({"query": query});
    if let Some(enabled) = semantic_enabled {
        payload["semanticEnabled"] = enabled.into();
    }
    search_json(app, payload, authorized).await
}

async fn search_json(app: &Router, payload: Value, authorized: bool) -> (StatusCode, Value) {
    search_rpc_json(app, SEARCH, payload, authorized).await
}

async fn search_rpc_json(
    app: &Router,
    procedure: &str,
    payload: Value,
    authorized: bool,
) -> (StatusCode, Value) {
    search_rpc_with_vault(app, procedure, payload, authorized, None).await
}

async fn search_rpc_with_vault(
    app: &Router,
    procedure: &str,
    payload: Value,
    authorized: bool,
    vault: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::post(procedure)
        .header(header::CONTENT_TYPE, "application/json")
        .header("connect-protocol-version", "1");
    if authorized {
        request = request.header(header::AUTHORIZATION, format!("Bearer {FILE_TOKEN}"));
    }
    if let Some(vault) = vault {
        request = request.header(super::SESSION_HEADER, vault);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, 64 * 1024).await.unwrap();
    (parts.status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn background_face_matching_lists_groups_and_validates_corrections() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let fake = Router::new()
        .route("/healthz", get(|headers: HeaderMap| async move {
            verify_worker_token(&headers);
            Json(json!({"ready": true, "embedding": {"model":"words","dimensions":2},
                "face_embedding":{"model":"faces@1","dimensions":128}}))
        }))
        .route("/v1/embed-faces", post(|headers: HeaderMap, data: Bytes| async move {
            verify_worker_token(&headers);
            let mut vector = vec![0.0; 128];
            vector[usize::from(data.as_ref() == b"other person")] = 1.0;
            Json(json!({"model":"faces@1","faces":[{"bounds":[0.1,0.2,0.3,0.5],"vector": vector}]}))
        }));
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    let files = data.join("files");
    fs::create_dir_all(&files).unwrap();
    for (name, bytes) in [
        ("first.jpg", "same person"),
        ("second.jpg", "another angle"),
        ("other.jpg", "other person"),
    ] {
        fs::write(files.join(name), bytes).unwrap();
    }
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let access = Access::development(&web, &data, &token_file).unwrap();
    let app = router(
        router_with_worker(&web, &data, Some(worker)).unwrap(),
        access,
    );
    let photos = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let (_, response) =
                search_rpc_json(&app, VECTOR_FILES, json!({"photosOnly":true}), true).await;
            if let Some(photos) = response["files"].as_array()
                && photos.len() == 3
                && photos.iter().all(|photo| {
                    photo["faces"]
                        .as_array()
                        .is_some_and(|faces| faces.len() == 1)
                })
            {
                break photos.clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("face scanning should catch up");
    let get = |path: &str| photos.iter().find(|photo| photo["path"] == path).unwrap();
    let first = get("first.jpg");
    let second = get("second.jpg");
    assert_eq!(first["faces"][0]["groupId"], second["faces"][0]["groupId"]);
    assert_ne!(
        first["faces"][0]["groupId"],
        get("other.jpg")["faces"][0]["groupId"]
    );
    assert!(first["faces"][0]["vector"].is_null());

    let lookup =
        json!({"entryId":first["entry"]["entryId"],"expectedRevision":first["entry"]["revision"]});
    assert_eq!(
        search_rpc_json(&app, GET_FACES, lookup.clone(), false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut stale_lookup = lookup.clone();
    stale_lookup["expectedRevision"] = json!("stale");
    assert_eq!(
        search_rpc_json(&app, GET_FACES, stale_lookup, true).await.0,
        StatusCode::CONFLICT
    );
    let (status, details) = search_rpc_json(&app, GET_FACES, lookup, true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(details["scanComplete"], true);
    assert_eq!(details["faces"], first["faces"]);
    assert_eq!(details["groups"].as_array().unwrap().len(), 2);
    assert!(details["faces"][0]["vector"].is_null());

    let request = json!({"entryId":second["entry"]["entryId"],"expectedRevision":second["entry"]["revision"],
        "faceId":second["faces"][0]["faceId"],"separate":true});
    assert_eq!(
        search_rpc_json(&app, UPDATE_FACE, request.clone(), false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut stale = request.clone();
    stale["expectedRevision"] = json!("stale");
    assert_eq!(
        search_rpc_json(&app, UPDATE_FACE, stale, true).await.0,
        StatusCode::CONFLICT
    );
    let (status, response) = search_rpc_json(&app, UPDATE_FACE, request, true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["face"]["manual"], true);
    assert_ne!(response["face"]["groupId"], first["faces"][0]["groupId"]);

    // Uploading through the regular file API schedules recognition without visiting Photos.
    let (_, root) = search_rpc_json(
        &app,
        "/arcdos.files.v1.FileService/GetEntry",
        json!({}),
        true,
    )
    .await;
    let (status, upload) = search_rpc_json(&app, "/arcdos.files.v1.TransferService/BeginUpload", json!({
        "name":"uploaded.png", "expectedParentRevision":root["entry"]["revision"], "sizeBytes":"11",
        "sha256":STANDARD.encode(Sha256::digest(b"same person"))
    }), true).await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    let upload_id = upload["upload"]["uploadId"].as_str().unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::patch(format!("/api/files/v1/uploads/{upload_id}"))
                .header(header::AUTHORIZATION, format!("Bearer {FILE_TOKEN}"))
                .header("upload-offset", "0")
                .header(header::CONTENT_LENGTH, "11")
                .body(Body::from("same person"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let (status, committed) = search_rpc_json(
        &app,
        "/arcdos.files.v1.TransferService/CommitUpload",
        json!({"uploadId":upload_id}),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{committed}");
    let lookup = json!({"entryId":committed["entry"]["entryId"],"expectedRevision":committed["entry"]["revision"]});
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let (status, details) = search_rpc_json(&app, GET_FACES, lookup.clone(), true).await;
            assert_eq!(status, StatusCode::OK, "{details}");
            if details["scanComplete"] == true {
                assert_eq!(details["faces"].as_array().unwrap().len(), 1);
                assert!(
                    details["faces"][0]["groupName"]
                        .as_str()
                        .unwrap_or_default()
                        .is_empty()
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("new uploads should be recognized automatically");
    // Files discovered by the indexer receive faces without opening any viewer.
    for name in [
        "document.pdf",
        "slides.pptx",
        "spreadsheet.xlsx",
        "video.mp4",
    ] {
        fs::write(files.join(name), b"same person").unwrap();
        let (_, entry) = search_rpc_json(
            &app,
            "/arcdos.files.v1.FileService/GetEntry",
            json!({"path":[name]}),
            true,
        )
        .await;
        let lookup = json!({"entryId":entry["entry"]["entryId"],"expectedRevision":entry["entry"]["revision"]});
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let (status, result) = search_rpc_json(&app, GET_FACES, lookup.clone(), true).await;
                assert_eq!(status, StatusCode::OK, "{name}: {result}");
                if result["scanComplete"] == true {
                    assert_eq!(result["faces"].as_array().unwrap().len(), 1, "{name}");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("indexed documents and videos should receive automatic face scans");
    }
    service.abort();
}

#[tokio::test]
async fn image_captions_are_keyword_searchable_and_follow_the_current_file_revision() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let fake = Router::new()
        .route(
            "/healthz",
            get(|headers: HeaderMap| async move {
                verify_worker_token(&headers);
                Json(
                    json!({"ready":true, "embedding":{"model":"words","dimensions":2},
                "image_caption_model":"test-captions-v1"}),
                )
            }),
        )
        .route(
            "/v1/caption-image",
            post(|headers: HeaderMap, body: Bytes| async move {
                verify_worker_token(&headers);
                assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
                let caption = match body.as_ref() {
                    b"original raster" => {
                        "A person wearing blue pants with a black glove on one hand."
                    }
                    b"replacement raster" => "A picture of red boots.",
                    _ => panic!("unexpected image"),
                };
                Json(json!({"model":"test-captions-v1","caption":caption}))
            }),
        );
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    let files = data.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("frame.jpg"), b"original raster").unwrap();
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let app = router(
        router_with_worker(&web, &data, Some(worker)).unwrap(),
        Access::development(&web, &data, &token_file).unwrap(),
    );
    let search = |query: &'static str| {
        let app = &app;
        async move {
            search_rpc_json(
                app,
                SEARCH,
                json!({"query":query,"semanticEnabled":false}),
                true,
            )
            .await
        }
    };
    for (query, expected) in [("blue pants", "frame.jpg"), ("black hand", "frame.jpg")] {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let (status, response) = search(query).await;
                assert_eq!(status, StatusCode::OK, "{response}");
                if response["hits"][0]["path"] == expected {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("caption should be indexed");
    }
    let (status, _) = search_rpc_json(&app, SEARCH, json!({"query":"blue pants"}), false).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    fs::write(files.join("frame.jpg"), b"replacement raster").unwrap();
    let (_, stale) = search("blue pants").await;
    assert!(stale["hits"].is_null() || stale["hits"].as_array().is_some_and(Vec::is_empty));
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let (status, response) = search("red boots").await;
            assert_eq!(status, StatusCode::OK, "{response}");
            if response["hits"][0]["path"] == "frame.jpg" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("caption should update after replacement");
    service.abort();
}

#[tokio::test]
async fn caption_progress_distinguishes_pending_skipped_and_failed_photos() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let release = Arc::new(tokio::sync::Notify::new());
    let inference = release.clone();
    let fake = Router::new()
        .route(
            "/healthz",
            get(|| async {
                Json(
                    json!({"ready":true, "embedding":{"model":"words","dimensions":2},
                        "image_caption_model":"test-captions-v1"}),
                )
            }),
        )
        .route(
            "/v1/caption-image",
            post(move |body: Bytes| {
                let inference = inference.clone();
                async move {
                    match body.as_ref() {
                        b"slow photo" => {
                            inference.notified().await;
                            (
                                StatusCode::OK,
                                Json(json!({"model":"test-captions-v1","caption":""})),
                            )
                        }
                        b"oversized pixels" => (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({}))),
                        b"corrupt image" => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({}))),
                        _ => panic!("excluded file reached the worker"),
                    }
                }
            }),
        );
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    let files = data.join("files");
    fs::create_dir_all(&files).unwrap();
    for (name, bytes) in [
        ("ready.jpg", &b"slow photo"[..]),
        ("tall.png", &b"oversized pixels"[..]),
        ("corrupt.jpg", &b"corrupt image"[..]),
        ("empty.png", &b""[..]),
        ("phone.heic", &b"unsupported"[..]),
        ("readme.txt", &b"not a photo"[..]),
    ] {
        fs::write(files.join(name), bytes).unwrap();
    }
    fs::File::create(files.join("large.jpg"))
        .unwrap()
        .set_len(super::ai_client::MAX_IMAGE_BYTES + 1)
        .unwrap();
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let app = router(
        router_with_worker(&web, &data, Some(worker)).unwrap(),
        Access::development(&web, &data, &token_file).unwrap(),
    );
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let status = indexing_snapshot(&app).await;
            let captions = &status.caption_scanning;
            if captions.counts_ready && captions.active && captions.pending_files > 0 {
                assert_eq!(
                    captions.worker_status.as_known(),
                    Some(CaptionWorkerStatus::Ready)
                );
                assert_eq!(captions.processed_files, 0);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("caption counts should be published while inference is running");
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let status = indexing_snapshot(&app).await;
            let captions = &status.caption_scanning;
            if captions.counts_ready
                && !captions.active
                && captions.pending_files == 0
                && captions.processed_files == 1
            {
                assert_eq!(captions.skipped_files, 4);
                assert_eq!(captions.failed_files, 1);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("only the supported photo should complete");
    service.abort();
}

#[tokio::test]
async fn vaulted_photo_captions_and_vectors_are_available_only_to_unlocked_requests() {
    use std::os::unix::fs::PermissionsExt;

    use crate::{WorkspaceConfig, hash_workspace_password, workspaces};

    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    let hash_file = fixture.path().join("vault.hash");
    let files = data.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("portrait.jpg"), b"vaulted photo").unwrap();
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let password = "test vault password for image backfill";
    fs::write(&hash_file, hash_workspace_password(password).unwrap()).unwrap();
    fs::set_permissions(&hash_file, fs::Permissions::from_mode(0o600)).unwrap();
    {
        let store = super::store::Store::open(&data).unwrap();
        let photo = store.get_path("", &["portrait.jpg".into()]).unwrap();
        store.set_entries_hidden(&[photo.id], true).unwrap();
    }
    let (registry, gate) = workspaces::router_and_gate(
        &web,
        &data,
        WorkspaceConfig {
            password_hash_file: Some(hash_file),
            ..Default::default()
        },
    )
    .unwrap();
    let initial = router(
        registry,
        Access::development(&web, &data, &token_file).unwrap(),
    );
    let (status, session) = search_rpc_json(
        &initial,
        "/arcdos.files.v1.WorkspaceService/UnlockWorkspace",
        json!({"password":password}),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let token = session["sessionToken"].as_str().unwrap();
    tokio::task::spawn_blocking(move || drop(initial))
        .await
        .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let fake = Router::new()
        .route(
            "/healthz",
            get(|| async {
                Json(
                    json!({"ready":true, "embedding":{"model":"words","dimensions":2},
                "image_embedding":{"model":"pixels","dimensions":2},
                "image_caption_model":"captions-v1"}),
                )
            }),
        )
        .route(
            "/v1/caption-image",
            post(|bytes: Bytes| async move {
                assert_eq!(bytes.as_ref(), b"vaulted photo");
                Json(json!({"model":"captions-v1","caption":"a turquoise raincoat"}))
            }),
        )
        .route(
            "/v1/embed-image",
            post(|bytes: Bytes| async move {
                assert_eq!(bytes.as_ref(), b"vaulted photo");
                Json(json!({"model":"pixels","vectors":[[1.0,0.0]]}))
            }),
        )
        .route(
            "/v1/embed-image-query",
            post(|Json(body): Json<Value>| async move {
                let vectors = vec![[1.0, 0.0]; body["texts"].as_array().unwrap().len()];
                Json(json!({"model":"pixels","vectors":vectors}))
            }),
        );
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    let app = router(
        super::build_workspace(&web, &data, Some(worker), gate)
            .unwrap()
            .router,
        Access::development(&web, &data, &token_file).unwrap(),
    );
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let (status, unlocked) = search_rpc_with_vault(
                &app,
                SEARCH,
                json!({"query":"turquoise raincoat"}),
                true,
                Some(token),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{unlocked}");
            if unlocked["hits"][0]["position"]["space"] == "VECTOR_SPACE_IMAGE" {
                assert_eq!(unlocked["hits"][0]["entry"]["hidden"], true);
                let (status, keyword) = search_rpc_with_vault(
                    &app,
                    SEARCH,
                    json!({"query":"turquoise raincoat","semanticEnabled":false}),
                    true,
                    Some(token),
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{keyword}");
                if keyword["hits"][0]["path"] == "portrait.jpg" {
                    let (status, progress) =
                        search_rpc_with_vault(&app, INDEXING_STATUS, json!({}), true, Some(token))
                            .await;
                    assert_eq!(status, StatusCode::OK, "{progress}");
                    if progress["captionScanning"]["processedFiles"] == "1" {
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("vaulted photo should gain captions and an embedding");

    let (_, locked) =
        search_rpc_json(&app, SEARCH, json!({"query":"turquoise raincoat"}), true).await;
    assert!(locked["hits"].is_null() || locked["hits"].as_array().is_some_and(Vec::is_empty));
    let (_, map) = search_rpc_json(&app, VECTOR_FILES, json!({}), true).await;
    assert!(map["files"].is_null() || map["files"].as_array().is_some_and(Vec::is_empty));
    let (_, map) = search_rpc_with_vault(&app, VECTOR_FILES, json!({}), true, Some(token)).await;
    assert_eq!(map["files"][0]["position"]["space"], "VECTOR_SPACE_IMAGE");
    let progress = indexing_snapshot(&app).await;
    assert!(progress.caption_scanning.counts_ready);
    assert_eq!(progress.caption_scanning.processed_files, 0);
    service.abort();
}

#[tokio::test]
async fn visual_search_links_current_image_matches_and_respects_filters() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let invalid_reads = Arc::new(AtomicUsize::new(0));
    let worker_invalid_reads = invalid_reads.clone();
    let topic_requests = Arc::new(AtomicUsize::new(0));
    let worker_topic_requests = topic_requests.clone();
    let fake = Router::new()
        .route(
            "/healthz",
            get(|headers: HeaderMap| async move {
                verify_worker_token(&headers);
                Json(json!({
                    "ready": true,
                    "embedding": {"model": "words@1", "dimensions": 2},
                    "image_embedding": {"model": "pixels@1", "dimensions": 2}
                }))
            }),
        )
        .route(
            "/v1/embed",
            post(|headers: HeaderMap, Json(_): Json<Value>| async move {
                verify_worker_token(&headers);
                Json(json!({"model":"words@1","vectors":[[1.0,0.0]]}))
            }),
        )
        .route(
            "/v1/embed-image-query",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let topic_requests = worker_topic_requests.clone();
                async move {
                    verify_worker_token(&headers);
                    let texts = body["texts"].as_array().unwrap();
                    if texts.len() > 1 {
                        topic_requests.fetch_add(1, Ordering::SeqCst);
                    }
                    let vectors: Vec<_> = texts
                        .iter()
                        .map(|text| match text.as_str().unwrap() {
                            "red sailboat" | "a photo of a bicycle" => [1.0, 0.0],
                            "a photo of a kayak" => [0.0, -1.0],
                            _ => [-1.0, 0.0],
                        })
                        .collect();
                    Json(json!({"model":"pixels@1","vectors":vectors}))
                }
            }),
        )
        .route(
            "/v1/embed-image",
            post(move |headers: HeaderMap, body: Bytes| {
                let invalid_reads = worker_invalid_reads.clone();
                async move {
                    verify_worker_token(&headers);
                    assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
                    let vector = match body.as_ref() {
                        b"first synthetic raster" => [1.0, 0.0],
                        b"second synthetic raster" => [0.8, 0.6],
                        b"third synthetic raster" => [0.0, -1.0],
                        _ => {
                            invalid_reads.fetch_add(1, Ordering::SeqCst);
                            return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({})));
                        }
                    };
                    (
                        StatusCode::OK,
                        Json(json!({"model":"pixels@1","vectors":[vector]})),
                    )
                }
            }),
        );
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    let files = data.join("files");
    fs::create_dir_all(&files).unwrap();
    for (name, contents) in [
        ("abc.png", "first synthetic raster"),
        ("def.webp", "second synthetic raster"),
        ("ghi.jpg", "third synthetic raster"),
        ("broken.jpg", "invalid bytes"),
        ("notes.txt", "a synthetic text file"),
    ] {
        fs::write(files.join(name), contents).unwrap();
    }
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let access = Access::development(&web, &data, &token_file).unwrap();
    let app = router(
        router_with_worker(&web, &data, Some(worker)).unwrap(),
        access,
    );

    let query = "red sailboat";
    assert_eq!(search(&app, query, false).await.0, StatusCode::UNAUTHORIZED);
    let all = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let response = search_binary(&app, query, None).await;
            if response.hits.len() == 3 && invalid_reads.load(Ordering::SeqCst) != 0 {
                break response;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .expect("expected image and text embeddings");
    let png = all.hits.iter().find(|hit| hit.path == "abc.png").unwrap();
    let webp = all.hits.iter().find(|hit| hit.path == "def.webp").unwrap();
    assert_eq!(png.semantic_distance, Some(0.0));
    assert!(webp.semantic_distance.unwrap() > 0.1);
    assert_eq!(png.position.space.to_i32(), 2);
    assert!(!png.position.model_id.is_empty());
    assert_eq!(png.position.model_id, webp.position.model_id);
    assert_ne!(
        [png.position.x, png.position.y, png.position.z],
        [webp.position.x, webp.position.y, webp.position.z]
    );
    let text = all
        .hits
        .iter()
        .find(|hit| hit.position.space.to_i32() == 1)
        .unwrap();
    assert_ne!(text.position.model_id, png.position.model_id);
    assert_eq!(all.links.len(), 1);
    let link = &all.links[0];
    assert_eq!(link.source_id, png.entry.entry_id);
    assert_eq!(link.target_id, webp.entry.entry_id);
    assert!((link.similarity - 0.8).abs() < 0.001);
    assert_eq!(invalid_reads.load(Ordering::SeqCst), 1);
    assert!(
        search_binary(&app, query, Some(false))
            .await
            .hits
            .is_empty()
    );

    let (_, filtered) = search_json(
        &app,
        json!({"query":query,"filters":{"extensions":["webp"]}}),
        true,
    )
    .await;
    assert_eq!(filtered["hits"][0]["path"], "def.webp");
    assert_eq!(filtered["hits"].as_array().unwrap().len(), 1);
    assert!(filtered["links"].as_array().is_none_or(Vec::is_empty));

    wait_for_indexed_items(&app, 5).await;
    let (status, map) = search_rpc_json(&app, VECTOR_FILES, json!({}), true).await;
    assert_eq!(status, StatusCode::OK);
    let map_files = map["files"].as_array().unwrap();
    let file = |path: &str| map_files.iter().find(|file| file["path"] == path).unwrap();
    assert_eq!(file("abc.png")["imageTopic"], "bicycle");
    assert_eq!(file("def.webp")["imageTopic"], "bicycle");
    assert_eq!(file("ghi.jpg")["imageTopic"], "kayak");
    assert!(file("abc.png")["tags"].as_array().is_none_or(Vec::is_empty));
    assert!(file("broken.jpg")["imageTopic"].is_null());
    let selection = |path: &str| {
        json!({
            "entryId": file(path)["entry"]["entryId"],
            "revision": file(path)["entry"]["revision"],
        })
    };
    assert_eq!(
        search_rpc_json(&app, IMAGE_NEIGHBORS, selection("abc.png"), false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, matches) =
        search_rpc_json(&app, IMAGE_NEIGHBORS, selection("abc.png"), true).await;
    assert_eq!(status, StatusCode::OK);
    let matches = matches["neighbors"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["entryId"], file("def.webp")["entry"]["entryId"]);
    assert!((matches[0]["similarity"].as_f64().unwrap() - 0.8).abs() < 0.001);
    let (status, matches) =
        search_rpc_json(&app, IMAGE_NEIGHBORS, selection("ghi.jpg"), true).await;
    assert_eq!(status, StatusCode::OK);
    assert!(matches["neighbors"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(topic_requests.load(Ordering::SeqCst), 1);

    fs::write(files.join("abc.png"), "changed raster revision").unwrap();
    for path in ["abc.png", "def.webp"] {
        let (status, matches) = search_rpc_json(&app, IMAGE_NEIGHBORS, selection(path), true).await;
        assert_eq!(status, StatusCode::OK);
        assert!(matches["neighbors"].as_array().is_none_or(Vec::is_empty));
    }
    let (_, stale) = search(&app, query, true).await;
    assert!(
        stale["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|hit| hit["path"] != "abc.png")
    );
    assert!(stale["links"].as_array().is_none_or(Vec::is_empty));

    service.abort();
    let _ = service.await;
    let (_, keyword) = search(&app, "broken", true).await;
    assert_eq!(keyword["hits"][0]["path"], "broken.jpg");
    assert!(keyword["hits"][0]["semanticDistance"].is_null());
    assert!(keyword["hits"][0]["position"].is_null());
}

fn verify_worker_token(headers: &HeaderMap) {
    assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {AI_TOKEN}"));
}

async fn search_binary(
    app: &Router,
    query: &str,
    semantic_enabled: Option<bool>,
) -> SearchFilesResponse {
    let payload = SearchFilesRequest {
        query: query.into(),
        semantic_enabled,
        ..Default::default()
    };
    let response = app
        .clone()
        .oneshot(
            Request::post(SEARCH)
                .header(header::CONTENT_TYPE, "application/proto")
                .header("connect-protocol-version", "1")
                .header(header::AUTHORIZATION, format!("Bearer {FILE_TOKEN}"))
                .body(Body::from(payload.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    SearchFilesResponse::decode_from_slice(
        &to_bytes(response.into_body(), 64 * 1024).await.unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn semantic_results_obey_access_and_revisions_and_keyword_search_survives_outage() {
    let query_calls = Arc::new(AtomicUsize::new(0));
    let worker_query_calls = query_calls.clone();
    let query_busy = Arc::new(AtomicBool::new(false));
    let worker_query_busy = query_busy.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let fake = Router::new()
        .route(
            "/healthz",
            get(|headers: HeaderMap| async move {
                verify_worker_token(&headers);
                Json(json!({"ready": true, "embedding": {"model": "fixture@1", "dimensions": 2}}))
            }),
        )
        .route(
            "/v1/embed",
            post(move |headers: HeaderMap, Json(input): Json<Value>| {
                let query_calls = worker_query_calls.clone();
                let query_busy = worker_query_busy.clone();
                async move {
                    verify_worker_token(&headers);
                    if input["texts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|text| text.as_str().unwrap() != "solar array output")
                        && query_busy.load(Ordering::SeqCst)
                    {
                        query_calls.fetch_add(1, Ordering::SeqCst);
                        return (
                            StatusCode::TOO_MANY_REQUESTS,
                            Json(json!({"error":"worker busy"})),
                        );
                    }
                    let vectors: Vec<_> = input["texts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|text| {
                            if text.as_str().unwrap() != "solar array output" {
                                query_calls.fetch_add(1, Ordering::SeqCst);
                            }
                            match text.as_str().unwrap() {
                                "solar array output" | "photovoltaic performance" => [1.0, 0.0],
                                _ => [0.0, 1.0],
                            }
                        })
                        .collect();
                    (
                        StatusCode::OK,
                        Json(json!({"model": "fixture@1", "vectors": vectors})),
                    )
                }
            }),
        );
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    fs::create_dir_all(data.join("files")).unwrap();
    let source = data.join("files/measurements.txt");
    fs::write(&source, "solar array output").unwrap();
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let access = Access::development(&web, &data, &token_file).unwrap();
    let app = router(
        router_with_worker(&web, &data, Some(worker)).unwrap(),
        access,
    );

    let query = "photovoltaic performance";
    assert_eq!(search(&app, query, false).await.0, StatusCode::UNAUTHORIZED);
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let (status, response) = search(&app, query, true).await;
            assert_eq!(status, StatusCode::OK);
            if response["hits"][0]["path"] == "measurements.txt" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .expect("expected an indexed semantic-only result");

    let (status, response) = search_with_mode(&app, query, true, Some(true)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["hits"][0]["path"], "measurements.txt");
    for mode in [None, Some(true)] {
        let response = search_binary(&app, query, mode).await;
        assert_eq!(response.hits[0].path, "measurements.txt");
    }
    assert_eq!(
        search_with_mode(&app, query, false, Some(false)).await.0,
        StatusCode::UNAUTHORIZED
    );
    // Simulate a busy inference slot. Explicit keyword-only requests must not
    // visit that slot or wait for worker fallback, in either wire format.
    query_busy.store(true, Ordering::SeqCst);
    let before_keyword_only = query_calls.load(Ordering::SeqCst);
    assert!(before_keyword_only > 0);
    let (status, response) = search_with_mode(&app, query, true, Some(false)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(response["hits"].as_array().is_none_or(Vec::is_empty));
    let (status, response) = search_with_mode(&app, "measurements", true, Some(false)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["hits"][0]["path"], "measurements.txt");
    assert!(
        search_binary(&app, query, Some(false))
            .await
            .hits
            .is_empty()
    );
    assert_eq!(
        search_binary(&app, "measurements", Some(false)).await.hits[0].path,
        "measurements.txt"
    );
    assert_eq!(
        query_calls.load(Ordering::SeqCst),
        before_keyword_only,
        "keyword-only searches must not call the embedding worker"
    );
    assert_eq!(
        search_rpc_json(&app, VECTOR_FILES, json!({}), false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, map) = search_rpc_json(&app, VECTOR_FILES, json!({}), true).await;
    assert_eq!(status, StatusCode::OK);
    let point = &map["files"][0];
    assert_eq!(point["path"], "measurements.txt");
    assert_eq!(point["position"]["space"], "VECTOR_SPACE_TEXT");
    for axis in ["x", "y", "z"] {
        assert_eq!(point["position"][axis].as_f64().unwrap().abs(), 1.0);
    }
    assert_eq!(query_calls.load(Ordering::SeqCst), before_keyword_only);
    query_busy.store(false, Ordering::SeqCst);

    fs::write(&source, "unrelated laboratory notebook").unwrap();
    let (status, changed) = search_rpc_json(&app, VECTOR_FILES, json!({}), true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changed["files"][0]["path"], "measurements.txt");
    assert!(changed["files"][0].get("position").is_none());
    let (status, response) = search(&app, query, true).await;
    assert_eq!(status, StatusCode::OK);
    assert!(response["hits"].as_array().is_none_or(Vec::is_empty));

    service.abort();
    let _ = service.await;
    let (status, response) = search(&app, "measurements", true).await;
    assert_eq!(status, StatusCode::OK);
    // The revised document may need one more observation before it reenters the keyword index.
    if response["hits"][0]["path"] != "measurements.txt" {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (status, response) = search(&app, "measurements", true).await;
                assert_eq!(status, StatusCode::OK);
                if response["hits"][0]["path"] == "measurements.txt" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        })
        .await
        .expect("expected a keyword result while the worker is stopped");
    }
}

#[tokio::test]
async fn semantic_search_rejects_weak_neighbors_without_losing_paraphrases_or_keyword_hits() {
    const ORCHARD: &str =
        "Apple trees grow in the orchard. The branches produce ripe fruit in autumn.";
    const FINANCE: &str = "Savings accounts, household budgets, and investment returns.";
    const EMPLOYMENT: &str = "Recruitment interviews and professional development.";
    const PAINTING: &str = "Watercolor pigments and brush techniques for painting landscapes.";

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = AiClient::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        AI_TOKEN,
    )
    .unwrap();
    let fake = Router::new()
        .route(
            "/healthz",
            get(|headers: HeaderMap| async move {
                verify_worker_token(&headers);
                Json(json!({"ready": true, "embedding": {"model": "relevance-fixture@1", "dimensions": 5}}))
            }),
        )
        .route(
            "/v1/embed",
            post(|headers: HeaderMap, Json(input): Json<Value>| async move {
                verify_worker_token(&headers);
                let vectors: Vec<_> = input["texts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|text| match text.as_str().unwrap() {
                        ORCHARD => [1.0, 0.0, 0.0, 0.0, 0.0],
                        FINANCE => [0.0, 1.0, 0.0, 0.0, 0.0],
                        EMPLOYMENT => [0.0, 0.0, 1.0, 0.0, 0.0],
                        PAINTING => [0.0, 0.0, 0.0, 1.0, 0.0],
                        // Unrelated documents still have positive cosine similarity.
                        // They are neighbors, but should not become search matches.
                        "fruit cultivation" => [0.97, 0.12, 0.10, 0.02, 0.0],
                        "money" => [0.12, 0.97, 0.10, 0.02, 0.0],
                        "work" => [0.12, 0.10, 0.97, 0.02, 0.0],
                        "volcanic ash" => [0.15, 0.15, 0.15, 0.15, 0.95],
                        unexpected => panic!("unexpected embedding text: {unexpected}"),
                    })
                    .collect();
                Json(json!({"model": "relevance-fixture@1", "vectors": vectors}))
            }),
        );
    let service = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let fixture = tempdir().unwrap();
    let data = fixture.path().join("data");
    let web = fixture.path().join("web");
    let token_file = fixture.path().join("token");
    fs::create_dir_all(data.join("files")).unwrap();
    for (name, content) in [
        ("orchard.txt", ORCHARD),
        ("finance.txt", FINANCE),
        ("employment.txt", EMPLOYMENT),
        // Its filename is a literal match even though its content is unrelated.
        ("money-records.txt", PAINTING),
    ] {
        fs::write(data.join("files").join(name), content).unwrap();
    }
    fs::write(&token_file, FILE_TOKEN).unwrap();
    let access = Access::development(&web, &data, &token_file).unwrap();
    let app = router(
        router_with_worker(&web, &data, Some(worker)).unwrap(),
        access,
    );

    fn paths(response: &Value) -> Vec<String> {
        let mut paths: Vec<_> = response["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|hit| hit["path"].as_str().unwrap().to_owned())
            .collect();
        paths.sort();
        paths
    }

    // Wait for genuine semantic-only matches for each topic before checking
    // negatives. An empty or not-yet-published index must not make this pass.
    for (query, expected) in [
        ("fruit cultivation", "orchard.txt"),
        ("money", "finance.txt"),
        ("work", "employment.txt"),
    ] {
        tokio::time::timeout(Duration::from_secs(25), async {
            loop {
                let (status, response) = search(&app, query, true).await;
                assert_eq!(status, StatusCode::OK);
                if paths(&response).iter().any(|path| path == expected) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expected a published semantic match for {query:?}"));
    }

    for (query, expected) in [
        ("fruit cultivation", vec!["orchard.txt"]),
        ("money", vec!["finance.txt", "money-records.txt"]),
        ("work", vec!["employment.txt"]),
        ("volcanic ash", vec![]),
    ] {
        let (status, response) = search(&app, query, true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(paths(&response), expected, "query {query:?}: {response}");
        assert_ne!(response["hasMore"], true, "query {query:?}: {response}");
    }

    service.abort();
    let _ = service.await;
}
