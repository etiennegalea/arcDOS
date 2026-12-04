use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    os::unix::fs::PermissionsExt,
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
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    middleware::{self, Next},
    response::Response as HttpResponse,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use connectrpc::{ConnectError, Limits, RequestContext, Response, ServiceRequest, ServiceResult};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{BoxError, auth, files};

const SESSION_SECONDS: u32 = 900;
const SESSION_HEADER: &str = "x-arcdos-workspace-token";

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
            return Err(invalid(
                "configure at most 15 additional workspaces and one secure workspace",
            ));
        }
        let mut roots = vec![data.canonicalize()?];
        for mount in &self.workspaces {
            if mount.name.trim().is_empty()
                || mount.name.len() > 100
                || mount.name.chars().any(char::is_control)
            {
                return Err(invalid("workspace name is invalid"));
            }
            let path = mount.data_dir.canonicalize()?;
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
        if self.password_hash_file.is_some() != self.workspaces.iter().any(|mount| mount.secure) {
            return Err(invalid("a secure workspace requires a password hash file"));
        }
        Ok(roots)
    }
}

struct Workspace {
    id: String,
    name: String,
    secure: bool,
    default: bool,
    storage: Arc<Root>,
}

impl Workspace {
    fn message(&self) -> pb::Workspace {
        let usage = self.storage.storage_usage().ok();
        pb::Workspace {
            workspace_id: self.id.clone(),
            name: self.name.clone(),
            secure: self.secure,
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

struct Gate {
    hash: Arc<str>,
    sessions: Mutex<HashMap<[u8; 32], Instant>>,
    attempts: Mutex<(Instant, usize)>,
    verification: Arc<Semaphore>,
}

impl Gate {
    fn new(hash: String) -> io::Result<Self> {
        let parsed =
            PasswordHash::new(&hash).map_err(|_| invalid("invalid workspace password hash"))?;
        if parsed.algorithm.as_str() != "argon2id"
            || parsed.version != Some(19)
            || parsed.params.get_decimal("m") != Some(65_536)
            || parsed.params.get_decimal("t") != Some(3)
            || parsed.params.get_decimal("p") != Some(1)
            || parsed.hash.is_none_or(|value| value.len() != 32)
        {
            return Err(invalid(
                "use hash-workspace-password to generate the password hash",
            ));
        }
        Ok(Self {
            hash: hash.into(),
            sessions: Mutex::new(HashMap::new()),
            attempts: Mutex::new((Instant::now(), 0)),
            verification: Arc::new(Semaphore::new(1)),
        })
    }

    fn valid(&self, token: &str) -> bool {
        if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return false;
        }
        let Ok(mut sessions) = self.sessions.lock() else {
            return false;
        };
        sessions.retain(|_, expiry| *expiry > Instant::now());
        sessions.contains_key(&token_key(token))
    }

    async fn unlock(&self, password: String) -> Result<String, ConnectError> {
        if password.len() > 256 {
            return Err(ConnectError::invalid_argument("password is too long"));
        }
        {
            let mut attempts = self
                .attempts
                .lock()
                .map_err(|_| ConnectError::internal("workspace unavailable"))?;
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
        let hash = self.hash.clone();
        let verified = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            PasswordHash::new(&hash)
                .is_ok_and(|hash| argon().verify_password(password.as_bytes(), &hash).is_ok())
        })
        .await
        .map_err(|_| ConnectError::internal("workspace unavailable"))?;
        if !verified {
            return Err(ConnectError::permission_denied(
                "Incorrect workspace password",
            ));
        }
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| ConnectError::internal("workspace unavailable"))?;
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
}

fn token_key(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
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
            Some(Arc::new(Gate::new(auth::read_secret(
                web, data, path, 40, 512,
            )?)?))
        }
        None => None,
    };
    let default = files::open_workspace(web, data, false)?;
    let mut routes = default.router;
    let mut workspaces = vec![Workspace {
        id: default.id,
        name: "My files".into(),
        secure: false,
        default: true,
        storage: default.storage,
    }];
    for (index, mount) in config.workspaces.into_iter().enumerate() {
        let opened = files::open_workspace(web, &roots[index + 1], mount.secure)?;
        if workspaces.iter().any(|workspace| workspace.id == opened.id) {
            return Err(invalid("workspace catalogs must have distinct root identities").into());
        }
        let files = if mount.secure {
            opened.router.route_layer(middleware::from_fn_with_state(
                gate.clone().expect("validated secure workspace"),
                protect,
            ))
        } else {
            opened.router
        };
        routes = routes.nest(&format!("/_workspaces/{}", opened.id), files);
        workspaces.push(Workspace {
            id: opened.id,
            name: mount.name,
            secure: mount.secure,
            default: false,
            storage: opened.storage,
        });
    }
    let registry = Arc::new(Registry { workspaces, gate });
    let procedures = [
        service::WORKSPACE_SERVICE_LIST_WORKSPACES_SPEC.procedure,
        service::WORKSPACE_SERVICE_UNLOCK_WORKSPACE_SPEC.procedure,
        service::WORKSPACE_SERVICE_LOCK_WORKSPACE_SPEC.procedure,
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
    Ok(procedures.iter().fold(routes, |router, procedure| {
        router.route_service(procedure, connect.clone())
    }))
}

