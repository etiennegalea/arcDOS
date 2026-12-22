use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{Cursor, Read},
    sync::Arc,
    time::Duration,
};

use arcdos_filesystem::Entry;
use axum::{
    body::Bytes,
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
const CACHE_ENTRIES: usize = 512;
const CACHE_BYTES: usize = 32 * 1024 * 1024;

/// Disposable, workspace-local LRU. Access and source revisions are checked on every read.
#[derive(Default)]
pub(super) struct Cache {
    images: HashMap<String, (String, Bytes)>,
    order: VecDeque<String>,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, id: &str, revision: &str) -> Option<Bytes> {
        let (cached_revision, image) = self.images.get(id)?;
        if cached_revision != revision {
            return None;
        }
        let image = image.clone();
        self.order.retain(|key| key != id);
        self.order.push_back(id.to_owned());
        Some(image)
    }

    fn insert(&mut self, id: String, revision: String, image: Bytes) {
        if image.len() > THUMBNAIL_BYTES_LIMIT {
            return;
        }
        if let Some((_, previous)) = self.images.remove(&id) {
            self.bytes -= previous.len();
            self.order.retain(|key| key != &id);
        }
        self.bytes += image.len();
        self.order.push_back(id.clone());
        self.images.insert(id, (revision, image));
        while self.images.len() > CACHE_ENTRIES || self.bytes > CACHE_BYTES {
            if let Some(oldest) = self.order.pop_front()
                && let Some((_, image)) = self.images.remove(&oldest)
            {
                self.bytes -= image.len();
            }
        }
    }
}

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
    let cached = api.thumbnail_cache.lock().await.get(&id, &expected);
    let bytes = if let Some(bytes) = cached {
        bytes
    } else {
        let Ok(Ok(permit)) = tokio::time::timeout(
            Duration::from_secs(2),
            api.thumbnail_workers.clone().acquire_owned(),
        )
        .await
        else {
            return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "1")]).into_response();
        };
        // A request ahead of this one may have populated the cache while we waited.
        let cached = api.thumbnail_cache.lock().await.get(&id, &expected);
        if let Some(bytes) = cached {
            bytes
        } else {
            let opened_id = id.clone();
            let source_revision = expected.clone();
            let decoded = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let bytes = generate(&file, format)?;
                if revision(&opened_id, &Entry::from_file(&file)?) != source_revision {
                    return Err(Error::Stale);
                }
                Ok(Bytes::from(bytes))
            })
            .await
            .unwrap_or(Err(Error::Inconsistent));
            match decoded {
                Ok(bytes) => bytes,
                Err(error) => return error_response(error),
            }
        }
    };

    let source_revision = expected.clone();
    let source_id = id.clone();
    let result = api
        .run_with_access(access.clone(), move |store| {
            let current = store.get(&source_id)?;
            if current.trashed() || current.revision != expected {
                return Err(Error::Stale);
            }
            Ok(current.hidden)
        })
        .await;
    match result {
        Ok(hidden) if !hidden || access.unlocked() => {
            api.thumbnail_cache
                .lock()
                .await
                .insert(id, source_revision.clone(), bytes.clone());
            image_response(bytes, &source_revision)
        }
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

fn image_response(bytes: Bytes, revision: &str) -> Response {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_tracks_revisions_and_evicts_the_least_recently_used_entry() {
        let mut cache = Cache::default();
        for index in 0..CACHE_ENTRIES {
            cache.insert(index.to_string(), "r1".into(), Bytes::from_static(b"frame"));
        }
        assert!(cache.get("0", "r1").is_some());
        cache.insert("new".into(), "r1".into(), Bytes::from_static(b"new"));
        assert!(cache.get("1", "r1").is_none());
        assert!(cache.get("0", "r1").is_some());
        assert!(cache.get("0", "r2").is_none());
        cache.insert("0".into(), "r2".into(), Bytes::from_static(b"replacement"));
        assert!(cache.get("0", "r1").is_none());
        assert_eq!(cache.get("0", "r2").unwrap(), "replacement");
        assert_eq!(cache.images.len(), CACHE_ENTRIES);
        assert_eq!(cache.order.len(), CACHE_ENTRIES);
        assert_eq!(cache.bytes, (CACHE_ENTRIES - 2) * 5 + 3 + 11);
    }

    #[test]
    fn cache_bounds_total_bytes_and_rejects_oversized_frames() {
        let mut cache = Cache::default();
        let frame = Bytes::from(vec![0; THUMBNAIL_BYTES_LIMIT]);
        let capacity = CACHE_BYTES / frame.len();
        for index in 0..=capacity {
            cache.insert(index.to_string(), "r1".into(), frame.clone());
        }
        assert!(cache.get("0", "r1").is_none());
        assert!(cache.get("1", "r1").is_some());
        assert_eq!(cache.images.len(), capacity);
        assert_eq!(cache.bytes, CACHE_BYTES);
        cache.insert(
            "oversized".into(),
            "r1".into(),
            Bytes::from(vec![0; THUMBNAIL_BYTES_LIMIT + 1]),
        );
        assert!(cache.get("oversized", "r1").is_none());
        assert_eq!(cache.bytes, CACHE_BYTES);
    }
}
