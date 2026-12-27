use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use arcdos_filesystem::Kind;
use arcdos_protocol::{connect::arcdos::files::v1 as service, proto::arcdos::files::v1 as pb};
use arcdos_protocol::{
    connect::arcdos::search::v1 as search_service, proto::arcdos::search::v1 as search_pb,
};
use arcdos_transfers::{Upload, UploadSpec};
use buffa_types::google::protobuf::Timestamp;
use connectrpc::{
    ConnectError, ErrorDetail, Limits, RequestContext, Response, ServiceRequest, ServiceResult,
};
use uuid::Uuid;

use super::{
    Error, FileApi, Result, VaultAccess,
    catalog::Change,
    faces::{Correction, Face, ScanStatus},
    index,
    live_transfers::Observer,
    progress::ScanWorkerStatus,
    semantic::{Candidate, EmbeddingKind, SemanticIndex, image_extension, project},
    store::{Resource, SearchHit, parse_id},
};

pub(super) fn router(api: Arc<FileApi>) -> axum::Router {
    let procedures = [
        service::FILE_SERVICE_GET_ENTRY_SPEC.procedure,
        service::FILE_SERVICE_LIST_ENTRIES_SPEC.procedure,
        service::FILE_SERVICE_CREATE_DIRECTORY_SPEC.procedure,
        service::FILE_SERVICE_MOVE_ENTRY_SPEC.procedure,
        service::FILE_SERVICE_COPY_ENTRY_SPEC.procedure,
        service::FILE_SERVICE_TRASH_ENTRY_SPEC.procedure,
        service::FILE_SERVICE_DELETE_TRASH_ENTRY_SPEC.procedure,
        service::FILE_SERVICE_RESTORE_ENTRY_SPEC.procedure,
        service::FILE_SERVICE_LIST_TRASH_SPEC.procedure,
        service::FILE_SERVICE_LIST_CHANGES_SPEC.procedure,
        service::FILE_SERVICE_SET_ENTRIES_HIDDEN_SPEC.procedure,
        service::FILE_SERVICE_SET_PROCESSING_OPTIONS_SPEC.procedure,
        service::FILE_SERVICE_SAVE_TEXT_SPEC.procedure,
        service::FILE_SERVICE_GET_STORAGE_BREAKDOWN_SPEC.procedure,
        service::TRANSFER_SERVICE_BEGIN_UPLOAD_SPEC.procedure,
        service::TRANSFER_SERVICE_GET_UPLOAD_SPEC.procedure,
        service::TRANSFER_SERVICE_COMMIT_UPLOAD_SPEC.procedure,
        service::TRANSFER_SERVICE_CANCEL_UPLOAD_SPEC.procedure,
        service::TRANSFER_SERVICE_LIST_ACTIVE_TRANSFERS_SPEC.procedure,
        search_service::SEARCH_SERVICE_SEARCH_FILES_SPEC.procedure,
        search_service::SEARCH_SERVICE_GET_INDEXING_STATUS_SPEC.procedure,
        search_service::SEARCH_SERVICE_SET_TAGS_SPEC.procedure,
        search_service::SEARCH_SERVICE_LIST_VECTOR_FILES_SPEC.procedure,
        search_service::SEARCH_SERVICE_GET_IMAGE_NEIGHBORS_SPEC.procedure,
        search_service::SEARCH_SERVICE_SET_IMAGE_TOPICS_SPEC.procedure,
        search_service::SEARCH_SERVICE_SET_PHOTO_PEOPLE_SPEC.procedure,
        search_service::SEARCH_SERVICE_GET_PHOTO_FACES_SPEC.procedure,
        search_service::SEARCH_SERVICE_UPDATE_PHOTO_FACE_SPEC.procedure,
    ];
    let connect = service::FileServiceExt::register(api.clone(), connectrpc::Router::new());
    let connect = service::TransferServiceExt::register(api.clone(), connect);
    let connect = search_service::SearchServiceExt::register(api, connect);
    let limits = Limits::default()
        .with_max_request_body_size(8192)
        .with_max_message_size(2 * 1024 * 1024)
        .with_element_memory_limit(4 * 1024 * 1024);
    let connect = procedures
        .iter()
        .fold(connect, |router, procedure| {
            let limits = if *procedure == service::FILE_SERVICE_SET_ENTRIES_HIDDEN_SPEC.procedure {
                limits.with_max_request_body_size(32 * 1024)
            } else if *procedure == service::FILE_SERVICE_SAVE_TEXT_SPEC.procedure {
                limits.with_max_request_body_size(800 * 1024)
            } else {
                limits
            };
            router.with_route_limits(procedure, limits)
        })
        .into_axum_service();
    procedures
        .iter()
        .fold(axum::Router::new(), |router, procedure| {
            router.route_service(procedure, connect.clone())
        })
}

