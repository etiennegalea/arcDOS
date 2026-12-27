#![cfg(target_os = "linux")]

use std::{fs, os::unix::fs::symlink, path::PathBuf};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::{TempDir, tempdir};
use tower::ServiceExt;

const TOKEN: &str = "arcDOS-test-key-000000000000000000000000";

struct Fixture {
    _root: TempDir,
    data: PathBuf,
    web: PathBuf,
    token: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let data = root.path().join("data");
        let web = root.path().join("web");
        let token = root.path().join("token");
        fs::create_dir(&data).unwrap();
        fs::write(&token, TOKEN).unwrap();
        Self {
            _root: root,
            data,
            web,
            token,
        }
    }

    fn app(&self) -> Router {
        arcdos_server::app_with_files(&self.web, &self.data, &self.token).unwrap()
    }
}

async fn send(
    app: &Router,
    request: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, 1024 * 1024).await.unwrap();
    (parts.status, parts.headers, bytes.to_vec())
}

fn request(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
}

async fn rpc(app: &Router, service: &str, method: &str, payload: Value) -> (StatusCode, Value) {
    let path = format!("/arcdos.files.v1.{service}/{method}");
    let request = request("POST", &path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("connect-protocol-version", "1")
        .body(Body::from(payload.to_string()))
        .unwrap();
    let (status, _, bytes) = send(app, request).await;
    let decoded = serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        panic!(
            "could not decode {method} HTTP {status}: {error}; {}",
            String::from_utf8_lossy(&bytes)
        );
    });
    (status, decoded)
}

async fn ok(app: &Router, service: &str, method: &str, payload: Value) -> Value {
    let (status, response) = rpc(app, service, method, payload).await;
    assert_eq!(status, StatusCode::OK, "{method}: {response}");
    response
}

async fn file(app: &Router, method: &str, payload: Value) -> Value {
    ok(app, "FileService", method, payload).await
}

async fn root(app: &Router) -> Value {
    file(app, "GetEntry", json!({})).await["entry"].clone()
}

