use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use arcdos_filesystem::Root;
use arcdos_protocol::{connect::arcdos::files::v1 as service, proto::arcdos::files::v1 as pb};
use argon2::{
    Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version,
    password_hash::SaltString,
};
#[cfg(test)]
use axum::body::Body;
use axum::{
    Router,
    http::{
        HeaderMap, HeaderValue,
        header::{COOKIE, SET_COOKIE},
    },
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use connectrpc::{ConnectError, Limits, RequestContext, Response, ServiceRequest, ServiceResult};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

use crate::{BoxError, auth, files};

const SESSION_SECONDS: u32 = 900;
pub(super) const SESSION_HEADER: &str = "x-arcdos-workspace-token";
const VAULT_COOKIE: &str = "__Host-arcdos-vault";
const MAX_BROWSER_GRANTS: i64 = 16_384;

#[derive(Clone, Copy, Debug)]
pub(super) struct VaultPrincipal {
    pub(crate) key: [u8; 32],
    expires_at: Option<i64>,
}

impl VaultPrincipal {
    pub(super) fn new(scope: &str, identity: &str) -> Self {
        let mut digest = Sha256::new();
        digest.update(scope.as_bytes());
        digest.update([0]);
        digest.update(identity.as_bytes());
        Self {
            key: digest.finalize().into(),
            expires_at: None,
        }
    }

    pub(super) fn with_expiry(mut self, expires_at: i64) -> Self {
        self.expires_at = Some(expires_at);
        self
    }
}

#[derive(Clone, Copy)]
pub(super) struct AccountKey(pub(super) [u8; 32]);

#[derive(Clone, Copy)]
pub(super) struct BrowserGrant {
    token: [u8; 32],
    principal: VaultPrincipal,
}

impl BrowserGrant {
    pub(super) fn from_headers(
        headers: &HeaderMap,
        principal: Option<VaultPrincipal>,
    ) -> Option<Self> {
        let principal = principal?;
        let mut token = None;
        for header in headers.get_all(COOKIE) {
            for part in header.to_str().ok()?.split(';') {
                if let Some((VAULT_COOKIE, value)) = part.trim().split_once('=')
                    && token.replace(value).is_some()
                {
                    return None;
                }
            }
        }
        let token = token.filter(|value| valid_token(value))?;
        Some(Self {
            token: token_key(token),
            principal,
        })
    }
}

fn browser_vault_cookie(token: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{VAULT_COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Strict"
    ))
    .expect("generated vault tokens use hex digits")
}

pub(super) fn expire_vault_cookie() -> HeaderValue {
    HeaderValue::from_static(
        "__Host-arcdos-vault=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict",
    )
}

/// Administrator-owned configuration, stored outside every exposed storage root.
#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    #[serde(default)]
    pub workspaces: Vec<WorkspaceMount>,
    pub password_hash_file: Option<PathBuf>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceMount {
    pub name: String,
    pub data_dir: PathBuf,
    #[serde(default)]
    pub secure: bool,
}

impl WorkspaceConfig {
    pub(super) fn configured(web: &Path, data: &Path) -> Result<Self, BoxError> {
        let Some(path) = std::env::var_os("ARCDOS_WORKSPACES_FILE") else {
            return Ok(Self::default());
        };
        let path = PathBuf::from(path).canonicalize()?;
        if !fs::metadata(&path)?.is_file() {
            return Err(invalid("workspace configuration must be a regular file").into());
        }
        let mut contents = Vec::new();
        fs::File::open(&path)?
            .take(32_769)
            .read_to_end(&mut contents)?;
        if contents.len() > 32_768 {
            return Err(invalid("workspace configuration is too large").into());
        }
        let config: Self = serde_json::from_slice(&contents)?;
        let roots = config.roots(data)?;
        if roots.iter().any(|root| path.starts_with(root))
            || web.canonicalize().is_ok_and(|web| path.starts_with(web))
        {
            return Err(
                invalid("workspace configuration must be outside web and storage roots").into(),
            );
        }
        Ok(config)
    }

