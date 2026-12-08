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
use arcdos_transfers::{TransferError, Upload, UploadSpec};
use buffa_types::google::protobuf::Timestamp;
use connectrpc::{
    ConnectError, ErrorDetail, Limits, RequestContext, Response, ServiceRequest, ServiceResult,
};
use uuid::Uuid;

use super::{
    Error, FileApi, Result,
    catalog::Change,
    faces::{Correction, Face},
    index,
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
        service::FILE_SERVICE_RESTORE_ENTRY_SPEC.procedure,
        service::FILE_SERVICE_LIST_TRASH_SPEC.procedure,
        service::FILE_SERVICE_LIST_CHANGES_SPEC.procedure,
        service::TRANSFER_SERVICE_BEGIN_UPLOAD_SPEC.procedure,
        service::TRANSFER_SERVICE_GET_UPLOAD_SPEC.procedure,
        service::TRANSFER_SERVICE_COMMIT_UPLOAD_SPEC.procedure,
        service::TRANSFER_SERVICE_CANCEL_UPLOAD_SPEC.procedure,
        search_service::SEARCH_SERVICE_SEARCH_FILES_SPEC.procedure,
        search_service::SEARCH_SERVICE_GET_INDEXING_STATUS_SPEC.procedure,
        search_service::SEARCH_SERVICE_SET_TAGS_SPEC.procedure,
        search_service::SEARCH_SERVICE_LIST_VECTOR_FILES_SPEC.procedure,
        search_service::SEARCH_SERVICE_GET_IMAGE_NEIGHBORS_SPEC.procedure,
        search_service::SEARCH_SERVICE_SET_IMAGE_TOPICS_SPEC.procedure,
        search_service::SEARCH_SERVICE_SET_PHOTO_PEOPLE_SPEC.procedure,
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
        _ctx: RequestContext,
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
                    candidate_limit
                ),
                search_candidates(image, request.query, candidate_limit),
            );
            [text, image]
        } else {
            [Vec::new(), Vec::new()]
        };
        let (hits, has_more) = self
            .run(move |store| {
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
        _ctx: RequestContext,
        _request: ServiceRequest<'_, search_pb::GetIndexingStatusRequest>,
    ) -> ServiceResult<search_pb::GetIndexingStatusResponse> {
        let progress = self.indexing.snapshot();
        Response::ok(search_pb::GetIndexingStatusResponse {
            scanning: progress.scanning,
            pending_items: progress.pending_items,
            completed_items: progress.completed_items,
            total_items: progress.total_items,
            semantic_active: progress.semantic_active,
            retrying: progress.retrying,
            ..Default::default()
        })
    }

    async fn set_tags(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::SetTagsRequest>,
    ) -> ServiceResult<search_pb::SetTagsResponse> {
        let request = request.to_owned_message();
        let tags = self
            .run(move |store| {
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
        _ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::ListVectorFilesRequest>,
    ) -> ServiceResult<search_pb::ListVectorFilesResponse> {
        let request = request.to_owned_message();
        let text = self
            .semantic
            .as_ref()
            .and_then(SemanticIndex::vector_source);
        let image = self
            .image_semantic
            .as_ref()
            .and_then(SemanticIndex::vector_source);
        let (files, next_page_token) = self
            .run(move |store| store.vector_files(&request.page_token, request.photos_only))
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
                        faces: file.faces.into_iter().map(photo_face).collect(),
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
        Response::ok(search_pb::ListVectorFilesResponse {
            files,
            next_page_token,
            ..Default::default()
        })
    }

    async fn get_image_neighbors(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::GetImageNeighborsRequest>,
    ) -> ServiceResult<search_pb::GetImageNeighborsResponse> {
        let request = request.to_owned_message();
        let id = parse_id(&request.entry_id)?;
        if request.revision.is_empty() || request.revision.len() > 128 {
            return Err(Error::Invalid("invalid image revision").into());
        }
        let Some(index) = &self.image_semantic else {
            return Response::ok(search_pb::GetImageNeighborsResponse::default());
        };
        let revision = request.revision;
        let matches = tokio::time::timeout(
            Duration::from_secs(1),
            index.image_neighbors(id.clone(), revision.clone()),
        )
        .await
        .map_err(|_| ConnectError::unavailable("image connections are busy"))?
        .map_err(|error| {
            tracing::debug!(%error, "could not read image connections");
            ConnectError::unavailable("image connections are unavailable")
        })?;
        let matches = self
            .run(move |store| store.current_image_neighbors(&id, &revision, matches))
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
        _ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::SetImageTopicsRequest>,
    ) -> ServiceResult<search_pb::SetImageTopicsResponse> {
        let request = request.to_owned_message();
        let targets = request
            .targets
            .into_iter()
            .map(|target| (target.entry_id, target.expected_revision))
            .collect();
        let topic = self
            .run(move |store| store.set_image_topics(targets, request.topic))
            .await?;
        Response::ok(search_pb::SetImageTopicsResponse {
            topic,
            ..Default::default()
        })
    }

    async fn set_photo_people(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::SetPhotoPeopleRequest>,
    ) -> ServiceResult<search_pb::SetPhotoPeopleResponse> {
        let request = request.to_owned_message();
        let people = self
            .run(move |store| {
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

    async fn update_photo_face(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, search_pb::UpdatePhotoFaceRequest>,
    ) -> ServiceResult<search_pb::UpdatePhotoFaceResponse> {
        use search_pb::update_photo_face_request::Change;
        let request = request.to_owned_message();
        let change = match request.change {
            Some(Change::GroupName(name)) => Correction::Name(name),
            Some(Change::MoveToGroup(group)) => Correction::Move(group),
            Some(Change::Separate(true)) => Correction::Separate,
            Some(Change::Hidden(hidden)) => Correction::Hidden(hidden),
            _ => return Err(Error::Invalid("choose a face correction").into()),
        };
        let face = self
            .run(move |store| {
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
) -> Vec<Candidate> {
    let Some(index) = index else {
        return Vec::new();
    };
    tokio::time::timeout(Duration::from_secs(1), index.candidates(query, limit))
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
    async fn get_entry(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::GetEntryRequest>,
    ) -> ServiceResult<pb::GetEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run(move |store| store.get_path(&request.entry_id, &request.path))
            .await?;
        Response::ok(pb::GetEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn list_entries(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::ListEntriesRequest>,
    ) -> ServiceResult<pb::ListEntriesResponse> {
        let request = request.to_owned_message();
        let page = self
            .run(move |store| {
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
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::CreateDirectoryRequest>,
    ) -> ServiceResult<pb::CreateDirectoryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run(move |store| {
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
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::MoveEntryRequest>,
    ) -> ServiceResult<pb::MoveEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run(move |store| {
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
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::CopyEntryRequest>,
    ) -> ServiceResult<pb::CopyEntryResponse> {
        let request = request.to_owned_message();
        let job = self
            .run(move |store| {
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
        let entry = self.run(move |store| store.finish_copy(job)).await?;
        Response::ok(pb::CopyEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn trash_entry(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::TrashEntryRequest>,
    ) -> ServiceResult<pb::TrashEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run(move |store| store.trash(&request.entry_id, &request.expected_revision))
            .await?;
        Response::ok(pb::TrashEntryResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn restore_entry(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::RestoreEntryRequest>,
    ) -> ServiceResult<pb::RestoreEntryResponse> {
        let request = request.to_owned_message();
        let entry = self
            .run(move |store| {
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
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::ListTrashRequest>,
    ) -> ServiceResult<pb::ListTrashResponse> {
        let request = request.to_owned_message();
        let page = self
            .run(move |store| store.list_trash(request.page_size, &request.page_token))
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
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::ListChangesRequest>,
    ) -> ServiceResult<pb::ListChangesResponse> {
        let (after, size) = (request.after_sequence, request.page_size);
        let changes = self.run(move |store| store.changes(after, size)).await?;
        let next_sequence = changes.last().map_or(after, |change| change.sequence);
        Response::ok(pb::ListChangesResponse {
            changes: changes.into_iter().map(to_change).collect(),
            next_sequence,
            ..Default::default()
        })
    }
}

#[allow(refining_impl_trait)]
impl service::TransferService for FileApi {
    async fn begin_upload(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::BeginUploadRequest>,
    ) -> ServiceResult<pb::BeginUploadResponse> {
        let digest = request
            .sha256
            .try_into()
            .map_err(|_| Error::Invalid("SHA-256 must be 32 bytes"))?;
        let length = request.size_bytes;
        let request = request.to_owned_message();
        let target = self
            .run(move |store| {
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
        Response::ok(pb::BeginUploadResponse {
            upload: to_upload(upload).into(),
            ..Default::default()
        })
    }

    async fn get_upload(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::GetUploadRequest>,
    ) -> ServiceResult<pb::GetUploadResponse> {
        let id = upload_id(request.upload_id)?;
        let upload = self.uploads.status(id).await.map_err(Error::from)?;
        Response::ok(pb::GetUploadResponse {
            upload: to_upload(upload).into(),
            ..Default::default()
        })
    }

    async fn commit_upload(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::CommitUploadRequest>,
    ) -> ServiceResult<pb::CommitUploadResponse> {
        let id = upload_id(request.upload_id)?;
        let expected = request.expected_parent_revision.to_owned();
        let replacement = request.replace_revision.to_owned();
        let entry = self.commit(id, expected, replacement).await?;
        Response::ok(pb::CommitUploadResponse {
            entry: to_entry(entry).into(),
            ..Default::default()
        })
    }

    async fn cancel_upload(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, pb::CancelUploadRequest>,
    ) -> ServiceResult<pb::CancelUploadResponse> {
        let id = upload_id(request.upload_id)?;
        self.uploads.cancel(id).await.map_err(Error::from)?;
        Response::ok(pb::CancelUploadResponse::default())
    }
}

impl FileApi {
    async fn commit(&self, id: Uuid, expected: String, replacement: String) -> Result<Resource> {
        let upload_id = id.to_string();
        let prepared = match self.uploads.prepare_commit(id).await {
            Ok(prepared) => prepared,
            Err(TransferError::NotFound) => {
                return self
                    .run(move |store| store.committed_upload(&upload_id)?.ok_or(Error::NotFound))
                    .await;
            }
            Err(error) => return Err(error.into()),
        };
        let (entry, prepared) = self
            .run(move |store| {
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
            Error::Exhausted => Self::resource_exhausted(message),
            _ => Self::internal(message).with_source(error),
        }
    }
}
