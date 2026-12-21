use std::{
    fs::File,
    io::{Cursor, Read},
    sync::Arc,
};

use arcdos_filesystem::Entry;
use axum::{
    extract::{Path, State},
    http::{Extensions, HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
};
use image::{ImageDecoder, ImageFormat, ImageReader, codecs::webp::WebPEncoder};

use super::{Error, FileApi, Result, http::error_response, store::revision};

const SOURCE_LIMIT: u64 = 32 * 1024 * 1024;
const THUMBNAIL_BYTES_LIMIT: usize = 256 * 1024;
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
    let result = api
        .run_with_access(access.clone(), move |store| {
            let (file, source) = store.download(&source_id)?;
            let format = raster_format(&source.name).ok_or(Error::NotFound)?;
            if source.entry.size > SOURCE_LIMIT {
                return Err(Error::NotFound);
            }
            Ok((file, source.revision, format))
        })
        .await;

    let (file, expected, format) = match result {
        Ok(result) => result,
        Err(error) => return error_response(error),
    };
    let Ok(permit) = api.thumbnail_workers.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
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

    let revision = expected.clone();
    let result = api
        .run_with_access(access.clone(), move |store| {
            let current = store.get(&id)?;
            if current.trashed() || current.revision != expected {
                return Err(Error::Stale);
            }
            Ok(current.hidden)
        })
        .await;
    match result {
        Ok(hidden) if !hidden || access.unlocked() => image_response(bytes, &revision),
        Ok(_) => error_response(Error::VaultLocked),
        Err(error) => error_response(error),
    }
}

fn raster_format(name: &str) -> Option<ImageFormat> {
    let (_, extension) = name.rsplit_once('.')?;
    Some(match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        "webp" => ImageFormat::WebP,
        "gif" => ImageFormat::Gif,
        "bmp" => ImageFormat::Bmp,
        _ => return None,
    })
}

fn generate(file: &File, format: ImageFormat) -> Result<Vec<u8>> {
    // Limit the read even if another process extends the source after open.
    let mut source = Vec::new();
    file.take(SOURCE_LIMIT + 1).read_to_end(&mut source)?;
    if source.len() as u64 > SOURCE_LIMIT {
        return Err(Error::NotFound);
    }
    let mut reader = ImageReader::with_format(Cursor::new(source), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| Error::NotFound)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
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
    if output.len() > THUMBNAIL_BYTES_LIMIT {
        return Err(Error::NotFound);
    }
    Ok(output)
}

fn image_response(bytes: Vec<u8>, revision: &str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/webp"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (
                HeaderName::from_static("x-arcdos-source-revision"),
                revision,
            ),
        ],
        bytes,
    )
        .into_response()
}