    pub(super) fn roots(&self, data: &Path) -> io::Result<Vec<PathBuf>> {
        if self.workspaces.len() > 15
            || self.workspaces.iter().filter(|mount| mount.secure).count() > 1
        {
            return Err(invalid("too many workspace mounts"));
        }
        let mut roots = vec![data.canonicalize()?];
        // Normal mounts come first so the router can use these validated paths.
        for mount in self
            .workspaces
            .iter()
            .filter(|mount| !mount.secure)
            .chain(self.workspaces.iter().filter(|mount| mount.secure))
        {
            if mount.name.trim().is_empty()
                || mount.name.len() > 100
                || mount.name.chars().any(char::is_control)
            {
                return Err(invalid("workspace name is invalid"));
            }
            let path = match mount.data_dir.canonicalize() {
                Err(error) if mount.secure && error.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            if roots
                .iter()
                .any(|root| path.starts_with(root) || root.starts_with(&path))
            {
                return Err(invalid(
                    "workspace storage roots must be separate, never nested",
                ));
            }
            roots.push(path);
        }
        Ok(roots)
    }
}

struct Workspace {
    id: String,
    name: String,
    default: bool,
    storage: Arc<Root>,
}

impl Workspace {
    fn message(&self) -> pb::Workspace {
        let usage = self.storage.storage_usage().ok();
        pb::Workspace {
            workspace_id: self.id.clone(),
            name: self.name.clone(),
            default_workspace: self.default,
            storage_id: usage
                .map(|usage| {
                    URL_SAFE_NO_PAD.encode(Sha256::digest(usage.device.to_le_bytes()).as_slice())
                })
                .unwrap_or_default(),
            total_bytes: usage.map_or(0, |usage| usage.total),
            used_bytes: usage.map_or(0, |usage| usage.used),
            available_bytes: usage.map_or(0, |usage| usage.available),
            capacity_available: usage.is_some(),
            ..Default::default()
        }
    }
}

pub(super) struct Gate {
    hash: Arc<str>,
    sessions: Mutex<HashMap<[u8; 32], Instant>>,
    browser: Mutex<Connection>,
    attempts: Mutex<(Instant, usize)>,
    verification: Arc<Semaphore>,
}

impl Gate {
    fn new(hash: String, state: &Path) -> Result<Self, BoxError> {
        let parsed =
            PasswordHash::new(&hash).map_err(|_| invalid("invalid workspace password hash"))?;
        if parsed.algorithm.as_str() != "argon2id"
            || parsed.version != Some(19)
            || parsed.params.get_decimal("m") != Some(65_536)
            || parsed.params.get_decimal("t") != Some(3)
            || parsed.params.get_decimal("p") != Some(1)
            || parsed.hash.is_none_or(|value| value.len() != 32)
        {
            return Err(
                invalid("use hash-workspace-password to generate the password hash").into(),
            );
        }
        let browser = open_browser_grants(state)?;
        browser.execute(
            "DELETE FROM vault_password WHERE bootstrap<>?1",
            [token_key(&hash)],
        )?;
        let current = effective_password(&browser, &hash)?;
        browser.execute(
            "DELETE FROM browser_grants WHERE password_hash<>?1 OR expires_at<=unixepoch()",
            [token_key(&current)],
        )?;
        Ok(Self {
            hash: hash.into(),
            sessions: Mutex::new(HashMap::new()),
            browser: Mutex::new(browser),
            attempts: Mutex::new((Instant::now(), 0)),
            verification: Arc::new(Semaphore::new(1)),
        })
    }

    pub(super) fn valid(&self, token: &str) -> bool {
        if !valid_token(token) {
            return false;
        }
        let Ok(mut sessions) = self.sessions.lock() else {
            return false;
        };
        sessions.retain(|_, expiry| *expiry > Instant::now());
        sessions.contains_key(&token_key(token))
    }

