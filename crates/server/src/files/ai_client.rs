use std::{env, path::Path, sync::Arc, time::Duration};

use reqwest::{Client, Response, Url, header};
use serde::{Deserialize, de::DeserializeOwned};
use tokio::sync::Semaphore;

use super::semantic::EmbeddingKind;

const MAX_TEXTS: usize = 16;
const MAX_REQUEST_BYTES: usize = 256 * 1024;
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_DIMENSIONS: usize = 4096;
pub(super) const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const FACE_DIMENSIONS: usize = 128;
pub(super) const MAX_FACES: usize = 16;

#[derive(Debug, thiserror::Error)]
pub(super) enum AiError {
    #[error("invalid local AI configuration")]
    Configuration,
    #[error("local AI worker is unavailable")]
    Unavailable,
    #[error("local AI worker returned an invalid response")]
    InvalidResponse,
    #[error("invalid embedding input")]
    InvalidInput,
}

#[derive(Clone)]
pub(super) struct AiClient {
    http: Client,
    origin: Url,
    embed_slot: Arc<Semaphore>,
    image_slot: Arc<Semaphore>,
}

#[derive(Deserialize, PartialEq, Eq)]
pub(super) struct EmbeddingModel {
    pub model: String,
    pub dimensions: usize,
}

#[derive(Deserialize)]
struct Health {
    ready: bool,
    embedding: EmbeddingModel,
    image_embedding: Option<EmbeddingModel>,
    face_embedding: Option<EmbeddingModel>,
}

#[derive(Deserialize)]
pub(super) struct Embeddings {
    pub model: String,
    pub vectors: Vec<Vec<f32>>,
}

#[derive(Deserialize)]
pub(super) struct FaceEmbedding {
    pub bounds: [f32; 4],
    pub vector: Vec<f32>,
}

#[derive(Deserialize)]
pub(super) struct FaceEmbeddings {
    pub model: String,
    pub faces: Vec<FaceEmbedding>,
}

impl AiClient {
    pub fn configured(web: &Path, data: &Path) -> Result<Option<Self>, AiError> {
        let origin = env::var_os("ARCDOS_AI_WORKER_URL");
        let token = env::var_os("ARCDOS_AI_TOKEN_FILE");
        match (origin, token) {
            (None, None) => Ok(None),
            (Some(origin), Some(token)) => {
                let token = crate::auth::read_secret(web, data, Path::new(&token), 32, 256)
                    .map_err(|_| AiError::Configuration)?;
                Self::new(origin.to_str().ok_or(AiError::Configuration)?, &token).map(Some)
            }
            _ => Err(AiError::Configuration),
        }
    }

