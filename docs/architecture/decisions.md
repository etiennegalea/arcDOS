# Architecture decisions

## ADR 001 · Serve SvelteKit and Connect from Axum

**Status** Accepted

SvelteKit prerenders the status route with its static adapter. Axum serves the result alongside the Connect route. Production builds require one application process, and the browser uses same-origin requests. A Vite proxy forwards Connect calls to Axum during UI development.

This keeps the frontend independent of server-side JavaScript at runtime and sets up the same-origin Authentik session design. Use dedicated HTTP endpoints for streaming large files as that feature arrives.

## ADR 002 · Share a versioned Protobuf contract

**Status** Accepted

Buf validates the public schema and detects breaking changes. Rust uses the Connect implementation and its matching Buffa toolchain. The web uses Connect-ES with Protobuf-ES descriptors. Kotlin bindings come from the same schema for future Android use. [Connect Rust release](https://github.com/connectrpc/connect-rust/releases/tag/v0.9.1) · [Buffa release](https://github.com/anthropics/buffa/releases/tag/v0.9.2) · [Connect-ES documentation](https://connectrpc.com/docs/web/getting-started/) · [Connect Kotlin release](https://github.com/connectrpc/connect-kotlin/releases/tag/v0.10.0)

Generate bindings from source with pinned tools. Check in the Rust and TypeScript output so routine builds can use their package lockfiles without contacting code-generation services. CI regenerates those bindings and verifies that they match. Generate Android output on demand until the Android app exists. Keep wire conventions in [the API guide](../api/conventions.md) and add a namespace when it has a real contract.

## ADR 003 · Keep file data and AI inference separate

**Status** Accepted for subsequent milestones

Use a Linux filesystem as the source of truth and keep searchable metadata and change history in SQLite. The API will perform bulk transfers directly using bounded buffers. Local inference will run in a separate service with resource limits and a narrow job interface. File management and keyword search must continue through model reloads and AI worker outages.

## ADR 004 · Pin the compatible frontend build toolchain

**Status** Accepted

Vite 8.3.7 pulls in Rolldown 1.2.18. The Linux x86-64 binding for that release exits with an illegal instruction on the Sandy Bridge development host. The same host loads Rolldown 1.2.16 successfully. Pin Vite 8.3.6 with an explicit Rolldown 1.2.16 override so lockfile updates preserve the working pair. [Vite 8.3.7 release](https://github.com/vitejs/vite/releases/tag/v8.3.7)

## ADR 005 · Confine files and journal atomic renames

**Status** Accepted

Use Linux directory capabilities and `openat2` with beneath, no-symlink, no-magic-link, and no-mount-crossing resolution. Open regular singly linked files before streaming them. Use a dedicated Linux data mount containing both `files/` and private `state/` so staged data, trash, and live files can move atomically with `renameat2(RENAME_NOREPLACE)`. Cross-mount renames fail without copying or deleting the source. [Linux openat2](https://man7.org/linux/man-pages/man2/openat2.2.html)

Write a SQLite intent before each rename and synchronize the affected directories before committing the catalog and journal update. On startup, compare the saved identity with the source and destination to finalize a completed rename or clear an unexecuted intent. If neither location matches, fail closed so an operator can inspect the storage.

Serialize catalog mutations in one server process. Use file identity and metadata for revisions and detect changes observed on the next read. A local process with write access to the same mount can still change open file contents or move directory handles. Use a dedicated writable mount and restrict direct access during mutation and streaming.

## ADR 006 · Keep the file workspace static and page directory data

**Status** Accepted

Serve a prerendered `/files/` shell. Store folder identity and the active collection in the URL so browser history and direct links work without a dynamic server route. Load data through the existing Connect clients and use a virtual window for list and grid rendering. The server remains the source of truth for mutation revisions and cursor order.

Keep the development token in page memory. A scoped service worker relays audio and video range requests through the tab that owns the preview. The tab performs the authenticated fetch and transfers its response stream. The worker serves no other routes and stores neither credentials nor file bytes.

## ADR 007 · Keep Authentik tokens in the ArcDOS backend

**Status** Shelved by ADR 014

Use the confidential OAuth2/OIDC client in Axum for authorization code flow with S256 PKCE, single-use state, nonce, and RS256 ID token verification. Keep the provider access token in a private local SQLite session database and issue a Secure, HttpOnly, SameSite=Lax cookie containing an opaque session ID. Require exact same-origin and session CSRF verification on browser writes. The server enforces access on the entire file router, including direct streaming and change requests.

Request Authentik reauthentication on web sign-in so the provider runs its configured MFA flow. Read live Authentik UserInfo for current group membership and account status on every protected request. This couples file access to Authentik availability and gives token revocation and membership changes effect on the next request. Limit browser sessions to the provider token lifetime, eight hours total, and 30 minutes idle. Logout revokes the local session and requests provider token revocation. Use a distinct, optional public client for future Android access, with confidential token introspection and the same live group check. [Authentik setup](../deployment/authentik.md)

## ADR 008 · Derive keyword search from the filesystem catalog

**Status** Accepted

Keep current file identities, observed revisions, tags, pending index jobs, and the FTS5 index in the same SQLite WAL database. Commit file catalog mutations and index jobs together. Use confined directory scans to discover files and periodically verify that catalog entries still exist. Treat Linux filesystem notifications as hints and reconcile after a notification overflow or an interrupted run.

Keep extraction bounded and independent of inference. Read supported UTF-8 files through confined descriptors and commit a document only for the matching current path and revision. Revalidate ranked candidates before returning their metadata. Keep versioned embedding storage and the vector index interface separate for the future worker. [Keyword search and indexing](../api/search-v1.md) · [Vector index evaluation](vector-index.md)

## ADR 009 · Opt in to local semantic ranking

**Status** Accepted

Run ONNX inference in a separate, resource-limited process. The worker accepts bounded text batches over an authenticated private HTTP connection and receives no file paths or storage access. ArcDOS reads text from its existing derived search catalog, stores versioned embeddings in private state, and revalidates semantic results against live file revisions. The worker receives only a query or text chunks.

Enabling the worker adds semantic candidates to the existing Connect search and combines the keyword and semantic orderings with reciprocal rank fusion. Require cosine similarity of at least 0.30 before fusion so weak nearest neighbors do not become matches merely because they rank first in a small corpus. The cutoff is calibrated for the pinned MiniLM model and does not apply to keyword candidates. A short inference budget and a keyword fallback keep search usable during worker restarts or failures. Background indexing never waits for inference while holding the file store lock. [Local AI setup](../deployment/local-ai.md) · [Reqwest client configuration](https://docs.rs/reqwest/0.12.28/reqwest/struct.ClientBuilder.html)

Allow callers to suppress semantic retrieval per request with the optional `semantic_enabled` Protobuf field. Omission retains semantic search for existing clients. An explicit false bypasses query embedding and semantic lookup, while extraction, background indexing, and keyword search stay independent. The browser exposes this as an accessible icon toggle that starts on and refreshes the current query.

Expose background indexing progress through an authenticated Connect snapshot maintained by the indexers. Browser polls read cached counters and phase flags without scanning the catalog or triggering inference. Show known document counts as progress, and scans, semantic work, and retry waits as indeterminate phases. Per-request semantic preferences do not pause background indexing.

## ADR 010 · Terminate production HTTPS in Traefik

**Status** Accepted

Keep the public HTTPS entry point in a separate, non-root Traefik container using a static upstream definition. Publish only the proxy ports. Give the file server its dedicated data mount and Authentik credential, and attach the optional inference process through an internal network with a distinct credential. Use a stopped VM backup to preserve filesystem identity along with SQLite state. [Production deployment](../deployment/production.md) · [Backup and restore](../deployment/backup-restore.md)

## ADR 011 · Keep Android journal pulls tied to an unlocked session

**Status** Accepted

Use the generated Kotlin and Java Lite bindings against the existing file and change APIs. Store Authentik state with a Keystore-backed key and bind it to the configured origins and public client. The app keeps journal records in a bounded Room cache keyed to the current sign-in. Commit each page and its cursor in one transaction. This increment uses explicit journal pulls while the app is unlocked. Future background transfers need their own durable authorization and cancellation design. [Android setup](../android.md)

## ADR 012 · Run self-hosted Authentik in its own Compose project

**Status** Shelved by ADR 014

Start and administer Authentik independently so its administrator and OIDC provider can be configured before ArcDOS starts. Persist identity data in dedicated volumes. Publish the Authentik setup endpoint on loopback and optionally join Traefik to an ingress network shared with the Authentik server. Keep the worker and database off that ingress network. ArcDOS connects to the provider through its HTTPS issuer, which also supports an existing Authentik installation. [Authentik setup](../deployment/authentik.md) · [Production deployment](../deployment/production.md)

## ADR 013 · Offer Cloudflare Tunnel as an alternative ingress

**Status** Accepted

For tunnel hosting, use a standalone Compose stack with the same ArcDOS mounts, Authentik settings, runtime restrictions, and limits as production, publishing only a loopback HTTP port. Run `cloudflared` as a service on the VM host and route the ArcDOS and Authentik hostnames to their separate loopback listeners. Cloudflare terminates public HTTPS, so this deployment omits Traefik and its inbound ACME challenge. Retain the existing production stack for direct HTTPS hosting.

Keep Authentik as the application's identity and live authorization provider. Cloudflare Access may protect the drive hostname but cannot replace ArcDOS sessions or block server-to-provider OIDC requests behind interactive login. Application, storage, and inference boundaries remain unchanged. [Tunnel deployment](../deployment/cloudflare-tunnel.md) · [Cloudflare tunnel setup](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/)

## ADR 014 · Use Cloudflare Access with an explicit disabled testing mode

**Status** Accepted; supersedes the authentication portions of ADR 007, 012, and 013

Use Cloudflare Access as the main application's only production identity provider. Verify the signed `Cf-Access-Jwt-Assertion` at the origin with RS256, the configured HTTPS team issuer and application audience, expiry, not-before time, subject, and email. Refresh bounded signing-key documents from that team origin and throttle refreshes for unknown key IDs. Do not trust unsigned identity headers or accept arbitrary key URLs from tokens. Keep the upstream private. Cloudflare owns browser sessions, reauthentication, and logout; origin JWT verification does not provide immediate independent revocation.

Require exact Origin plus a custom application header on browser writes, with no cross-origin CORS grants. All allowed human identities share read/write access. Authentication is controlled by `ARCDOS_AUTH_ENABLED`; the native default is false for testing, and normal deployment Compose files default it to true. A separately selected testing overlay disables it and mounts distinct synthetic storage. Invalid enabled configuration fails startup without falling back. Preserve development bearer tokens for synthetic automation.

Retain the former Authentik library code and tests behind a non-default Rust feature, but remove it from executable configuration, normal builds, browser login, and current deployment instructions. Android's older Authentik login is deferred rather than silently accepting it. [Cloudflare deployment](../deployment/cloudflare-tunnel.md) · [Cloudflare token verification](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/validating-json/)

## ADR 015 · Isolate document parsers from file storage and embedding inference

**Status** Accepted; M6.2 implemented and tested locally

Run PDF, DOCX, and XLSX parsers in an optional extraction service, separate from Axum and the ONNX embedding worker. The server alone opens files through the confined root. Send at most 16 MiB of raw file bytes to `POST /v1/extract/{pdf|docx|xlsx}` over authenticated private HTTP; do not send paths or mount shared files into the worker. Use a resource-limited child process per parser operation with a timeout of at most 20 seconds. Cap extracted UTF-8 text at 256 KiB, passages at 4,096, and the JSON response at 1 MiB. Keep the port unpublished and authenticate requests with the existing private worker credential. The optional `deploy/compose.extract.yml` overlay can be used with or without the AI overlay.

Return the versioned `extract-v1` document and passage locations to the server. Persist extraction provenance, source revision, and page, paragraph, or sheet/cell locations in private derived state. Recheck the live source revision before publishing text and before returning file search hits. Enabling extraction or changing its version schedules existing supported documents without changing file IDs or removing tags. Native UTF-8 indexing stays independent. Metadata search and file operations remain available when a document is unsupported, malformed, encrypted, oversized, or the worker is unavailable.

Use the extracted text for keyword search without requiring a model. If semantic search is also enabled, retain its existing first-eight-chunk limit; extraction does not establish full-document semantic coverage. PDF OCR, legacy XLS, images, and video are deferred. XLSX readers use cached values and do not evaluate formulas or execute macros.

Include the derived content hash in private embedding identity and validate it before saving embeddings or returning semantic hits. An extractor upgrade can change text without changing the source file's revision. Bump the private embedding format version for this change so existing vectors rebuild once.

This private HTTP interface carries bounded file contents, following the existing file-transfer boundary. Public typed application calls remain Connect RPC, and search continues to return files. Passage citations and public schema changes need a separate increment. [Document extraction setup](../deployment/document-extraction.md) · [Search behavior](../api/search-v1.md)

## ADR 016 · Route folders and retain rubbish for 30 days

**Status** Accepted

Make `/files` the landing page and use opaque folder IDs in `/files/{id}` routes so links survive renames and do not become filesystem paths. Serve the static app shell for folder deep links; keep missing assets as 404s and status at `/status/`. A shared workspace layout retains search preferences across folder navigation. Single-click inspection uses a right-side details drawer; double-click or Enter navigates folders. Selection supports a background marquee without replacing native item drag-to-move.

Keep exact supported-child totals separate from paged entries. Return them as additive optional listing fields. Reuse the confined directory scan and retain bounded page memory.

Extend the existing trash/restore mechanism with persisted 30-day deadlines set when an item enters the rubbish bin. Give legacy items a fresh persisted grace period. Expiry uses restart-safe staging and removal records before bounded physical cleanup outside the catalog lock. Never follow symlinks or cross a nested mount during purge, and never expire restored/live items. [Rubbish bin behavior](../api/files-v1.md#rubbish-bin)

An explicitly confirmed rubbish-bin cleanup records a manual purge intent for each authorized top-level item and its reviewed revision. It uses the same durable removal queue as expiry.

## ADR 017 · Publish tested container images and deployment bundles through GitHub

**Status** Accepted

Reuse the pull-request CI workflow as a release gate. Release only strict version tags; manual runs validate without publishing. Build and smoke-test the Linux amd64 server, semantic worker and extraction worker with read-only repository permissions, then transfer those exact images to a separate publishing job. Limit registry and release write credentials to that job. Use the repository's automatic GitHub token, pinned action commits, version tags, stable-only `latest`, and an image digest manifest.

Attach an allowlisted, reproducible deployment bundle and checksums to the GitHub Release. Convert copies of the existing tunnel and worker Compose files to image-only deployment, preserving source-based development builds. Keep credentials, shared files and models outside release assets. Publishing never connects to the VM; operators verify, back up and explicitly upgrade their stack. [Release procedure](../deployment/releases.md)

## ADR 020 · Separate local workspaces and password-protect private storage

**Status** The secure-workspace design was superseded by ADR 030.

Give each configured workspace an independent confined root, catalog, search index, change journal, upload staging and rubbish bin. Reject nested or duplicate roots. Keep the existing default routes compatible and namespace additional file APIs with server-issued opaque workspace IDs. Apply Cloudflare/development authentication around every namespace and the workspace-management service.

Keep secure workspace metadata out of discovery until an operator-set Argon2id password is verified. Protect every private metadata, search and file-stream route with an opaque short-lived token held only in page memory. Store only token digests on the server, cap sessions and unlock attempts, and bound concurrent password verification. Explicit lock, expiry and restart revoke access. Clear browser previews, selections, clipboard, transfers and private preferences on lock or workspace changes. Never send secure document content to embedding or extraction workers. This boundary supplies application access control; it does not encrypt filesystem data or restrict the VM administrator.

Read capacity through anchored filesystem descriptors and deduplicate disk cards by opaque filesystem identity. Show filesystem-wide usage, not recursive folder sizes, and report unavailable measurements honestly. Only explicitly mounted local roots are exposed. Keep cloud providers deferred. [Workspace configuration](../deployment/workspaces.md)

## ADR 021 · Index raster images with local CLIP encoders

**Status** Accepted

Use paired local CLIP text and vision ONNX encoders in the optional private embedding worker. Send at most 16 MiB of image bytes through the existing authenticated worker connection. Decode the first frame of supported raster formats with a 16-million-pixel limit. Keep the shared file tree outside the worker and keep secure workspace files out of worker requests. Index current image revisions separately from document chunks, retry temporary failures, and remember unsupported inputs until their revisions or the model change.

Rank keyword, document, and visual matches independently and fuse their ranks. Return optional query distances and sparse same-model similarity links for the final authorized results. Keep model vectors in private state. [Search API](../api/search-v1.md) · [Worker setup](../deployment/local-ai.md#enable-image-search)

## ADR 022 · Resolve named workspace URLs and confirm file replacements

**Status** Accepted. Supersedes the route decision in ADR 016.

Open files and folders at their exact named path under `/files/`. Resolve URL segments inside the chosen workspace through authorized Connect metadata reads. Opaque IDs continue to identify entries in the catalog and API. Named links follow locations, so an item's URL changes when it moves or its name changes.

Merge matching folders on move and restore, retaining the destination folder's ID and moving each unique child with its existing ID. Require confirmation of the current destination revision for each file replacement. Use the existing rubbish bin and durable rename journal to preserve displaced files. A multi-file merge can make partial progress if storage or an external writer interrupts it. Already moved items remain at the destination, and the remaining source contents can be retried. [File API](../api/files-v1.md)


## ADR 023 · Use a standalone Keycloak service for direct OIDC

**Status** Accepted

Run Keycloak and its PostgreSQL database in a standalone Compose project. The issuer is an HTTPS realm URL shared by the ArcDOS confidential web client and the separate public Android client. Other apps can register independent clients in the same service. Cloudflare Tunnel can still carry HTTPS traffic, and Cloudflare Access remains selectable as a rollback mode.

Keep credentials and MFA in Keycloak. Browser sessions use Secure, HttpOnly cookies and same-origin CSRF checks. ArcDOS refreshes web tokens on demand within an eight-hour absolute and 30-minute request idle limit. ArcDOS binds native bearer tokens to the configured realm, Android client, and ArcDOS API audience through introspection. Both request paths consult UserInfo for current group authorization and fail closed during identity-provider errors. Android uses a user-authenticated Keystore key to decrypt saved session credentials. [Deployment](../deployment/keycloak.md) · [Android setup](../android.md)

## ADR 024 · Project workspace embeddings for the file map

**Status** Accepted

Page over observed files through the workspace's authorized SearchService. Check the confined filesystem, metadata revision, and current derived content identity before attaching a position. Use the existing model records to read file vectors without initiating inference or depending on the in-memory search snapshot size.

Normalize and average each file's chunk embeddings, then apply a fixed signed projection to three dimensions. Send only those coordinates and an opaque model identity. The browser keeps incomparable model spaces apart and connects a selected file to its closest points in the same projection. Proximity is approximate. Files without current embeddings have a separate layout with no similarity links. This preserves the private embedding store and the secure workspace's inference boundary. [Search API](../api/search-v1.md)

For semantic search results, project the matched chunk with the same signed projection and return its coordinates alongside the query distance. The search graph uses the File map renderer and the cosine links calculated from the original embeddings. [Search API](../api/search-v1.md)

## ADR 025 · Remember completed MFA on ArcDOS devices

**Status** Implemented as an opt-in provider for the ArcDOS Keycloak clients.

Require MFA on the first sign-in for each browser or device and no later than 30 days after its last verified MFA. Ordinary token refresh and fingerprint unlock do not renew that window. Require MFA on sign-in when a reliable country differs from the account's last reliably verified country. Save a country only after MFA succeeds. If the country is unavailable or unreliable, apply the per-device 30-day rule and retain the last verified country. This check applies at sign-in.

Initiate both browser and Android sign-in through the configured ArcDOS origin. ArcDOS authenticates the ingress using a separate edge token and signs a short-lived country assertion bound to the realm issuer, client, OIDC state, and PKCE challenge. A trusted ingress can assert unknown. An unauthenticated ingress cannot opt out of the country check and requires OTP. Keycloak can remain on its private hostname. IP geolocation estimates network egress. [Cloudflare IP geolocation](https://developers.cloudflare.com/network/ip-geolocation/)

Keycloak saves the last verified country as an admin-only user attribute. A Secure, HttpOnly cookie carries signed evidence of the original OTP time for the specific realm, client, user, and OTP credentials. Keycloak puts the absolute deadline in the signed refresh token so refresh and later sign-ins cannot extend a token already issued. The standalone provider is pinned to the same Keycloak version as the service image. [Deployment guide](../deployment/keycloak.md)

## ADR 026 · Group image topics and score visual links at full resolution

**Status** Accepted. Extends ADR 024 for images.

Score stored image vectors against a fixed vocabulary of subject prompts encoded by the running CLIP text encoder. Load those prompt vectors in the background and refresh them when the model changes. Check for both a minimum score and a margin over the next subject. The File map groups and connects images by their primary topic and leaves uncertain images unclassified. Topic labels are derived workspace data independent of user tags.

Use the 3D projection for drawing. In Embeddings view, looking up neighbors for a selected image uses the original image vectors on the server and a 0.70 cosine floor. Bound the lookup by the existing snapshot budget and revalidate the source and matched revisions before returning up to five IDs. File map reads use the existing private model state without running inference. [Search API](../api/search-v1.md)

## ADR 027 · Preserve manual photo classification decisions

**Status** Accepted for image topics. People and pet grouping remain planned.

Store a topic override in the private workspace catalog under the opaque file ID. A missing row follows the current model, an empty row records a decision to leave the image unclassified, and a nonempty row supplies the effective topic to the map and keyword index. Check each file revision and save the whole supported raster batch in one transaction. Rebuilds can reconstruct search from these records. Permanent removal of a catalog entry cascades its override.

A future face-group subsystem should retain confirmed assignments and rejected matches across rescans and rebuilds. User corrections need to address individual faces in group photos. Group edits need to retain enough history for undo and keep confirmed assignments ahead of automatic suggestions.

## ADR 028 · Browse photos and confirmed names across a workspace

**Status** Accepted.

The Photos sidebar view uses the workspace-scoped vector-file listing with an image-only filter. It reuses the bounded thumbnail loader, file preview and image search. It builds category and people filters from paged photo metadata, and searches file names, paths, topics, tags and confirmed names even when the image model is offline.

Store user-assigned names for people and pets under the photo's opaque ID in the workspace catalog. Index them as metadata independent of tags and image topics. An empty list clears the names. A rebuild restores these fields from the user data. Automatic face groups and per-face corrections are a later recognition increment.

## ADR 029 · Match human faces locally for Photos

**Status** Accepted for the opt-in pilot.

Run the pinned YuNet detector and SFace encoder in the existing authenticated private worker with a separate inference slot. ArcDOS sends bounded image bytes from the confined root, checks that the original file revision is still current, and stores versioned derived data in the workspace catalog. Secure workspaces keep their inference boundary.

Compare detections against one current representative per group and enforce a minimum score and margin. Keep faces from the same photo out of the same automatically assigned group. Retain the identity and correction of a face at an overlapping location when rescanning the same image bytes. New content receives fresh detections. Corrections can name a group, move a face, separate it, or change its visibility. The public API returns boxes and opaque IDs for the gallery. Images with ambiguous matches can remain in their own groups. [Deployment](../deployment/local-ai.md#enable-local-face-matching)

## ADR 030 · Hide vault items in place

**Status** Accepted. Supersedes the secure-workspace design in ADR 020.

Use the existing password hash and short-lived unlock credential for hidden entries on any configured drive. Store explicit visibility on catalog entries and inherit it through ancestor directories. Preserve visibility when moving hidden items to the rubbish bin and remove inherited visibility when moving them back into the visible drive. Apply the same server-side visibility checks to direct content requests, transfer targets, search, file map and photo results. Publish drive-wide visibility invalidations without revealing hidden item identities in the locked change journal.

Keep credential and cached views scoped to an unlocked browser page. Relocking revokes the token and clears previews, selections and derived views. Exclude hidden content from new worker requests. Retain the former secure mount's files on disk and stop serving that mount. [Vault setup and migration](../deployment/workspaces.md)

## ADR 031 · Keep the vault unlocked for the browser session

**Status** Accepted. Updates browser session handling in ADR 030.

Keep the browser vault open across reloads using a Secure, HttpOnly session cookie. Store the credential digest in the private state directory and verify it against the current password hash and authenticated identity. Keycloak vault grants are bound to the specific ArcDOS login session. Cloudflare grants are bound to the verified subject and the browser cookie, and ArcDOS revokes the grant before redirecting to Cloudflare sign-out. Explicit lock revokes the browser grant. Browser grants have the primary session's lifetime. Existing clients using the bearer header keep the short-lived token flow. [Vault API](../api/files-v1.md)

## ADR 032 · Index capture dates for Photos

**Status** Accepted.

Read capture metadata through the confined filesystem in the native background indexer. Bound reads and parsing independently of file size and store only the resulting calendar date for the indexed revision in the private workspace catalog. Schedule supported existing files after upgrading. The authorized Photos listing serves current capture dates from the catalog without opening files for metadata extraction or involving an inference worker. Preserve the local calendar day when known and use the file's modification day when no date is available. [Search API](../api/search-v1.md)

## ADR 033 · Read face details independently of the gallery

**Status** Accepted. Extends ADR 029.

Keep recognition in the existing background scanner so supported uploads are eligible without opening Photos. Add a revision-checked Connect read for one picture's detections, scan completion, and bounded current workspace groups. Reuse server-side authorization and vault filtering, and revalidate group representatives against live storage. Reading details never starts inference or waits for the worker.

Use the shared picture preview for Files, Photos and direct URLs. Open Details by default; show face borders only while Faces is active and its details pane is visible. Present unnamed detections as crops without generated person labels, and open group corrections only after selecting a face. Poll incomplete results while Faces remains open and cancel requests when the tab, picture or workspace changes. [Search API](../api/search-v1.md)

## ADR 033 · Persist authorized thumbnails and share active transfer progress

**Status** Accepted. ADR 034 updates thumbnail storage.

Serve bounded WebP thumbnails through the authorized file HTTP routes. Generate still frames for supported raster images on the server. Re-encode browser-rendered video and AVIF frames and PDF first pages before caching them under the authenticated account and source revision. Keep a bounded, disposable cache in the private workspace catalog. Verify that callers can access the current source, including on cache hits, and use the original file revision to invalidate prior frames.

Expose a read-only Connect list of current transfers through each workspace. The server owns the observed upload offsets and streamed download byte counts. Match the authenticated account across Keycloak browser sessions and Android, and omit entries inaccessible to the caller's vault session. A tab ID suppresses duplicate rows for the browser that owns the local queue. Retain active progress in memory and leave resumable upload state in its existing durable store.

Use the existing staged publication and rubbish-bin recovery flow for revision-checked UTF-8 edits. Retain vault visibility on the replacement. Derive file-type totals from observed live files authorized to the caller. Store browser-initiated password changes as Argon2id hashes within private vault state, tied to the operator's bootstrap hash, and revoke prior grants on rotation.


## ADR 034 · Cache thumbnails in the browser

**Status** Accepted.

Use a bounded IndexedDB cache for visible files and key each record by workspace, opaque file ID, and revision. Recheck access and revision before reusing a stored thumbnail. Cache vaulted thumbnails in memory, and clear the browser cache on sign-out and known vault visibility changes.

Generate raster previews on demand from the authorized source. Browser decoders generate video and AVIF frames and PDF first pages. Remove the thumbnail upload route and drop the previous cache table during the catalog migration.

## ADR 035 · Enable face recognition by default with the AI worker

**Status** Accepted. Updates the opt-in default in ADR 029.

Default human face matching to enabled in the AI Compose overlay and worker startup, and include the existing pinned YuNet and SFace artifacts in standard model preparation. Keep an explicit `ARCDOS_AI_FACE_MATCHING=false` opt-out. Existing visible pictures and supported uploads use the existing bounded background scanner without depending on the gallery or details tab being open.

The AI overlay remains a deployment choice. File operations remain independent of inference, hidden photos retain their existing exclusion from new worker requests, and missing face artifacts continue to leave text and image inference available. Upgrades must prepare the face models and recreate the worker; deployments that explicitly disabled matching keep that override. [Deployment](../deployment/local-ai.md#enable-local-face-matching)

## ADR 036 · Scan document images and sampled videos for faces in the background

**Status** Accepted. Extends ADR 029, ADR 033 and ADR 035.

Extend the existing revision-checked background face scanner to supported PDF/Office images and video frames after native indexing. Enforce an exclusive decimal-MB input limit on both sides of the private worker boundary, configured by `ARCDOS_AI_FACE_MAX_FILE_MB` with a default of 100 and a bounded range of 1–256. Include the decoder version and size setting in the scan identity so upgrades and changed limits revisit existing files. Preserve the existing exclusion of hidden inputs and all confined filesystem reads.

Run document parsing and pinned FFmpeg decoding in disposable, resource-limited children with no shared-files mount. Keep scratch files in private temporary storage and remove them after normal completion or timeout. Bound document images, decoded pixels, video samples, processing time and output faces. Avoid duplicate representatives for repeated faces across a file. File operations and native indexing do not wait for inference.

Store bounded JPEG crops and page/image or timestamp labels beside versioned face vectors in private catalog state. Expose crops through existing authorized, revision-checked face RPCs; omit crops from paged gallery metadata. Keep corrections tied to face location and source label across rescans of identical bytes. Add Faces to supported document/video details without drawing unrelated boxes on the document or video viewer. [Worker setup and limits](../deployment/local-ai.md#prepare-and-recreate-the-background-face-worker)

## ADR 037 · Pause processing with persistent file and folder rules

**Status** Accepted. Extends ADR 008, ADR 009 and ADR 029.

Store independent indexing and face-matching pause flags under opaque entry IDs in the private workspace catalog. A paused folder applies recursively to existing and future descendants; children cannot override a paused ancestor. Flags follow moves and renames and survive saved text edits and replacement of an externally edited inode at the same path. Preserve explicit settings in the recoverable text-save intent without copying inherited restrictions. Expose effective and inherited states in entry metadata and an authorized, revision-checked Connect mutation, with controls in file and folder context menus.

Keep existing indexed content, embeddings, detections and user corrections when paused. Continue observing filesystem metadata and enforce the usual live revision and authorization checks when reading cached results. Remove paused native jobs from the queue, exclude paused entries from extraction and embedding selection, and recheck rules before publishing results from work already running. Resuming queues stale or missing native content; background embedding and face scans revisit eligible entries normally.

Select face jobs from current observed metadata independently of content indexing, so users can pause either pipeline without stopping the other. Preserve root confinement and the existing exclusion of hidden inputs from background inference. A locked caller cannot modify processing rules for a folder containing hidden descendants. [File API](../api/files-v1.md#processing-options)

## ADR 038 · Cache generated thumbnails and load media concurrently

**Status** Accepted. Extends ADR 034.

Keep the browser revision cache and add a disposable raster-thumbnail LRU in each server workspace, bounded to 512 entries and 32 MiB. Key frames by opaque file ID and source revision, replacing prior revisions. Open the source through the confined filesystem and recheck current visibility, vault access and revision before returning either generated or cached bytes. Keep HTTP responses `no-store`; cache hits skip image reads and decoding, but never skip authorization. Server restarts clear this cache, so it adds no persistent derived data or catalog migration.

Keep generation outside the catalog lock and limited to two workers. Wait at most two seconds for a worker and report HTTP 429 when busy. Browser retries use cancellable bounded backoff; exhausted busy or server-error responses do not trigger downloads of original images.

Always load up to four grid thumbnails concurrently and remove the ordering preference. Use provisional photo aspect ratios to lay out placeholders immediately, refining dimensions as thumbnails finish. One slow file must not hide later photos or stop their requests. Retain viewport-based scheduling, bounded browser caches and cancellation when files leave the loading window.

## ADR 039 · Report background face scanning progress

**Status** Accepted. Extends ADR 009, ADR 029 and ADR 037.

Extend the existing Connect indexing snapshot with independent face progress: processed, pending and failed eligible files, detected faces, worker capability/availability, active inference and whether counts are known. Maintain the snapshot in the background, including while long document/video inference requests run. UI polling reads cached state without starting file discovery or inference; locked callers recheck visible catalog counts when hidden entries exist so a cached count cannot disclose a newly hidden file.

Count observed supported nonempty files strictly below the configured size limit, excluding hidden files and inherited face-processing pauses. Match completed scans and failures to the current source revision and model/limit identity. Count successful zero-face scans as processed. Keep failed files separate from pending and persist the last failure's revision/model in private catalog state, clearing it with a successful scan in the same transaction. Source changes and model upgrades naturally make old failures inapplicable. Treat worker outages as unavailable service state with pending files; decoder/input or response-validation failures belong to the individual file.

Show a compact wrapping summary and a separate face progress bar in the existing footer. Keep polling while work or retries remain, return to idle polling after completion, and refresh gallery metadata as completed results change. Discovery can grow the total, so no ETA is presented. [Progress API](../api/search-v1.md)

## ADR 040 · Browse detected people and animal types in Photos

**Status** Accepted. Extends ADR 029 and ADR 036.

Use the current authorized Photos pages to group face results by opaque group ID. Sort named groups first, then by the number of distinct matching files. Fetch representative face crops on demand through the existing revision-checked RPC and skip its workspace-wide group list for those requests. Selecting a card filters the gallery to files containing that group.

Run the pinned OpenCV Zoo NanoDet detector in the private worker on the same bounded inputs as human detection. Retain distinct animal types per source revision and apply the existing face scan visibility, pause and size rules. Including the detector version in the worker's scan identity schedules a backfill of eligible files. Photos groups these results by animal type. Face processing continues when the animal model is unavailable. Reuse the pinned artifact preparation helper with the upstream checksum and download no models at runtime. [OpenCV NanoDet model card](https://huggingface.co/opencv/object_detection_nanodet)

## ADR 041 · Explain face scan exclusions and decode HEIF photos

**Status** Accepted. Extends ADR 036 and ADR 039.

Keep the face queue and eligible progress counts aligned on source size, format, visibility and inherited pause settings. Report exclusion counts for open files and an authorized per-file scan status in the Faces tab. Keep the queue cursor across healthy worker probes so slow inputs cannot repeatedly send the scanner back to the beginning of the catalog. Log the first failure for a source revision and model with its format and a category, without file names or contents.

Use the pinned Pillow HEIF integration in the existing resource-limited decoder child. Decode the oriented primary HEIC/HEIF image, enforce the source pixel and file size limits, and pass a reduced JPEG to the existing inference pipeline. Existing eligible HEIF files enter the background queue automatically. [Pillow HEIF documentation](https://pillow-heif.readthedocs.io/en/latest/options.html)

## ADR 042 · Edit named face groups from Photos

**Status** Accepted. Extends ADR 040.

Use the existing face correction RPC with a revision-checked representative and the expected group ID. The server separates current members the caller can access in a single transaction, keeps the detections and their visibility, and marks the new memberships as manual. Locked vault members stay in their existing group. The same RPC merges selected groups into a new named group in one transaction. It requires a visible representative in each source group and leaves locked vault matches in their original groups. Photos reloads its authorized gallery after the operation.

## ADR 043 · Index local image descriptions for attribute search

**Status** Accepted.

Run the pinned quantized Florence-2 encoder and decoder in the existing private CPU worker. A bounded background queue reads live eligible rasters through the confined root and checks visibility, indexing settings, path and revision before publishing. Store the generated description and region labels, source revision, and model identity in the workspace catalog. Index the descriptions separately from native content and manual tags. Keyword retrieval preserves native ranking and adds deduplicated caption hits. CLIP stays available for image similarity and File map links.

Report Florence-2 progress through the existing indexing snapshot. Persist terminal per-image outcomes alongside the caption so the outcome follows the same source revision and model checks. Re-evaluate old empty caption records whose outcomes were ambiguous, and preserve searchable captions. An independent background count refresh keeps the footer usable during inference. Exclude vaulted photos and refresh visibility for locked reads after vault changes.

## ADR 044 · Process vaulted content in the background

**Status** Accepted. Updates vault eligibility in ADR 030, ADR 035–037, ADR 039, ADR 041 and ADR 043.

Include vaulted files in the queues for extraction, text and image embeddings, Florence-2 captions, and face and animal scans. Continue to enforce inherited processing rules, input limits, current source revisions, and confined reads. The existing background passes pick up files with missing results for the current model.

Check vault access when returning search hits, map positions, image links, face groups, and indexing progress. Compute locked progress from visible files. Automatic face matching for open files uses prototypes from open photos. Vaulted photos may match prototypes from either scope.

## ADR 045 · Merge people and pet groups using confirmed examples

**Status** Accepted. Extends ADR 040 and ADR 042.

Keep the destination group ID and name when merging one or more source groups into an existing group. Check the source revision, expected membership, and visible representatives for every group in the transaction. Preserve detection visibility and use the authorized merged members as confirmed examples.

Decode bounded animal regions from the pinned NanoDet model and use the existing CLIP vision encoder for crop embeddings. The worker advertises the detector and encoder revision so existing eligible photos backfill. People and pets use separate matching spaces. Compare up to four current examples per group, prioritizing confirmed detections, and measure ambiguity across distinct groups. Automatic pet matching uses confirmed examples and a conservative threshold. Open photos use open examples. Species labels and appearance-based matching can be inaccurate. [NanoDet export reference](https://raw.githubusercontent.com/opencv/opencv_zoo/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/object_detection_nanodet/nanodet.py)