    async fn verify_password(
        &self,
        password: String,
    ) -> Result<OwnedSemaphorePermit, ConnectError> {
        if password.len() > 256 {
            return Err(ConnectError::invalid_argument("password is too long"));
        }
        {
            let mut attempts = self
                .attempts
                .lock()
                .map_err(|_| ConnectError::internal("vault unavailable"))?;
            if attempts.0.elapsed() >= Duration::from_secs(60) {
                *attempts = (Instant::now(), 0);
            }
            if attempts.1 >= 10 {
                return Err(ConnectError::resource_exhausted(
                    "Too many unlock attempts. Try again in a minute.",
                ));
            }
            attempts.1 += 1;
        }
        let permit = self.verification.clone().try_acquire_owned().map_err(|_| {
            ConnectError::resource_exhausted("An unlock is already in progress. Try again shortly.")
        })?;
        let hash = {
            let db = self.browser.lock().map_err(|_| vault_unavailable())?;
            effective_password(&db, &self.hash).map_err(|_| vault_unavailable())?
        };
        tokio::task::spawn_blocking(move || {
            if PasswordHash::new(&hash)
                .is_ok_and(|hash| argon().verify_password(password.as_bytes(), &hash).is_ok())
            {
                Ok(permit)
            } else {
                Err(ConnectError::permission_denied("Incorrect vault password"))
            }
        })
        .await
        .map_err(|_| vault_unavailable())?
    }

    async fn change_password(
        self: &Arc<Self>,
        current: String,
        replacement: String,
    ) -> Result<(), ConnectError> {
        if !(12..=256).contains(&replacement.len()) {
            return Err(ConnectError::invalid_argument(
                "Use a vault password between 12 and 256 UTF-8 bytes",
            ));
        }
        let permit = self.verify_password(current).await?;
        let gate = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let hash = hash_password(&replacement).map_err(|_| vault_unavailable())?;
            let mut sessions = gate.sessions.lock().map_err(|_| vault_unavailable())?;
            let mut db = gate.browser.lock().map_err(|_| vault_unavailable())?;
            let tx = db.transaction().map_err(|_| vault_unavailable())?;
            tx.execute(
                "INSERT INTO vault_password (slot, bootstrap, hash) VALUES (1, ?1, ?2)
                 ON CONFLICT(slot) DO UPDATE SET bootstrap=excluded.bootstrap, hash=excluded.hash",
                params![token_key(&gate.hash), hash],
            )
            .map_err(|_| vault_unavailable())?;
            tx.execute("DELETE FROM browser_grants", [])
                .map_err(|_| vault_unavailable())?;
            tx.commit().map_err(|_| vault_unavailable())?;
            sessions.clear();
            Ok(())
        })
        .await
        .map_err(|_| vault_unavailable())?
    }

    async fn unlock(&self, password: String) -> Result<String, ConnectError> {
        let _permit = self.verify_password(password).await?;
        let token = new_token();
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| ConnectError::internal("vault unavailable"))?;
        sessions.retain(|_, expiry| *expiry > Instant::now());
        if sessions.len() >= 128 {
            return Err(ConnectError::resource_exhausted(
                "Too many unlocked sessions",
            ));
        }
        sessions.insert(
            token_key(&token),
            Instant::now() + Duration::from_secs(SESSION_SECONDS.into()),
        );
        Ok(token)
    }

    fn lock(&self, token: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(&token_key(token));
        }
    }

    pub(super) fn valid_browser(&self, grant: BrowserGrant) -> bool {
        self.browser.lock().is_ok_and(|db| {
            db.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM browser_grants
                 WHERE token=?1 AND principal=?2
                 AND (expires_at IS NULL OR expires_at>unixepoch()))",
            )
            .and_then(|mut query| {
                query.query_row(params![grant.token, grant.principal.key], |row| {
                    row.get::<_, bool>(0)
                })
            })
            .unwrap_or(false)
        })
    }

    fn unlock_browser(
        &self,
        principal: VaultPrincipal,
        previous: Option<BrowserGrant>,
    ) -> Result<String, ConnectError> {
        let token = new_token();
        let mut db = self.browser.lock().map_err(|_| vault_unavailable())?;
        let tx = db.transaction().map_err(|_| vault_unavailable())?;
        let hash = effective_password(&tx, &self.hash).map_err(|_| vault_unavailable())?;
        tx.execute(
            "DELETE FROM browser_grants WHERE expires_at<=unixepoch() OR (token=?1 AND principal=?2)",
            params![previous.map(|grant| grant.token), principal.key],
        )
        .map_err(|_| vault_unavailable())?;
        let inserted = tx
            .execute(
                "INSERT INTO browser_grants(token, principal, password_hash, expires_at)
                 SELECT ?1,?2,?3,?4 WHERE (SELECT count(*) FROM browser_grants)<?5",
                params![
                    token_key(&token),
                    principal.key,
                    token_key(&hash),
                    principal.expires_at,
                    MAX_BROWSER_GRANTS,
                ],
            )
            .map_err(|_| vault_unavailable())?;
        tx.commit().map_err(|_| vault_unavailable())?;
        if inserted == 0 {
            return Err(ConnectError::resource_exhausted(
                "Too many unlocked sessions",
            ));
        }
        Ok(token)
    }

    fn lock_browser(&self, grant: BrowserGrant) -> Result<(), ConnectError> {
        self.browser
            .lock()
            .map_err(|_| vault_unavailable())?
            .execute(
                "DELETE FROM browser_grants WHERE token=?1 AND principal=?2",
                params![grant.token, grant.principal.key],
            )
            .map_err(|_| vault_unavailable())?;
        Ok(())
    }

    pub(super) fn revoke_principal(&self, principal: VaultPrincipal) -> Result<(), ConnectError> {
        self.browser
            .lock()
            .map_err(|_| vault_unavailable())?
            .execute(
                "DELETE FROM browser_grants WHERE principal=?1",
                [principal.key],
            )
            .map_err(|_| vault_unavailable())?;
        Ok(())
    }
}

