#![cfg(target_os = "linux")]

use std::{
    fs,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use arcdos_auth::AndroidClientConfig;
use arcdos_server::{KeycloakConfig, MfaSecretFiles, app_with_keycloak};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, Request, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rsa::{
    RsaPrivateKey,
    pkcs1v15::SigningKey,
    rand_core::OsRng,
    sha2::{Digest, Sha256},
    signature::{SignatureEncoding, Signer},
    traits::PublicKeyParts,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

const ORIGIN: &str = "https://arc.example.test";
const LIST: &str = "/arcdos.files.v1.FileService/ListEntries";
const REVOKE: &str = "/auth/admin/revoke";

struct Provider {
    base: String,
    login: Mutex<Option<(String, String)>>,
    account: Mutex<Account>,
    refreshes: AtomicUsize,
}

struct Account {
    active: bool,
    role: &'static str,
    revoked: bool,
}

struct Fixture {
    app: Router,
    provider: Arc<Provider>,
    root: TempDir,
    _task: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self._task.abort();
    }
}

impl Fixture {
    async fn start() -> Self {
        // Generate the fixture key before starting the provider's request deadlines.
        signing_key();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let provider = Arc::new(Provider {
            base: format!("http://{}", listener.local_addr().unwrap()),
            login: Mutex::new(None),
            refreshes: AtomicUsize::new(0),
            account: Mutex::new(Account {
                active: true,
                role: "drive-users",
                revoked: false,
            }),
        });
        let upstream = Router::new()
            .route(
                "/realms/home/.well-known/openid-configuration",
                get(discovery),
            )
            .route("/keys", get(jwks))
            .route("/token", post(exchange))
            .route("/userinfo", get(userinfo))
            .route("/introspect", post(introspect))
            .route("/revoke", post(revoke))
            .with_state(provider.clone());
        let task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let secret = root.path().join("secret");
        let signing_key = root.path().join("mfa-signing-key");
        let edge_token = root.path().join("mfa-edge-token");
        fs::create_dir(&data).unwrap();
        fs::write(&secret, "synthetic-secret").unwrap();
        fs::write(&signing_key, URL_SAFE_NO_PAD.encode([1; 32])).unwrap();
        fs::write(&edge_token, URL_SAFE_NO_PAD.encode([2; 32])).unwrap();
        let app = app_with_keycloak(
            &root.path().join("web"),
            &data,
            KeycloakConfig {
                issuer: provider.issuer(),
                public_origin: ORIGIN.to_owned(),
                client_id: "web".to_owned(),
                client_secret_file: secret,
                android: Some(AndroidClientConfig {
                    issuer: provider.issuer(),
                    client_id: "android".to_owned(),
                }),
                mfa_secrets: Some(MfaSecretFiles {
                    signing_key,
                    edge_token,
                }),
            },
        )
        .await
        .unwrap();
        fs::write(data.join("files/note.txt"), "synthetic file").unwrap();
        Self {
            app,
            provider,
            root,
            _task: task,
        }
    }

    async fn begin_login(&self) -> (String, String) {
        let reply = send(&self.app, Request::get("/auth/login"), "").await;
        assert_eq!(reply.0, StatusCode::SEE_OTHER);
        let location = reply.1[header::LOCATION].to_str().unwrap();
        let query = location.split_once('?').unwrap().1;
        assert_eq!(parameter(query, "response_type"), "code");
        assert_eq!(parameter(query, "client_id"), "web");
        assert_eq!(parameter(query, "prompt"), "login");
        assert_eq!(parameter(query, "code_challenge_method"), "S256");
        let nonce = parameter(query, "nonce").to_owned();
        let challenge = parameter(query, "code_challenge").to_owned();
        self.provider
            .login
            .lock()
            .unwrap()
            .replace((nonce, challenge));
        (
            cookie(&reply.1, "__Host-arcdos-login"),
            parameter(query, "state").to_owned(),
        )
    }

    async fn sign_in(&self, previous: Option<&str>) -> (String, String) {
        let (login, state) = self.begin_login().await;
        let cookies = match previous {
            Some(previous) => format!("{login}; {previous}"),
            None => login,
        };
        let reply = self.callback(&cookies, &state, "valid").await;
        assert_eq!(
            reply.0,
            StatusCode::SEE_OTHER,
            "{}",
            String::from_utf8_lossy(&reply.2)
        );
        assert_eq!(reply.1[header::LOCATION], "/files/");
        assert_eq!(reply.1[header::REFERRER_POLICY], "no-referrer");
        assert!(expires_vault_cookie(&reply.1));
        let session = cookie(&reply.1, "__Host-arcdos-session");
        let status = send(
            &self.app,
            Request::get("/auth/session").header(header::COOKIE, &session),
            "",
        )
        .await;
        assert_eq!(status.0, StatusCode::OK);
        let status = decode(&status.2);
        assert_eq!(status["mode"], "oidc");
        assert_eq!(status["user"]["subject"], "fixture-subject");
        assert_eq!(status["user"]["name"], "Fixture User");
        assert!(status.get("access_token").is_none());
        (session, status["csrf_token"].as_str().unwrap().to_owned())
    }

    async fn callback(&self, cookies: &str, state: &str, code: &str) -> Reply {
        send(
            &self.app,
            Request::get(format!("/auth/callback?state={state}&code={code}"))
                .header(header::COOKIE, cookies),
            "",
        )
        .await
    }
}

impl Provider {
    fn issuer(&self) -> String {
        format!("{}/realms/home", self.base)
    }
}

async fn discovery(State(provider): State<Arc<Provider>>) -> Json<Value> {
    Json(json!({
        "issuer": provider.issuer(),
        "authorization_endpoint": format!("{}/authorize", provider.base),
        "token_endpoint": format!("{}/token", provider.base),
        "jwks_uri": format!("{}/keys", provider.base),
        "userinfo_endpoint": format!("{}/userinfo", provider.base),
        "revocation_endpoint": format!("{}/revoke", provider.base),
        "introspection_endpoint": format!("{}/introspect", provider.base),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
    }))
}

fn signing_key() -> &'static RsaPrivateKey {
    static KEY: OnceLock<RsaPrivateKey> = OnceLock::new();
    KEY.get_or_init(|| RsaPrivateKey::new(&mut OsRng, 2048).unwrap())
}

