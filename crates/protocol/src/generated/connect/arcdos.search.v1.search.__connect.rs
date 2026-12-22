///Shorthand for `OwnedView<SearchFilesRequestView<'static>>`.
pub type OwnedSearchFilesRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SearchFilesRequestView<'static>,
>;
///Shorthand for `OwnedView<SearchFilesResponseView<'static>>`.
pub type OwnedSearchFilesResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SearchFilesResponseView<'static>,
>;
///Shorthand for `OwnedView<GetIndexingStatusRequestView<'static>>`.
pub type OwnedGetIndexingStatusRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusRequestView<
        'static,
    >,
>;
///Shorthand for `OwnedView<GetIndexingStatusResponseView<'static>>`.
pub type OwnedGetIndexingStatusResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusResponseView<
        'static,
    >,
>;
///Shorthand for `OwnedView<SetTagsRequestView<'static>>`.
pub type OwnedSetTagsRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetTagsRequestView<'static>,
>;
///Shorthand for `OwnedView<SetTagsResponseView<'static>>`.
pub type OwnedSetTagsResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetTagsResponseView<'static>,
>;
///Shorthand for `OwnedView<ListVectorFilesRequestView<'static>>`.
pub type OwnedListVectorFilesRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesRequestView<'static>,
>;
///Shorthand for `OwnedView<ListVectorFilesResponseView<'static>>`.
pub type OwnedListVectorFilesResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesResponseView<'static>,
>;
///Shorthand for `OwnedView<GetImageNeighborsRequestView<'static>>`.
pub type OwnedGetImageNeighborsRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsRequestView<
        'static,
    >,
>;
///Shorthand for `OwnedView<GetImageNeighborsResponseView<'static>>`.
pub type OwnedGetImageNeighborsResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsResponseView<
        'static,
    >,
>;
///Shorthand for `OwnedView<SetImageTopicsRequestView<'static>>`.
pub type OwnedSetImageTopicsRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsRequestView<'static>,
>;
///Shorthand for `OwnedView<SetImageTopicsResponseView<'static>>`.
pub type OwnedSetImageTopicsResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsResponseView<'static>,
>;
///Shorthand for `OwnedView<SetPhotoPeopleRequestView<'static>>`.
pub type OwnedSetPhotoPeopleRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleRequestView<'static>,
>;
///Shorthand for `OwnedView<SetPhotoPeopleResponseView<'static>>`.
pub type OwnedSetPhotoPeopleResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleResponseView<'static>,
>;
///Shorthand for `OwnedView<GetPhotoFacesRequestView<'static>>`.
pub type OwnedGetPhotoFacesRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesRequestView<'static>,
>;
///Shorthand for `OwnedView<GetPhotoFacesResponseView<'static>>`.
pub type OwnedGetPhotoFacesResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesResponseView<'static>,
>;
///Shorthand for `OwnedView<UpdatePhotoFaceRequestView<'static>>`.
pub type OwnedUpdatePhotoFaceRequestView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceRequestView<'static>,
>;
///Shorthand for `OwnedView<UpdatePhotoFaceResponseView<'static>>`.
pub type OwnedUpdatePhotoFaceResponseView = ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceResponseView<'static>,
>;
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SearchFilesResponse>
for crate::proto::arcdos::search::v1::__buffa::view::SearchFilesResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SearchFilesResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SearchFilesResponseView<'static>,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::GetIndexingStatusResponse>
for crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::GetIndexingStatusResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusResponseView<
        'static,
    >,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SetTagsResponse>
for crate::proto::arcdos::search::v1::__buffa::view::SetTagsResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SetTagsResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetTagsResponseView<'static>,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::ListVectorFilesResponse>
for crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::ListVectorFilesResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesResponseView<'static>,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::GetImageNeighborsResponse>
for crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::GetImageNeighborsResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsResponseView<
        'static,
    >,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SetImageTopicsResponse>
for crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SetImageTopicsResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsResponseView<'static>,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SetPhotoPeopleResponse>
for crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::SetPhotoPeopleResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleResponseView<'static>,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::GetPhotoFacesResponse>
for crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::GetPhotoFacesResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesResponseView<'static>,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::UpdatePhotoFaceResponse>
for crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceResponseView<'_> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self, codec)
    }
}
impl ::connectrpc::Encodable<crate::proto::arcdos::search::v1::UpdatePhotoFaceResponse>
for ::buffa::view::OwnedView<
    crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceResponseView<'static>,
> {
    fn encode(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::buffa::bytes::Bytes, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body(self.reborrow(), codec)
    }
    /// An `OwnedView` still holds the buffer it was decoded from, so
    /// its large fields can be handed to the response body by
    /// reference count instead of copied. The bare view impl above
    /// cannot do this: it has borrows but no buffer to name.
    fn encode_segments(
        &self,
        codec: ::connectrpc::CodecFormat,
    ) -> ::std::result::Result<::connectrpc::EncodedBody, ::connectrpc::ConnectError> {
        ::connectrpc::__codegen::encode_view_body_segments(
            self.reborrow(),
            self.bytes(),
            codec,
        )
    }
}
/// Full service name for this service.
pub const SEARCH_SERVICE_SERVICE_NAME: &str = "arcdos.search.v1.SearchService";
/// Static [`Spec`](::connectrpc::Spec) for the `SearchFiles` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_SEARCH_FILES_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/SearchFiles",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `GetIndexingStatus` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_GET_INDEXING_STATUS_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/GetIndexingStatus",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `SetTags` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_SET_TAGS_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/SetTags",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `ListVectorFiles` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_LIST_VECTOR_FILES_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/ListVectorFiles",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `GetImageNeighbors` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_GET_IMAGE_NEIGHBORS_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/GetImageNeighbors",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `SetImageTopics` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_SET_IMAGE_TOPICS_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/SetImageTopics",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `SetPhotoPeople` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_SET_PHOTO_PEOPLE_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/SetPhotoPeople",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `GetPhotoFaces` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_GET_PHOTO_FACES_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/GetPhotoFaces",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// Static [`Spec`](::connectrpc::Spec) for the `UpdatePhotoFace` RPC, as seen by the server; the generated client passes it with [`origin`](::connectrpc::Spec::origin) `Client` (compare across sides with [`Spec::same_method`](::connectrpc::Spec::same_method)).
pub const SEARCH_SERVICE_UPDATE_PHOTO_FACE_SPEC: ::connectrpc::Spec = ::connectrpc::Spec::server(
        "/arcdos.search.v1.SearchService/UpdatePhotoFace",
        ::connectrpc::StreamType::Unary,
    )
    .with_idempotency_level(::connectrpc::IdempotencyLevel::Unknown);