fn open_browser_grants(state: &Path) -> Result<Connection, BoxError> {
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(state)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error.into());
    }
    let metadata = fs::symlink_metadata(state)?;
    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
        return Err(invalid("vault state must be stored in a private directory").into());
    }
    let path = state.join("vault-sessions.sqlite3");
    if let Err(error) = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error.into());
    }
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.is_file() || metadata.mode() & 0o077 != 0 || metadata.nlink() != 1 {
        return Err(invalid("vault session database must be a private regular file").into());
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch(
        "PRAGMA synchronous=FULL;
         CREATE TABLE IF NOT EXISTS browser_grants (
           token BLOB PRIMARY KEY,
           principal BLOB NOT NULL,
           password_hash BLOB NOT NULL,
           expires_at INTEGER
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS vault_password (
           slot INTEGER PRIMARY KEY CHECK (slot=1),
           bootstrap BLOB NOT NULL,
           hash TEXT NOT NULL
         );",
    )?;
    Ok(db)
}

fn effective_password(db: &Connection, bootstrap: &str) -> rusqlite::Result<String> {
    Ok(db
        .query_row(
            "SELECT hash FROM vault_password WHERE slot=1 AND bootstrap=?1",
            [token_key(bootstrap)],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_else(|| bootstrap.to_owned()))
}

fn vault_unavailable() -> ConnectError {
    ConnectError::internal("vault unavailable")
}

fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn token_key(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}
pub(super) fn vault_token(headers: &HeaderMap) -> Option<&str> {
    let mut tokens = headers.get_all(SESSION_HEADER).iter();
    let token = tokens.next()?.to_str().ok()?;
    (token.len() == 64 && tokens.next().is_none()).then_some(token)
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::other(message)
}
fn argon() -> Argon2<'static> {
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65_536, 3, 1, Some(32)).expect("fixed Argon2 parameters"),
    )
}

