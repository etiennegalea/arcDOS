//! Verify Cloudflare Access application tokens against a configured issuer and audience.

use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use reqwest::{Client, Url};
use serde::Deserialize;
use tokio::sync::Mutex;

const MAX_TOKEN_BYTES: usize = 16 * 1024;
const MAX_KEYS_BYTES: usize = 256 * 1024;
const KEY_TTL: Duration = Duration::from_secs(15 * 60);
const REFRESH_INTERVAL: Duration = Duration::from_secs(30);

pub struct CloudflareConfig {
    /// Exact HTTPS team origin, e.g. https://example.cloudflareaccess.com.
    pub team_domain: String,
    pub audience: String,
    pub public_origin: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid Cloudflare Access configuration: {0}")]
    InvalidConfig(&'static str),
    #[error("Cloudflare Access signing keys unavailable")]
    Unavailable,
    #[error("invalid or expired Cloudflare Access token")]
    InvalidToken,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Identity {
    pub sub: String,
    pub email: String,
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    kid: String,
    kty: String,
    alg: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    key_ops: Option<Vec<String>>,
    n: Option<String>,
    e: Option<String>,
}

struct Key {
    id: String,
    decoding: DecodingKey,
}

struct Cache {
    keys: Vec<Key>,
    refreshed: Instant,
    attempted: Instant,
}

pub struct Verifier {
    client: Client,
    certs_url: Url,
    origin: String,
    validation: Validation,
    cache: Mutex<Cache>,
}

impl Verifier {
    pub async fn discover(config: CloudflareConfig) -> Result<Self, Error> {
        let verifier = Self::configured(config, Vec::new())?;
        let keys = verifier.fetch_keys().await?;
        verifier.cache.lock().await.keys = keys;
        Ok(verifier)
    }

    /// Seed the cache from a trusted JWKS document, for offline verification and tests.
    /// Normal application startup uses `discover` so keys come from the team endpoint.
    pub fn from_jwks(config: CloudflareConfig, document: &[u8]) -> Result<Self, Error> {
        Self::configured(config, parse_keys(document)?)
    }

    fn configured(config: CloudflareConfig, keys: Vec<Key>) -> Result<Self, Error> {
        let team = origin(&config.team_domain)?;
        if !team.host_str().is_some_and(|host| {
            host.ends_with(".cloudflareaccess.com") && host != "cloudflareaccess.com"
        }) {
            return Err(Error::InvalidConfig(
                "team domain must be a cloudflareaccess.com HTTPS origin",
            ));
        }
        let public = origin(&config.public_origin)?;
        if config.audience.is_empty()
            || config.audience.len() > 256
            || !config.audience.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(Error::InvalidConfig("application audience must be set"));
        }
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[config.audience]);
        validation.set_issuer(&[team.origin().ascii_serialization()]);
        validation.set_required_spec_claims(&["exp", "nbf", "iss", "aud", "sub"]);
        validation.validate_nbf = true;
        validation.leeway = 0;
        let now = Instant::now();
        Ok(Self {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(8))
                .build()
                .map_err(|_| Error::Unavailable)?,
            certs_url: team
                .join("/cdn-cgi/access/certs")
                .map_err(|_| Error::InvalidConfig("invalid team domain"))?,
            origin: public.origin().ascii_serialization(),
            validation,
            cache: Mutex::new(Cache {
                keys,
                refreshed: now,
                attempted: now,
            }),
        })
    }

    pub fn public_origin(&self) -> &str {
        &self.origin
    }

    pub async fn verify(&self, token: &str) -> Result<Identity, Error> {
        if token.is_empty() || token.len() > MAX_TOKEN_BYTES || !token.is_ascii() {
            return Err(Error::InvalidToken);
        }
        let header = decode_header(token).map_err(|_| Error::InvalidToken)?;
        if header.alg != Algorithm::RS256 {
            return Err(Error::InvalidToken);
        }
        let kid = header
            .kid
            .filter(|kid| !kid.is_empty() && kid.len() <= 256)
            .ok_or(Error::InvalidToken)?;
        let mut cache = self.cache.lock().await;
        let stale = cache.refreshed.elapsed() >= KEY_TTL;
        let missing = !cache.keys.iter().any(|key| key.id == kid);
        if stale || (missing && cache.attempted.elapsed() >= REFRESH_INTERVAL) {
            if cache.attempted.elapsed() < REFRESH_INTERVAL {
                return Err(Error::Unavailable);
            }
            cache.attempted = Instant::now();
            cache.keys = self.fetch_keys().await?;
            cache.refreshed = Instant::now();
        }
        let key = cache
            .keys
            .iter()
            .find(|key| key.id == kid)
            .map(|key| key.decoding.clone())
            .ok_or(Error::InvalidToken)?;
        drop(cache);
        let identity = decode::<Identity>(token, &key, &self.validation)
            .map_err(|_| Error::InvalidToken)?
            .claims;
        if identity.sub.is_empty()
            || identity.sub.len() > 1024
            || identity.email.is_empty()
            || identity.email.len() > 320
            || identity.email.chars().any(char::is_control)
        {
            return Err(Error::InvalidToken);
        }
        Ok(identity)
    }

    async fn fetch_keys(&self) -> Result<Vec<Key>, Error> {
        let mut response = self
            .client
            .get(self.certs_url.clone())
            .send()
            .await
            .map_err(|_| Error::Unavailable)?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|length| length > MAX_KEYS_BYTES as u64)
        {
            return Err(Error::Unavailable);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Unavailable)? {
            if bytes.len() + chunk.len() > MAX_KEYS_BYTES {
                return Err(Error::Unavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        parse_keys(&bytes)
    }
}

fn origin(value: &str) -> Result<Url, Error> {
    let url = Url::parse(value).map_err(|_| Error::InvalidConfig("expected an HTTPS origin"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::InvalidConfig(
            "expected an HTTPS origin without a path, credentials or port",
        ));
    }
    Ok(url)
}

fn parse_keys(bytes: &[u8]) -> Result<Vec<Key>, Error> {
    if bytes.len() > MAX_KEYS_BYTES {
        return Err(Error::Unavailable);
    }
    let jwks: Jwks = serde_json::from_slice(bytes).map_err(|_| Error::Unavailable)?;
    let mut keys = Vec::new();
    for key in jwks.keys {
        if key.kty != "RSA"
            || key.alg.as_deref().is_some_and(|alg| alg != "RS256")
            || key.usage.as_deref().is_some_and(|usage| usage != "sig")
            || key
                .key_ops
                .as_ref()
                .is_some_and(|ops| !ops.iter().any(|op| op == "verify"))
        {
            continue;
        }
        let (Some(n), Some(e)) = (key.n, key.e) else {
            continue;
        };
        let modulus = URL_SAFE_NO_PAD.decode(&n).map_err(|_| Error::Unavailable)?;
        if key.kid.is_empty()
            || key.kid.len() > 256
            || !(256..=1024).contains(&modulus.len())
            || e.len() > 16
            || keys.iter().any(|existing: &Key| existing.id == key.kid)
        {
            return Err(Error::Unavailable);
        }
        keys.push(Key {
            id: key.kid,
            decoding: DecodingKey::from_rsa_components(&n, &e).map_err(|_| Error::Unavailable)?,
        });
    }
    if keys.is_empty() {
        return Err(Error::Unavailable);
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn config() -> CloudflareConfig {
        CloudflareConfig {
            team_domain: "https://test.cloudflareaccess.com".into(),
            audience: "test-audience".into(),
            public_origin: "https://drive.example.com".into(),
        }
    }

    fn keys(kid: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"keys": [{ "kid": kid, "kty": "RSA", "alg": "RS256",
            "n": URL_SAFE_NO_PAD.encode([0xA5; 256]), "e": "AQAB" }]}))
        .unwrap()
    }

    fn token(kid: &str) -> String {
        format!(
            "{}.e30.AA",
            URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(&json!({"alg": "RS256", "kid": kid})).unwrap())
        )
    }

    #[test]
    fn configuration_and_key_documents_cannot_select_untrusted_origins_or_weak_keys() {
        for team in [
            "http://test.cloudflareaccess.com",
            "https://evil.example",
            "https://test.cloudflareaccess.com.evil.example",
            "https://user@test.cloudflareaccess.com",
            "https://test.cloudflareaccess.com/path",
        ] {
            let mut cfg = config();
            cfg.team_domain = team.into();
            assert!(Verifier::from_jwks(cfg, &keys("test")).is_err());
        }
        for public in [
            "http://drive.example.com",
            "https://drive.example.com/files/",
            "https://drive.example.com?query",
        ] {
            let mut cfg = config();
            cfg.public_origin = public.into();
            assert!(Verifier::from_jwks(cfg, &keys("test")).is_err());
        }
        for document in [
            br#"{"keys":[]}"#.to_vec(),
            b"invalid".to_vec(),
            vec![b' '; MAX_KEYS_BYTES + 1],
        ] {
            assert!(Verifier::from_jwks(config(), &document).is_err());
        }
        let mut document: serde_json::Value = serde_json::from_slice(&keys("test")).unwrap();
        document["keys"][0]["use"] = json!("enc");
        assert!(parse_keys(&serde_json::to_vec(&document).unwrap()).is_err());
    }

    #[tokio::test]
    async fn cache_refreshes_rotated_keys_throttles_unknown_ids_and_fails_closed() {
        let calls = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let observed = calls.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request).await;
                observed.fetch_add(1, Ordering::SeqCst);
                let body = keys("rotated");
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
                socket.write_all(&body).await.unwrap();
            }
        });
        let mut verifier = Verifier::from_jwks(config(), &keys("initial")).unwrap();
        verifier.certs_url = Url::parse(&format!("http://{address}/keys")).unwrap();
        verifier.cache.lock().await.attempted = Instant::now() - REFRESH_INTERVAL;
        // The synthetic signature is rejected, but its new key ID refreshes the JWKS.
        assert!(matches!(
            verifier.verify(&token("rotated")).await,
            Err(Error::InvalidToken)
        ));
        assert!(
            verifier
                .cache
                .lock()
                .await
                .keys
                .iter()
                .any(|key| key.id == "rotated")
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        for _ in 0..3 {
            assert!(verifier.verify(&token("unknown")).await.is_err());
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        task.abort();
        {
            let mut cache = verifier.cache.lock().await;
            cache.refreshed = Instant::now() - KEY_TTL;
            cache.attempted = Instant::now() - REFRESH_INTERVAL;
        }
        assert!(matches!(
            verifier.verify(&token("rotated")).await,
            Err(Error::Unavailable)
        ));
        // A failed refresh never falls back to stale keys or anonymous access.
        assert!(matches!(
            verifier.verify(&token("rotated")).await,
            Err(Error::Unavailable)
        ));
    }
}
