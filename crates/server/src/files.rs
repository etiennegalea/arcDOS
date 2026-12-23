mod ai_client;
mod captions;
mod capture_date;
mod catalog;
mod extract_client;
mod faces;
mod http;
mod index;
mod live_transfers;
mod observer;
mod processing;
mod progress;
mod rpc;
mod semantic;
mod store;
#[cfg(test)]
mod tests;
mod thumbnail;

use std::{
    io,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use arcdos_transfers::{TransferError, Upload, Uploads};
use axum::{
    Router,
    http::{Extensions, HeaderMap, StatusCode},
};
use connectrpc::RequestContext;
use store::Store;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::workspaces::{BrowserGrant, Gate, SESSION_HEADER, VaultPrincipal, vault_token};

pub(super) type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("entry does not exist")]
    NotFound,
    #[error("destination already exists")]
    Exists,
    #[error("file replacement requires confirmation")]
    ReplacementRequired(Vec<(String, String)>),
    #[error("revision or page token is stale")]
    Stale,
    #[error("{0}")]
    Conflict(&'static str),
    #[error("storage access denied")]
    Forbidden,
    #[error("vault is locked")]
    VaultLocked,
    #[error("storage is full")]
    Exhausted,
    #[error("persistent state is inconsistent")]
    Inconsistent,
    #[error(transparent)]
    Storage(io::Error),
    #[error(transparent)]
    Catalog(#[from] rusqlite::Error),
    #[error(transparent)]
    Serialization(#[from] serde_json::Error),
}

impl Error {
    fn status(&self) -> StatusCode {
        match self {
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Exists | Self::ReplacementRequired(_) | Self::Stale | Self::Conflict(_) => {
                StatusCode::CONFLICT
            }
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::VaultLocked => StatusCode::UNAUTHORIZED,
            Self::Exhausted => StatusCode::INSUFFICIENT_STORAGE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn message(&self) -> &'static str {
        match self {
            Self::Invalid(message) | Self::Conflict(message) => message,
            Self::NotFound => "entry does not exist",
            Self::Exists => "destination already exists",
            Self::ReplacementRequired(_) => "file replacement requires confirmation",
            Self::Stale => "revision or page token is stale",
            Self::Forbidden => "storage access denied",
            Self::VaultLocked => "vault is locked",
            Self::Exhausted => "storage is full",
            _ => "storage operation failed",
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        use io::ErrorKind::*;
        match error.kind() {
            InvalidInput => Self::Invalid("invalid filesystem input"),
            NotFound | NotADirectory => Self::NotFound,
            AlreadyExists => Self::Exists,
            PermissionDenied => Self::Forbidden,
            WouldBlock => Self::Stale,
            CrossesDevices => Self::Conflict("cross-filesystem moves are unavailable"),
            StorageFull | QuotaExceeded | FileTooLarge => Self::Exhausted,
            _ => Self::Storage(error),
        }
    }
}

impl From<TransferError> for Error {
    fn from(error: TransferError) -> Self {
        match error {
            TransferError::NotFound => Self::NotFound,
            TransferError::Busy => Self::Conflict("upload is busy"),
            TransferError::Offset { .. } => Self::Conflict("upload offset is stale"),
            TransferError::InvalidLength => Self::Invalid("invalid upload length"),
            TransferError::InvalidTarget => Self::Invalid("invalid upload destination"),
            TransferError::Incomplete => Self::Conflict("upload is incomplete"),
            TransferError::Checksum => Self::Invalid("upload checksum mismatch"),
            TransferError::Conflict => Self::Conflict("upload state conflicts with this operation"),
            TransferError::Corrupt => Self::Inconsistent,
            TransferError::Io(error) => error.into(),
        }
    }
}

pub(super) struct FileApi {
    store: Arc<Mutex<Store>>,
    uploads: Uploads,
    thumbnail_workers: Arc<tokio::sync::Semaphore>,
    thumbnail_cache: Mutex<thumbnail::Cache>,
    live_transfers: live_transfers::LiveTransfers,
    vault: Option<Arc<Gate>>,
    semantic: Option<semantic::SemanticIndex>,
    image_semantic: Option<semantic::SemanticIndex>,
    indexing: progress::IndexingProgress,
    _observer: observer::Observer,
    _faces: Option<faces::FaceScanner>,
    _captions: Option<captions::CaptionScanner>,
}

#[derive(Clone)]
enum VaultAccess {
    Locked,
    Token(Arc<Gate>, String),
    Browser(Arc<Gate>, BrowserGrant),
    Invalid,
}

impl VaultAccess {
    fn unlocked(&self) -> bool {
        match self {
            Self::Token(gate, token) => gate.valid(token),
            Self::Browser(gate, grant) => gate.valid_browser(*grant),
            Self::Locked | Self::Invalid => false,
        }
    }

    fn validate(&self) -> Result<bool> {
        match self {
            Self::Locked => Ok(false),
            _ if self.unlocked() => Ok(true),
            _ => Err(Error::VaultLocked),
        }
    }
}

impl FileApi {
    fn vault_access(&self, headers: &HeaderMap, extensions: &Extensions) -> VaultAccess {
        if headers.contains_key(SESSION_HEADER) {
            return self
                .vault
                .as_ref()
                .zip(vault_token(headers))
                .map_or(VaultAccess::Invalid, |(gate, token)| {
                    VaultAccess::Token(gate.clone(), token.to_owned())
                });
        }
        let principal = extensions.get::<VaultPrincipal>().copied();
        if let Some((gate, grant)) = self
            .vault
            .as_ref()
            .zip(BrowserGrant::from_headers(headers, principal))
            && gate.valid_browser(grant)
        {
            // Stale cookies see the locked view. If a valid cookie is revoked mid-request,
            // validate will reject the operation rather than return an unlocked response.
            return VaultAccess::Browser(gate.clone(), grant);
        }
        VaultAccess::Locked
    }

    fn rpc_vault_access(&self, ctx: &RequestContext) -> VaultAccess {
        self.vault_access(ctx.headers(), ctx.extensions())
    }

    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.store.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            store.recover()?;
            operation(&store)
        })
        .await
        .map_err(|_| Error::Inconsistent)?
    }

    async fn run_visible<T: Send + 'static>(
        &self,
        ctx: &RequestContext,
        operation: impl FnOnce(&Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.run_with_access(self.rpc_vault_access(ctx), operation)
            .await
    }

    async fn run_with_access<T: Send + 'static>(
        &self,
        access: VaultAccess,
        operation: impl FnOnce(&Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.run(move |store| store.with_vault_access(access.validate()?, operation))
            .await
    }

    async fn authorized_upload(&self, id: Uuid, access: VaultAccess) -> Result<Upload> {
        access.validate()?;
        let upload = self.uploads.status(id).await?;
        let target = upload.target.clone();
        self.run_with_access(access, move |store| store.authorize_upload_target(&target))
            .await?;
        Ok(upload)
    }
}

pub(super) struct OpenedWorkspace {
    pub router: Router,
    pub id: String,
    pub storage: Arc<arcdos_filesystem::Root>,
}

pub(super) fn open_workspace(
    web_dir: &Path,
    data: &Path,
    vault: Option<Arc<Gate>>,
) -> Result<OpenedWorkspace> {
    let worker = ai_client::AiClient::configured(web_dir, data).unwrap_or_else(|error| {
        tracing::warn!(%error, "Local AI disabled");
        None
    });
    build_workspace(web_dir, data, worker, vault)
}

#[cfg(test)]
fn router_with_worker(
    web_dir: &Path,
    data: &Path,
    worker: Option<ai_client::AiClient>,
) -> Result<Router> {
    build_workspace(web_dir, data, worker, None).map(|workspace| workspace.router)
}

fn build_workspace(
    web_dir: &Path,
    data: &Path,
    worker: Option<ai_client::AiClient>,
    vault: Option<Arc<Gate>>,
) -> Result<OpenedWorkspace> {
    let data_root = data.canonicalize()?;
    if let Ok(web) = web_dir.canonicalize()
        && (web.starts_with(&data_root) || data_root.starts_with(&web))
    {
        return Err(Error::Invalid(
            "web assets and data directories must be separate",
        ));
    }
    let opened = Store::open(&data_root)?;
    let id = opened.get("")?.id;
    let files = opened.files_root();
    let storage = Arc::new(arcdos_filesystem::Root::open(&data_root)?);
    let store = Arc::new(Mutex::new(opened));
    let uploads = Uploads::open(&data_root.join("state/transfers"))?;
    let extractor =
        extract_client::ExtractClient::configured(web_dir, data).unwrap_or_else(|error| {
            tracing::warn!(%error, "Document extraction disabled");
            None
        });
    let indexing = progress::IndexingProgress::new();
    let observer = observer::Observer::start(
        data_root.join("files"),
        store.clone(),
        extractor,
        indexing.clone(),
    )?;
    let api = Arc::new(FileApi {
        _captions: worker.clone().map(|worker| {
            captions::CaptionScanner::start(&data_root, files.clone(), worker, indexing.clone())
        }),
        _faces: worker.clone().map(|worker| {
            faces::FaceScanner::start(files.clone(), store.clone(), worker, indexing.clone())
        }),
        store,
        uploads,
        thumbnail_workers: Arc::new(tokio::sync::Semaphore::new(2)),
        thumbnail_cache: Mutex::new(thumbnail::Cache::default()),
        live_transfers: Default::default(),
        vault,
        semantic: worker.clone().map(|worker| {
            semantic::SemanticIndex::start(
                &data_root,
                files.clone(),
                worker,
                semantic::EmbeddingKind::Text,
                indexing.clone(),
            )
        }),
        image_semantic: worker.map(|worker| {
            semantic::SemanticIndex::start(
                &data_root,
                files,
                worker,
                semantic::EmbeddingKind::Image,
                indexing.clone(),
            )
        }),
        indexing,
        _observer: observer,
    });
    Ok(OpenedWorkspace {
        router: rpc::router(api.clone()).merge(http::router(api)),
        id,
        storage,
    })
}

pub(super) fn rebuild_search(data: &Path) -> Result<()> {
    Store::open(data)?.rebuild_search()
}

fn timestamp_parts(time: SystemTime) -> (i64, i32) {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => (duration.as_secs() as i64, duration.subsec_nanos() as i32),
        Err(error) => {
            let duration = error.duration();
            let nanos = duration.subsec_nanos() as i32;
            let seconds = -(duration.as_secs() as i64);
            if nanos == 0 {
                (seconds, 0)
            } else {
                (seconds - 1, 1_000_000_000 - nanos)
            }
        }
    }
}
