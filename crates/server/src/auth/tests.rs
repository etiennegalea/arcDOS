use super::*;
use axum::{
    body::to_bytes,
    http::{Request, StatusCode},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rsa::{
    RsaPrivateKey,
    pkcs1v15::SigningKey,
    rand_core::OsRng,
    sha2::Sha256 as RsaSha256,
    signature::{SignatureEncoding, Signer},
    traits::PublicKeyParts,
};
use serde_json::{Value, json};
use std::{
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::tempdir;
use tower::ServiceExt;

const ORIGIN: &str = "https://drive.example.com";
const ISSUER: &str = "https://test.cloudflareaccess.com";
const AUD: &str = "synthetic-application-audience";

fn key() -> &'static RsaPrivateKey {
    static KEY: OnceLock<RsaPrivateKey> = OnceLock::new();
    KEY.get_or_init(|| RsaPrivateKey::new(&mut OsRng, 2048).unwrap())
}

fn verifier() -> Verifier {
    let key = key();
    Verifier::from_jwks(
        CloudflareConfig {
            team_domain: ISSUER.into(),
            audience: AUD.into(),
            public_origin: ORIGIN.into(),
        },
        &serde_json::to_vec(&json!({"keys": [{
            "kid": "test-key", "kty": "RSA", "alg": "RS256", "use": "sig",
            "n": URL_SAFE_NO_PAD.encode(key.n().to_bytes_be()),
            "e": URL_SAFE_NO_PAD.encode(key.e().to_bytes_be()),
        }]}))
        .unwrap(),
    )
    .unwrap()
}

fn claims() -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    json!({"iss": ISSUER, "aud": [AUD], "exp": now + 600, "nbf": now - 1,
        "sub": "synthetic-user", "email": "member@example.test"})
}

fn token(claims: &Value, kid: &str) -> String {
    let header =
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({"alg": "RS256", "kid": kid})).unwrap());
    let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
    let message = format!("{header}.{body}");
    let signature = SigningKey::<RsaSha256>::new(key().clone()).sign(message.as_bytes());
    format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

#[tokio::test]
async fn cloudflare_validates_signature_issuer_audience_expiry_and_identity() {
    let verifier = verifier();
    let valid = token(&claims(), "test-key");
    assert_eq!(
        verifier.verify(&valid).await.unwrap().email,
        "member@example.test"
    );
    for (field, value) in [
        ("iss", json!("https://other.cloudflareaccess.com")),
        ("aud", json!(["other-app"])),
        ("exp", json!(1)),
        ("nbf", json!(u64::MAX)),
        ("sub", json!("")),
        ("email", json!("")),
    ] {
        let mut bad = claims();
        bad[field] = value;
        assert!(
            verifier.verify(&token(&bad, "test-key")).await.is_err(),
            "{field}"
        );
    }
    for field in ["iss", "aud", "exp", "nbf", "sub", "email"] {
        let mut bad = claims();
        bad.as_object_mut().unwrap().remove(field);
        assert!(
            verifier.verify(&token(&bad, "test-key")).await.is_err(),
            "missing {field}"
        );
    }
    assert!(
        verifier
            .verify(&token(&claims(), "unknown-key"))
            .await
            .is_err()
    );
    let mut parts = valid.split('.').map(str::to_owned).collect::<Vec<_>>();
    let mut bad = claims();
    bad["email"] = json!("attacker@example.test");
    parts[1] = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&bad).unwrap());
    assert!(verifier.verify(&parts.join(".")).await.is_err());
    for bad in [
        "not-a-token".to_owned(),
        "x".repeat(16 * 1024 + 1),
        format!(
            "{}.{}.",
            URL_SAFE_NO_PAD.encode(br#"{"alg":"none","kid":"test-key"}"#),
            parts[1]
        ),
    ] {
        assert!(verifier.verify(&bad).await.is_err());
    }
}

#[tokio::test]
async fn protected_router_checks_all_data_routes_and_blocks_forged_headers() {
    let app = router(
        Router::new()
            .route("/rpc", axum::routing::post(|| async { "rpc" }))
            .route("/content", get(|| async { "bytes" }))
            .route("/upload", axum::routing::patch(|| async { "upload" })),
        Access::Cloudflare(Arc::new(verifier())),
    );
    for (method, path) in [("POST", "/rpc"), ("GET", "/content"), ("PATCH", "/upload")] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("origin", ORIGIN)
                    .header(REQUEST_HEADER, "1")
                    .header("cf-access-authenticated-user-email", "member@example.test")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("origin", ORIGIN)
                    .header(REQUEST_HEADER, "1")
                    .header(ASSERTION, token(&claims(), "test-key"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    for (origin, custom) in [("https://evil.example", true), (ORIGIN, false), ("", true)] {
        let mut req = Request::post("/rpc").header(ASSERTION, token(&claims(), "test-key"));
        if !origin.is_empty() {
            req = req.header("origin", origin);
        }
        if custom {
            req = req.header(REQUEST_HEADER, "1");
        }
        assert_eq!(
            app.clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let response = app
        .clone()
        .oneshot(
            Request::get("/auth/session")
                .header(ASSERTION, token(&claims(), "test-key"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(status["mode"], "cloudflare");
    assert_eq!(status["user"]["name"], "member@example.test");
    let response = app
        .oneshot(Request::get("/auth/session").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert!(status.get("user").is_none());
}

#[tokio::test]
async fn disabled_auth_opens_real_file_api_without_a_token_or_identity_provider() {
    let web = tempdir().unwrap();
    let data = tempdir().unwrap();
    let app = crate::app_without_auth(web.path(), data.path()).unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::post("/arcdos.files.v1.FileService/ListEntries")
                .header("content-type", "application/json")
                .header(REQUEST_HEADER, "1")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .clone()
        .oneshot(Request::get("/auth/session").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(status, json!({"mode": "disabled", "files_enabled": true}));
    for route in ["/auth/login", "/auth/callback", "/auth/admin/revoke"] {
        assert_eq!(
            app.clone()
                .oneshot(Request::get(route).body(Body::empty()).unwrap())
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
}
