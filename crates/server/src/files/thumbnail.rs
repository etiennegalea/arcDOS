use std::{
    fs::File,
    io::{Cursor, Read},
    sync::Arc,
    time::Duration,
};

use arcdos_filesystem::Entry;
use axum::{
    body::{Body, to_bytes},
    extract::{Path, State},
    http::{Extensions, HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use image::{ImageDecoder, ImageFormat, ImageReader, codecs::webp::WebPEncoder};

use super::{
    Error, FileApi, Result,
    http::{error_response, etag},
    store::revision,
};
use crate::workspaces::AccountKey;

const SOURCE_LIMIT: u64 = 32 * 1024 * 1024;
const CACHE_ENTRY_LIMIT: usize = 256 * 1024;
const MAX_EDGE: u32 = 384;
const MAX_PIXELS: u64 = 48_000_000;

pub(super) async fn get(
    State(api): State<Arc<FileApi>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let access = api.vault_access(&headers, &extensions);
    let source_id = id.clone();
    let account = extensions.get::<AccountKey>().copied();
    let result = api
        .run_with_access(access.clone(), move |store| {
            let (file, source) = store.download(&source_id)?;
            let format = raster_format(&source.name);
            let key = if format.is_some() && source.entry.size <= SOURCE_LIMIT {
                format!("webp384-v1:{}", source.revision)
            } else {
                browser_key(&source.name, &source.revision, account).ok_or(Error::NotFound)?
            };
            let cached = store.thumbnail(&key)?;
            Ok((file, source, format, key, cached))
        })
        .await;

    let (file, source, format, key, cached) = match result {
        Ok(result) => result,
        Err(error) => return error_response(error),
    };
    if let Some(bytes) = cached {
        return if source.hidden && !access.unlocked() {
            error_response(Error::VaultLocked)
        } else {
            image_response(bytes)
        };
    }

    let Some(format) = format else {
        return error_response(Error::NotFound);
    };
    let Ok(permit) = api.thumbnail_workers.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let expected = source.revision;
    let opened_id = id.clone();
    let decoded = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let bytes = generate(&file, format)?;
        if revision(&opened_id, &Entry::from_file(&file)?) != expected {
            return Err(Error::Stale);
        }
        Ok((bytes, expected))
    })
    .await
    .unwrap_or(Err(Error::Inconsistent));
    let (bytes, expected) = match decoded {
        Ok(result) => result,
        Err(error) => return error_response(error),
    };

    let result = api
        .run_with_access(access.clone(), move |store| {
            let current = store.get(&id)?;
            if current.trashed() || current.revision != expected {
                return Err(Error::Stale);
            }
            // Cache storage failures leave the thumbnail and source file usable.
            if let Err(error) = store.cache_thumbnail(&key, &bytes) {
                tracing::debug!(%error, "could not cache thumbnail");
            }
            Ok((bytes, current.hidden))
        })
        .await;
    match result {
        Ok((bytes, hidden)) if !hidden || access.unlocked() => image_response(bytes),
        Ok(_) => error_response(Error::VaultLocked),
        Err(error) => error_response(error),
    }
}

pub(super) async fn put(
    State(api): State<Arc<FileApi>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Body,
) -> Response {
    let access = api.vault_access(&headers, &extensions);
    let account = extensions.get::<AccountKey>().copied();
    let requested = headers.get(header::IF_MATCH).cloned();
    if headers
        .get(header::CONTENT_TYPE)
        .is_none_or(|value| value != "image/webp")
    {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let source_id = id.clone();
    let validated = api
        .run_with_access(access.clone(), move |store| {
            let source = store.get(&source_id)?;
            if source.trashed() || source.entry.kind != arcdos_filesystem::Kind::File {
                return Err(Error::NotFound);
            }
            if requested.as_ref() != Some(&etag(&source.revision)) {
                return Err(Error::Stale);
            }
            let key =
                browser_key(&source.name, &source.revision, account).ok_or(Error::NotFound)?;
            Ok((source.revision, key))
        })
        .await;
    let (expected, key) = match validated {
        Ok(source) => source,
        Err(error) => return error_response(error),
    };

    let data = match tokio::time::timeout(Duration::from_secs(8), to_bytes(body, CACHE_ENTRY_LIMIT))
        .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(permit) = api.thumbnail_workers.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        make_webp(
            data,
            ImageFormat::WebP,
            MAX_EDGE,
            u64::from(MAX_EDGE).pow(2),
        )
    })
    .await;
    let Ok(Ok(bytes)) = verified else {
        return error_response(Error::Invalid("invalid thumbnail image"));
    };
    let result = api
        .run_with_access(access, move |store| {
            let current = store.get(&id)?;
            if current.trashed() || current.revision != expected {
                return Err(Error::Stale);
            }
            store.cache_thumbnail(&key, &bytes)
        })
        .await;
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error_response(error),
    }
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or_else(String::new, |(_, ext)| ext.to_ascii_lowercase())
}

fn raster_format(name: &str) -> Option<ImageFormat> {
    Some(match extension(name).as_str() {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        "webp" => ImageFormat::WebP,
        "gif" => ImageFormat::Gif,
        "bmp" => ImageFormat::Bmp,
        _ => return None,
    })
}

fn browser_key(name: &str, revision: &str, account: Option<AccountKey>) -> Option<String> {
    if !matches!(
        extension(name).as_str(),
        "avif" | "m4v" | "mov" | "mp4" | "ogv" | "pdf" | "webm"
    ) {
        return None;
    }
    // Browser-generated frames remain private to the authenticated account.
    let account = URL_SAFE_NO_PAD.encode(account?.0);
    Some(format!("browser-webp384-v1:{account}:{revision}"))
}

fn generate(file: &File, format: ImageFormat) -> Result<Vec<u8>> {
    // Limit the read even if another process extends the source after open.
    let mut source = Vec::new();
    file.take(SOURCE_LIMIT + 1).read_to_end(&mut source)?;
    if source.len() as u64 > SOURCE_LIMIT {
        return Err(Error::NotFound);
    }
    make_webp(source, format, 16_384, MAX_PIXELS)
}

fn make_webp(
    data: impl AsRef<[u8]>,
    format: ImageFormat,
    edge_limit: u32,
    pixel_limit: u64,
) -> Result<Vec<u8>> {
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(edge_limit);
    limits.max_image_height = Some(edge_limit);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| Error::NotFound)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > pixel_limit {
        return Err(Error::NotFound);
    }
    let orientation = decoder.orientation().map_err(|_| Error::NotFound)?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|_| Error::NotFound)?;
    image.apply_orientation(orientation);
    let frame = image.thumbnail(MAX_EDGE, MAX_EDGE).into_rgba8();
    let mut output = Vec::new();
    WebPEncoder::new_lossless(&mut output)
        .encode(
            &frame,
            frame.width(),
            frame.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|_| Error::NotFound)?;
    if output.len() > CACHE_ENTRY_LIMIT {
        return Err(Error::NotFound);
    }
    Ok(output)
}

fn image_response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/webp"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response()
}