#[allow(refining_impl_trait)]
impl search_service::SearchService for FileApi {
    async fn search_files(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::SearchFilesRequest>,
    ) -> ServiceResult<search_pb::SearchFilesResponse> {
        let request = request.to_owned_message();
        let limit = match request.limit {
            0 => 40,
            1..=100 => request.limit as usize,
            _ => return Err(Error::Invalid("invalid search result limit").into()),
        };
        let expression = index::search_expression(&request.query)?;
        let scope = request.filters.folder_id.clone();
        let kind = match request.filters.kind.to_i32() {
            0 => None,
            kind @ (1 | 2) => Some(i64::from(kind)),
            _ => return Err(Error::Invalid("invalid search entry kind").into()),
        };
        let mut filters = index::SearchFilter {
            kind,
            extensions: index::normalized_extensions(request.filters.extensions.clone())?,
            tags: index::normalized_tags(request.filters.tags.clone())?,
            modified_from: request.filters.modified_from_seconds,
            modified_before: request.filters.modified_before_seconds,
            ..Default::default()
        };
        if matches!((filters.modified_from, filters.modified_before), (Some(from), Some(before)) if from >= before)
        {
            return Err(Error::Invalid("invalid search date range").into());
        }
        let candidate_limit = if scope.is_empty() && filters.is_empty() {
            2 * (limit + 1)
        } else {
            100
        };
        let access = self.rpc_vault_access(&ctx);
        let vault_unlocked = access.validate()?;
        let candidates = if request.semantic_enabled.unwrap_or(true)
            && !expression.is_empty()
            && kind != Some(2)
        {
            let image = self.image_semantic.as_ref().filter(|_| {
                filters.extensions.is_empty()
                    || filters
                        .extensions
                        .iter()
                        .any(|extension| image_extension(extension))
            });
            let (text, image) = tokio::join!(
                search_candidates(
                    self.semantic.as_ref(),
                    request.query.clone(),
                    candidate_limit,
                    vault_unlocked,
                ),
                search_candidates(image, request.query, candidate_limit, vault_unlocked),
            );
            [text, image]
        } else {
            [Vec::new(), Vec::new()]
        };
        let (hits, has_more) = self
            .run_with_access(access.clone(), move |store| {
                filters.folder_prefix = store.search_folder_prefix(&scope)?;
                let (hits, has_more) = store.search(&expression, &filters, limit)?;
                if candidates.iter().all(Vec::is_empty) {
                    return Ok((hits, has_more));
                }
                let [text, image] = candidates.map(|candidates| {
                    if candidates.is_empty() {
                        return Vec::new();
                    }
                    let mut hits = store.semantic_hits(candidates).unwrap_or_else(|error| {
                        tracing::debug!(%error, "semantic candidates could not be verified");
                        Vec::new()
                    });
                    hits.retain(|hit| {
                        filters.matches(&hit.path, &hit.entry.name, &hit.entry.entry, &hit.tags)
                    });
                    hits
                });
                Ok(merge_search([hits, text, image], limit, has_more))
            })
            .await?;
        let (hits, links) = tokio::task::spawn_blocking(move || {
            let links = search_links(&hits);
            (hits, links)
        })
        .await
        .map_err(|_| Error::Inconsistent)?;
        access.validate()?;
        Response::ok(search_pb::SearchFilesResponse {
            hits: hits
                .into_iter()
                .map(|hit| search_pb::SearchHit {
                    entry: to_entry(hit.entry).into(),
                    path: hit.path,
                    tags: hit.tags,
                    semantic_distance: hit.embedding.as_ref().map(|embedding| embedding.distance),
                    position: hit
                        .embedding
                        .map(|embedding| {
                            vector_position(
                                embedding.kind,
                                embedding.model_id,
                                project(&embedding.vector),
                            )
                        })
                        .into(),
                    ..Default::default()
                })
                .collect(),
            has_more,
            links,
            ..Default::default()
        })
    }