async fn jwks() -> Json<Value> {
    let key = signing_key();
    Json(json!({"keys": [{
        "kty": "RSA", "alg": "RS256", "kid": "fixture",
        "n": URL_SAFE_NO_PAD.encode(key.n().to_bytes_be()),
        "e": URL_SAFE_NO_PAD.encode(key.e().to_bytes_be()),
    }]}))
}

async fn exchange(State(provider): State<Arc<Provider>>, form: String) -> Json<Value> {
    if parameter(&form, "grant_type") == "refresh_token" {
        assert_eq!(parameter(&form, "refresh_token"), "fixture-refresh");
        assert_eq!(provider.refreshes.fetch_add(1, Ordering::SeqCst), 0);
        return Json(json!({
            "token_type": "Bearer", "access_token": "fixture-new-access",
            "refresh_token": "fixture-new-refresh", "expires_in": 300,
        }));
    }
    let (nonce, challenge) = provider.login.lock().unwrap().take().unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.encode(Sha256::digest(parameter(&form, "code_verifier").as_bytes())),
        challenge
    );
    let code = parameter(&form, "code");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "iss": provider.issuer(),
        "sub": "fixture-subject",
        "aud": if code == "wrong-audience" { "foreign-client" } else { "web" },
        "iat": now.saturating_sub(120),
        "exp": if code == "expired" { now - 60 } else { now + 900 },
        "nonce": if code == "wrong-nonce" { "invalid" } else { &nonce },
    });
    let message = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","kid":"fixture"}"#),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let mut signature = SigningKey::<Sha256>::new(signing_key().clone())
        .sign(message.as_bytes())
        .to_vec();
    if code == "bad-signature" {
        signature[0] ^= 1;
    }
    Json(json!({
        "token_type": "Bearer",
        "access_token": "fixture-access",
        "refresh_token": "fixture-refresh",
        "expires_in": 900,
        "id_token": format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature)),
    }))
}