pub(super) fn hash_password(password: &str) -> io::Result<String> {
    if password.chars().count() < 12
        || password.len() > 256
        || password.chars().any(char::is_control)
    {
        return Err(invalid(
            "password must contain at least 12 characters, at most 256 UTF-8 bytes, and no control characters",
        ));
    }
    let mut random = Vec::from(Uuid::new_v4().as_bytes().as_slice());
    random.extend_from_slice(Uuid::new_v4().as_bytes());
    let salt = SaltString::encode_b64(&random).map_err(|_| invalid("could not generate salt"))?;
    argon()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| invalid("could not hash password"))
}

struct Registry {
    workspaces: Vec<Workspace>,
    gate: Option<Arc<Gate>>,
}

pub(super) fn router(web: &Path, data: &Path, config: WorkspaceConfig) -> Result<Router, BoxError> {
    router_and_gate(web, data, config).map(|(router, _)| router)
}

pub(super) fn router_and_gate(
    web: &Path,
    data: &Path,
    config: WorkspaceConfig,
) -> Result<(Router, Option<Arc<Gate>>), BoxError> {
    let roots = config.roots(data)?;
    for setting in ["ARCDOS_AI_TOKEN_FILE", "ARCDOS_EXTRACT_TOKEN_FILE"] {
        if let Some(path) = std::env::var_os(setting)
            && PathBuf::from(path)
                .canonicalize()
                .is_ok_and(|path| roots.iter().any(|root| path.starts_with(root)))
        {
            return Err(invalid("worker credentials must be outside all storage roots").into());
        }
    }
    let gate = match &config.password_hash_file {
        Some(path) => {
            let canonical = path.canonicalize()?;
            if roots.iter().any(|root| canonical.starts_with(root)) {
                return Err(invalid("password hash must be outside all storage roots").into());
            }
            if fs::metadata(&canonical)?.permissions().mode() & 0o037 != 0 {
                return Err(invalid(
                    "password hash file must not be writable by its group or accessible to others",
                )
                .into());
            }
            Some(Arc::new(Gate::new(
                auth::read_secret(web, data, path, 40, 512)?,
                &roots[0].join("state"),
            )?))
        }
        None => None,
    };
    let default = files::open_workspace(web, &roots[0], gate.clone())?;
    let mut routes = default.router;
    let mut workspaces = vec![Workspace {
        id: default.id,
        name: "My files".into(),
        default: true,
        storage: default.storage,
    }];
    if config.workspaces.iter().any(|mount| mount.secure) {
        tracing::warn!(
            "Legacy vault storage is no longer served. See docs/deployment/workspaces.md for migration"
        );
    }
    for (index, mount) in config
        .workspaces
        .into_iter()
        .filter(|mount| !mount.secure)
        .enumerate()
    {
        let opened = files::open_workspace(web, &roots[index + 1], gate.clone())?;
        if workspaces.iter().any(|workspace| workspace.id == opened.id) {
            return Err(invalid("workspace catalogs must have distinct root identities").into());
        }
        routes = routes.nest(&format!("/_workspaces/{}", opened.id), opened.router);
        workspaces.push(Workspace {
            id: opened.id,
            name: mount.name,
            default: false,
            storage: opened.storage,
        });
    }
    let registry = Arc::new(Registry {
        workspaces,
        gate: gate.clone(),
    });
    let procedures = [
        service::WORKSPACE_SERVICE_LIST_WORKSPACES_SPEC.procedure,
        service::WORKSPACE_SERVICE_UNLOCK_WORKSPACE_SPEC.procedure,
        service::WORKSPACE_SERVICE_LOCK_WORKSPACE_SPEC.procedure,
        service::WORKSPACE_SERVICE_CHANGE_VAULT_PASSWORD_SPEC.procedure,
    ];
    let connect = service::WorkspaceServiceExt::register(registry, connectrpc::Router::new());
    let limits = Limits::default()
        .with_max_request_body_size(8192)
        .with_max_message_size(32768)
        .with_element_memory_limit(65536);
    let connect = procedures
        .iter()
        .fold(connect, |router, procedure| {
            router.with_route_limits(procedure, limits)
        })
        .into_axum_service();
    let routes = procedures.iter().fold(routes, |router, procedure| {
        router.route_service(procedure, connect.clone())
    });
    Ok((routes, gate))
}

