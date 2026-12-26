use std::{env, path::Path, sync::Arc, time::Duration};

use base64::{Engine, engine::general_purpose::STANDARD};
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
pub(super) const PET_DIMENSIONS: usize = 512;
pub(super) const MAX_FACES: usize = 16;
const MAX_PETS: usize = 8;
const ANIMAL_TYPES: [&str; 10] = [
    "bird", "cat", "dog", "horse", "sheep", "cow", "elephant", "bear", "zebra", "giraffe",
];
pub(super) const MAX_FACE_THUMBNAIL_BYTES: usize = 16 * 1024;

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
    face_max_file_bytes: u64,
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
    image_caption_model: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Embeddings {
    pub model: String,
    pub vectors: Vec<Vec<f32>>,
}

#[derive(Default, Deserialize)]
pub(super) struct FaceEmbedding {
    pub bounds: [f32; 4],
    pub vector: Vec<f32>,
    #[serde(default, deserialize_with = "decode_thumbnail")]
    pub thumbnail: Vec<u8>,
    #[serde(default)]
    pub source_label: String,
    #[serde(default)]
    pub animal_type: String,
}

#[derive(Default, Deserialize)]
pub(super) struct FaceScan {
    pub faces: Vec<FaceEmbedding>,
    pub animal_types: Option<Vec<String>>,
    #[serde(default)]
    pub pets: Vec<FaceEmbedding>,
}

impl From<Vec<FaceEmbedding>> for FaceScan {
    fn from(faces: Vec<FaceEmbedding>) -> Self {
        Self {
            faces,
            animal_types: None,
            pets: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct FaceEmbeddings {
    model: String,
    #[serde(flatten)]
    scan: FaceScan,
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
        let face_max_file_bytes =
            face_file_limit(env::var("ARCDOS_AI_FACE_MAX_FILE_MB").ok().as_deref())?;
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
            face_max_file_bytes,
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

    pub async fn caption_model(&self) -> Result<Option<String>, AiError> {
        let response = self.http.get(self.endpoint("/healthz")).send().await;
        let health: Health = parse(response, 4096).await?;
        if !health.ready
            || health
                .image_caption_model
                .as_deref()
                .is_some_and(|model| !valid_model(model))
        {
            return Err(AiError::InvalidResponse);
        }
        Ok(health.image_caption_model)
    }

    pub async fn caption_image(
        &self,
        bytes: Vec<u8>,
        model: &str,
    ) -> Result<Option<String>, AiError> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(AiError::InvalidInput);
        }
        let response = self
            .http
            .post(self.endpoint("/v1/caption-image"))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .timeout(Duration::from_secs(90))
            .body(bytes)
            .send()
            .await
            .map_err(|_| AiError::Unavailable)?;
        match response.status() {
            reqwest::StatusCode::PAYLOAD_TOO_LARGE => return Ok(None),
            reqwest::StatusCode::UNPROCESSABLE_ENTITY => return Err(AiError::InvalidInput),
            _ => {}
        }
        #[derive(Deserialize)]
        struct Caption {
            model: String,
            caption: String,
        }
        let result: Caption = parse(Ok(response), 16 * 1024).await?;
        if result.model != model || result.caption.len() > 4096 || result.caption.contains('\0') {
            return Err(AiError::InvalidResponse);
        }
        Ok(Some(result.caption))
    }

    pub async fn embed_faces(
        &self,
        bytes: Vec<u8>,
        model: &str,
        extension: &str,
    ) -> Result<FaceScan, AiError> {
        if bytes.is_empty() || bytes.len() as u64 >= self.face_max_file_bytes {
            return Err(AiError::InvalidInput);
        }
        let response = self
            .http
            .post(self.endpoint("/v1/embed-faces"))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header("x-arcdos-file-extension", extension)
            .timeout(Duration::from_secs(90))
            .body(bytes)
            .send()
            .await
            .map_err(|_| AiError::Unavailable)?;
        if response.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
            return Err(AiError::InvalidInput);
        }
        let result: FaceEmbeddings = parse(Ok(response), 1024 * 1024).await?;
        if result.model != model
            || result.scan.animal_types.as_ref().is_some_and(|types| {
                types.len() > ANIMAL_TYPES.len()
                    || types
                        .iter()
                        .any(|kind| !ANIMAL_TYPES.contains(&kind.as_str()))
            })
            || result.scan.faces.len() > MAX_FACES
            || result.scan.pets.len() > MAX_PETS
            || result
                .scan
                .faces
                .iter()
                .any(|face| !face.animal_type.is_empty() || !valid_detection(face, FACE_DIMENSIONS))
            || result.scan.pets.iter().any(|pet| {
                !ANIMAL_TYPES.contains(&pet.animal_type.as_str())
                    || !valid_detection(
                        pet,
                        if pet.vector.is_empty() {
                            0
                        } else {
                            PET_DIMENSIONS
                        },
                    )
            })
        {
            return Err(AiError::InvalidResponse);
        }
        let mut scan = result.scan;
        if let Some(types) = &mut scan.animal_types {
            types.sort_unstable();
            types.dedup();
        }
        Ok(scan)
    }

    pub fn face_max_file_bytes(&self) -> u64 {
        self.face_max_file_bytes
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

fn valid_detection(face: &FaceEmbedding, dimensions: usize) -> bool {
    let [left, top, right, bottom] = face.bounds;
    let norm = face.vector.iter().map(|value| value * value).sum::<f32>();
    face.vector.len() == dimensions
        && (dimensions == 0 || (0.98..=1.02).contains(&norm))
        && face.source_label.len() <= 128
        && !face.source_label.chars().any(char::is_control)
        && face.thumbnail.len() <= MAX_FACE_THUMBNAIL_BYTES
        && (face.thumbnail.is_empty() || face.thumbnail.starts_with(&[0xff, 0xd8, 0xff]))
        && (0.0..right).contains(&left)
        && (0.0..bottom).contains(&top)
        && right <= 1.0
        && bottom <= 1.0
}

fn decode_thumbnail<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<u8>, D::Error> {
    let encoded = String::deserialize(deserializer)?;
    if encoded.len() > MAX_FACE_THUMBNAIL_BYTES.div_ceil(3) * 4 {
        return Err(serde::de::Error::custom("face thumbnail too large"));
    }
    STANDARD.decode(encoded).map_err(serde::de::Error::custom)
}

fn face_file_limit(value: Option<&str>) -> Result<u64, AiError> {
    let megabytes = value
        .unwrap_or("100")
        .parse::<u64>()
        .map_err(|_| AiError::Configuration)?;
    if !(1..=256).contains(&megabytes) {
        return Err(AiError::Configuration);
    }
    Ok(megabytes * 1_000_000)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_file_limit_defaults_to_100_decimal_mb_and_rejects_invalid_settings() {
        assert_eq!(face_file_limit(None).unwrap(), 100_000_000);
        assert_eq!(face_file_limit(Some("12")).unwrap(), 12_000_000);
        assert_eq!(face_file_limit(Some("256")).unwrap(), 256_000_000);
        for value in ["0", "257", "-1", "1.5", "bad", "18446744073709551616"] {
            assert!(face_file_limit(Some(value)).is_err(), "{value}");
        }
    }
}
