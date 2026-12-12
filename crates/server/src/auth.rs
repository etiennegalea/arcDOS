use std::{
    fs,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

pub use arcdos_auth::cloudflare::CloudflareConfig;
use arcdos_auth::cloudflare::{Error, Identity, Verifier};
use axum::{
    Json, Router,
    body::Body,
    extract::{Request, State},
    http::{
        HeaderMap, HeaderName,
        header::{AUTHORIZATION, CACHE_CONTROL, ORIGIN},
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use connectrpc::ConnectError;
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::workspaces::VaultPrincipal;

const ASSERTION: HeaderName = HeaderName::from_static("cf-access-jwt-assertion");
const REQUEST_HEADER: HeaderName = HeaderName::from_static("x-arcdos-request");
const MAX_DEV_TOKEN: usize = 256;

#[derive(Clone)]
pub(super) enum Access {
    Disabled,
    Development([u8; 32]),
    Cloudflare(Arc<Verifier>),
}

impl Access {
    pub(super) fn development(web: &Path, data: &Path, secret: &Path) -> io::Result<Self> {
        let secret = read_secret(web, data, secret, 32, MAX_DEV_TOKEN)?;
        Ok(Self::Development(Sha256::digest(secret).into()))
    }
}

pub(super) fn router(files: Router, access: Access) -> Router {
    let files = files.route_layer(middleware::from_fn_with_state(access.clone(), protect));
    let session = Router::new()
        .route("/auth/session", get(session_status))
        .with_state(access);
    files
        .merge(session)
        .layer(middleware::from_fn(private_response))
}

async fn private_response(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(CACHE_CONTROL, "no-store".parse().unwrap());
    response
        .headers_mut()
        .insert("referrer-policy", "no-referrer".parse().unwrap());
    response
}

async fn protect(State(access): State<Access>, mut request: Request, next: Next) -> Response {
    let headers = request.headers();
    let write = !request.method().is_safe();
    let result = match access {
        Access::Disabled => {
            check_request(headers, write, None).map(|()| VaultPrincipal::new("disabled", ""))
        }
        Access::Development(key) => bearer(headers)
            .filter(|token| (32..=MAX_DEV_TOKEN).contains(&token.len()))
            .filter(|token| bool::from(key.ct_eq(Sha256::digest(token).as_slice())))
            .map(|_| VaultPrincipal::new("development", &URL_SAFE_NO_PAD.encode(key)))
            .ok_or(Denial::Unauthenticated),
        Access::Cloudflare(verifier) => {
            match check_request(headers, write, Some(verifier.public_origin())) {
                Err(error) => Err(error),
                Ok(()) => identity(&verifier, headers)
                    .await
                    .map(|user| VaultPrincipal::new("cloudflare", &user.sub)),
            }
        }
    };
    match result {
        Ok(principal) => {
            request.extensions_mut().insert(principal);
            request
                .extensions_mut()
                .insert(crate::workspaces::AccountKey(principal.key));
            next.run(request).await
        }
        Err(error) => error.response(headers),
    }
}

async fn identity(verifier: &Verifier, headers: &HeaderMap) -> Result<Identity, Denial> {
    let token = single_header(headers, &ASSERTION).ok_or(Denial::Unauthenticated)?;
    verifier.verify(token).await.map_err(|error| match error {
        Error::InvalidToken => Denial::Unauthenticated,
        Error::Unavailable | Error::InvalidConfig(_) => Denial::Unavailable,
    })
}

async fn session_status(State(access): State<Access>, headers: HeaderMap) -> Response {
    let status = match access {
        Access::Disabled => json!({"mode": "disabled", "files_enabled": true}),
        Access::Development(_) => json!({"mode": "development"}),
        Access::Cloudflare(verifier) => {
            if let Err(error) = check_request(&headers, false, Some(verifier.public_origin())) {
                return error.response(&headers);
            }
            match identity(&verifier, &headers).await {
                Ok(user) => json!({"mode": "cloudflare", "user": {
                    "subject": user.sub, "name": user.email, "roles": ["member"]
                }}),
                Err(Denial::Unauthenticated) => json!({"mode": "cloudflare"}),
                Err(error) => return error.response(&headers),
            }
        }
    };
    Json(status).into_response()
}

#[derive(Debug, Clone, Copy)]
enum Denial {
    Unauthenticated,
    Forbidden,
    Unavailable,
}

impl Denial {
    fn response(self, headers: &HeaderMap) -> Response {
        let error = match self {
            Self::Unauthenticated => {
                ConnectError::unauthenticated("Cloudflare Access sign-in required")
            }
            Self::Forbidden => {
                ConnectError::permission_denied("same-origin application request required")
            }
            Self::Unavailable => {
                ConnectError::unavailable("Cloudflare Access signing keys unavailable")
            }
        };
        error.into_http_response(headers).map(Body::new)
    }
}

// Cloudflare authenticates with browser cookies, so writes also require a custom
// header and an exact Origin. No CORS permissions are granted to other origins.
fn check_request(headers: &HeaderMap, write: bool, origin: Option<&str>) -> Result<(), Denial> {
    if headers
        .get("sec-fetch-site")
        .is_some_and(|value| value == "cross-site" || value == "same-site")
    {
        return Err(Denial::Forbidden);
    }
    if let Some(origin) = origin
        && (write || headers.contains_key(ORIGIN))
        && single_header(headers, &ORIGIN) != Some(origin)
    {
        return Err(Denial::Forbidden);
    }
    if write && single_header(headers, &REQUEST_HEADER) != Some("1") {
        return Err(Denial::Forbidden);
    }
    Ok(())
}

fn single_header<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, value) = single_header(headers, &AUTHORIZATION)?.split_once(' ')?;
    (scheme.eq_ignore_ascii_case("Bearer")
        && !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_graphic()))
    .then_some(value)
}

pub(super) fn read_secret(
    web: &Path,
    data: &Path,
    file: &Path,
    min: usize,
    max: usize,
) -> io::Result<String> {
    let canonical = file.canonicalize()?;
    if canonical.starts_with(data.canonicalize()?)
        || web
            .canonicalize()
            .is_ok_and(|web| canonical.starts_with(web))
        || !fs::metadata(&canonical)?.is_file()
    {
        return Err(io::Error::other(
            "secret must be a regular file outside the web and data directories",
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(canonical)?
        .take((max + 3) as u64)
        .read_to_end(&mut bytes)?;
    let trimmed = bytes.trim_ascii_end();
    if !(min..=max).contains(&trimmed.len())
        || bytes.len() > max + 2
        || !trimmed.iter().all(u8::is_ascii_graphic)
    {
        return Err(io::Error::other(
            "secret file has an invalid size or format",
        ));
    }
    String::from_utf8(trimmed.to_vec()).map_err(io::Error::other)
}

#[cfg(test)]
mod tests;
