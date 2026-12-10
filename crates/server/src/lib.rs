//! The ArcDOS HTTP application shared by the server binary and integration tests.

use std::{path::Path, sync::Arc};

use arcdos_protocol::{
    connect::arcdos::account::v1::{HEALTH_SERVICE_CHECK_SPEC, HealthService},
    proto::arcdos::account::v1::{CheckRequest, CheckResponse},
};
use connectrpc::{Limits, RequestContext, Response, ServiceRequest, ServiceResult};
use tower_http::services::{ServeDir, ServeFile};

#[cfg(target_os = "linux")]
mod auth;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
mod oidc;
#[cfg(target_os = "linux")]
mod workspaces;

#[cfg(target_os = "linux")]
pub use workspaces::{WorkspaceConfig, WorkspaceMount};

#[cfg(target_os = "linux")]
fn configured_files(web: &Path, data: &Path) -> Result<axum::Router, BoxError> {
    workspaces::router(web, data, WorkspaceConfig::configured(web, data)?)
}

/// Hash a preset workspace password without storing or logging the plaintext.
#[cfg(target_os = "linux")]
pub fn hash_workspace_password(password: &str) -> std::io::Result<String> {
    workspaces::hash_password(password)
}

/// Explicit workspace configuration for embedders and synthetic integration tests.
#[cfg(target_os = "linux")]
pub fn app_without_auth_with_workspaces(
    web: &Path,
    data: &Path,
    config: WorkspaceConfig,
) -> Result<axum::Router, BoxError> {
    Ok(base_app(web).merge(auth::router(
        workspaces::router(web, data, config)?,
        auth::Access::Disabled,
    )))
}

#[cfg(target_os = "linux")]
pub use auth::CloudflareConfig;
#[cfg(all(target_os = "linux", feature = "authentik"))]
pub use oidc::KeycloakConfig as AuthentikConfig;
#[cfg(target_os = "linux")]
pub use oidc::{KeycloakConfig, MfaSecretFiles};

#[cfg(target_os = "linux")]
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Clear derived search rows and persist jobs to rebuild them on the next startup.
#[cfg(target_os = "linux")]
pub fn rebuild_search(data_dir: &Path) -> Result<(), BoxError> {
    Ok(files::rebuild_search(data_dir)?)
}

/// Enable the Linux file and transfer routes with a separate local development token.
#[cfg(target_os = "linux")]
pub fn app_with_files(
    web_dir: &Path,
    data_dir: &Path,
    token_file: &Path,
) -> Result<axum::Router, BoxError> {
    let access = auth::Access::development(web_dir, data_dir, token_file)?;
    let config = WorkspaceConfig::configured(web_dir, data_dir)?;
    let token_path = token_file.canonicalize()?;
    if config
        .roots(data_dir)?
        .iter()
        .any(|root| token_path.starts_with(root))
    {
        return Err(
            std::io::Error::other("development token must be outside all storage roots").into(),
        );
    }
    Ok(base_app(web_dir).merge(auth::router(
        workspaces::router(web_dir, data_dir, config)?,
        access,
    )))
}

/// Enable OIDC sign-in and protect every configured workspace with Keycloak.
#[cfg(target_os = "linux")]
pub async fn app_with_keycloak(
    web_dir: &Path,
    data_dir: &Path,
    config: KeycloakConfig,
) -> Result<axum::Router, BoxError> {
    app_with_oidc(web_dir, data_dir, config, true).await
}

/// Retain the former Authentik adapter for integration tests.
#[cfg(all(target_os = "linux", feature = "authentik"))]
pub async fn app_with_authentik(
    web_dir: &Path,
    data_dir: &Path,
    config: AuthentikConfig,
) -> Result<axum::Router, BoxError> {
    app_with_oidc(web_dir, data_dir, config, false).await
}

#[cfg(target_os = "linux")]
async fn app_with_oidc(
    web_dir: &Path,
    data_dir: &Path,
    config: KeycloakConfig,
    keycloak: bool,
) -> Result<axum::Router, BoxError> {
    let workspaces = WorkspaceConfig::configured(web_dir, data_dir)?;
    let (provider, signer) = config
        .discover(web_dir, data_dir, &workspaces, keycloak)
        .await?;
    let (files, vault) = workspaces::router_and_gate(web_dir, data_dir, workspaces)?;
    let access = oidc::OidcAccess::open(provider, data_dir, keycloak, signer, vault)?;
    Ok(base_app(web_dir).merge(oidc::router(files, access)))
}

/// Enable file operations without identity checks for explicitly configured testing.
#[cfg(target_os = "linux")]
pub fn app_without_auth(web_dir: &Path, data_dir: &Path) -> Result<axum::Router, BoxError> {
    tracing::warn!(
        "Authentication is disabled: anyone who can reach ArcDOS can change shared files"
    );
    Ok(base_app(web_dir).merge(auth::router(
        configured_files(web_dir, data_dir)?,
        auth::Access::Disabled,
    )))
}

/// Enable file operations using Cloudflare Access signed application tokens.
#[cfg(target_os = "linux")]
pub async fn app_with_cloudflare(
    web_dir: &Path,
    data_dir: &Path,
    config: CloudflareConfig,
) -> Result<axum::Router, BoxError> {
    let verifier = arcdos_auth::cloudflare::Verifier::discover(config).await?;
    Ok(base_app(web_dir).merge(auth::router(
        configured_files(web_dir, data_dir)?,
        auth::Access::Cloudflare(Arc::new(verifier)),
    )))
}

/// Mount the Connect API and serve the static SvelteKit build from the same origin.
pub fn app(web_dir: &Path) -> axum::Router {
    base_app(web_dir).route(
        "/auth/session",
        axum::routing::get(|| async {
            (
                [
                    (axum::http::header::CONTENT_TYPE, "application/json"),
                    (axum::http::header::CACHE_CONTROL, "no-store"),
                ],
                r#"{"mode":"disabled"}"#,
            )
        }),
    )
}

fn base_app(web_dir: &Path) -> axum::Router {
    let procedure = HEALTH_SERVICE_CHECK_SPEC.procedure;
    let health_limits = Limits::default()
        .with_max_request_body_size(4096)
        .with_max_message_size(4096)
        .with_element_memory_limit(16384);
    let connect = connectrpc::Router::new()
        .add_service(Arc::new(Health))
        .with_route_limits(procedure, health_limits)
        .into_axum_service();

    axum::Router::new()
        .route_service(procedure, connect)
        .route(
            "/",
            axum::routing::get(|| async { axum::response::Redirect::temporary("/files") }),
        )
        .route_service("/files/{*folder}", ServeFile::new(web_dir.join("200.html")))
        .fallback_service(ServeDir::new(web_dir))
}

struct Health;

#[allow(refining_impl_trait)]
impl HealthService for Health {
    async fn check(
        &self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, CheckRequest>,
    ) -> ServiceResult<CheckResponse> {
        Response::ok(CheckResponse {
            ready: true,
            ..Default::default()
        })
    }
}