    async fn get_indexing_status(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, search_pb::GetIndexingStatusRequest>,
    ) -> ServiceResult<search_pb::GetIndexingStatusResponse> {
        let mut progress = self.indexing.snapshot();
        let mut faces = self.indexing.face_snapshot();
        let mut captions = self.indexing.caption_snapshot();
        let model = faces.model.clone();
        let caption_model = captions.model.clone();
        let max_file_bytes = faces.max_file_bytes;
        let access = self.rpc_vault_access(&ctx);
        if !access.validate()?
            && let Some(((total, pending, waiting), visible_faces, visible_captions)) = self
                .run_with_access(access.clone(), move |store| {
                    let Some(native) = store.visible_indexing_progress()? else {
                        return Ok(None);
                    };
                    // Recheck visibility after a vault change instead of exposing
                    // counters cached before files were hidden.
                    let faces = model
                        .map(|model| store.face_progress(&model, max_file_bytes))
                        .transpose()?;
                    let captions = caption_model
                        .map(|model| store.caption_progress(&model))
                        .transpose()?;
                    Ok(Some((native, faces, captions)))
                })
                .await?
        {
            progress.total_items = total;
            progress.pending_items = pending;
            progress.completed_items = total.saturating_sub(pending);
            progress.retrying = waiting;
            progress.semantic_active = false;
            if let Some(counts) = visible_faces {
                faces.counts = counts;
                faces.counts_ready = true;
                faces.active = faces.worker == ScanWorkerStatus::Ready
                    && (counts.pending > 0 || counts.failed > 0);
            }
            if let Some(counts) = visible_captions {
                captions.counts = Some(counts);
                captions.active = captions.worker == ScanWorkerStatus::Ready && counts.pending > 0;
            }
        }
        access.validate()?;
        let caption_counts = captions.counts.unwrap_or_default();
        Response::ok(search_pb::GetIndexingStatusResponse {
            scanning: progress.scanning,
            pending_items: progress.pending_items,
            completed_items: progress.completed_items,
            total_items: progress.total_items,
            semantic_active: progress.semantic_active,
            retrying: progress.retrying,
            face_scanning: search_pb::FaceScanningProgress {
                processed_files: faces.counts.processed,
                pending_files: faces.counts.pending,
                failed_files: faces.counts.failed,
                detected_faces: faces.counts.detected,
                worker_status: face_worker_status(faces.worker).into(),
                active: faces.active,
                counts_ready: faces.counts_ready,
                unsupported_files: faces.counts.unsupported,
                oversized_files: faces.counts.oversized,
                empty_files: faces.counts.empty,
                paused_files: faces.counts.paused,
                max_file_bytes: faces.max_file_bytes,
                ..Default::default()
            }
            .into(),
            caption_scanning: Some(search_pb::CaptionScanningProgress {
                processed_files: caption_counts.processed,
                pending_files: caption_counts.pending,
                skipped_files: caption_counts.skipped,
                failed_files: caption_counts.failed,
                worker_status: caption_worker_status(captions.worker).into(),
                active: captions.active,
                counts_ready: captions.counts.is_some(),
                ..Default::default()
            })
            .into(),
            ..Default::default()
        })
    }

    async fn set_tags(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::SetTagsRequest>,
    ) -> ServiceResult<search_pb::SetTagsResponse> {
        let request = request.to_owned_message();
        let tags = self
            .run_visible(&ctx, move |store| {
                store.set_tags(&request.entry_id, &request.expected_revision, request.tags)
            })
            .await?;
        Response::ok(search_pb::SetTagsResponse {
            tags,
            ..Default::default()
        })
    }

    async fn list_vector_files(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::ListVectorFilesRequest>,
    ) -> ServiceResult<search_pb::ListVectorFilesResponse> {
        let request = request.to_owned_message();
        let access = self.rpc_vault_access(&ctx);
        let text = self
            .semantic
            .as_ref()
            .and_then(SemanticIndex::vector_source);
        let image = self
            .image_semantic
            .as_ref()
            .and_then(SemanticIndex::vector_source);
        let (files, next_page_token) = self
            .run_with_access(access.clone(), move |store| {
                store.vector_files(
                    &request.page_token,
                    request.photos_only,
                    request.include_videos,
                )
            })
            .await?;
        let files = tokio::task::spawn_blocking(move || {
            let text = text.as_ref().map(|source| source.open()).transpose()?;
            let image = image.as_ref().map(|source| source.open()).transpose()?;
            files
                .into_iter()
                .map(|file| {
                    let hit = file.hit;
                    let (reader, kind) = if file.content_hash.is_some() {
                        (&text, EmbeddingKind::Text)
                    } else {
                        (&image, EmbeddingKind::Image)
                    };
                    let vector = if file.indexed
                        && let Some(reader) = reader
                    {
                        reader.file(
                            &hit.entry.id,
                            &hit.entry.revision,
                            file.content_hash.as_deref(),
                        )?
                    } else {
                        None
                    };
                    let (position, suggested_image_topic) = vector.map_or_else(
                        || (None, String::new()),
                        |vector| {
                            (
                                Some(vector_position(kind, vector.model_id, vector.position)),
                                vector.image_topic,
                            )
                        },
                    );
                    let image_topic_manual = file.image_topic_override.is_some();
                    let image_topic = file
                        .image_topic_override
                        .unwrap_or_else(|| suggested_image_topic.clone());
                    let (faces, pets) = file
                        .faces
                        .into_iter()
                        .map(photo_face)
                        .partition(|face| face.animal_type.is_empty());
                    Ok(search_pb::VectorFile {
                        entry: to_entry(hit.entry).into(),
                        path: hit.path,
                        tags: hit.tags,
                        position: position.into(),
                        image_topic,
                        image_topic_manual,
                        suggested_image_topic,
                        supports_image_topic: file.supports_image_topic,
                        photo_people: file.photo_people,
                        faces,
                        pets,
                        animal_types: file.animal_types,
                        capture_date: file.capture_date,
                        ..Default::default()
                    })
                })
                .collect::<std::result::Result<Vec<_>, super::semantic::SemanticError>>()
        })
        .await
        .map_err(|_| Error::Inconsistent)?
        .map_err(|error| {
            tracing::debug!(%error, "could not read workspace vector data");
            Error::Inconsistent
        })?;
        access.validate()?;
        Response::ok(search_pb::ListVectorFilesResponse {
            files,
            next_page_token,
            ..Default::default()
        })
    }

