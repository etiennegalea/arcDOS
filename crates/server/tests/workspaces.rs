#![cfg(target_os = "linux")]

use arcdos_server::{WorkspaceConfig, WorkspaceMount};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use tempfile::tempdir;
use tower::ServiceExt;

async fn request(
    app: &Router,
    path: &str,
    body: Value,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let response = rpc_request(
        app,
        path,
        body,
        token.map(|token| ("x-arcdos-workspace-token", token)),
    )
    .await;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn rpc_request(
    app: &Router,
    path: &str,
    body: Value,
    credential: Option<(&str, &str)>,
) -> Response {
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("connect-protocol-version", "1")
        .header("x-arcdos-request", "1");
    if let Some((header, value)) = credential {
        request = request.header(header, value);
    }
    app.clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}

const WORKSPACES: &str = "/arcdos.files.v1.WorkspaceService";
const FILES: &str = "/arcdos.files.v1.FileService";
const TRANSFERS: &str = "/arcdos.files.v1.TransferService";

#[tokio::test]
async fn browser_vault_cookie_survives_reload_and_restart_until_locked() {
    let root = tempdir().unwrap();
    let drive = root.path().join("drive");
    fs::create_dir_all(drive.join("files")).unwrap();
    fs::write(drive.join("files/hidden.txt"), b"vault fixture").unwrap();
    let hash = root.path().join("password.hash");
    let password = "synthetic-browser-vault-password";
    fs::write(
        &hash,
        arcdos_server::hash_workspace_password(password).unwrap(),
    )
    .unwrap();
    fs::set_permissions(&hash, fs::Permissions::from_mode(0o600)).unwrap();
    let config = WorkspaceConfig {
        password_hash_file: Some(hash),
        ..Default::default()
    };
    let open = || {
        arcdos_server::app_without_auth_with_workspaces(
            &root.path().join("web"),
            &drive,
            config.clone(),
        )
        .unwrap()
    };
    let app = open();
    let list = format!("{WORKSPACES}/ListWorkspaces");
    let unlock = format!("{WORKSPACES}/UnlockWorkspace");
    let lock = format!("{WORKSPACES}/LockWorkspace");
    let get = format!("{FILES}/GetEntry");
    let hide = format!("{FILES}/SetEntriesHidden");
    let lookup = json!({"path":["hidden.txt"]});
    let (_, public) = request(&app, &get, lookup.clone(), None).await;
    let entry = public["entry"]["entryId"].as_str().unwrap();

    let response = rpc_request(
        &app,
        &unlock,
        json!({"password":password,"browserSession":true}),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let set_cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set_cookie.starts_with("__Host-arcdos-vault="));
    for attribute in ["Path=/", "HttpOnly", "Secure", "SameSite=Strict"] {
        assert!(set_cookie.split(';').any(|value| value.trim() == attribute));
    }
    assert!(!set_cookie.contains("Max-Age"));
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let credential = Some(("cookie", cookie.as_str()));
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap()).unwrap();
    assert!(body.get("sessionToken").is_none());
    assert!(body.get("expiresInSeconds").is_none());
    assert_eq!(
        rpc_request(
            &app,
            &hide,
            json!({"entryIds":[entry],"hidden":true}),
            credential
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        request(&app, &get, lookup.clone(), None).await.0,
        StatusCode::NOT_FOUND
    );
    let cookie_value = cookie.split_once('=').unwrap().1;
    assert_eq!(
        request(&app, &get, lookup.clone(), Some(cookie_value))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    drop(app);
    let app = open();
    let status = rpc_request(&app, &list, json!({}), credential).await;
    assert_eq!(status.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(status.into_body(), 1024 * 1024).await.unwrap()).unwrap();
    assert_eq!(body["vaultUnlocked"], true);
    assert_eq!(
        rpc_request(&app, &get, lookup.clone(), credential)
            .await
            .status(),
        StatusCode::OK
    );
    let locked = rpc_request(&app, &lock, json!({}), credential).await;
    assert_eq!(locked.status(), StatusCode::OK);
    assert!(
        locked.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    let replay = rpc_request(&app, &get, lookup, credential).await;
    assert_eq!(replay.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn vault_hides_items_in_place_and_guards_metadata_and_transfers() {
    let root = tempdir().unwrap();
    let drive = root.path().join("drive");
    let archive = root.path().join("archive");
    let legacy = root.path().join("legacy");
    fs::create_dir_all(drive.join("files/private")).unwrap();
    fs::create_dir_all(legacy.join("files")).unwrap();
    fs::create_dir(&archive).unwrap();
    fs::write(drive.join("files/private/existing.txt"), b"vault fixture").unwrap();
    image::RgbImage::from_pixel(32, 16, image::Rgb([30, 60, 90]))
        .save(drive.join("files/private/photo.png"))
        .unwrap();
    fs::write(drive.join("files/public.txt"), b"public fixture").unwrap();
    fs::write(legacy.join("files/legacy.txt"), b"legacy fixture").unwrap();
    let hash = root.path().join("password.hash");
    let password = "synthetic-password-for-tests";
    fs::write(
        &hash,
        arcdos_server::hash_workspace_password(password).unwrap(),
    )
    .unwrap();
    fs::set_permissions(&hash, fs::Permissions::from_mode(0o600)).unwrap();
    let app = arcdos_server::app_without_auth_with_workspaces(
        &root.path().join("web"),
        &drive,
        WorkspaceConfig {
            password_hash_file: Some(hash),
            workspaces: vec![
                WorkspaceMount {
                    name: "Archive".into(),
                    data_dir: archive,
                    secure: false,
                },
                WorkspaceMount {
                    name: "Former vault".into(),
                    data_dir: legacy,
                    secure: true,
                },
            ],
        },
    )
    .unwrap();
    let call = |service: &str, method: &str, body, token| {
        let path = format!("{service}/{method}");
        let app = &app;
        async move { request(app, &path, body, token).await }
    };

    let (status, workspaces) = call(WORKSPACES, "ListWorkspaces", json!({}), None).await;
    assert_eq!(status, StatusCode::OK);
    let list = workspaces["workspaces"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[1]["name"], "Archive");
    assert_eq!(workspaces["secureWorkspaceEnabled"], true);
    for workspace in list {
        assert_eq!(workspace["capacityAvailable"], true);
        let total: u64 = workspace["totalBytes"].as_str().unwrap().parse().unwrap();
        let used: u64 = workspace["usedBytes"].as_str().unwrap().parse().unwrap();
        assert!(total > 0 && used <= total);
    }
    assert_eq!(list[0]["storageId"], list[1]["storageId"]);
    assert_eq!(
        call(
            WORKSPACES,
            "UnlockWorkspace",
            json!({"password":"wrong"}),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, unlocked) = call(
        WORKSPACES,
        "UnlockWorkspace",
        json!({"password":password}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(unlocked.get("workspace").is_none());
    let token = unlocked["sessionToken"].as_str().unwrap();
    let authorized = Some(token);
    assert_eq!(token.len(), 64);
    let (_, discovered) = call(
        WORKSPACES,
        "ListWorkspaces",
        json!({"secureSessionToken":token}),
        authorized,
    )
    .await;
    let discovered = discovered["workspaces"].as_array().unwrap();
    assert_eq!(discovered.len(), list.len());
    for (before, after) in list.iter().zip(discovered) {
        assert_eq!(before["workspaceId"], after["workspaceId"]);
        assert_eq!(before["name"], after["name"]);
    }

    let (_, photo) = call(
        FILES,
        "GetEntry",
        json!({"path":["private","photo.png"]}),
        None,
    )
    .await;
    let thumbnail_url = format!(
        "/api/files/v1/{}/thumbnail",
        photo["entry"]["entryId"].as_str().unwrap()
    );
    let thumbnail = |token: Option<&str>| {
        let mut request = Request::builder().uri(&thumbnail_url);
        if let Some(token) = token {
            request = request.header("x-arcdos-workspace-token", token);
        }
        app.clone().oneshot(request.body(Body::empty()).unwrap())
    };
    let public_thumbnail = thumbnail(None).await.unwrap();
    assert_eq!(public_thumbnail.status(), StatusCode::OK);
    let public_thumbnail = to_bytes(public_thumbnail.into_body(), 256 * 1024)
        .await
        .unwrap();

    let (_, folder) = call(FILES, "GetEntry", json!({"path":["private"]}), None).await;
    let folder_id = folder["entry"]["entryId"].as_str().unwrap();
    let folder_revision = folder["entry"]["revision"].as_str().unwrap();
    let (_, existing) = call(
        FILES,
        "GetEntry",
        json!({"path":["private","existing.txt"]}),
        None,
    )
    .await;
    let existing = existing["entry"]["entryId"].as_str().unwrap();
    let hide = json!({"entryIds":[folder_id],"hidden":true});
    assert_eq!(
        call(FILES, "SetEntriesHidden", hide.clone(), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(FILES, "SetEntriesHidden", hide, authorized).await.0,
        StatusCode::OK
    );
    // A public cache entry must not bypass a subsequent vault visibility change.
    assert_eq!(
        thumbnail(None).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let cached_thumbnail = thumbnail(authorized).await.unwrap();
    assert_eq!(cached_thumbnail.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(cached_thumbnail.into_body(), 256 * 1024)
            .await
            .unwrap(),
        public_thumbnail
    );
    let (_, locked_page) = call(FILES, "ListEntries", json!({"pageSize":1}), None).await;
    assert_eq!(locked_page["totalEntries"], "1");
    assert_eq!(locked_page["entries"][0]["name"], "public.txt");
    let (_, open_page) = call(FILES, "ListEntries", json!({}), authorized).await;
    assert_eq!(open_page["totalEntries"], "2");
    assert_eq!(open_page["entries"][0]["hidden"], true);

    for body in [
        json!({"entryId":existing}),
        json!({"path":["private","existing.txt"]}),
    ] {
        assert_eq!(
            call(FILES, "GetEntry", body, None).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let (_, changes) = call(FILES, "ListChanges", json!({}), None).await;
    assert!(!changes.to_string().contains(existing));
    assert!(!changes.to_string().contains(folder_id));

    let begin = json!({
        "parentId": folder_id,
        "name": "upload.txt",
        "expectedParentRevision": folder_revision,
        "sizeBytes": "5",
        "sha256": "LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ="
    });
    assert_eq!(
        call(TRANSFERS, "BeginUpload", begin.clone(), None).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, upload) = call(TRANSFERS, "BeginUpload", begin, authorized).await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    let upload_id = upload["upload"]["uploadId"].as_str().unwrap();
    for method in ["GetUpload", "CancelUpload", "CommitUpload"] {
        assert_eq!(
            call(TRANSFERS, method, json!({"uploadId":upload_id}), None)
                .await
                .0,
            StatusCode::NOT_FOUND,
            "{method}"
        );
    }
    let chunk = || {
        Request::builder()
            .method("PATCH")
            .uri(format!("/api/files/v1/uploads/{upload_id}"))
            .header("x-arcdos-request", "1")
            .header("content-length", "5")
            .header("upload-offset", "0")
    };
    let patch = |req| app.clone().oneshot(req);
    assert_eq!(
        patch(chunk().body(Body::from("hello")).unwrap())
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND,
    );
    assert_eq!(
        patch(
            chunk()
                .header("x-arcdos-workspace-token", token)
                .body(Body::from("hello"))
                .unwrap()
        )
        .await
        .unwrap()
        .status(),
        StatusCode::NO_CONTENT,
    );
    let (status, upload) = call(
        TRANSFERS,
        "CommitUpload",
        json!({"uploadId":upload_id}),
        authorized,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    assert_eq!(upload["entry"]["hidden"], true);
    assert_eq!(
        call(
            TRANSFERS,
            "CommitUpload",
            json!({"uploadId":upload_id}),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, drive_root) = call(FILES, "GetEntry", json!({}), None).await;
    let (status, moved) = call(
        FILES,
        "MoveEntry",
        json!({
            "entryId":upload["entry"]["entryId"],
            "expectedRevision":upload["entry"]["revision"],
            "destinationParentId":drive_root["entry"]["entryId"],
            "expectedParentRevision":drive_root["entry"]["revision"],
            "name":"upload.txt"
        }),
        authorized,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_ne!(moved["entry"]["hidden"], true);
    assert_eq!(
        call(FILES, "GetEntry", json!({"path":["upload.txt"]}), None)
            .await
            .0,
        StatusCode::OK
    );

    let content = |method: &str| {
        Request::builder()
            .method(method)
            .uri(format!("/api/files/v1/{existing}/content"))
    };
    for method in ["GET", "HEAD"] {
        let response = patch(content(method).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    let download = || content("GET").header("x-arcdos-workspace-token", token);
    let response = patch(
        download()
            .header("x-arcdos-workspace-token", token)
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = patch(download().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        &to_bytes(response.into_body(), 1024).await.unwrap()[..],
        b"vault fixture"
    );
    let opened = patch(download().body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (status, _) = call(
        WORKSPACES,
        "LockWorkspace",
        json!({"sessionToken":token}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(to_bytes(opened.into_body(), 1024).await.is_err());
    let response = patch(download().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        call(FILES, "ListEntries", json!({}), authorized).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (_, locked_again) = call(FILES, "ListEntries", json!({}), None).await;
    assert_eq!(locked_again["totalEntries"], "2");
}

#[test]
fn rejects_overlapping_roots_and_weak_or_unbounded_passwords() {
    let root = tempdir().unwrap();
    let public = root.path().join("public");
    fs::create_dir(&public).unwrap();
    let nested = public.join("nested");
    fs::create_dir(&nested).unwrap();
    let config = WorkspaceConfig {
        password_hash_file: None,
        workspaces: vec![WorkspaceMount {
            name: "Nested".into(),
            data_dir: nested,
            secure: false,
        }],
    };
    assert!(
        arcdos_server::app_without_auth_with_workspaces(&root.path().join("web"), &public, config)
            .is_err()
    );
    assert!(arcdos_server::hash_workspace_password("abcdefg").is_err());
    assert!(arcdos_server::hash_workspace_password("🦀🦀🦀").is_err());
    assert!(arcdos_server::hash_workspace_password(&"x".repeat(257)).is_err());
    assert!(arcdos_server::hash_workspace_password("password\nwith newline").is_err());
}

#[test]
fn rejects_insecure_hash_permissions_and_hashes_inside_storage() {
    let root = tempdir().unwrap();
    let public = root.path().join("public");
    let private = root.path().join("private");
    for path in [&public, &private] {
        fs::create_dir(path).unwrap();
    }
    let mut config = WorkspaceConfig {
        password_hash_file: None,
        workspaces: vec![WorkspaceMount {
            name: "Vault".into(),
            data_dir: private,
            secure: true,
        }],
    };
    let web = root.path().join("web");
    let hash =
        arcdos_server::hash_workspace_password("synthetic-password-for-permissions").unwrap();
    let path = root.path().join("password.hash");
    fs::write(&path, &hash).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    config.password_hash_file = Some(path.clone());
    assert!(
        arcdos_server::app_without_auth_with_workspaces(&web, &public, config.clone()).is_err()
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&path, hash.replace("m=65536", "m=262144")).unwrap();
    assert!(
        arcdos_server::app_without_auth_with_workspaces(&web, &public, config.clone()).is_err()
    );
    let path = public.join("password.hash");
    fs::write(&path, hash).unwrap();
    config.password_hash_file = Some(path);
    assert!(arcdos_server::app_without_auth_with_workspaces(&web, &public, config).is_err());
}

#[tokio::test]
async fn vaulted_text_edits_and_password_rotation_keep_private_data_confined() {
    let root = tempdir().unwrap();
    let drive = root.path().join("drive");
    fs::create_dir_all(drive.join("files")).unwrap();
    fs::write(drive.join("files/hidden.txt"), b"old text").unwrap();
    let hash = root.path().join("password.hash");
    let initial = "testseed";
    let changed = "testnext";
    fs::write(
        &hash,
        arcdos_server::hash_workspace_password(initial).unwrap(),
    )
    .unwrap();
    fs::set_permissions(&hash, fs::Permissions::from_mode(0o600)).unwrap();
    let open = || {
        arcdos_server::app_without_auth_with_workspaces(
            &root.path().join("web"),
            &drive,
            WorkspaceConfig {
                password_hash_file: Some(hash.clone()),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let app = open();
    let unlock = format!("{WORKSPACES}/UnlockWorkspace");
    let response = rpc_request(
        &app,
        &unlock,
        json!({"password":initial,"browserSession":true}),
        None,
    )
    .await;
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let credential = Some(("cookie", cookie.as_str()));
    let get = format!("{FILES}/GetEntry");
    let save = format!("{FILES}/SaveText");
    let breakdown = format!("{FILES}/GetStorageBreakdown");
    let (_, data) = request(&app, &get, json!({"path":["hidden.txt"]}), None).await;
    let id = &data["entry"]["entryId"];
    let revision = &data["entry"]["revision"];
    assert_eq!(
        rpc_request(
            &app,
            &format!("{FILES}/SetEntriesHidden"),
            json!({"hidden":true,"entryIds":[id]}),
            credential
        )
        .await
        .status(),
        StatusCode::OK
    );
    let (_, visible) = request(&app, &breakdown, json!({}), None).await;
    assert!(visible.get("fileTypes").is_none());
    let body = json!({"entryId":id,"expectedRevision":revision,"text":"new secret text"});
    assert_eq!(
        rpc_request(&app, &save, body.clone(), None).await.status(),
        StatusCode::NOT_FOUND
    );
    let response = rpc_request(&app, &save, body.clone(), credential).await;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let updated: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(updated["entry"]["hidden"], true);
    assert_eq!(
        fs::read_to_string(drive.join("files/hidden.txt")).unwrap(),
        "new secret text"
    );
    assert_ne!(
        rpc_request(&app, &save, body, credential).await.status(),
        StatusCode::OK
    );
    let result = rpc_request(&app, &breakdown, json!({}), credential).await;
    let totals: Value =
        serde_json::from_slice(&to_bytes(result.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(
        totals["fileTypes"][0],
        json!({"extension":"txt", "sizeBytes":"15"})
    );

    let rotate = format!("{WORKSPACES}/ChangeVaultPassword");
    for too_short in ["abcdefg", "ééééééé"] {
        assert_eq!(
            rpc_request(
                &app,
                &rotate,
                json!({"currentPassword":initial,"newPassword":too_short}),
                credential,
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let response = rpc_request(
        &app,
        &rotate,
        json!({"currentPassword":initial,"newPassword":changed}),
        credential,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    let list = format!("{WORKSPACES}/ListWorkspaces");
    let response = rpc_request(&app, &list, json!({}), credential).await;
    let status: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_ne!(status["vaultUnlocked"], true);
    drop(app);

    let app = open();
    assert_eq!(
        request(&app, &unlock, json!({"password":initial}), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&app, &unlock, json!({"password":changed}), None)
            .await
            .0,
        StatusCode::OK
    );
}