async fn userinfo(State(provider): State<Arc<Provider>>, headers: HeaderMap) -> impl IntoResponse {
    let account = provider.account.lock().unwrap();
    if account.revoked
        || !account.active
        || !matches!(
            headers[header::AUTHORIZATION].to_str().unwrap(),
            "Bearer fixture-access"
                | "Bearer fixture-android-access"
                | "Bearer fixture-new-access"
                | "Bearer wrong-resource"
        )
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({
        "sub": "fixture-subject",
        "arcdos_groups": [format!("/{}", account.role)],
        "preferred_username": "Fixture User",
    }))
    .into_response()
}

async fn introspect(State(provider): State<Arc<Provider>>, form: String) -> Json<Value> {
    assert_eq!(parameter(&form, "client_id"), "web");
    assert_eq!(parameter(&form, "client_secret"), "synthetic-secret");
    let token = parameter(&form, "token");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let client = if token == "fixture-access" {
        "web"
    } else {
        "android"
    };
    Json(json!({
        "active": token != "unknown",
        "client_id": client,
        "aud": if token == "wrong-resource" { json!(["account"]) } else { json!(["account", "web"]) },
        "iss": provider.issuer(),
        "sub": "fixture-subject",
        "scope": "openid arcdos",
        "exp": if token == "expired" { now - 1 } else { now + 300 },
    }))
}

async fn revoke(State(provider): State<Arc<Provider>>, form: String) -> StatusCode {
    assert!(matches!(
        (
            parameter(&form, "token"),
            parameter(&form, "token_type_hint")
        ),
        ("fixture-access" | "fixture-new-access", "access_token")
            | ("fixture-refresh" | "fixture-new-refresh", "refresh_token")
    ));
    provider.account.lock().unwrap().revoked = true;
    StatusCode::OK
}

fn parameter<'a>(query: &'a str, name: &str) -> &'a str {
    query
        .split('&')
        .filter_map(|field| field.split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))
        .unwrap_or_else(|| panic!("missing fixture parameter {name}"))
}

fn cookie(headers: &HeaderMap, name: &str) -> String {
    let cookie = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .find(|value| value.starts_with(&format!("{name}=")))
        .unwrap();
    for flag in ["Path=/", "HttpOnly", "Secure", "SameSite=Lax"] {
        assert!(cookie.split("; ").any(|field| field == flag), "{cookie}");
    }
    cookie.split_once(';').unwrap().0.to_owned()
}

fn expires_vault_cookie(headers: &HeaderMap) -> bool {
    headers.get_all(header::SET_COOKIE).iter().any(|value| {
        let Ok(value) = value.to_str() else {
            return false;
        };
        let mut parts = value.split("; ");
        parts.next() == Some("__Host-arcdos-vault=") && parts.any(|part| part == "Max-Age=0")
    })
}

type Reply = (StatusCode, HeaderMap, Vec<u8>);

async fn send(app: &Router, builder: axum::http::request::Builder, body: &str) -> Reply {
    let request = builder.body(Body::from(body.to_owned())).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    (
        parts.status,
        parts.headers,
        to_bytes(body, 1024 * 1024).await.unwrap().to_vec(),
    )
}

fn decode(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap()
}

fn list() -> axum::http::request::Builder {
    Request::post(LIST)
        .header(header::CONTENT_TYPE, "application/json")
        .header("connect-protocol-version", "1")
}

