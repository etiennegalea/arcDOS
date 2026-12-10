#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    time::{Duration, UNIX_EPOCH},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};
use tower::ServiceExt;

const TOKEN: &str = "arcdos-search-fixture-token-0000000000000000";
const SEARCH: &str = "/arcdos.search.v1.SearchService/SearchFiles";
const TAGS: &str = "/arcdos.search.v1.SearchService/SetTags";
const VECTOR_FILES: &str = "/arcdos.search.v1.SearchService/ListVectorFiles";
const IMAGE_TOPICS: &str = "/arcdos.search.v1.SearchService/SetImageTopics";
const PHOTO_PEOPLE: &str = "/arcdos.search.v1.SearchService/SetPhotoPeople";

struct Fixture {
    root: TempDir,
    data: PathBuf,
    files: PathBuf,
    token: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let data = root.path().join("data");
        let files = data.join("files");
        let token = root.path().join("token");
        fs::create_dir_all(&files).unwrap();
        fs::write(&token, TOKEN).unwrap();
        Self {
            root,
            data,
            files,
            token,
        }
    }

    fn app(&self) -> Router {
        arcdos_server::app_with_files(&self.root.path().join("web"), &self.data, &self.token)
            .unwrap()
    }
}

async fn rpc(app: &Router, path: &str, payload: Value, token: Option<&str>) -> (StatusCode, Value) {
    rpc_with_vault(app, path, payload, token, None).await
}

async fn rpc_with_vault(
    app: &Router,
    path: &str,
    payload: Value,
    token: Option<&str>,
    vault: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("connect-protocol-version", "1")
        .header("x-arcdos-request", "1");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(vault) = vault {
        request = request.header("x-arcdos-workspace-token", vault);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, 1024 * 1024).await.unwrap();
    let response = serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        panic!(
            "could not decode {path} HTTP {}: {error}; {}",
            parts.status,
            String::from_utf8_lossy(&bytes)
        );
    });
    (parts.status, response)
}

