#![cfg(target_os = "linux")]

use arcdos_server::{WorkspaceConfig, WorkspaceMount};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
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
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("connect-protocol-version", "1")
        .header("x-arcdos-request", "1");
    if let Some(token) = token {
        request = request.header("x-arcdos-workspace-token", token);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

const WORKSPACES: &str = "/arcdos.files.v1.WorkspaceService";
const FILES: &str = "/arcdos.files.v1.FileService";
const TRANSFERS: &str = "/arcdos.files.v1.TransferService";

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
    assert_eq!(workspaces, discovered);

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
    assert!(arcdos_server::hash_workspace_password("short").is_err());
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