    async fn get_image_neighbors(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::GetImageNeighborsRequest>,
    ) -> ServiceResult<search_pb::GetImageNeighborsResponse> {
        let request = request.to_owned_message();
        let id = parse_id(&request.entry_id)?;
        if request.revision.is_empty() || request.revision.len() > 128 {
            return Err(Error::Invalid("invalid image revision").into());
        }
        let access = self.rpc_vault_access(&ctx);
        let vault_unlocked = access.validate()?;
        let Some(index) = &self.image_semantic else {
            return Response::ok(search_pb::GetImageNeighborsResponse::default());
        };
        let revision = request.revision;
        let (source_id, source_revision) = (id.clone(), revision.clone());
        if !self
            .run_with_access(access.clone(), move |store| {
                store.has_current_image(&source_id, &source_revision)
            })
            .await?
        {
            return Response::ok(search_pb::GetImageNeighborsResponse::default());
        }
        let matches = tokio::time::timeout(
            Duration::from_secs(1),
            index.image_neighbors(id.clone(), revision.clone(), vault_unlocked),
        )
        .await
        .map_err(|_| ConnectError::unavailable("image connections are busy"))?
        .map_err(|error| {
            tracing::debug!(%error, "could not read image connections");
            ConnectError::unavailable("image connections are unavailable")
        })?;
        let matches = self
            .run_with_access(access, move |store| {
                store.current_image_neighbors(&id, &revision, matches)
            })
            .await?;
        Response::ok(search_pb::GetImageNeighborsResponse {
            neighbors: matches
                .into_iter()
                .map(|hit| search_pb::ImageNeighbor {
                    entry_id: hit.source.file_id,
                    revision: hit.source.revision,
                    similarity: 1.0 - hit.distance,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        })
    }

    async fn set_image_topics(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::SetImageTopicsRequest>,
    ) -> ServiceResult<search_pb::SetImageTopicsResponse> {
        let request = request.to_owned_message();
        let targets = request
            .targets
            .into_iter()
            .map(|target| (target.entry_id, target.expected_revision))
            .collect();
        let topic = self
            .run_visible(&ctx, move |store| {
                store.set_image_topics(targets, request.topic)
            })
            .await?;
        Response::ok(search_pb::SetImageTopicsResponse {
            topic,
            ..Default::default()
        })
    }

    async fn set_photo_people(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::SetPhotoPeopleRequest>,
    ) -> ServiceResult<search_pb::SetPhotoPeopleResponse> {
        let request = request.to_owned_message();
        let people = self
            .run_visible(&ctx, move |store| {
                store.set_photo_people(
                    &request.entry_id,
                    &request.expected_revision,
                    request.people,
                )
            })
            .await?;
        Response::ok(search_pb::SetPhotoPeopleResponse {
            people,
            ..Default::default()
        })
    }

    async fn get_photo_faces(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::GetPhotoFacesRequest>,
    ) -> ServiceResult<search_pb::GetPhotoFacesResponse> {
        let request = request.to_owned_message();
        let progress = self.indexing.face_snapshot();
        let worker_status = face_worker_status(progress.worker);
        let max_file_bytes = progress.max_file_bytes;
        let ((faces, groups, scan_complete), scan_status) = self
            .run_visible(&ctx, move |store| {
                let result = store.photo_faces(
                    &request.entry_id,
                    &request.expected_revision,
                    request.omit_groups,
                    request.pets_only,
                )?;
                let status = store.face_scan_status(
                    &request.entry_id,
                    &request.expected_revision,
                    &progress,
                )?;
                Ok((result, status))
            })
            .await?;
        let scan_status = match scan_status {
            ScanStatus::Pending => search_pb::FaceScanStatus::Pending,
            ScanStatus::Processed => search_pb::FaceScanStatus::Processed,
            ScanStatus::Failed => search_pb::FaceScanStatus::Failed,
            ScanStatus::Paused => search_pb::FaceScanStatus::Paused,
            ScanStatus::Oversized => search_pb::FaceScanStatus::Oversized,
            ScanStatus::Empty => search_pb::FaceScanStatus::Empty,
            ScanStatus::Unsupported => search_pb::FaceScanStatus::Unsupported,
        };
        Response::ok(search_pb::GetPhotoFacesResponse {
            faces: faces.into_iter().map(photo_face).collect(),
            groups: groups
                .into_iter()
                .map(|(group_id, name)| search_pb::PhotoFaceGroup {
                    group_id,
                    name,
                    ..Default::default()
                })
                .collect(),
            scan_complete,
            scan_status: scan_status.into(),
            worker_status: worker_status.into(),
            max_file_bytes,
            ..Default::default()
        })
    }

    async fn update_photo_face(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::UpdatePhotoFaceRequest>,
    ) -> ServiceResult<search_pb::UpdatePhotoFaceResponse> {
        use search_pb::update_photo_face_request::Change;
        let request = request.to_owned_message();
        let change = match request.change {
            Some(Change::GroupName(name)) => Correction::Name(name, request.expected_group_id),
            Some(Change::MoveToGroup(group)) => Correction::Move(group),
            Some(Change::Separate(true)) => Correction::Separate,
            Some(Change::Hidden(hidden)) => Correction::Hidden(hidden),
            Some(Change::Ungroup(group)) => Correction::Ungroup(group),
            Some(Change::MergeGroups(merge)) => Correction::Merge {
                groups: merge.group_ids,
                name: merge.name,
                target_group: merge.target_group_id,
                expected_group: request.expected_group_id,
            },
            _ => return Err(Error::Invalid("choose a face correction").into()),
        };
        let face = self
            .run_visible(&ctx, move |store| {
                store.correct_photo_face(
                    &request.entry_id,
                    &request.expected_revision,
                    &request.face_id,
                    change,
                )
            })
            .await?;
        Response::ok(search_pb::UpdatePhotoFaceResponse {
            face: Some(photo_face(face)).into(),
            ..Default::default()
        })
    }
}

fn face_worker_status(status: ScanWorkerStatus) -> search_pb::FaceWorkerStatus {
    match status {
        ScanWorkerStatus::NotConfigured => search_pb::FaceWorkerStatus::NotConfigured,
        ScanWorkerStatus::Checking => search_pb::FaceWorkerStatus::Checking,
        ScanWorkerStatus::Ready => search_pb::FaceWorkerStatus::Ready,
        ScanWorkerStatus::Unavailable => search_pb::FaceWorkerStatus::Unavailable,
        ScanWorkerStatus::ModelsUnavailable => search_pb::FaceWorkerStatus::ModelsUnavailable,
    }
}

fn caption_worker_status(status: ScanWorkerStatus) -> search_pb::CaptionWorkerStatus {
    match status {
        ScanWorkerStatus::NotConfigured => search_pb::CaptionWorkerStatus::NotConfigured,
        ScanWorkerStatus::Checking => search_pb::CaptionWorkerStatus::Checking,
        ScanWorkerStatus::Ready => search_pb::CaptionWorkerStatus::Ready,
        ScanWorkerStatus::Unavailable => search_pb::CaptionWorkerStatus::Unavailable,
        ScanWorkerStatus::ModelsUnavailable => search_pb::CaptionWorkerStatus::ModelsUnavailable,
    }
}

fn photo_face(face: Face) -> search_pb::PhotoFace {
    let [left, top, right, bottom] = face.bounds;
    search_pb::PhotoFace {
        face_id: face.id,
        group_id: face.group_id,
        group_name: face.name,
        left,
        top,
        right,
        bottom,
        hidden: face.hidden,
        manual: face.manual,
        thumbnail: face.thumbnail,
        source_label: face.source_label,
        animal_type: face.animal_type,
        ..Default::default()
    }
}

fn vector_position(
    kind: EmbeddingKind,
    model_id: String,
    [x, y, z]: [f32; 3],
) -> search_pb::VectorPosition {
    let space = match kind {
        EmbeddingKind::Text => search_pb::VectorSpace::Text,
        EmbeddingKind::Image => search_pb::VectorSpace::Image,
    };
    search_pb::VectorPosition {
        space: space.into(),
        model_id,
        x,
        y,
        z,
        ..Default::default()
    }
}

async fn search_candidates(
    index: Option<&SemanticIndex>,
    query: String,
    limit: usize,
    vault_unlocked: bool,
) -> Vec<Candidate> {
    let Some(index) = index else {
        return Vec::new();
    };
    tokio::time::timeout(
        Duration::from_secs(1),
        index.candidates(query, limit, vault_unlocked),
    )
    .await
    .ok()
    .and_then(std::result::Result::ok)
    .unwrap_or_default()
}

fn merge_search(
    sources: [Vec<SearchHit>; 3],
    limit: usize,
    keyword_has_more: bool,
) -> (Vec<SearchHit>, bool) {
    // Fuse independent rankings because BM25 and cosine scores in different models have different scales.
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut ranked: Vec<(SearchHit, f64)> = Vec::new();
    for hits in sources {
        for (rank, hit) in hits.into_iter().enumerate() {
            let score = 1.0 / (61 + rank) as f64;
            if let Some(&position) = positions.get(&hit.entry.id) {
                ranked[position].1 += score;
                if ranked[position].0.embedding.is_none() {
                    ranked[position].0.embedding = hit.embedding;
                }
            } else {
                positions.insert(hit.entry.id.clone(), ranked.len());
                ranked.push((hit, score));
            }
        }
    }
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let has_more = keyword_has_more || ranked.len() > limit;
    let hits = ranked.into_iter().take(limit).map(|(hit, _)| hit).collect();
    (hits, has_more)
}

fn search_links(hits: &[SearchHit]) -> Vec<search_pb::SearchLink> {
    // Each result can nominate its strongest neighbor. Deduplication keeps the graph sparse.
    let semantic: Vec<_> = hits
        .iter()
        .filter_map(|hit| {
            hit.embedding
                .as_ref()
                .map(|embedding| (&hit.entry.id, embedding))
        })
        .collect();
    let mut strongest = vec![None; semantic.len()];
    for (i, (_, left)) in semantic.iter().enumerate() {
        for (j, (_, right)) in semantic.iter().enumerate().skip(i + 1) {
            if left.kind != right.kind || left.model_id != right.model_id {
                continue;
            }
            let similarity = left
                .vector
                .iter()
                .zip(&right.vector)
                .map(|(a, b)| a * b)
                .sum::<f32>()
                .clamp(-1.0, 1.0);
            if similarity < left.kind.link_threshold() {
                continue;
            }
            for (from, to) in [(i, j), (j, i)] {
                if strongest[from].is_none_or(|(_, best)| similarity > best) {
                    strongest[from] = Some((to, similarity));
                }
            }
        }
    }
    let mut seen = HashSet::new();
    strongest
        .into_iter()
        .enumerate()
        .filter_map(|(i, neighbor)| {
            let (j, similarity) = neighbor?;
            seen.insert((i.min(j), i.max(j)))
                .then(|| search_pb::SearchLink {
                    source_id: semantic[i].0.clone(),
                    target_id: semantic[j].0.clone(),
                    similarity,
                    ..Default::default()
                })
        })
        .collect()
}

#[allow(refining_impl_trait)]
impl service::FileService for FileApi {
    async fn set_processing_options(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::SetProcessingOptionsRequest>,
    ) -> ServiceResult<pb::SetProcessingOptionsResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run_visible(&ctx, move |store| {
                store.set_processing_options(
                    &request.entry_id,
                    &request.expected_revision,
                    request.indexing_disabled,
                    request.face_matching_disabled,
                )
            })
            .await?;
        Response::ok(pb::SetProcessingOptionsResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }
    async fn get_entry(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::GetEntryRequest>,
    ) -> ServiceResult<pb::GetEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run_visible(&ctx, move |store| {
                store.get_path(&request.entry_id, &request.path)
            })
            .await?;
        Response::ok(pb::GetEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn list_entries(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::ListEntriesRequest>,
    ) -> ServiceResult<pb::ListEntriesResponse> {
        let request = request.to_owned_message();
        let page = self
            .run_visible(&ctx, move |store| {
                store.list(&request.parent_id, request.page_size, &request.page_token)
            })
            .await?;
        Response::ok(pb::ListEntriesResponse {
            entries: page.entries.into_iter().map(to_entry).collect(),
            next_page_token: page.next,
            total_entries: Some(page.total),
            ..Default::default()
        })
    }

    async fn create_directory(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::CreateDirectoryRequest>,
    ) -> ServiceResult<pb::CreateDirectoryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run_visible(&ctx, move |store| {
                store.create_directory(
                    &request.parent_id,
                    &request.name,
                    &request.expected_parent_revision,
                )
            })
            .await?;
        Response::ok(pb::CreateDirectoryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn move_entry(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::MoveEntryRequest>,
    ) -> ServiceResult<pb::MoveEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run_visible(&ctx, move |store| {
                store.move_entry(
                    &request.entry_id,
                    &request.expected_revision,
                    &request.destination_parent_id,
                    &request.name,
                    &request.expected_parent_revision,
                    &request.replace_revisions,
                )
            })
            .await?;
        Response::ok(pb::MoveEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn copy_entry(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::CopyEntryRequest>,
    ) -> ServiceResult<pb::CopyEntryResponse> {
        let request = request.to_owned_message();
        let job = self
            .run_visible(&ctx, move |store| {
                store.plan_copy(
                    &request.entry_id,
                    &request.expected_revision,
                    &request.destination_parent_id,
                    &request.name,
                    &request.expected_parent_revision,
                    &request.replace_revision,
                )
            })
            .await?;
        let job = tokio::task::spawn_blocking(move || job.copy())
            .await
            .map_err(|_| Error::Inconsistent)??;
        let entry = self
            .run_visible(&ctx, move |store| store.finish_copy(job))
            .await?;
        Response::ok(pb::CopyEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn trash_entry(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::TrashEntryRequest>,
    ) -> ServiceResult<pb::TrashEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run_visible(&ctx, move |store| {
                store.trash(&request.entry_id, &request.expected_revision)
            })
            .await?;
        Response::ok(pb::TrashEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn delete_trash_entry(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::DeleteTrashEntryRequest>,
    ) -> ServiceResult<pb::DeleteTrashEntryResponse> {
        let request = request.to_owned_message();
        self.run_visible(&ctx, move |store| {
            store.delete_trash_entry(&request.entry_id, &request.expected_revision)
        })
        .await?;
        Response::ok(pb::DeleteTrashEntryResponse::default())
    }

    async fn restore_entry(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::RestoreEntryRequest>,
    ) -> ServiceResult<pb::RestoreEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run_visible(&ctx, move |store| {
                store.restore(
                    &request.entry_id,
                    &request.expected_revision,
                    &request.replace_revisions,
                )
            })
            .await?;
        Response::ok(pb::RestoreEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn list_trash(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::ListTrashRequest>,
    ) -> ServiceResult<pb::ListTrashResponse> {
        let request = request.to_owned_message();
        let page = self
            .run_visible(&ctx, move |store| {
                store.list_trash(request.page_size, &request.page_token)
            })
            .await?;
        Response::ok(pb::ListTrashResponse {
            entries: page.entries.into_iter().map(to_entry).collect(),
            next_page_token: page.next,
            total_entries: Some(page.total),
            ..Default::default()
        })
    }

    async fn list_changes(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::ListChangesRequest>,
    ) -> ServiceResult<pb::ListChangesResponse> {
        let (after, size) = (request.after_sequence, request.page_size);
        let changes = self
            .run_visible(&ctx, move |store| store.changes(after, size))
            .await?;
        let next_sequence = changes.last().map_or(after, |change| change.sequence);
        Response::ok(pb::ListChangesResponse {
            changes: changes.into_iter().map(to_change).collect(),
            next_sequence,
            ..Default::default()
        })
    }

    async fn save_text(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::SaveTextRequest>,
    ) -> ServiceResult<pb::SaveTextResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run_visible(&ctx, move |store| {
                store.save_text(&request.entry_id, &request.expected_revision, &request.text)
            })
            .await?;
        Response::ok(pb::SaveTextResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn get_storage_breakdown(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, pb::GetStorageBreakdownRequest>,
    ) -> ServiceResult<pb::GetStorageBreakdownResponse> {
        let breakdown = self
            .run_visible(&ctx, |store| store.storage_file_types())
            .await?;
        Response::ok(pb::GetStorageBreakdownResponse {
            file_types: breakdown
                .into_iter()
                .map(|(extension, size_bytes)| pb::StorageFileType {
                    extension,
                    size_bytes,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        })
    }

    async fn set_entries_hidden(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::SetEntriesHiddenRequest>,
    ) -> ServiceResult<pb::SetEntriesHiddenResponse> {
        let request = request.to_owned_message();
        self.run_visible(&ctx, move |store| {
            if !store.vault_unlocked() {
                return Err(Error::VaultLocked);
            }
            store.set_entries_hidden(&request.entry_ids, request.hidden)
        })
        .await?;
        Response::ok(pb::SetEntriesHiddenResponse::default())
    }
}

#[allow(refining_impl_trait)]
impl service::TransferService for FileApi {
    async fn list_active_transfers(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, pb::ListActiveTransfersRequest>,
    ) -> ServiceResult<pb::ListActiveTransfersResponse> {
        let observer = Observer::from_request(ctx.headers(), ctx.extensions())
            .ok_or_else(|| ConnectError::unauthenticated("sign-in required"))?;
        let active = self.live_transfers.clone();
        let transfers = self
            .run_visible(&ctx, move |store| Ok(active.list(store, observer)))
            .await?;
        Response::ok(pb::ListActiveTransfersResponse {
            transfers,
            ..Default::default()
        })
    }

    async fn begin_upload(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::BeginUploadRequest>,
    ) -> ServiceResult<pb::BeginUploadResponse> {
        let digest = request
            .sha256
            .try_into()
            .map_err(|_| Error::Invalid("SHA-256 must be 32 bytes"))?;
        let length = request.size_bytes;
        let request = request.to_owned_message();
        let target = self
            .run_visible(&ctx, move |store| {
                store.upload_target(
                    &request.parent_id,
                    &request.name,
                    &request.expected_parent_revision,
                    &request.replace_revision,
                )
            })
            .await?;
        let upload = self
            .uploads
            .create(UploadSpec {
                target,
                length,
                sha256: digest,
            })
            .await
            .map_err(Error::from)?;
        self.live_transfers.upload(
            &upload,
            Observer::from_request(ctx.headers(), ctx.extensions()),
        );
        Response::ok(pb::BeginUploadResponse {
            upload: to_upload(upload).into(),
            ..Default::default()
        })
    }

    async fn get_upload(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::GetUploadRequest>,
    ) -> ServiceResult<pb::GetUploadResponse> {
        let id = upload_id(request.upload_id)?;
        let upload = self
            .authorized_upload(id, self.rpc_vault_access(&ctx))
            .await?;
        Response::ok(pb::GetUploadResponse {
            upload: to_upload(upload).into(),
            ..Default::default()
        })
    }

    async fn commit_upload(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::CommitUploadRequest>,
    ) -> ServiceResult<pb::CommitUploadResponse> {
        let id = upload_id(request.upload_id)?;
        let expected = request.expected_parent_revision.to_owned();
        let replacement = request.replace_revision.to_owned();
        let entry = self
            .commit(id, expected, replacement, self.rpc_vault_access(&ctx))
            .await?;
        self.live_transfers.remove(id);
        Response::ok(pb::CommitUploadResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn cancel_upload(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, pb::CancelUploadRequest>,
    ) -> ServiceResult<pb::CancelUploadResponse> {
        let id = upload_id(request.upload_id)?;
        self.authorized_upload(id, self.rpc_vault_access(&ctx))
            .await?;
        self.uploads.cancel(id).await.map_err(Error::from)?;
        self.live_transfers.remove(id);
        Response::ok(pb::CancelUploadResponse::default())
    }
}

impl FileApi {
    async fn commit(
        &self,
        id: Uuid,
        expected: String,
        replacement: String,
        access: VaultAccess,
    ) -> Result<Resource> {
        let upload_id = id.to_string();
        let result = match self.authorized_upload(id, access.clone()).await {
            Ok(_) => self.uploads.prepare_commit(id).await.map_err(Error::from),
            Err(error) => Err(error),
        };
        let prepared = match result {
            Ok(prepared) => prepared,
            Err(Error::NotFound) => {
                return self
                    .run_with_access(access, move |store| {
                        store.committed_upload(&upload_id)?.ok_or(Error::NotFound)
                    })
                    .await;
            }
            Err(error) => return Err(error),
        };
        let (entry, prepared) = self
            .run_with_access(access, move |store| {
                let entry = if prepared.is_staged() {
                    let target = &prepared.upload().target;
                    let expected = if expected.is_empty() {
                        &target.parent_revision
                    } else {
                        &expected
                    };
                    store.publish_upload(
                        &upload_id,
                        target,
                        expected,
                        prepared.staging_name(),
                        &prepared.identity(),
                        if replacement.is_empty() {
                            &target.replace_revision
                        } else {
                            &replacement
                        },
                    )?
                } else {
                    store
                        .committed_upload(&upload_id)?
                        .ok_or(Error::Inconsistent)?
                };
                Ok((entry, prepared))
            })
            .await?;
        prepared.finish().await?;
        Ok(entry)
    }
}

fn upload_id(id: &str) -> Result<Uuid> {
    Uuid::try_parse(id).map_err(|_| Error::Invalid("invalid upload ID"))
}

fn to_entry(resource: Resource) -> pb::Entry {
    let kind = match resource.entry.kind {
        Kind::File => pb::EntryKind::File,
        Kind::Directory => pb::EntryKind::Directory,
    };
    let trashed = resource.trashed();
    pb::Entry {
        entry_id: resource.id,
        parent_id: resource.parent_id,
        name: resource.name,
        kind: kind.into(),
        size_bytes: if kind == pb::EntryKind::File {
            resource.entry.size
        } else {
            0
        },
        revision: resource.revision,
        modified_at: timestamp(resource.entry.mtime_sec, resource.entry.mtime_nsec as i32).into(),
        trashed,
        hidden: resource.hidden,
        indexing_disabled: resource.processing.indexing_disabled,
        face_matching_disabled: resource.processing.face_matching_disabled,
        indexing_disabled_by_parent: resource.processing.indexing_disabled_by_parent,
        face_matching_disabled_by_parent: resource.processing.face_matching_disabled_by_parent,
        ..Default::default()
    }
}

fn to_change(change: Change) -> pb::Change {
    let kind = match change.kind {
        1 => pb::ChangeKind::Created,
        2 => pb::ChangeKind::Moved,
        3 => pb::ChangeKind::Copied,
        4 => pb::ChangeKind::Trashed,
        5 => pb::ChangeKind::Restored,
        6 => pb::ChangeKind::Uploaded,
        7 => pb::ChangeKind::Modified,
        8 => pb::ChangeKind::Removed,
        9 => pb::ChangeKind::VisibilityChanged,
        _ => pb::ChangeKind::Unspecified,
    };
    pb::Change {
        sequence: change.sequence,
        entry_id: change.entry_id,
        kind: kind.into(),
        occurred_at: timestamp(change.seconds, change.nanos).into(),
        ..Default::default()
    }
}

fn to_upload(upload: Upload) -> pb::Upload {
    pb::Upload {
        upload_id: upload.id.to_string(),
        size_bytes: upload.length,
        committed_offset: upload.offset,
        ..Default::default()
    }
}

fn timestamp(seconds: i64, nanos: i32) -> Timestamp {
    Timestamp {
        seconds,
        nanos,
        ..Default::default()
    }
}

impl From<Error> for ConnectError {
    fn from(error: Error) -> Self {
        let message = error.message();
        match error {
            Error::Invalid(_) => Self::invalid_argument(message),
            Error::NotFound => Self::not_found(message),
            Error::Exists => Self::already_exists(message),
            Error::ReplacementRequired(files) => {
                let detail = pb::ReplacementRequired {
                    files: files
                        .into_iter()
                        .map(|(path, revision)| pb::Replacement {
                            path,
                            revision,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                };
                Self::already_exists(message).with_detail(ErrorDetail::from_message(
                    "arcdos.files.v1.ReplacementRequired",
                    &detail,
                ))
            }
            Error::Stale => Self::aborted(message),
            Error::Conflict(_) => Self::failed_precondition(message),
            Error::Forbidden => Self::permission_denied(message),
            Error::VaultLocked => Self::unauthenticated(message),
            Error::Exhausted => Self::resource_exhausted(message),
            _ => Self::internal(message).with_source(error),
        }
    }
}