async fn ok(app: &Router, path: &str, payload: Value) -> Value {
    let (status, response) = rpc(app, path, payload, Some(TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {response}");
    response
}

async fn search(app: &Router, query: &str) -> Value {
    ok(app, SEARCH, json!({"query": query})).await
}

fn hits(response: &Value) -> &[Value] {
    response.get("hits").map_or(&[], |hits| {
        hits.as_array().expect("search hits must be an array")
    })
}

async fn wait_for_hits(app: &Router, query: &str, count: usize) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let response = search(app, query).await;
            if hits(&response).len() == count {
                return response;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("search did not return {count} hits for {query:?}"))
}

#[tokio::test]
async fn locked_vault_filters_search_maps_photos_counts_and_metadata_writes() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.files.join("private")).unwrap();
    fs::write(
        fixture.files.join("private/vaultneedle-private.jpg"),
        jpeg_with_capture_time(),
    )
    .unwrap();
    fs::write(fixture.files.join("vaultneedle-public.jpg"), "public").unwrap();
    let password = "synthetic-vault-password-for-search-tests";
    let hash_file = fixture.root.path().join("vault.hash");
    fs::write(
        &hash_file,
        arcdos_server::hash_workspace_password(password).unwrap(),
    )
    .unwrap();
    fs::set_permissions(&hash_file, fs::Permissions::from_mode(0o600)).unwrap();
    let app = arcdos_server::app_without_auth_with_workspaces(
        &fixture.root.path().join("web"),
        &fixture.data,
        arcdos_server::WorkspaceConfig {
            password_hash_file: Some(hash_file),
            ..Default::default()
        },
    )
    .unwrap();
    let initial = wait_for_hits(&app, "vaultneedle", 2).await;
    let private = hits(&initial)
        .iter()
        .find(|hit| hit["entry"]["name"] == "vaultneedle-private.jpg")
        .unwrap();
    let folder_id = &private["entry"]["parentId"];

    let unlock = "/arcdos.files.v1.WorkspaceService/UnlockWorkspace";
    let hide = "/arcdos.files.v1.FileService/SetEntriesHidden";
    let lock = "/arcdos.files.v1.WorkspaceService/LockWorkspace";
    let session = ok(&app, unlock, json!({"password": password})).await;
    let vault = session["sessionToken"].as_str().unwrap();
    let (status, response) = rpc_with_vault(
        &app,
        hide,
        json!({"entryIds": [folder_id], "hidden": true}),
        None,
        Some(vault),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");

    let locked = ok(&app, SEARCH, json!({"query": "vaultneedle", "limit": 1})).await;
    assert_eq!(hits(&locked).len(), 1);
    assert_eq!(hits(&locked)[0]["entry"]["name"], "vaultneedle-public.jpg");
    assert_ne!(locked["hasMore"], true);
    let scoped = json!({"query": "vaultneedle", "filters": {"folderId": folder_id}});
    let (status, _) = rpc(&app, SEARCH, scoped.clone(), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, unlocked) = rpc_with_vault(&app, SEARCH, scoped, None, Some(vault)).await;
    assert_eq!(status, StatusCode::OK, "{unlocked}");
    assert_eq!(hits(&unlocked).len(), 1);
    assert_eq!(hits(&unlocked)[0]["entry"]["hidden"], true);

    for photos_only in [false, true] {
        let request = json!({"photosOnly": photos_only});
        let public_map = ok(&app, VECTOR_FILES, request.clone()).await;
        let files = public_map["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["entry"]["name"], "vaultneedle-public.jpg");
        let (status, private_map) =
            rpc_with_vault(&app, VECTOR_FILES, request, None, Some(vault)).await;
        assert_eq!(status, StatusCode::OK, "{private_map}");
        let files = private_map["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        let private = files
            .iter()
            .find(|file| file["entry"]["name"] == "vaultneedle-private.jpg")
            .unwrap();
        assert_eq!(
            private["captureDate"].as_str(),
            photos_only.then_some("2012-03-04")
        );
    }
    let status = ok(
        &app,
        "/arcdos.search.v1.SearchService/GetIndexingStatus",
        json!({}),
    )
    .await;
    assert_eq!(status["totalItems"], "1");

    let tags = tag_request(private, json!(["private label"]));
    let (status, _) = rpc(&app, TAGS, tags.clone(), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = rpc_with_vault(&app, TAGS, tags, None, Some(vault)).await;
    assert_eq!(status, StatusCode::OK);

    ok(&app, lock, json!({"sessionToken": vault})).await;
    let (status, revoked) = rpc_with_vault(
        &app,
        VECTOR_FILES,
        json!({"photosOnly": true}),
        None,
        Some(vault),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{revoked}");
    let relocked = ok(&app, VECTOR_FILES, json!({"photosOnly": true})).await;
    assert_eq!(relocked["files"].as_array().unwrap().len(), 1);
}

fn tag_request(hit: &Value, tags: Value) -> Value {
    json!({
        "entryId": hit["entry"]["entryId"],
        "expectedRevision": hit["entry"]["revision"],
        "tags": tags,
    })
}

fn jpeg_with_capture_time() -> Vec<u8> {
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
    // TIFF IFD0 links to the EXIF IFD, which stores DateTimeOriginal.
    exif.extend([1, 0, 0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0]);
    exif.extend([1, 0, 0x03, 0x90, 2, 0, 20, 0, 0, 0, 44, 0, 0, 0, 0, 0, 0, 0]);
    exif.extend(b"2012:03:04 23:59:58\0");
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend(((exif.len() + 2) as u16).to_be_bytes());
    jpeg.extend(exif);
    jpeg.extend([0xff, 0xd9]);
    jpeg
}

fn movie_with_capture_time() -> Vec<u8> {
    let mut media = Vec::new();
    media.extend(20u32.to_be_bytes());
    media.extend(b"ftypisom\0\0\0\0isom");
    media.extend(116u32.to_be_bytes());
    media.extend(b"moov");
    media.extend(108u32.to_be_bytes());
    media.extend(b"mvhd\0\0\0\0");
    // ISO base media creation time uses seconds from 1904-01-01.
    media.extend((2_082_844_800u32 + 1_577_836_800).to_be_bytes());
    media.resize(136, 0);
    media
}

#[tokio::test]
async fn photo_listing_returns_current_capture_dates_from_image_and_video_metadata() {
    let fixture = Fixture::new();
    let image = fixture.files.join("capturefixture.jpg");
    fs::write(&image, jpeg_with_capture_time()).unwrap();
    fs::write(
        fixture.files.join("capturefixture.mp4"),
        movie_with_capture_time(),
    )
    .unwrap();
    fs::write(
        fixture.files.join("capturefixture.png"),
        b"no capture metadata",
    )
    .unwrap();
    let app = fixture.app();
    wait_for_hits(&app, "capturefixture", 3).await;

    let request = json!({"photosOnly": true, "includeVideos": true});
    let gallery = ok(&app, VECTOR_FILES, request.clone()).await;
    let captures: std::collections::BTreeMap<_, _> = gallery["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| (file["path"].as_str().unwrap(), file["captureDate"].as_str()))
        .collect();
    assert_eq!(
        captures,
        [
            ("capturefixture.jpg", Some("2012-03-04")),
            ("capturefixture.mp4", Some("2020-01-01")),
            ("capturefixture.png", None),
        ]
        .into()
    );
    let map = ok(&app, VECTOR_FILES, json!({})).await;
    assert!(
        map["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| file.get("captureDate").is_none())
    );

    fs::write(image, b"replacement without capture metadata").unwrap();
    let updated = ok(&app, VECTOR_FILES, request.clone()).await;
    assert!(
        updated["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| file["path"] != "capturefixture.jpg" || file.get("captureDate").is_none())
    );
    wait_for_hits(&app, "capturefixture", 3).await;
    let indexed = ok(&app, VECTOR_FILES, request).await;
    let image = indexed["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "capturefixture.jpg")
        .unwrap();
    assert!(image.get("captureDate").is_none());
    assert!(image["entry"]["modifiedAt"].is_string());
}

#[tokio::test]
async fn vector_map_pages_live_files_and_tags_without_an_embedding_worker() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.files.join("folder")).unwrap();
    for index in 0..132 {
        fs::write(fixture.files.join(format!("file-{index}.txt")), "fixture").unwrap();
    }
    symlink(
        fixture.files.join("file-0.txt"),
        fixture.files.join("shortcut.txt"),
    )
    .unwrap();
    let app = fixture.app();
    let listing = ok(
        &app,
        "/arcdos.files.v1.FileService/ListEntries",
        json!({"pageSize": 200}),
    )
    .await;
    let entries = listing["entries"].as_array().unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry["name"] == "file-0.txt")
        .unwrap();
    ok(
        &app,
        TAGS,
        tag_request(&json!({"entry": entry}), json!(["review"])),
    )
    .await;

    let first = ok(&app, VECTOR_FILES, json!({})).await;
    let cursor = first["nextPageToken"].as_str().unwrap();
    let second = ok(&app, VECTOR_FILES, json!({"pageToken": cursor})).await;
    assert!(second.get("nextPageToken").is_none());
    let files: Vec<_> = first["files"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["files"].as_array().unwrap())
        .collect();
    assert_eq!(files.len(), 132);
    let unique: std::collections::HashSet<_> = files
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(unique.len(), 132);
    assert!(files.iter().all(|file| file.get("position").is_none()
        && file["path"].as_str().unwrap().starts_with("file-")));
    let tagged = files
        .iter()
        .find(|file| file["path"] == "file-0.txt")
        .unwrap();
    assert_eq!(tagged["tags"], json!(["review"]));
    assert_eq!(
        rpc(
            &app,
            VECTOR_FILES,
            json!({"pageToken": "bad cursor"}),
            Some(TOKEN)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn search_combines_exact_tags_scope_type_and_date_before_limiting_hits() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.files.join("Scope/Nested")).unwrap();
    fs::create_dir(fixture.files.join("Scope-other")).unwrap();
    let exact = fixture.files.join("Scope/Nested/report.TXT");
    fs::write(&exact, "filterneedle").unwrap();
    fs::File::options()
        .write(true)
        .open(exact)
        .unwrap()
        .set_times(
            fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1_770_000_000)),
        )
        .unwrap();
    fs::write(fixture.files.join("Scope-other/filterneedle.txt"), "sample").unwrap();
    for suffix in 0..10 {
        fs::write(
            fixture
                .files
                .join(format!("Scope/filterneedle-{suffix}.txt")),
            "sample",
        )
        .unwrap();
    }
    let app = fixture.app();
    let matches = wait_for_hits(&app, "filterneedle", 12).await;
    let mut matched_folder = String::new();
    for hit in hits(&matches) {
        let path = hit["path"].as_str().unwrap();
        let tags = match path {
            "Scope/Nested/report.TXT" => {
                matched_folder = hit["entry"]["parentId"].as_str().unwrap().to_owned();
                json!(["2026, Q4", "review"])
            }
            "Scope-other/filterneedle.txt" => json!(["2026, Q4", "review"]),
            _ => json!(["2026, Q4", "reviewed"]),
        };
        ok(&app, TAGS, tag_request(hit, tags)).await;
    }
    let folder = ok(
        &app,
        "/arcdos.files.v1.FileService/GetEntry",
        json!({"entryId": matched_folder}),
    )
    .await;
    let scope = &folder["entry"]["parentId"];
    let filters = json!({
        "folderId": scope,
        "kind": "ENTRY_KIND_FILE",
        "extensions": ["TXT"],
        "tags": ["review", "2026, Q4"],
        "modifiedFromSeconds": "1769999999",
        "modifiedBeforeSeconds": "1770000001"
    });
    for query in ["filterneedle", ""] {
        let result = ok(
            &app,
            SEARCH,
            json!({"query": query, "filters": filters, "limit": 1}),
        )
        .await;
        assert_eq!(hits(&result).len(), 1);
        assert_eq!(hits(&result)[0]["path"], "Scope/Nested/report.TXT");
        assert_ne!(result["hasMore"], true);
    }
    let folders = ok(
        &app,
        SEARCH,
        json!({"filters": {"kind": "ENTRY_KIND_DIRECTORY", "folderId": scope}}),
    )
    .await;
    assert_eq!(hits(&folders).len(), 1);
    assert_eq!(hits(&folders)[0]["path"], "Scope/Nested");
}

#[tokio::test]
async fn search_and_tags_require_authorization_and_validate_requests() {
    let fixture = Fixture::new();
    let app = fixture.app();
    for path in [SEARCH, TAGS] {
        for token in [None, Some("wrong-development-token-000000000000000000")] {
            let (status, response) = rpc(&app, path, json!({}), token).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}: {response}");
            assert_eq!(response["code"], "unauthenticated");
        }
    }
    for payload in [
        json!({"query": "record", "limit": 101}),
        json!({"query": "a".repeat(257)}),
        json!({"query": "one two three four five six seven eight nine ten eleven twelve thirteen"}),
        json!({"query": {"invalid": "type"}}),
    ] {
        let (status, response) = rpc(&app, SEARCH, payload, Some(TOKEN)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
        assert_eq!(response["code"], "invalid_argument");
    }
    assert!(hits(&search(&app, "\") (*").await).is_empty());
}

#[tokio::test]
async fn searches_filenames_paths_contents_metadata_and_tags_with_a_result_limit() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.files.join("research-silo")).unwrap();
    fs::write(
        fixture.files.join("research-silo/contract.txt"),
        "copperfield survey material",
    )
    .unwrap();
    fs::write(
        fixture.files.join("contract-draft.txt"),
        "copperfield draft memo",
    )
    .unwrap();
    let app = fixture.app();

    let contents = wait_for_hits(&app, "copperfield", 2).await;
    let nested = hits(&contents)
        .iter()
        .find(|hit| hit["path"] == "research-silo/contract.txt")
        .unwrap();
    assert_eq!(nested["entry"]["name"], "contract.txt");
    let by_name = search(&app, "contract draft").await;
    assert_eq!(hits(&by_name)[0]["path"], "contract-draft.txt");
    let by_path = search(&app, "research silo").await;
    assert!(
        hits(&by_path)
            .iter()
            .any(|hit| hit["path"] == nested["path"])
    );
    assert_eq!(hits(&search(&app, "file txt").await).len(), 2);
    let limited = ok(&app, SEARCH, json!({"query": "copperfield", "limit": 1})).await;
    assert_eq!(hits(&limited).len(), 1);
    assert_eq!(limited["hasMore"], true);

    let mut stale = tag_request(nested, json!(["archival dossier"]));
    stale["expectedRevision"] = json!("stale");
    let (status, response) = rpc(&app, TAGS, stale, Some(TOKEN)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{response}");
    assert_eq!(response["code"], "aborted");
    let invalid = tag_request(nested, json!(["   "]));
    let (status, response) = rpc(&app, TAGS, invalid, Some(TOKEN)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");

    let tags = tag_request(nested, json!([" archival dossier ", "archival dossier"]));
    assert_eq!(
        ok(&app, TAGS, tags).await["tags"],
        json!(["archival dossier"])
    );
    let response = wait_for_hits(&app, "archival dossier", 1).await;
    let tagged = &hits(&response)[0];
    assert_eq!(tagged["entry"]["entryId"], nested["entry"]["entryId"]);
    assert_eq!(tagged["tags"], json!(["archival dossier"]));

    ok(&app, TAGS, tag_request(tagged, json!([]))).await;
    wait_for_hits(&app, "archival dossier", 0).await;
}

#[tokio::test]
async fn matches_canonically_equivalent_unicode_queries_and_paths() {
    let fixture = Fixture::new();
    let name = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}.txt";
    fs::write(fixture.files.join(name), "résumé").unwrap();
    let app = fixture.app();
    let by_name = wait_for_hits(&app, "한글", 1).await;
    assert_eq!(hits(&by_name)[0]["path"], name);
    let by_content = search(&app, "re\u{301}sume\u{301}").await;
    assert_eq!(hits(&by_content)[0]["path"], name);
}

#[tokio::test]
async fn manual_image_topics_are_atomic_searchable_and_survive_rebuilding() {
    let fixture = Fixture::new();
    for extension in ["png", "jpg", "txt"] {
        fs::write(
            fixture.files.join(format!("topicfixture.{extension}")),
            "synthetic",
        )
        .unwrap();
    }
    let app = fixture.app();
    let found = wait_for_hits(&app, "topicfixture", 3).await;
    let target = |extension: &str| {
        let entry = &hits(&found)
            .iter()
            .find(|hit| hit["path"].as_str().unwrap().ends_with(extension))
            .unwrap()["entry"];
        json!({"entryId": entry["entryId"], "expectedRevision": entry["revision"]})
    };
    let png = target(".png");
    let jpg = target(".jpg");
    let request = json!({"targets": [png, jpg], "topic": "  Montaña   Biking "});
    assert_eq!(
        rpc(&app, IMAGE_TOPICS, request.clone(), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut stale = jpg.clone();
    stale["expectedRevision"] = json!("stale");
    for (other, expected) in [
        (stale, StatusCode::CONFLICT),
        (target(".txt"), StatusCode::BAD_REQUEST),
    ] {
        let rejected = json!({"targets": [png, other], "topic": "mountain biking"});
        assert_eq!(
            rpc(&app, IMAGE_TOPICS, rejected, Some(TOKEN)).await.0,
            expected
        );
    }
    assert!(hits(&search(&app, "biking").await).is_empty());
    assert_eq!(
        ok(&app, IMAGE_TOPICS, request).await["topic"],
        "montaña biking"
    );
    assert_eq!(hits(&search(&app, "montana biking").await).len(), 2);

    drop(app);
    arcdos_server::rebuild_search(&fixture.data).unwrap();
    let app = fixture.app();
    wait_for_hits(&app, "montana biking", 2).await;
    let map_file = |response: Value| {
        response["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["entry"]["entryId"] == png["entryId"])
            .unwrap()
            .clone()
    };
    let file = map_file(ok(&app, VECTOR_FILES, json!({})).await);
    assert_eq!(file["imageTopic"], "montaña biking");
    assert_eq!(file["imageTopicManual"], true);
    assert_eq!(file["supportsImageTopic"], true);
    assert!(file["position"].is_null());

    let cleared = ok(&app, IMAGE_TOPICS, json!({"targets": [png], "topic": ""})).await;
    assert_eq!(cleared["topic"], "");
    let suppressed = map_file(ok(&app, VECTOR_FILES, json!({})).await);
    assert_eq!(suppressed["imageTopicManual"], true);
    assert!(suppressed["imageTopic"].is_null());
    assert_eq!(hits(&search(&app, "montana biking").await).len(), 1);
    let restored = ok(&app, IMAGE_TOPICS, json!({"targets": [png]})).await;
    assert!(restored["topic"].is_null());
    let automatic = map_file(ok(&app, VECTOR_FILES, json!({})).await);
    assert_ne!(automatic["imageTopicManual"], true);
}

#[tokio::test]
async fn photo_listing_spans_folders_and_keeps_confirmed_names_searchable() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.files.join("Trips")).unwrap();
    for path in [
        "Trips/galleryfixture.JPG",
        "Trips/galleryfixture.mp4",
        "galleryfixture.svg",
        "galleryfixture.txt",
    ] {
        fs::write(fixture.files.join(path), "synthetic").unwrap();
    }
    let app = fixture.app();
    let indexed = wait_for_hits(&app, "galleryfixture", 4).await;
    let all = ok(&app, VECTOR_FILES, json!({"photosOnly": true})).await;
    let photos = all["files"].as_array().unwrap();
    assert_eq!(photos.len(), 2);
    let media = ok(
        &app,
        VECTOR_FILES,
        json!({"photosOnly": true, "includeVideos": true}),
    )
    .await;
    let media = media["files"].as_array().unwrap();
    assert_eq!(media.len(), 3);
    assert!(
        media
            .iter()
            .any(|item| item["path"] == "Trips/galleryfixture.mp4")
    );
    assert!(
        photos
            .iter()
            .any(|photo| photo["path"] == "galleryfixture.svg")
    );
    let jpeg = photos
        .iter()
        .find(|photo| photo["path"] == "Trips/galleryfixture.JPG")
        .unwrap();
    let target = |entry: &Value, people: Value| {
        json!({
            "entryId": entry["entryId"], "expectedRevision": entry["revision"], "people": people
        })
    };
    let request = target(&jpeg["entry"], json!(["  Maya Vale ", "Luna", "luna"]));
    assert_eq!(
        rpc(&app, PHOTO_PEOPLE, request.clone(), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut stale = request.clone();
    stale["expectedRevision"] = json!("stale");
    assert_eq!(
        rpc(&app, PHOTO_PEOPLE, stale, Some(TOKEN)).await.0,
        StatusCode::CONFLICT
    );
    let text = &hits(&indexed)
        .iter()
        .find(|hit| hit["path"] == "galleryfixture.txt")
        .unwrap()["entry"];
    assert_eq!(
        rpc(
            &app,
            PHOTO_PEOPLE,
            target(text, json!(["Maya"])),
            Some(TOKEN)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        ok(&app, PHOTO_PEOPLE, request).await["people"],
        json!(["Luna", "Maya Vale"])
    );
    ok(
        &app,
        IMAGE_TOPICS,
        json!({"targets": [{
        "entryId": jpeg["entry"]["entryId"], "expectedRevision": jpeg["entry"]["revision"]
    }], "topic": "cycling"}),
    )
    .await;
    assert_eq!(hits(&search(&app, "maya cycling").await).len(), 1);
    drop(app);
    arcdos_server::rebuild_search(&fixture.data).unwrap();
    let app = fixture.app();
    wait_for_hits(&app, "luna cycling", 1).await;
    let reloaded = ok(&app, VECTOR_FILES, json!({"photosOnly": true})).await;
    let photos = reloaded["files"].as_array().unwrap();
    let jpeg = photos
        .iter()
        .find(|photo| photo["path"] == "Trips/galleryfixture.JPG")
        .unwrap();
    assert_eq!(jpeg["photoPeople"], json!(["Luna", "Maya Vale"]));
    ok(&app, PHOTO_PEOPLE, target(&jpeg["entry"], json!(["Luna"]))).await;
    assert!(hits(&search(&app, "maya").await).is_empty());
    assert_eq!(hits(&search(&app, "luna cycling").await).len(), 1);
}

#[tokio::test]
async fn reindexes_external_edits_and_renames_without_following_symlinks() {
    let fixture = Fixture::new();
    let original = fixture.files.join("original-note.txt");
    let renamed = fixture.files.join("renamed-note.txt");
    fs::write(&original, "pruneword").unwrap();
    let app = fixture.app();
    let first = wait_for_hits(&app, "pruneword", 1).await;

    fs::write(&original, "refreshword with longer bytes").unwrap();
    let changed = wait_for_hits(&app, "refreshword", 1).await;
    assert_ne!(
        hits(&first)[0]["entry"]["revision"],
        hits(&changed)[0]["entry"]["revision"]
    );
    assert!(hits(&search(&app, "pruneword").await).is_empty());

    fs::rename(&original, &renamed).unwrap();
    let moved = wait_for_hits(&app, "renamed note", 1).await;
    assert_eq!(hits(&moved)[0]["path"], "renamed-note.txt");
    assert!(hits(&search(&app, "original note").await).is_empty());

    fs::remove_file(&renamed).unwrap();
    let outside = fixture.root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let outside_file = outside.join("outside-unique.txt");
    fs::write(&outside_file, "outsidefixturecontent").unwrap();
    symlink(&outside_file, &renamed).unwrap();
    symlink(&outside, fixture.files.join("outside-directory")).unwrap();
    fs::write(fixture.files.join("barrier.txt"), "scanbarrier").unwrap();
    wait_for_hits(&app, "scanbarrier", 1).await;
    for query in [
        "refreshword",
        "renamed note",
        "outsidefixturecontent",
        "outside directory",
    ] {
        assert!(hits(&search(&app, query).await).is_empty(), "{query}");
    }
}

#[tokio::test]
async fn offline_rebuild_resumes_indexing_and_preserves_catalog_metadata() {
    let fixture = Fixture::new();
    let keep = fixture.files.join("restart-note.md");
    let gone = fixture.files.join("obsolete.txt");
    fs::write(&keep, "retainedseed").unwrap();
    fs::write(&gone, "obsoletecontent").unwrap();
    let app = fixture.app();
    let before = wait_for_hits(&app, "retainedseed", 1).await;
    let entry = &hits(&before)[0];
    ok(&app, TAGS, tag_request(entry, json!(["persisttag"]))).await;
    wait_for_hits(&app, "persisttag", 1).await;
    wait_for_hits(&app, "obsoletecontent", 1).await;
    assert!(arcdos_server::rebuild_search(&fixture.data).is_err());
    drop(app);

    fs::write(&keep, "reconciledcontent edited while stopped").unwrap();
    fs::remove_file(gone).unwrap();
    fs::write(fixture.files.join("offline-added.txt"), "offlinecontent").unwrap();
    arcdos_server::rebuild_search(&fixture.data).unwrap();

    let app = fixture.app();
    let response = wait_for_hits(&app, "reconciledcontent", 1).await;
    let rebuilt = &hits(&response)[0];
    assert_eq!(rebuilt["entry"]["entryId"], entry["entry"]["entryId"]);
    assert_ne!(rebuilt["entry"]["revision"], entry["entry"]["revision"]);
    assert_eq!(rebuilt["tags"], json!(["persisttag"]));
    assert_eq!(hits(&search(&app, "persisttag").await).len(), 1);
    let added = wait_for_hits(&app, "offlinecontent", 1).await;
    assert_eq!(hits(&added)[0]["path"], "offline-added.txt");
    assert!(hits(&search(&app, "obsoletecontent").await).is_empty());
    assert!(hits(&search(&app, "retainedseed").await).is_empty());
}