async fn protect(State(gate): State<Arc<Gate>>, request: Request, next: Next) -> HttpResponse {
    let mut tokens = request.headers().get_all(SESSION_HEADER).iter();
    let token = tokens.next().and_then(|value| value.to_str().ok());
    if token.is_some_and(|token| gate.valid(token)) && tokens.next().is_none() {
        next.run(request).await
    } else {
        ConnectError::unauthenticated("Secure workspace is locked")
            .into_http_response(request.headers())
            .map(Body::new)
    }
}

#[allow(refining_impl_trait)]
impl service::WorkspaceService for Registry {
    async fn list_workspaces(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::ListWorkspacesRequest>,
    ) -> ServiceResult<pb::ListWorkspacesResponse> {
        Response::ok(pb::ListWorkspacesResponse {
            workspaces: self
                .workspaces
                .iter()
                .filter(|space| {
                    !space.secure
                        || self
                            .gate
                            .as_ref()
                            .is_some_and(|gate| gate.valid(request.secure_session_token))
                })
                .map(Workspace::message)
                .collect(),
            secure_workspace_enabled: self.gate.is_some(),
            ..Default::default()
        })
    }
    async fn unlock_workspace(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::UnlockWorkspaceRequest>,
    ) -> ServiceResult<pb::UnlockWorkspaceResponse> {
        let gate = self
            .gate
            .as_ref()
            .ok_or_else(|| ConnectError::not_found("secure workspace is not configured"))?;
        let token = gate.unlock(request.password.to_owned()).await?;
        Response::ok(pb::UnlockWorkspaceResponse {
            workspace: self
                .workspaces
                .iter()
                .find(|space| space.secure)
                .map(Workspace::message)
                .into(),
            session_token: token,
            expires_in_seconds: SESSION_SECONDS,
            ..Default::default()
        })
    }
    async fn lock_workspace(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::LockWorkspaceRequest>,
    ) -> ServiceResult<pb::LockWorkspaceResponse> {
        if request.session_token.len() > 64 {
            return Err(ConnectError::invalid_argument("invalid session token"));
        }
        if let Some(gate) = &self.gate {
            gate.lock(request.session_token);
        }
        Response::ok(pb::LockWorkspaceResponse::default())
    }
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
        let password = "synthetic-password-for-gate-tests";
        let hash = hash_password(password).unwrap();
        assert!(Gate::new(hash.replace("m=65536", "m=262144")).is_err());
        let gate = Gate::new(hash).unwrap();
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
}
