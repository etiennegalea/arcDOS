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

#[tokio::test]
async fn secure_workspace_is_hidden_isolated_and_revoked_across_all_data_routes() {
    let root = tempdir().unwrap();
    let public = root.path().join("public");
    let secure = root.path().join("private");
    let extra = root.path().join("archive");
    for path in [&public, &secure, &extra] {
        fs::create_dir(path).unwrap();
    }
    fs::create_dir(secure.join("files")).unwrap();
    fs::write(
        secure.join("files/private-needle.txt"),
        "confidential vault needle",
    )
    .unwrap();
    let secret = root.path().join("password.hash");
    fs::write(
        &secret,
        arcdos_server::hash_workspace_password("synthetic-password-for-tests").unwrap(),
    )
    .unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
    let config = WorkspaceConfig {
        password_hash_file: Some(secret),
        workspaces: vec![
            WorkspaceMount {
                name: "Archive".into(),
                data_dir: extra,
                secure: false,
            },
            WorkspaceMount {
                name: "Private family files".into(),
                data_dir: secure,
                secure: true,
            },
        ],
    };
    let app =
        arcdos_server::app_without_auth_with_workspaces(&root.path().join("web"), &public, config)
            .unwrap();
    let list_path = "/arcdos.files.v1.WorkspaceService/ListWorkspaces";
    let (status, locked) = request(&app, list_path, json!({}), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(locked["workspaces"].as_array().unwrap().len(), 2);
    assert_eq!(locked["secureWorkspaceEnabled"], true);
    assert!(!locked.to_string().contains("Private family files"));
    assert!(!locked.to_string().contains("private-needle"));
    for workspace in locked["workspaces"].as_array().unwrap() {
        assert_eq!(workspace["capacityAvailable"], true);
        let total: u64 = workspace["totalBytes"].as_str().unwrap().parse().unwrap();
        let used: u64 = workspace["usedBytes"].as_str().unwrap().parse().unwrap();
        assert!(total > 0 && used <= total);
    }
    assert_eq!(
        locked["workspaces"][0]["storageId"],
        locked["workspaces"][1]["storageId"]
    );
    let (status, _) = request(
        &app,
        "/arcdos.files.v1.WorkspaceService/UnlockWorkspace",
        json!({"password":"wrong"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, unlocked) = request(
        &app,
        "/arcdos.files.v1.WorkspaceService/UnlockWorkspace",
        json!({"password":"synthetic-password-for-tests"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = unlocked["workspace"]["workspaceId"].as_str().unwrap();
    let token = unlocked["sessionToken"].as_str().unwrap();
    assert_eq!(token.len(), 64);
    let prefix = format!("/_workspaces/{id}");
    let (status, page) = request(
        &app,
        &format!("{prefix}/arcdos.files.v1.FileService/ListEntries"),
        json!({}),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["entries"][0]["name"], "private-needle.txt");
    let file_id = page["entries"][0]["entryId"].as_str().unwrap();
    let (status, _) = request(
        &app,
        "/arcdos.files.v1.FileService/GetEntry",
        json!({"entryId":file_id}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, public_search) = request(
        &app,
        "/arcdos.search.v1.SearchService/SearchFiles",
        json!({"query":"private-needle"}),
        None,
    )
    .await;
    assert!(public_search["hits"].as_array().is_none_or(Vec::is_empty));
    let (_, public_changes) = request(
        &app,
        "/arcdos.files.v1.FileService/ListChanges",
        json!({}),
        None,
    )
    .await;
    assert!(!public_changes.to_string().contains(file_id));
    let (_, visible) = request(&app, list_path, json!({"secureSessionToken":token}), None).await;
    assert_eq!(visible["workspaces"].as_array().unwrap().len(), 3);
    let (_, still_locked) = request(&app, list_path, json!({}), None).await;
    assert_eq!(still_locked["workspaces"].as_array().unwrap().len(), 2);

    for (service, method) in [
        ("arcdos.files.v1.FileService", "GetEntry"),
        ("arcdos.files.v1.FileService", "ListEntries"),
        ("arcdos.files.v1.FileService", "CreateDirectory"),
        ("arcdos.files.v1.FileService", "CopyEntry"),
        ("arcdos.files.v1.FileService", "MoveEntry"),
        ("arcdos.files.v1.FileService", "TrashEntry"),
        ("arcdos.files.v1.FileService", "RestoreEntry"),
        ("arcdos.files.v1.FileService", "ListTrash"),
        ("arcdos.files.v1.FileService", "ListChanges"),
        ("arcdos.files.v1.TransferService", "BeginUpload"),
        ("arcdos.files.v1.TransferService", "GetUpload"),
        ("arcdos.files.v1.TransferService", "CommitUpload"),
        ("arcdos.files.v1.TransferService", "CancelUpload"),
        ("arcdos.search.v1.SearchService", "SearchFiles"),
        ("arcdos.search.v1.SearchService", "GetIndexingStatus"),
        ("arcdos.search.v1.SearchService", "SetTags"),
    ] {
        let (status, response) = request(
            &app,
            &format!("{prefix}/{service}/{method}"),
            json!({}),
            None,
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{service}/{method}: {response}"
        );
        assert!(!response.to_string().contains("private-needle"));
    }
    let content = format!("{prefix}/api/files/v1/{file_id}/content");
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("{prefix}/api/files/v1/uploads/unknown"))
                .header("x-arcdos-request", "1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(&content)
                .header("x-arcdos-workspace-token", token)
                .header("x-arcdos-workspace-token", token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    for method in ["GET", "HEAD"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(&content)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&content)
                .header("x-arcdos-workspace-token", token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        &to_bytes(response.into_body(), 1024).await.unwrap()[..],
        b"confidential vault needle"
    );
    let (status, _) = request(
        &app,
        "/arcdos.files.v1.WorkspaceService/LockWorkspace",
        json!({"sessionToken":token}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(
        &app,
        &format!("{prefix}/arcdos.files.v1.FileService/ListEntries"),
        json!({}),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[test]
fn rejects_overlapping_roots_missing_passwords_and_weak_or_unbounded_hashes() {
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
fn rejects_missing_hash_insecure_hash_permissions_and_hashes_inside_storage() {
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
    assert!(
        arcdos_server::app_without_auth_with_workspaces(&web, &public, config.clone()).is_err()
    );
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