#[tokio::test]
async fn web_and_android_sign_in_accept_country_only_from_the_verified_ingress() {
    let fixture = Fixture::start().await;
    let marker = URL_SAFE_NO_PAD.encode([2; 32]);
    let state = "abcdefghijkabcdefghijk";
    let nonce = "lmnopqrstuvlmnopqrstuv";
    let challenge = "a".repeat(43);
    let android = format!(
        "/auth/android/login?client_id=android&state={state}&nonce={nonce}&code_challenge={challenge}"
    );
    for (path, client, country, trusted, expected) in [
        ("/auth/login", "web", "NL", true, Some("NL")),
        ("/auth/login", "web", "US", false, None),
        (android.as_str(), "android", "NL", true, Some("NL")),
        (android.as_str(), "android", "T1", true, Some("-")),
        (android.as_str(), "android", "US", false, None),
    ] {
        let mut request = Request::get(path).header("cf-ipcountry", country);
        if trusted {
            request = request.header("x-arcdos-edge-token", &marker);
        }
        let (status, headers, _) = send(&fixture.app, request, "").await;
        assert!(status.is_redirection());
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        let target = reqwest::Url::parse(headers[header::LOCATION].to_str().unwrap()).unwrap();
        let query = target
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(query["client_id"], client);
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["prompt"], "login");
        assert_eq!(
            query
                .get("arcdos_mfa")
                .and_then(|proof| proof.split('.').nth(1)),
            expected,
        );
        if client == "android" {
            assert_eq!(query["redirect_uri"], "io.arcdos.mobile:/oauth2redirect");
            assert_eq!(query["state"], state);
            assert_eq!(query["nonce"], nonce);
            assert_eq!(query["code_challenge"], challenge);
        }
    }

    let mismatched = android.replace("client_id=android", "client_id=web");
    assert_eq!(
        send(&fixture.app, Request::get(mismatched), "").await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn login_rejects_invalid_state_and_signed_token_claims() {
    let fixture = Fixture::start().await;
    for code in ["wrong-audience", "wrong-nonce", "bad-signature", "expired"] {
        let (login, state) = fixture.begin_login().await;
        assert_eq!(
            fixture.callback("", &state, code).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            fixture.callback(&login, "forged-state", code).await.0,
            StatusCode::BAD_REQUEST
        );
        let rejected = fixture.callback(&login, &state, code).await;
        assert_eq!(rejected.0, StatusCode::UNAUTHORIZED, "{code}");
        assert_eq!(rejected.1.get_all(header::SET_COOKIE).iter().count(), 1);
        assert_eq!(
            fixture.callback(&login, &state, code).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (old, _) = fixture.sign_in(None).await;
    let (new, _) = fixture.sign_in(Some(&old)).await;
    assert_ne!(old, new);
    let reply = send(
        &fixture.app,
        Request::get("/auth/session").header(header::COOKIE, old),
        "",
    )
    .await;
    assert!(decode(&reply.2).get("user").is_none());
}

#[tokio::test]
async fn file_access_checks_csrf_origin_and_live_account_state() {
    let fixture = Fixture::start().await;
    let app = &fixture.app;
    let (session, csrf) = fixture.sign_in(None).await;
    let reply = send(app, list().header(header::ORIGIN, ORIGIN), "{}").await;
    assert_eq!(reply.0, StatusCode::UNAUTHORIZED);
    assert_eq!(decode(&reply.2)["code"], "unauthenticated");
    for (origin, token) in [
        (ORIGIN, ""),
        (ORIGIN, "wrong"),
        ("https://other.example.test", csrf.as_str()),
    ] {
        let reply = send(
            app,
            list()
                .header(header::COOKIE, &session)
                .header(header::ORIGIN, origin)
                .header("x-csrf-token", token),
            "{}",
        )
        .await;
        assert_eq!(reply.0, StatusCode::FORBIDDEN);
        assert_eq!(decode(&reply.2)["code"], "permission_denied");
    }
    let reply = send(
        app,
        Request::patch("/api/files/v1/uploads/fake")
            .header(header::COOKIE, &session)
            .header(header::ORIGIN, ORIGIN),
        "",
    )
    .await;
    assert_eq!(reply.0, StatusCode::FORBIDDEN);
    let reply = send(
        app,
        list()
            .header(header::COOKIE, &session)
            .header(header::ORIGIN, ORIGIN)
            .header("x-csrf-token", &csrf),
        "{}",
    )
    .await;
    assert_eq!(reply.0, StatusCode::OK);
    let id = decode(&reply.2)["entries"][0]["entryId"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/api/files/v1/{id}/content");
    assert_eq!(
        send(app, Request::get(&path), "").await.0,
        StatusCode::UNAUTHORIZED
    );
    let reply = send(
        app,
        Request::get(&path)
            .header(header::COOKIE, &session)
            .header("sec-fetch-site", "same-site"),
        "",
    )
    .await;
    assert_eq!(reply.0, StatusCode::FORBIDDEN);
    let reply = send(
        app,
        Request::get(&path).header(header::COOKIE, &session),
        "",
    )
    .await;
    assert_eq!(reply.0, StatusCode::OK);
    assert_eq!(reply.1[header::CACHE_CONTROL], "no-store");
    assert_eq!(reply.2, b"synthetic file");

    fixture.provider.account.lock().unwrap().active = false;
    assert_eq!(
        send(
            app,
            Request::get(&path).header(header::COOKIE, &session),
            ""
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    {
        let mut account = fixture.provider.account.lock().unwrap();
        account.active = true;
        account.role = "unrelated-group";
    }
    let (login, state) = fixture.begin_login().await;
    assert_eq!(
        fixture.callback(&login, &state, "valid").await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn logout_and_admin_revocation_invalidate_existing_sessions() {
    let fixture = Fixture::start().await;
    let app = &fixture.app;
    let (session, csrf) = fixture.sign_in(None).await;
    let (other_session, _) = fixture.sign_in(None).await;
    let revoke_request = || {
        Request::post(REVOKE)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &session)
            .header(header::ORIGIN, ORIGIN)
            .header("x-csrf-token", &csrf)
    };
    let target = r#"{"subject":"fixture-subject"}"#;
    assert_eq!(
        send(app, revoke_request(), target).await.0,
        StatusCode::FORBIDDEN
    );
    fixture.provider.account.lock().unwrap().role = "drive-admins";
    assert_eq!(
        send(app, revoke_request(), target).await.0,
        StatusCode::NO_CONTENT
    );
    for cookie in [session, other_session] {
        let reply = send(
            app,
            Request::get("/auth/session").header(header::COOKIE, cookie),
            "",
        )
        .await;
        assert!(decode(&reply.2).get("user").is_none());
    }
    let (session, csrf) = fixture.sign_in(None).await;
    let logout_request = || {
        Request::post("/auth/logout")
            .header(header::COOKIE, &session)
            .header(header::ORIGIN, ORIGIN)
    };
    assert_eq!(
        send(app, logout_request(), "").await.0,
        StatusCode::FORBIDDEN
    );
    let reply = send(app, logout_request().header("x-csrf-token", csrf), "").await;
    assert_eq!(reply.0, StatusCode::NO_CONTENT);
    assert_eq!(
        cookie(&reply.1, "__Host-arcdos-session"),
        "__Host-arcdos-session="
    );
    assert!(expires_vault_cookie(&reply.1));
    assert!(fixture.provider.account.lock().unwrap().revoked);
    let reply = send(
        app,
        Request::get("/auth/session").header(header::COOKIE, session),
        "",
    )
    .await;
    assert!(decode(&reply.2).get("user").is_none());
}

#[tokio::test]
async fn android_bearer_requires_the_public_clients_active_access_token() {
    let fixture = Fixture::start().await;
    let request = |token| list().header(header::AUTHORIZATION, format!("Bearer {token}"));
    for token in [
        "fixture-access",
        "unknown",
        "expired",
        "fixture-refresh",
        "wrong-resource",
    ] {
        assert_eq!(
            send(&fixture.app, request(token), "{}").await.0,
            StatusCode::UNAUTHORIZED,
            "{token}"
        );
    }
    assert_eq!(
        send(&fixture.app, request("fixture-android-access"), "{}")
            .await
            .0,
        StatusCode::OK
    );
    fixture.provider.account.lock().unwrap().role = "other-app/drive-users";
    assert_eq!(
        send(&fixture.app, request("fixture-android-access"), "{}")
            .await
            .0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn concurrent_browser_requests_keep_the_session_after_token_rotation() {
    let fixture = Fixture::start().await;
    let (session, csrf) = fixture.sign_in(None).await;
    let db = rusqlite::Connection::open(
        fixture
            .root
            .path()
            .join("data/state/keycloak-sessions.sqlite3"),
    )
    .unwrap();
    db.execute("UPDATE sessions SET refresh_after = 0", [])
        .unwrap();
    let first = send(
        &fixture.app,
        Request::get("/auth/session").header(header::COOKIE, &session),
        "",
    );
    let second = send(
        &fixture.app,
        Request::get("/auth/session").header(header::COOKIE, &session),
        "",
    );
    let (first, second) = tokio::join!(first, second);
    for result in [first, second] {
        assert_eq!(result.0, StatusCode::OK);
        assert_eq!(decode(&result.2)["csrf_token"], csrf);
        assert!(!expires_vault_cookie(&result.1));
    }
    assert_eq!(fixture.provider.refreshes.load(Ordering::SeqCst), 1);
    let refresh_token: String = db
        .query_row("SELECT refresh_token FROM sessions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(refresh_token, "fixture-new-refresh");
}