#[allow(refining_impl_trait)]
impl service::WorkspaceService for Registry {
    async fn list_workspaces(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, pb::ListWorkspacesRequest>,
    ) -> ServiceResult<pb::ListWorkspacesResponse> {
        Response::ok(pb::ListWorkspacesResponse {
            workspaces: self.workspaces.iter().map(Workspace::message).collect(),
            secure_workspace_enabled: self.gate.is_some(),
            vault_unlocked: self
                .gate
                .as_ref()
                .zip(browser_grant(&ctx))
                .is_some_and(|(gate, grant)| gate.valid_browser(grant)),
            ..Default::default()
        })
    }
    async fn unlock_workspace(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::UnlockWorkspaceRequest>,
    ) -> ServiceResult<pb::UnlockWorkspaceResponse> {
        let gate = self
            .gate
            .as_ref()
            .ok_or_else(|| ConnectError::not_found("vault is not configured"))?;
        if request.browser_session {
            let principal = ctx
                .extensions()
                .get::<VaultPrincipal>()
                .copied()
                .ok_or_else(|| ConnectError::unauthenticated("browser sign-in required"))?;
            let permit = gate.verify_password(request.password.to_owned()).await?;
            let gate = gate.clone();
            let previous = browser_grant(&ctx);
            let token = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                gate.unlock_browser(principal, previous)
            })
            .await
            .map_err(|_| vault_unavailable())??;
            return Ok(Response::new(pb::UnlockWorkspaceResponse::default())
                .with_header(SET_COOKIE, browser_vault_cookie(&token)));
        }
        let token = gate.unlock(request.password.to_owned()).await?;
        Response::ok(pb::UnlockWorkspaceResponse {
            session_token: token,
            expires_in_seconds: SESSION_SECONDS,
            ..Default::default()
        })
    }
    async fn change_vault_password(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::ChangeVaultPasswordRequest>,
    ) -> ServiceResult<pb::ChangeVaultPasswordResponse> {
        if ctx.extensions().get::<VaultPrincipal>().is_none() {
            return Err(ConnectError::permission_denied("browser sign-in required"));
        }
        let gate = self
            .gate
            .as_ref()
            .ok_or_else(|| ConnectError::not_found("vault is not configured"))?;
        gate.change_password(
            request.current_password.to_owned(),
            request.new_password.to_owned(),
        )
        .await?;
        Ok(Response::new(pb::ChangeVaultPasswordResponse::default())
            .with_header(SET_COOKIE, expire_vault_cookie()))
    }

    async fn lock_workspace(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::LockWorkspaceRequest>,
    ) -> ServiceResult<pb::LockWorkspaceResponse> {
        if request.session_token.len() > 64 {
            return Err(ConnectError::invalid_argument("invalid session token"));
        }
        if request.session_token.is_empty() {
            if let Some((gate, grant)) = self.gate.clone().zip(browser_grant(&ctx)) {
                tokio::task::spawn_blocking(move || gate.lock_browser(grant))
                    .await
                    .map_err(|_| vault_unavailable())??;
            }
            return Ok(Response::new(pb::LockWorkspaceResponse::default())
                .with_header(SET_COOKIE, expire_vault_cookie()));
        }
        if let Some(gate) = &self.gate {
            gate.lock(request.session_token);
        }
        Response::ok(pb::LockWorkspaceResponse::default())
    }
}