/// SearchService queries and tags entries on the shared filesystem.
///
/// # Implementing handlers
///
/// Implement methods with plain `async fn`; the returned future satisfies
/// the `Send` bound automatically.
///
/// **Unary and server-streaming requests** arrive as
/// [`ServiceRequest<'_, Req>`](::connectrpc::ServiceRequest): a zero-copy
/// view of the request plus its body, valid for the duration of the call.
/// Fields are read directly (`request.name` is a `&str` into the decoded
/// buffer) and the borrow may be held across `.await` points. Anything
/// that must outlive the call — `tokio::spawn`, channels, server state,
/// or data captured by a returned response stream — takes owned data:
/// call `request.to_owned_message()` (or copy the specific fields)
/// first.
///
/// **Client-streaming and bidi requests** arrive as
/// [`InboundStream<Req>`](::connectrpc::InboundStream) — a
/// `ServiceStream` of [`StreamMessage`](::connectrpc::StreamMessage)s.
/// Each item owns its decoded buffer and is `Send + 'static`, so items
/// can be buffered or moved into spawned tasks; read fields zero-copy
/// through the generated accessor methods (`item.name()`) or `.view()`,
/// convert with `.to_owned_message()`, or yield an item back unchanged —
/// `StreamMessage<M>` implements `Encodable<M>`.
///
/// Request types resolved through `extern_path` (e.g. well-known types
/// from another crate) use the same wrappers; the crate that owns the
/// type must be generated with buffa ≥ 0.9.0 and views enabled so the
/// backing `HasMessageView` impl exists.
///
/// The `impl Encodable<Out>` return bound accepts the owned `Out`, the
/// generated `OutView<'_>` / `OwnedOutView`,
/// [`MaybeBorrowed`](::connectrpc::MaybeBorrowed), or
/// [`PreEncoded`](::connectrpc::PreEncoded) for handlers that encode a
/// non-`'static` view internally and pass the bytes across the handler
/// boundary. View bodies are not emitted for output types mapped via
/// `extern_path` (the impl would be an orphan); return owned for
/// WKT/extern outputs.
///
/// Server-streaming and bidi-streaming methods return
/// `ServiceStream<impl Encodable<Out> + Send + use<Self>>`. The
/// `use<Self>` precise-capturing clause excludes `&self`'s lifetime and
/// the request's lifetime (unary methods use `use<'a, Self>` and may
/// borrow from `&self`), so stream items must be `'static` and cannot
/// borrow from the request. To stream view-encoded data, encode each
/// item inside the stream body and yield
/// [`PreEncoded`](::connectrpc::PreEncoded) — see its `# Streaming
/// example` doc.
#[allow(clippy::type_complexity)]
pub trait SearchService: Send + Sync + 'static {
    /// Handle the SearchFiles RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn search_files<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::SearchFilesRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::SearchFilesResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the GetIndexingStatus RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn get_indexing_status<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::GetIndexingStatusRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::GetIndexingStatusResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the SetTags RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn set_tags<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::SetTagsRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::SetTagsResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the ListVectorFiles RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn list_vector_files<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::ListVectorFilesRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::ListVectorFilesResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the GetImageNeighbors RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn get_image_neighbors<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::GetImageNeighborsRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::GetImageNeighborsResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the SetImageTopics RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn set_image_topics<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::SetImageTopicsRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::SetImageTopicsResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the SetPhotoPeople RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn set_photo_people<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::SetPhotoPeopleRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::SetPhotoPeopleResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the GetPhotoFaces RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn get_photo_faces<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::GetPhotoFacesRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::GetPhotoFacesResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
    /// Handle the UpdatePhotoFace RPC.
    ///
    /// `'a` lets the response body borrow from `&self` (e.g. server-resident state).
    ///
    /// `request` is borrowed from the request body and is valid for the
    /// duration of the call; message fields are read directly on it
    /// (zero-copy). The response cannot borrow from `request` — use
    /// `.to_owned_message()` (or copy the specific fields) for anything
    /// returned, stored, or moved into `tokio::spawn`.
    fn update_photo_face<'a>(
        &'a self,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::ServiceRequest<
            '_,
            crate::proto::arcdos::search::v1::UpdatePhotoFaceRequest,
        >,
    ) -> impl ::std::future::Future<
        Output = ::connectrpc::ServiceResult<
            impl ::connectrpc::Encodable<
                crate::proto::arcdos::search::v1::UpdatePhotoFaceResponse,
            > + Send + use<'a, Self>,
        >,
    > + Send;
}
/// Extension trait for registering a service implementation with a Router.
///
/// This trait is automatically implemented for all types that implement the service trait.
/// Prefer [`Router::add_service`](::connectrpc::Router::add_service) for
/// top-down registration; `register` remains available for compatibility
/// and cases where the service-first call shape is more convenient.
///
/// # Example
///
/// ```rust,ignore
/// use std::sync::Arc;
///
/// let service = Arc::new(MyServiceImpl);
/// let router = service.register(Router::new());
/// ```
pub trait SearchServiceExt: SearchService {
    /// Register this service implementation with a Router.
    ///
    /// Takes ownership of the `Arc<Self>` and returns a new Router with
    /// this service's methods registered.
    fn register(
        self: ::std::sync::Arc<Self>,
        router: ::connectrpc::Router,
    ) -> ::connectrpc::Router;
}
impl<S: SearchService> SearchServiceExt for S {
    fn register(
        self: ::std::sync::Arc<Self>,
        router: ::connectrpc::Router,
    ) -> ::connectrpc::Router {
        router
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "SearchFiles",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::SearchFilesRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::SearchFilesRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.search_files(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::SearchFilesResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_SEARCH_FILES_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "GetIndexingStatus",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::GetIndexingStatusRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.get_indexing_status(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::GetIndexingStatusResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_GET_INDEXING_STATUS_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "SetTags",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::SetTagsRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::SetTagsRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.set_tags(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::SetTagsResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_SET_TAGS_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "ListVectorFiles",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::ListVectorFilesRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.list_vector_files(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::ListVectorFilesResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_LIST_VECTOR_FILES_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "GetImageNeighbors",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::GetImageNeighborsRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.get_image_neighbors(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::GetImageNeighborsResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_GET_IMAGE_NEIGHBORS_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "SetImageTopics",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::SetImageTopicsRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.set_image_topics(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::SetImageTopicsResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_SET_IMAGE_TOPICS_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "SetPhotoPeople",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::SetPhotoPeopleRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.set_photo_people(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::SetPhotoPeopleResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_SET_PHOTO_PEOPLE_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "GetPhotoFaces",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::GetPhotoFacesRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.get_photo_faces(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::GetPhotoFacesResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_GET_PHOTO_FACES_SPEC)
            .route_view(
                SEARCH_SERVICE_SERVICE_NAME,
                "UpdatePhotoFace",
                {
                    let svc = ::std::sync::Arc::clone(&self);
                    ::connectrpc::view_handler_fn(move |
                        ctx,
                        req: ::buffa::view::OwnedView<
                            crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceRequestView<
                                'static,
                            >,
                        >,
                        format|
                    {
                        let svc = ::std::sync::Arc::clone(&svc);
                        async move {
                            let sreq = ::connectrpc::ServiceRequest::<
                                crate::proto::arcdos::search::v1::UpdatePhotoFaceRequest,
                            >::from_parts(req.reborrow(), req.bytes());
                            svc.update_photo_face(ctx, sreq)
                                .await?
                                .encode::<
                                    crate::proto::arcdos::search::v1::UpdatePhotoFaceResponse,
                                >(format)
                        }
                    })
                },
            )
            .with_spec(SEARCH_SERVICE_UPDATE_PHOTO_FACE_SPEC)
    }
}
/// Type-inference marker used by [`Router::add_service`](::connectrpc::Router::add_service).
#[doc(hidden)]
pub struct SearchServiceRegisterMarker;
impl<S: SearchService> ::connectrpc::ServiceRegister<SearchServiceRegisterMarker>
for ::std::sync::Arc<S> {
    fn register_service(self, router: ::connectrpc::Router) -> ::connectrpc::Router {
        <S as SearchServiceExt>::register(self, router)
    }
}
/// Monomorphic dispatcher for `SearchService`.
///
/// Unlike `.register(Router)` which type-erases each method into an `Arc<dyn ErasedHandler>` stored in a `HashMap`, this struct dispatches via a compile-time `match` on method name: no vtable, no hash lookup.
///
/// # Example
///
/// ```rust,ignore
/// use connectrpc::ConnectRpcService;
///
/// let server = SearchServiceServer::new(MyImpl);
/// let service = ConnectRpcService::new(server);
/// // hand `service` to axum/hyper as a fallback_service
/// ```
pub struct SearchServiceServer<T> {
    inner: ::std::sync::Arc<T>,
}
impl<T: SearchService> SearchServiceServer<T> {
    /// Wrap a service implementation in a monomorphic dispatcher.
    pub fn new(service: T) -> Self {
        Self {
            inner: ::std::sync::Arc::new(service),
        }
    }
    /// Wrap an already-`Arc`'d service implementation.
    pub fn from_arc(inner: ::std::sync::Arc<T>) -> Self {
        Self { inner }
    }
}
impl<T> Clone for SearchServiceServer<T> {
    fn clone(&self) -> Self {
        Self {
            inner: ::std::sync::Arc::clone(&self.inner),
        }
    }
}
impl<T: SearchService> ::connectrpc::Dispatcher for SearchServiceServer<T> {
    #[inline]
    fn lookup(
        &self,
        path: &str,
    ) -> Option<::connectrpc::dispatcher::codegen::MethodDescriptor> {
        let method = path.strip_prefix("arcdos.search.v1.SearchService/")?;
        match method {
            "SearchFiles" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_SEARCH_FILES_SPEC),
                )
            }
            "GetIndexingStatus" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_GET_INDEXING_STATUS_SPEC),
                )
            }
            "SetTags" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_SET_TAGS_SPEC),
                )
            }
            "ListVectorFiles" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_LIST_VECTOR_FILES_SPEC),
                )
            }
            "GetImageNeighbors" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_GET_IMAGE_NEIGHBORS_SPEC),
                )
            }
            "SetImageTopics" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_SET_IMAGE_TOPICS_SPEC),
                )
            }
            "SetPhotoPeople" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_SET_PHOTO_PEOPLE_SPEC),
                )
            }
            "GetPhotoFaces" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_GET_PHOTO_FACES_SPEC),
                )
            }
            "UpdatePhotoFace" => {
                Some(
                    ::connectrpc::dispatcher::codegen::MethodDescriptor::unary(false)
                        .with_spec(SEARCH_SERVICE_UPDATE_PHOTO_FACE_SPEC),
                )
            }
            _ => None,
        }
    }
    fn call_unary(
        &self,
        path: &str,
        ctx: ::connectrpc::RequestContext,
        request: ::connectrpc::Payload,
        format: ::connectrpc::CodecFormat,
    ) -> ::connectrpc::dispatcher::codegen::UnaryResult {
        let Some(method) = path.strip_prefix("arcdos.search.v1.SearchService/") else {
            return ::connectrpc::dispatcher::codegen::unimplemented_unary(path);
        };
        let _ = (&ctx, &request, &format);
        match method {
            "SearchFiles" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::SearchFilesRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::SearchFilesRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::SearchFilesRequest,
                    >::from_parts(&req, &body);
                    svc.search_files(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::SearchFilesResponse,
                        >(format)
                })
            }
            "GetIndexingStatus" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::GetIndexingStatusRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::GetIndexingStatusRequest,
                    >::from_parts(&req, &body);
                    svc.get_indexing_status(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::GetIndexingStatusResponse,
                        >(format)
                })
            }
            "SetTags" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::SetTagsRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::SetTagsRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::SetTagsRequest,
                    >::from_parts(&req, &body);
                    svc.set_tags(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::SetTagsResponse,
                        >(format)
                })
            }
            "ListVectorFiles" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::ListVectorFilesRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::ListVectorFilesRequest,
                    >::from_parts(&req, &body);
                    svc.list_vector_files(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::ListVectorFilesResponse,
                        >(format)
                })
            }
            "GetImageNeighbors" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::GetImageNeighborsRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::GetImageNeighborsRequest,
                    >::from_parts(&req, &body);
                    svc.get_image_neighbors(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::GetImageNeighborsResponse,
                        >(format)
                })
            }
            "SetImageTopics" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::SetImageTopicsRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::SetImageTopicsRequest,
                    >::from_parts(&req, &body);
                    svc.set_image_topics(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::SetImageTopicsResponse,
                        >(format)
                })
            }
            "SetPhotoPeople" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::SetPhotoPeopleRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::SetPhotoPeopleRequest,
                    >::from_parts(&req, &body);
                    svc.set_photo_people(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::SetPhotoPeopleResponse,
                        >(format)
                })
            }
            "GetPhotoFaces" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::GetPhotoFacesRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::GetPhotoFacesRequest,
                    >::from_parts(&req, &body);
                    svc.get_photo_faces(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::GetPhotoFacesResponse,
                        >(format)
                })
            }
            "UpdatePhotoFace" => {
                let svc = ::std::sync::Arc::clone(&self.inner);
                Box::pin(async move {
                    let body = ::connectrpc::dispatcher::codegen::request_proto_bytes::<
                        crate::proto::arcdos::search::v1::UpdatePhotoFaceRequest,
                    >(request.encoded()?, format)?;
                    let req: crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceRequestView<
                        '_,
                    > = ::connectrpc::dispatcher::codegen::decode_borrowed_request_view(
                        &body,
                        ctx.decode_options(),
                    )?;
                    let req = ::connectrpc::ServiceRequest::<
                        crate::proto::arcdos::search::v1::UpdatePhotoFaceRequest,
                    >::from_parts(&req, &body);
                    svc.update_photo_face(ctx, req)
                        .await?
                        .encode::<
                            crate::proto::arcdos::search::v1::UpdatePhotoFaceResponse,
                        >(format)
                })
            }
            _ => ::connectrpc::dispatcher::codegen::unimplemented_unary(path),
        }
    }
    fn call_server_streaming(
        &self,
        path: &str,
        ctx: ::connectrpc::RequestContext,
        request: ::buffa::bytes::Bytes,
        format: ::connectrpc::CodecFormat,
    ) -> ::connectrpc::dispatcher::codegen::StreamingResult {
        let Some(method) = path.strip_prefix("arcdos.search.v1.SearchService/") else {
            return ::connectrpc::dispatcher::codegen::unimplemented_streaming(path);
        };
        let _ = (&ctx, &request, &format);
        match method {
            _ => ::connectrpc::dispatcher::codegen::unimplemented_streaming(path),
        }
    }
    fn call_client_streaming(
        &self,
        path: &str,
        ctx: ::connectrpc::RequestContext,
        requests: ::connectrpc::dispatcher::codegen::RequestStream,
        format: ::connectrpc::CodecFormat,
    ) -> ::connectrpc::dispatcher::codegen::UnaryResult {
        let Some(method) = path.strip_prefix("arcdos.search.v1.SearchService/") else {
            return ::connectrpc::dispatcher::codegen::unimplemented_unary(path);
        };
        let _ = (&ctx, &requests, &format);
        match method {
            _ => ::connectrpc::dispatcher::codegen::unimplemented_unary(path),
        }
    }
    fn call_bidi_streaming(
        &self,
        path: &str,
        ctx: ::connectrpc::RequestContext,
        requests: ::connectrpc::dispatcher::codegen::RequestStream,
        format: ::connectrpc::CodecFormat,
    ) -> ::connectrpc::dispatcher::codegen::StreamingResult {
        let Some(method) = path.strip_prefix("arcdos.search.v1.SearchService/") else {
            return ::connectrpc::dispatcher::codegen::unimplemented_streaming(path);
        };
        let _ = (&ctx, &requests, &format);
        match method {
            _ => ::connectrpc::dispatcher::codegen::unimplemented_streaming(path),
        }
    }
}
/// Client for this service.
///
/// Generic over `T: ClientTransport`. For **gRPC** (HTTP/2), use
/// `Http2Connection` — it has honest `poll_ready` and composes with
/// `tower::balance` for multi-connection load balancing. For **Connect
/// over HTTP/1.1** (or unknown protocol), use `HttpClient`.
///
/// # Example (gRPC / HTTP/2)
///
/// ```rust,ignore
/// use connectrpc::client::{Http2Connection, ClientConfig};
/// use connectrpc::Protocol;
///
/// let uri: http::Uri = "http://localhost:8080".parse()?;
/// let conn = Http2Connection::connect_plaintext(uri.clone()).await?.shared(1024);
/// let config = ClientConfig::new(uri).with_protocol(Protocol::Grpc);
///
/// let client = SearchServiceClient::new(conn, config);
/// let response = client.search_files(request).await?;
/// ```
///
/// # Example (Connect / HTTP/1.1 or ALPN)
///
/// ```rust,ignore
/// use connectrpc::client::{HttpClient, ClientConfig};
///
/// let http = HttpClient::plaintext();  // cleartext http:// only
/// let config = ClientConfig::new("http://localhost:8080".parse()?);
///
/// let client = SearchServiceClient::new(http, config);
/// let response = client.search_files(request).await?;
/// ```
///
/// # Working with the response
///
/// Unary calls return [`UnaryResponse<OwnedView<FooView>>`](::connectrpc::client::UnaryResponse).
/// [`view()`](::connectrpc::client::UnaryResponse::view) borrows the response
/// message, so field access is zero-copy:
///
/// ```rust,ignore
/// let resp = client.search_files(request).await?;
/// let name: &str = resp.view().name;  // borrow into the response buffer
/// ```
///
/// If you need the owned struct (e.g. to store or pass by value), use
/// [`into_owned()`](::connectrpc::client::UnaryResponse::into_owned):
///
/// ```rust,ignore
/// let owned = client.search_files(request).await?.into_owned();
/// ```
///
/// [`into_view()`](::connectrpc::client::UnaryResponse::into_view) keeps the
/// zero-copy decoded body (an `OwnedView`) without copying; field access on it
/// goes through `.reborrow()`. Streaming responses yield one
/// [`StreamMessage`](::connectrpc::StreamMessage) per received message from
/// `.message().await` — read fields zero-copy through the generated accessor
/// methods (`msg.name()`) or `.view()`, or convert with `.to_owned_message()`.
#[derive(Clone)]
pub struct SearchServiceClient<T> {
    transport: T,
    config: ::connectrpc::client::ClientConfig,
}
impl<T> SearchServiceClient<T>
where
    T: ::connectrpc::client::ClientTransport,
    <T::ResponseBody as ::connectrpc::http_body::Body>::Error: ::std::fmt::Display,
{
    /// Create a new client with the given transport and configuration.
    pub fn new(transport: T, config: ::connectrpc::client::ClientConfig) -> Self {
        Self { transport, config }
    }
    /// Get the client configuration.
    pub fn config(&self) -> &::connectrpc::client::ClientConfig {
        &self.config
    }
    /// Get a mutable reference to the client configuration.
    pub fn config_mut(&mut self) -> &mut ::connectrpc::client::ClientConfig {
        &mut self.config
    }
    /// Call the SearchFiles RPC. Sends a request to /arcdos.search.v1.SearchService/SearchFiles.
    pub async fn search_files(
        &self,
        request: crate::proto::arcdos::search::v1::SearchFilesRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SearchFilesResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.search_files_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the SearchFiles RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn search_files_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::SearchFilesRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SearchFilesResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_SEARCH_FILES_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the GetIndexingStatus RPC. Sends a request to /arcdos.search.v1.SearchService/GetIndexingStatus.
    pub async fn get_indexing_status(
        &self,
        request: crate::proto::arcdos::search::v1::GetIndexingStatusRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.get_indexing_status_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the GetIndexingStatus RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn get_indexing_status_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::GetIndexingStatusRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::GetIndexingStatusResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_GET_INDEXING_STATUS_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the SetTags RPC. Sends a request to /arcdos.search.v1.SearchService/SetTags.
    pub async fn set_tags(
        &self,
        request: crate::proto::arcdos::search::v1::SetTagsRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SetTagsResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.set_tags_with_options(request, ::connectrpc::client::CallOptions::default())
            .await
    }
    /// Call the SetTags RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn set_tags_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::SetTagsRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SetTagsResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_SET_TAGS_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the ListVectorFiles RPC. Sends a request to /arcdos.search.v1.SearchService/ListVectorFiles.
    pub async fn list_vector_files(
        &self,
        request: crate::proto::arcdos::search::v1::ListVectorFilesRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.list_vector_files_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the ListVectorFiles RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn list_vector_files_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::ListVectorFilesRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::ListVectorFilesResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_LIST_VECTOR_FILES_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the GetImageNeighbors RPC. Sends a request to /arcdos.search.v1.SearchService/GetImageNeighbors.
    pub async fn get_image_neighbors(
        &self,
        request: crate::proto::arcdos::search::v1::GetImageNeighborsRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.get_image_neighbors_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the GetImageNeighbors RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn get_image_neighbors_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::GetImageNeighborsRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::GetImageNeighborsResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_GET_IMAGE_NEIGHBORS_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the SetImageTopics RPC. Sends a request to /arcdos.search.v1.SearchService/SetImageTopics.
    pub async fn set_image_topics(
        &self,
        request: crate::proto::arcdos::search::v1::SetImageTopicsRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.set_image_topics_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the SetImageTopics RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn set_image_topics_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::SetImageTopicsRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SetImageTopicsResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_SET_IMAGE_TOPICS_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the SetPhotoPeople RPC. Sends a request to /arcdos.search.v1.SearchService/SetPhotoPeople.
    pub async fn set_photo_people(
        &self,
        request: crate::proto::arcdos::search::v1::SetPhotoPeopleRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.set_photo_people_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the SetPhotoPeople RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn set_photo_people_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::SetPhotoPeopleRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::SetPhotoPeopleResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_SET_PHOTO_PEOPLE_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the GetPhotoFaces RPC. Sends a request to /arcdos.search.v1.SearchService/GetPhotoFaces.
    pub async fn get_photo_faces(
        &self,
        request: crate::proto::arcdos::search::v1::GetPhotoFacesRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.get_photo_faces_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the GetPhotoFaces RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn get_photo_faces_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::GetPhotoFacesRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::GetPhotoFacesResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_GET_PHOTO_FACES_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
    /// Call the UpdatePhotoFace RPC. Sends a request to /arcdos.search.v1.SearchService/UpdatePhotoFace.
    pub async fn update_photo_face(
        &self,
        request: crate::proto::arcdos::search::v1::UpdatePhotoFaceRequest,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        self.update_photo_face_with_options(
                request,
                ::connectrpc::client::CallOptions::default(),
            )
            .await
    }
    /// Call the UpdatePhotoFace RPC with explicit per-call options. Options override [`ClientConfig`](::connectrpc::client::ClientConfig) defaults.
    pub async fn update_photo_face_with_options(
        &self,
        request: crate::proto::arcdos::search::v1::UpdatePhotoFaceRequest,
        options: ::connectrpc::client::CallOptions,
    ) -> Result<
        ::connectrpc::client::UnaryResponse<
            ::buffa::view::OwnedView<
                crate::proto::arcdos::search::v1::__buffa::view::UpdatePhotoFaceResponseView<
                    'static,
                >,
            >,
        >,
        ::connectrpc::ConnectError,
    > {
        ::connectrpc::client::call_unary(
                &self.transport,
                &self.config,
                SEARCH_SERVICE_UPDATE_PHOTO_FACE_SPEC
                    .with_origin(::connectrpc::SpecOrigin::Client),
                request,
                options,
            )
            .await
    }
}