    pub fn new(origin: &str, token: &str) -> Result<Self, AiError> {
        let origin = Url::parse(origin).map_err(|_| AiError::Configuration)?;
        if origin.scheme() != "http"
            || !matches!(origin.host_str(), Some("127.0.0.1" | "[::1]" | "ai-worker"))
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.path() != "/"
            || origin.query().is_some()
            || origin.fragment().is_some()
            || !(32..=256).contains(&token.len())
            || !token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err(AiError::Configuration);
        }
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| AiError::Configuration)?;
        authorization.set_sensitive(true);
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, authorization);
        let http = Client::builder()
            .default_headers(headers)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_millis(500))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| AiError::Configuration)?;
        Ok(Self {
            http,
            origin,
            embed_slot: Arc::new(Semaphore::new(1)),
            image_slot: Arc::new(Semaphore::new(1)),
        })
    }

    pub async fn health(&self, kind: EmbeddingKind) -> Result<Option<EmbeddingModel>, AiError> {
        let response = self.http.get(self.endpoint("/healthz")).send().await;
        let health: Health = parse(response, 4096).await?;
        let model = match kind {
            EmbeddingKind::Text => Some(health.embedding),
            EmbeddingKind::Image => health.image_embedding,
        };
        if !health.ready
            || model.as_ref().is_some_and(|model| {
                !valid_model(&model.model) || !(1..=MAX_DIMENSIONS).contains(&model.dimensions)
            })
        {
            return Err(AiError::InvalidResponse);
        }
        Ok(model)
    }

    pub async fn embed(
        &self,
        kind: EmbeddingKind,
        texts: &[String],
    ) -> Result<Embeddings, AiError> {
        if !(1..=MAX_TEXTS).contains(&texts.len()) {
            return Err(AiError::InvalidInput);
        }
        let body = serde_json::to_vec(&serde_json::json!({ "texts": texts }))
            .map_err(|_| AiError::InvalidInput)?;
        if body.len() > MAX_REQUEST_BYTES {
            return Err(AiError::InvalidInput);
        }
        let (_slot, path) = match kind {
            EmbeddingKind::Text => (
                self.embed_slot
                    .try_acquire()
                    .map_err(|_| AiError::Unavailable)?,
                "/v1/embed",
            ),
            EmbeddingKind::Image => (
                self.image_slot
                    .acquire()
                    .await
                    .map_err(|_| AiError::Unavailable)?,
                "/v1/embed-image-query",
            ),
        };
        let response = self.post(path, "application/json", body).await;
        validate_embeddings(parse(response, MAX_RESPONSE_BYTES).await?, texts.len())
    }

    pub async fn embed_image(&self, bytes: Vec<u8>) -> Result<Option<Embeddings>, AiError> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(AiError::InvalidInput);
        }
        let _slot = self
            .image_slot
            .try_acquire()
            .map_err(|_| AiError::Unavailable)?;
        let response = self
            .post("/v1/embed-image", "application/octet-stream", bytes)
            .await
            .map_err(|_| AiError::Unavailable)?;
        if response.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
            return Ok(None);
        }
        validate_embeddings(parse(Ok(response), MAX_RESPONSE_BYTES).await?, 1).map(Some)
    }

    pub async fn face_model(&self) -> Result<Option<String>, AiError> {
        let response = self.http.get(self.endpoint("/healthz")).send().await;
        let health: Health = parse(response, 4096).await?;
        if !health.ready
            || health.face_embedding.as_ref().is_some_and(|model| {
                !valid_model(&model.model) || model.dimensions != FACE_DIMENSIONS
            })
        {
            return Err(AiError::InvalidResponse);
        }
        Ok(health.face_embedding.map(|model| model.model))
    }

    pub async fn embed_faces(
        &self,
        bytes: Vec<u8>,
        model: &str,
    ) -> Result<Vec<FaceEmbedding>, AiError> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(AiError::InvalidInput);
        }
        let response = self
            .post("/v1/embed-faces", "application/octet-stream", bytes)
            .await
            .map_err(|_| AiError::Unavailable)?;
        if response.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
            return Ok(Vec::new());
        }
        let result: FaceEmbeddings = parse(Ok(response), 128 * 1024).await?;
        if result.model != model
            || result.faces.len() > MAX_FACES
            || result.faces.iter().any(|face| {
                let [left, top, right, bottom] = face.bounds;
                let norm = face.vector.iter().map(|value| value * value).sum::<f32>();
                face.vector.len() != FACE_DIMENSIONS
                    || !(0.98..=1.02).contains(&norm)
                    || !(0.0..right).contains(&left)
                    || !(0.0..bottom).contains(&top)
                    || right > 1.0
                    || bottom > 1.0
            })
        {
            return Err(AiError::InvalidResponse);
        }
        Ok(result.faces)
    }

    async fn post(
        &self,
        path: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<Response, reqwest::Error> {
        self.http
            .post(self.endpoint(path))
            .header(header::CONTENT_TYPE, content_type)
            .body(body)
            .send()
            .await
    }

    fn endpoint(&self, path: &str) -> Url {
        let mut url = self.origin.clone();
        url.set_path(path);
        url
    }
}

fn validate_embeddings(output: Embeddings, count: usize) -> Result<Embeddings, AiError> {
    if !valid_model(&output.model)
        || output.vectors.len() != count
        || output.vectors.iter().any(|vector| {
            !(1..=MAX_DIMENSIONS).contains(&vector.len())
                || vector.len() != output.vectors[0].len()
                || vector.iter().any(|value| !value.is_finite())
                || vector.iter().all(|value| *value == 0.0)
        })
    {
        return Err(AiError::InvalidResponse);
    }
    Ok(output)
}

fn valid_model(model: &str) -> bool {
    (1..=128).contains(&model.len()) && model.bytes().all(|c| c.is_ascii_graphic())
}

async fn parse<T: DeserializeOwned>(
    response: Result<Response, reqwest::Error>,
    limit: usize,
) -> Result<T, AiError> {
    let mut response = response.map_err(|_| AiError::Unavailable)?;
    if !response.status().is_success() {
        return Err(AiError::Unavailable);
    }
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(AiError::InvalidResponse);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| AiError::Unavailable)? {
        if chunk.len() > limit - body.len() {
            return Err(AiError::InvalidResponse);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| AiError::InvalidResponse)
}