fn browser_grant(ctx: &RequestContext) -> Option<BrowserGrant> {
    BrowserGrant::from_headers(
        ctx.headers(),
        ctx.extensions().get::<VaultPrincipal>().copied(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workspace_management_remains_behind_primary_authentication() {
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        let fixture = tempfile::tempdir().unwrap();
        let app = auth::router(
            router(
                &fixture.path().join("web"),
                fixture.path(),
                WorkspaceConfig::default(),
            )
            .unwrap(),
            auth::Access::Development(
                Sha256::digest(b"synthetic-development-token-for-tests").into(),
            ),
        );
        for method in ["ListWorkspaces", "UnlockWorkspace", "LockWorkspace"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/arcdos.files.v1.WorkspaceService/{method}"))
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method}");
        }
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/arcdos.files.v1.WorkspaceService/ListWorkspaces")
                    .header("content-type", "application/json")
                    .header(
                        "authorization",
                        "Bearer synthetic-development-token-for-tests",
                    )
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn expiry_revocation_and_bounded_unlock_verification_fail_closed() {
        let fixture = tempfile::tempdir().unwrap();
        let state = fixture.path().join("state");
        let password = "synthetic-password-for-gate-tests";
        let hash = hash_password(password).unwrap();
        assert!(Gate::new(hash.replace("m=65536", "m=262144"), &state).is_err());
        let gate = Gate::new(hash, &state).unwrap();
        let token = gate.unlock(password.into()).await.unwrap();
        assert!(gate.valid(&token));
        gate.sessions
            .lock()
            .unwrap()
            .insert(token_key(&token), Instant::now() - Duration::from_secs(1));
        assert!(!gate.valid(&token));
        assert!(!gate.valid("arbitrary-token"));
        *gate.attempts.lock().unwrap() = (Instant::now(), 10);
        assert!(gate.unlock(password.into()).await.is_err());
        *gate.attempts.lock().unwrap() = (Instant::now(), 0);
        let _permit = gate.verification.clone().acquire_owned().await.unwrap();
        assert!(gate.unlock(password.into()).await.is_err());
        assert!(gate.sessions.lock().unwrap().is_empty());
    }

    #[test]
    fn browser_grants_survive_reopen_and_follow_authentication_and_password() {
        let fixture = tempfile::tempdir().unwrap();
        let state = fixture.path().join("state");
        let password = "synthetic-password-for-browser-grants";
        let hash = hash_password(password).unwrap();
        let principal = VaultPrincipal::new("oidc-browser", "test-session-one");
        let other = VaultPrincipal::new("oidc-browser", "test-session-two");
        let make_grant = |token: &str, principal| BrowserGrant {
            token: token_key(token),
            principal,
        };
        let gate = Gate::new(hash.clone(), &state).unwrap();
        let token = gate.unlock_browser(principal, None).unwrap();
        let grant = make_grant(&token, principal);
        assert!(gate.valid_browser(grant));
        assert!(!gate.valid_browser(make_grant(&token, other)));
        assert!(!gate.valid(&token));
        drop(gate);

        let gate = Gate::new(hash.clone(), &state).unwrap();
        assert!(gate.valid_browser(grant));
        let renewed_token = gate.unlock_browser(principal, Some(grant)).unwrap();
        let renewed = make_grant(&renewed_token, principal);
        assert!(!gate.valid_browser(grant));
        assert!(gate.valid_browser(renewed));
        gate.revoke_principal(principal).unwrap();
        assert!(!gate.valid_browser(renewed));

        let expired_principal = principal.with_expiry(1);
        let expired = gate.unlock_browser(expired_principal, None).unwrap();
        assert!(!gate.valid_browser(make_grant(&expired, expired_principal)));
        let token = gate.unlock_browser(other, None).unwrap();
        let grant = make_grant(&token, other);
        drop(gate);
        let changed = Gate::new(hash_password(password).unwrap(), &state).unwrap();
        assert!(!changed.valid_browser(grant));
        drop(changed);
        assert!(!Gate::new(hash, &state).unwrap().valid_browser(grant));
    }
}