#[tokio::test]
async fn confirmed_trash_deletion_removes_the_reviewed_folder_and_keeps_new_items() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let files = fixture.data.join("files");
    fs::create_dir(files.join("archive")).unwrap();
    fs::write(files.join("archive/report.txt"), "synthetic report").unwrap();
    fs::write(files.join("later.txt"), "another item").unwrap();
    let mut targets = Vec::new();
    for name in ["archive", "later.txt"] {
        let entry = file(&app, "GetEntry", json!({"path": [name]})).await;
        let item = &entry["entry"];
        let trash = file(
            &app,
            "TrashEntry",
            json!({"entryId": item["entryId"], "expectedRevision": item["revision"]}),
        )
        .await;
        let item = &trash["entry"];
        targets.push(json!({"entryId": item["entryId"], "expectedRevision": item["revision"]}));
    }
    file(&app, "DeleteTrashEntry", targets[0].clone()).await;
    assert_eq!(
        rpc(&app, "FileService", "RestoreEntry", targets[0].clone())
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let remaining = file(&app, "ListTrash", json!({})).await;
    assert_eq!(remaining["entries"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["entries"][0]["entryId"], targets[1]["entryId"]);
}

#[tokio::test]
async fn named_entries_merge_recursively_after_confirming_current_files() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let files = fixture.data.join("files");
    let source_path = files.join("Outgoing/Plans/資料");
    let target_path = files.join("Incoming/Plans/資料");
    fs::create_dir_all(&source_path).unwrap();
    fs::create_dir_all(&target_path).unwrap();
    fs::write(source_path.join("report #1.txt"), "incoming").unwrap();
    fs::write(source_path.join("independent.txt"), "other source file").unwrap();
    fs::write(target_path.join("report #1.txt"), "existing").unwrap();
    fs::write(target_path.join("untouched.txt"), "other destination file").unwrap();

    let source = file(&app, "GetEntry", json!({"path": ["Outgoing", "Plans"]})).await;
    let child = file(
        &app,
        "GetEntry",
        json!({"path": ["Outgoing", "Plans", "資料", "report #1.txt"]}),
    )
    .await;
    let parent = file(&app, "GetEntry", json!({"path": ["Incoming"]})).await;
    let target = file(&app, "GetEntry", json!({"path": ["Incoming", "Plans"]})).await;
    let duplicate = file(
        &app,
        "CreateDirectory",
        json!({
            "parentId": parent["entry"]["entryId"],
            "expectedParentRevision": parent["entry"]["revision"],
            "name": "Plans",
        }),
    )
    .await;
    assert_eq!(target["entry"]["entryId"], duplicate["entry"]["entryId"]);

    let mut request = json!({
        "entryId": source["entry"]["entryId"],
        "expectedRevision": source["entry"]["revision"],
        "destinationParentId": parent["entry"]["entryId"],
        "expectedParentRevision": parent["entry"]["revision"],
        "name": "Plans",
    });
    let (status, error) = rpc(&app, "FileService", "MoveEntry", request.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "already_exists");
    assert_eq!(
        error["details"][0]["type"],
        "arcdos.files.v1.ReplacementRequired"
    );
    assert!(source_path.join("independent.txt").exists());
    assert!(!target_path.join("independent.txt").exists());

    let path = json!({"path": ["Incoming", "Plans", "資料", "report #1.txt"]});
    let old = file(&app, "GetEntry", path.clone()).await;
    request["replaceRevisions"] = json!([old["entry"]["revision"]]);
    fs::write(target_path.join("report #1.txt"), "changed after review").unwrap();
    assert_eq!(
        rpc(&app, "FileService", "MoveEntry", request.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(source_path.join("report #1.txt").exists());
    assert_eq!(
        fs::read_to_string(target_path.join("report #1.txt")).unwrap(),
        "changed after review"
    );

    let current = file(&app, "GetEntry", path.clone()).await;
    request["replaceRevisions"] = json!([current["entry"]["revision"]]);
    let merged = file(&app, "MoveEntry", request).await;
    assert_eq!(merged["entry"]["entryId"], target["entry"]["entryId"]);
    assert!(!files.join("Outgoing/Plans").exists());
    assert!(target_path.join("independent.txt").exists());
    assert!(target_path.join("untouched.txt").exists());
    assert_eq!(
        fs::read_to_string(target_path.join("report #1.txt")).unwrap(),
        "incoming"
    );
    let replacement = file(&app, "GetEntry", path).await;
    assert_eq!(replacement["entry"]["entryId"], child["entry"]["entryId"]);
    let trash = file(&app, "ListTrash", json!({})).await;
    assert_eq!(trash["entries"][0]["entryId"], old["entry"]["entryId"]);
    assert_eq!(
        fs::read_to_string(
            fixture
                .data
                .join("state/trash")
                .join(old["entry"]["entryId"].as_str().unwrap())
        )
        .unwrap(),
        "changed after review"
    );

    for path in [json!(["..", "state"]), json!(["Incoming/Plans"])] {
        assert_eq!(
            rpc(&app, "FileService", "GetEntry", json!({"path": path}))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn upload_replacement_checks_staged_bytes_and_the_reviewed_destination() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let path = fixture.data.join("files/test.txt");
    fs::write(&path, "original").unwrap();
    let lookup = json!({"path": ["test.txt"]});
    let original = file(&app, "GetEntry", lookup.clone()).await;
    let mut begin = json!({
        "name": "test.txt",
        "expectedParentRevision": root(&app).await["revision"],
        "sizeBytes": "3",
        "sha256": STANDARD.encode(Sha256::digest(b"new")),
    });
    assert_eq!(
        rpc(&app, "TransferService", "BeginUpload", begin.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    begin["replaceRevision"] = original["entry"]["revision"].clone();
    let stage = ok(&app, "TransferService", "BeginUpload", begin.clone()).await;
    let id = stage["upload"]["uploadId"].as_str().unwrap();
    let route = format!("/api/files/v1/uploads/{id}");
    assert_eq!(
        patch(&app, &route, 0, b"bad").await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        rpc(
            &app,
            "TransferService",
            "CommitUpload",
            json!({"uploadId": id})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");

    let stage = ok(&app, "TransferService", "BeginUpload", begin).await;
    let id = stage["upload"]["uploadId"].as_str().unwrap();
    let route = format!("/api/files/v1/uploads/{id}");
    assert_eq!(
        patch(&app, &route, 0, b"new").await.0,
        StatusCode::NO_CONTENT
    );
    fs::write(&path, "edited").unwrap();
    let (status, error) = rpc(
        &app,
        "TransferService",
        "CommitUpload",
        json!({"uploadId": id}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        error["details"][0]["type"],
        "arcdos.files.v1.ReplacementRequired"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "edited");

    let current = file(&app, "GetEntry", lookup).await;
    let published = ok(
        &app,
        "TransferService",
        "CommitUpload",
        json!({
            "uploadId": id, "replaceRevision": current["entry"]["revision"]
        }),
    )
    .await;
    assert_eq!(fs::read_to_string(path).unwrap(), "new");
    let retry = ok(
        &app,
        "TransferService",
        "CommitUpload",
        json!({"uploadId": id}),
    )
    .await;
    assert_eq!(retry["entry"]["entryId"], published["entry"]["entryId"]);
    assert_eq!(
        file(&app, "ListTrash", json!({})).await["entries"][0]["entryId"],
        original["entry"]["entryId"]
    );
}

#[tokio::test]
async fn file_routes_are_opt_in_and_require_the_token() {
    let fixture = Fixture::new();
    let get_entry = "/arcdos.files.v1.FileService/GetEntry";
    let contents = "/api/files/v1/entry/content";
    let upload = "/api/files/v1/uploads/id";
    let m1 = arcdos_server::app(&fixture.web);
    let (status, _, _) = send(&m1, Request::get(contents).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let app = fixture.app();
    for (method, path) in [
        ("POST", get_entry),
        ("GET", contents),
        ("HEAD", contents),
        ("PATCH", upload),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let (status, headers, _) = send(&app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    }
    assert!(
        !root(&app)
            .await
            .get("entryId")
            .unwrap()
            .as_str()
            .unwrap()
            .is_empty()
    );
    assert!(arcdos_server::app_with_files(&fixture.data, &fixture.data, &fixture.token).is_err());
}

#[tokio::test]
async fn file_operations_keep_opaque_ids_and_journal_across_restart() {
    let fixture = Fixture::new();
    let app = fixture.app();
    fs::write(fixture.data.join("files/é.txt"), b"synthetic").unwrap();
    symlink(&fixture.token, fixture.data.join("files/escape.txt")).unwrap();
    let initial = root(&app).await;
    let list = file(&app, "ListEntries", json!({})).await;
    let entries = list["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    let original = &entries[0];
    let folder = file(
        &app,
        "CreateDirectory",
        json!({
            "name": "資料", "expectedParentRevision": initial["revision"]
        }),
    )
    .await["entry"]
        .clone();
    let (status, conflict) = rpc(
        &app,
        "FileService",
        "CreateDirectory",
        json!({
            "name": "other", "expectedParentRevision": initial["revision"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "aborted");
    let copied = file(
        &app,
        "CopyEntry",
        json!({
            "entryId": original["entryId"], "expectedRevision": original["revision"],
            "destinationParentId": folder["entryId"], "name": "copy.txt",
            "expectedParentRevision": folder["revision"]
        }),
    )
    .await["entry"]
        .clone();
    assert_ne!(copied["entryId"], original["entryId"]);
    let folder =
        file(&app, "GetEntry", json!({"entryId": folder["entryId"]})).await["entry"].clone();
    let moved = file(
        &app,
        "MoveEntry",
        json!({
            "entryId": folder["entryId"], "expectedRevision": folder["revision"],
            "name": "renamed", "expectedParentRevision": root(&app).await["revision"]
        }),
    )
    .await["entry"]
        .clone();
    assert_eq!(moved["entryId"], folder["entryId"]);
    let child =
        file(&app, "GetEntry", json!({"entryId": copied["entryId"]})).await["entry"].clone();
    assert_eq!(child["parentId"], moved["entryId"]);

    let trashed = file(
        &app,
        "TrashEntry",
        json!({
            "entryId": moved["entryId"], "expectedRevision": moved["revision"]
        }),
    )
    .await["entry"]
        .clone();
    assert_eq!(trashed["trashed"], true);
    assert_eq!(
        file(&app, "ListTrash", json!({})).await["entries"][0]["name"],
        "renamed"
    );
    drop(app);
    let app = fixture.app();
    assert_eq!(root(&app).await["entryId"], initial["entryId"]);
    let restored = file(
        &app,
        "RestoreEntry",
        json!({
            "entryId": trashed["entryId"], "expectedRevision": trashed["revision"]
        }),
    )
    .await["entry"]
        .clone();
    assert_eq!(restored["entryId"], folder["entryId"]);
    assert_eq!(
        fs::read(fixture.data.join("files/renamed/copy.txt")).unwrap(),
        b"synthetic"
    );
    let changes = file(&app, "ListChanges", json!({"pageSize": 2})).await;
    assert_eq!(changes["changes"].as_array().unwrap().len(), 2);
    let remaining = file(
        &app,
        "ListChanges",
        json!({"afterSequence": changes["nextSequence"]}),
    )
    .await;
    let kinds: Vec<_> = changes["changes"]
        .as_array()
        .unwrap()
        .iter()
        .chain(remaining["changes"].as_array().unwrap())
        .filter(|change| change["entryId"] != original["entryId"])
        .map(|change| change["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "CHANGE_KIND_CREATED",
            "CHANGE_KIND_COPIED",
            "CHANGE_KIND_MOVED",
            "CHANGE_KIND_TRASHED",
            "CHANGE_KIND_RESTORED"
        ]
    );
}

#[tokio::test]
async fn pagination_and_simultaneous_mutations_detect_stale_revisions() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let files = fixture.data.join("files");
    fs::write(files.join("b"), b"b").unwrap();
    fs::write(files.join("a"), b"a").unwrap();
    let page = file(&app, "ListEntries", json!({"pageSize": 1})).await;
    assert_eq!(page["entries"][0]["name"], "a");
    let next = file(
        &app,
        "ListEntries",
        json!({
            "pageSize": 1, "pageToken": page["nextPageToken"]
        }),
    )
    .await;
    assert_eq!(next["entries"][0]["name"], "b");
    let revision = root(&app).await["revision"].clone();
    let (first, second) = tokio::join!(
        rpc(
            &app,
            "FileService",
            "CreateDirectory",
            json!({"name": "c", "expectedParentRevision": revision})
        ),
        rpc(
            &app,
            "FileService",
            "CreateDirectory",
            json!({"name": "d", "expectedParentRevision": revision})
        ),
    );
    assert!(matches!(
        (first.0, second.0),
        (StatusCode::OK, StatusCode::CONFLICT) | (StatusCode::CONFLICT, StatusCode::OK)
    ));
    let (status, response) = rpc(
        &app,
        "FileService",
        "ListEntries",
        json!({
            "pageSize": 1, "pageToken": page["nextPageToken"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(response["code"], "aborted");

    let original = &page["entries"][0];
    fs::write(files.join("a"), b"outside update").unwrap();
    let current = file(&app, "GetEntry", json!({"entryId": original["entryId"]})).await;
    assert_ne!(original["revision"], current["entry"]["revision"]);
}

async fn patch(
    app: &Router,
    path: &str,
    offset: u64,
    bytes: &'static [u8],
) -> (StatusCode, axum::http::HeaderMap) {
    let (status, headers, _) = send(
        app,
        request("PATCH", path)
            .header("upload-offset", offset)
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(Body::from(bytes))
            .unwrap(),
    )
    .await;
    (status, headers)
}

#[tokio::test]
async fn resumable_uploads_survive_restart_and_publish_once_with_ranges() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let payload = b"hello world";
    let root_entry = root(&app).await;
    let upload = ok(&app, "TransferService", "BeginUpload", json!({
        "name": "test.txt", "expectedParentRevision": root_entry["revision"],
        "sizeBytes": payload.len().to_string(), "sha256": STANDARD.encode(Sha256::digest(payload))
    })).await["upload"].clone();
    let path = format!(
        "/api/files/v1/uploads/{}",
        upload["uploadId"].as_str().unwrap()
    );
    let (status, headers) = patch(&app, &path, 0, b"hello ").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(headers["upload-offset"], "6");
    drop(app);
    let app = fixture.app();
    let status = ok(
        &app,
        "TransferService",
        "GetUpload",
        json!({"uploadId": upload["uploadId"]}),
    )
    .await;
    assert_eq!(status["upload"]["committedOffset"], "6");
    let (status, headers) = patch(&app, &path, 0, b"hello ").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(headers["upload-offset"], "6");
    assert_eq!(
        patch(&app, &path, 6, b"world").await.0,
        StatusCode::NO_CONTENT
    );
    file(
        &app,
        "CreateDirectory",
        json!({
            "name": "changed", "expectedParentRevision": root_entry["revision"]
        }),
    )
    .await;
    let (status, _) = rpc(
        &app,
        "TransferService",
        "CommitUpload",
        json!({
            "uploadId": upload["uploadId"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let commit = ok(
        &app,
        "TransferService",
        "CommitUpload",
        json!({
            "uploadId": upload["uploadId"], "expectedParentRevision": root(&app).await["revision"]
        }),
    )
    .await;
    let retry = ok(
        &app,
        "TransferService",
        "CommitUpload",
        json!({"uploadId": upload["uploadId"]}),
    )
    .await;
    assert_eq!(commit["entry"]["entryId"], retry["entry"]["entryId"]);
    assert_eq!(
        file(&app, "ListChanges", json!({})).await["changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let content = format!(
        "/api/files/v1/{}/content",
        commit["entry"]["entryId"].as_str().unwrap()
    );
    let (status, headers, body) = send(
        &app,
        request("GET", &content)
            .header(header::RANGE, "bytes=-5")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(headers[header::CONTENT_RANGE], "bytes 6-10/11");
    assert_eq!(body, b"world");
    let (status, headers, body) =
        send(&app, request("HEAD", &content).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_LENGTH], "11");
    assert!(body.is_empty());
    assert_eq!(
        fs::read(fixture.data.join("files/test.txt")).unwrap(),
        payload
    );
}

#[tokio::test]
async fn raster_thumbnails_follow_the_source_revision_and_reject_uploads() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let path = fixture.data.join("files/wide.png");
    image::RgbImage::from_pixel(800, 400, image::Rgb([30, 60, 90]))
        .save(&path)
        .unwrap();
    let lookup = file(&app, "GetEntry", json!({"path":["wide.png"]})).await;
    let id = lookup["entry"]["entryId"].as_str().unwrap();
    let href = format!("/api/files/v1/{id}/thumbnail");
    let load = |url: &str| request("GET", url).body(Body::empty()).unwrap();
    let (status, headers, first) = send(&app, load(&href)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/webp");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let frame = image::load_from_memory(&first).unwrap();
    assert_eq!((frame.width(), frame.height()), (384, 192));
    assert_eq!(
        headers["x-arcdos-source-revision"],
        lookup["entry"]["revision"].as_str().unwrap()
    );
    let (status, warm_headers, warm) = send(&app, load(&href)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(warm, first);
    assert_eq!(
        warm_headers["x-arcdos-source-revision"],
        headers["x-arcdos-source-revision"]
    );
    let unauthorized = Request::builder().uri(&href).body(Body::empty()).unwrap();
    assert_eq!(send(&app, unauthorized).await.0, StatusCode::UNAUTHORIZED);
    let upload = request("PUT", &href)
        .header(header::CONTENT_TYPE, "image/webp")
        .body(Body::from(first.clone()))
        .unwrap();
    assert_eq!(send(&app, upload).await.0, StatusCode::METHOD_NOT_ALLOWED);

    image::RgbImage::from_pixel(400, 800, image::Rgb([0, 0, 200]))
        .save(&path)
        .unwrap();
    let (status, updated, second) = send(&app, load(&href)).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(
        headers["x-arcdos-source-revision"],
        updated["x-arcdos-source-revision"]
    );
    assert_ne!(first, second);
    fs::remove_file(path).unwrap();
    assert_ne!(send(&app, load(&href)).await.0, StatusCode::OK);
}

#[tokio::test]
async fn active_transfers_are_shared_between_clients_until_the_upload_or_stream_ends() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let root = root(&app).await;
    let source = "0123456789abcdef0123456789abcdef";
    let observer = "1123456789abcdef0123456789abcdef";
    let transfer_rpc = |method: &str, client: &str, payload: Value| {
        request(
            "POST",
            &format!("/arcdos.files.v1.TransferService/{method}"),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .header("connect-protocol-version", "1")
        .header("x-arcdos-transfer-client", client)
        .body(Body::from(payload.to_string()))
        .unwrap()
    };
    let list = |client: &str| transfer_rpc("ListActiveTransfers", client, json!({}));
    let (_, _, bytes) = send(&app, transfer_rpc("BeginUpload", source, json!({
        "parentId": root["entryId"], "expectedParentRevision": root["revision"],
        "name":"current.txt", "sizeBytes":"3", "sha256": STANDARD.encode(Sha256::digest(b"abc"))
    }))).await;
    let upload: Value = serde_json::from_slice(&bytes).unwrap();
    let id = upload["upload"]["uploadId"].as_str().unwrap();
    let patch = request("PATCH", &format!("/api/files/v1/uploads/{id}"))
        .header("x-arcdos-transfer-client", source)
        .header("upload-offset", "0")
        .header(header::CONTENT_LENGTH, "2")
        .body(Body::from("ab"))
        .unwrap();
    assert_eq!(send(&app, patch).await.0, StatusCode::NO_CONTENT);
    let local: Value = serde_json::from_slice(&send(&app, list(source)).await.2).unwrap();
    assert!(local.get("transfers").is_none());
    let remote: Value = serde_json::from_slice(&send(&app, list(observer)).await.2).unwrap();
    assert_eq!(
        remote["transfers"][0]["direction"],
        "TRANSFER_DIRECTION_UPLOAD"
    );
    assert_eq!(remote["transfers"][0]["transferredBytes"], "2");
    assert_eq!(remote["transfers"][0]["name"], "current.txt");
    assert_eq!(
        send(
            &app,
            transfer_rpc("CancelUpload", source, json!({"uploadId": id}))
        )
        .await
        .0,
        StatusCode::OK
    );

    fs::write(fixture.data.join("files/synthetic.txt"), "test contents").unwrap();
    let lookup = file(&app, "GetEntry", json!({"path":["synthetic.txt"]})).await;
    let path = format!(
        "/api/files/v1/{}/content",
        lookup["entry"]["entryId"].as_str().unwrap()
    );
    let stream = app
        .clone()
        .oneshot(
            request("GET", &path)
                .header("x-arcdos-transfer-client", source)
                .header("x-arcdos-transfer", "download")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let remote: Value = serde_json::from_slice(&send(&app, list(observer)).await.2).unwrap();
    assert_eq!(
        remote["transfers"][0]["direction"],
        "TRANSFER_DIRECTION_DOWNLOAD"
    );
    assert_eq!(remote["transfers"][0]["name"], "synthetic.txt");
    drop(stream);
    let remote: Value = serde_json::from_slice(&send(&app, list(observer)).await.2).unwrap();
    assert!(remote.get("transfers").is_none());
}

#[tokio::test]
async fn processing_options_are_authenticated_revision_checked_and_inherited() {
    let fixture = Fixture::new();
    let app = fixture.app();
    fs::create_dir(fixture.data.join("files/folder")).unwrap();
    fs::write(
        fixture.data.join("files/folder/child.txt"),
        b"synthetic child",
    )
    .unwrap();
    let folder = file(&app, "GetEntry", json!({"path":["folder"]})).await["entry"].clone();
    let payload = json!({"entryId":folder["entryId"],"expectedRevision":folder["revision"],"indexingDisabled":true});
    let path = "/arcdos.files.v1.FileService/SetProcessingOptions";
    let unauthenticated = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("connect-protocol-version", "1")
        .body(Body::from(payload.to_string()))
        .unwrap();
    assert_eq!(
        send(&app, unauthenticated).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut stale = payload.clone();
    stale["expectedRevision"] = json!("stale");
    assert_eq!(
        rpc(&app, "FileService", "SetProcessingOptions", stale)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let updated = file(&app, "SetProcessingOptions", payload).await;
    assert_eq!(updated["entry"]["indexingDisabled"], true);
    assert_ne!(updated["entry"]["faceMatchingDisabled"], true);
    let child =
        file(&app, "GetEntry", json!({"path":["folder","child.txt"]})).await["entry"].clone();
    assert_eq!(child["indexingDisabledByParent"], true);
    let (status, _) = rpc(
        &app,
        "FileService",
        "SetProcessingOptions",
        json!({
            "entryId":child["entryId"],"expectedRevision":child["revision"],"indexingDisabled":false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let changed = file(&app, "SetProcessingOptions", json!({
        "entryId":child["entryId"],"expectedRevision":child["revision"],"faceMatchingDisabled":true
    })).await;
    assert_eq!(changed["entry"]["faceMatchingDisabled"], true);
    assert_eq!(changed["entry"]["indexingDisabled"], true);
}
