use std::{
    env,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use reqwest::{Client, Url, header};
use serde::Deserialize;

pub(super) const VERSION: &str = "extract-v1";
pub(super) const INPUT_LIMIT: u64 = 16 * 1024 * 1024;
const RESPONSE_LIMIT: usize = 1024 * 1024;
const TEXT_LIMIT: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub(super) enum ExtractError {
    #[error("invalid document extraction configuration")]
    Configuration,
    #[error("document extraction worker is unavailable")]
    Unavailable,
    #[error("document extraction worker returned an invalid response")]
    InvalidResponse,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Passage {
    pub text: String,
    pub location: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Extraction {
    version: String,
    pub passages: Vec<Passage>,
}

pub(super) struct ExtractClient {
    http: Client,
    origin: Url,
    runtime: tokio::runtime::Handle,
    retry_after: Mutex<Option<Instant>>,
}

pub(super) fn format(path: &str) -> Option<&'static str> {
    match Path::new(path)
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => Some("pdf"),
        "docx" => Some("docx"),
        "xlsx" => Some("xlsx"),
        _ => None,
    }
}

impl ExtractClient {
    pub fn configured(web: &Path, data: &Path) -> Result<Option<Self>, ExtractError> {
        match (
            env::var_os("ARCDOS_EXTRACT_WORKER_URL"),
            env::var_os("ARCDOS_EXTRACT_TOKEN_FILE"),
        ) {
            (None, None) => Ok(None),
            (Some(origin), Some(token)) => {
                let token = crate::auth::read_secret(web, data, Path::new(&token), 32, 256)
                    .map_err(|_| ExtractError::Configuration)?;
                Self::new(origin.to_str().ok_or(ExtractError::Configuration)?, &token).map(Some)
            }
            _ => Err(ExtractError::Configuration),
        }
    }

    pub fn new(origin: &str, token: &str) -> Result<Self, ExtractError> {
        let origin = Url::parse(origin).map_err(|_| ExtractError::Configuration)?;
        if origin.scheme() != "http"
            || !matches!(
                origin.host_str(),
                Some("127.0.0.1" | "[::1]" | "extract-worker")
            )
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
            return Err(ExtractError::Configuration);
        }
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| ExtractError::Configuration)?;
        authorization.set_sensitive(true);
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, authorization);
        let http = Client::builder()
            .default_headers(headers)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_millis(500))
            .timeout(Duration::from_secs(22))
            .build()
            .map_err(|_| ExtractError::Configuration)?;
        Ok(Self {
            http,
            origin,
            runtime: tokio::runtime::Handle::current(),
            retry_after: Mutex::new(None),
        })
    }

    // Called only by the dedicated indexing thread, outside the catalog lock.
    // None is a permanent parser rejection, while errors keep a durable retry job.
    pub fn extract(
        &self,
        format: &str,
        bytes: Vec<u8>,
    ) -> Result<Option<Extraction>, ExtractError> {
        if self
            .retry_after
            .lock()
            .unwrap()
            .is_some_and(|until| Instant::now() < until)
        {
            return Err(ExtractError::Unavailable);
        }
        let result = self.runtime.block_on(self.request(format, bytes));
        if result.is_err() {
            *self.retry_after.lock().unwrap() = Some(Instant::now() + Duration::from_secs(15));
        }
        result
    }

    async fn request(
        &self,
        format: &str,
        bytes: Vec<u8>,
    ) -> Result<Option<Extraction>, ExtractError> {
        let mut endpoint = self.origin.clone();
        endpoint.set_path(&format!("/v1/extract/{format}"));
        let mut response = self
            .http
            .post(endpoint)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(bytes)
            .send()
            .await
            .map_err(|_| ExtractError::Unavailable)?;
        if response.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(ExtractError::Unavailable);
        }
        if response
            .content_length()
            .is_some_and(|len| len > RESPONSE_LIMIT as u64)
        {
            return Err(ExtractError::InvalidResponse);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| ExtractError::Unavailable)?
        {
            if chunk.len() > RESPONSE_LIMIT - body.len() {
                return Err(ExtractError::InvalidResponse);
            }
            body.extend_from_slice(&chunk);
        }
        let output: Extraction =
            serde_json::from_slice(&body).map_err(|_| ExtractError::InvalidResponse)?;
        if output.version != VERSION
            || output.passages.len() > 4096
            || output.passages.iter().map(|p| p.text.len()).sum::<usize>() > TEXT_LIMIT
            || output.passages.iter().any(|p| {
                p.text.contains('\0')
                    || p.location.is_empty()
                    || p.location.len() > 512
                    || p.location.chars().any(char::is_control)
            })
        {
            return Err(ExtractError::InvalidResponse);
        }
        Ok(Some(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn private_worker_configuration_cannot_send_the_credential_to_other_origins() {
        let token = "fixture-extraction-token-0000000000000000";
        for origin in [
            "http://example.com:8082",
            "https://extract-worker:8082",
            "http://127.0.0.1:8082/path",
            "http://127.0.0.1:8082/?redirect=elsewhere",
            "http://user@127.0.0.1:8082",
            "http://127.0.0.1:8082/#fragment",
        ] {
            assert!(ExtractClient::new(origin, token).is_err(), "{origin}");
        }
        assert!(ExtractClient::new("http://extract-worker:8082", token).is_ok());
        assert!(ExtractClient::new("http://127.0.0.1:8082", "short").is_err());
    }
}
