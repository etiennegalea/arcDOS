# Architecture

ArcDOS is a self-hosted file manager for a shared filesystem. Its first milestone implements a Svelte status page and a generated Connect RPC health endpoint in Axum. The Linux deployment target is a Docker host inside a Proxmox VM.

```mermaid
flowchart LR
    Proto[Protobuf schema] --> Rust[Rust bindings and service trait]
    Proto --> TS[TypeScript service descriptor]
    Proto --> Android[Kotlin bindings]
    TS --> Browser[Svelte browser client]
    Browser -- "GET / and static assets" --> Server[Axum server]
    Browser -- "Connect RPC with binary Protobuf" --> Server
    Rust --> Server
```

The Rust server serves both the static site and RPC from one origin. A browser calls the generated service from JavaScript after the page loads. The Kotlin output gives the future Android client the same protocol without adding an Android application to M1.

The M2 Linux file API uses the filesystem as the source of truth. A private SQLite WAL catalog maps relative locations to opaque IDs, records mutation intents, and assigns durable change sequence numbers. Connect handles structured operations. Separate HTTP routes stream uploads and downloads.

The workspace opens at `/files`. File and folder URLs use the names in their paths, with each segment URL-encoded. The browser resolves paths through the authorized Connect metadata API and uses opaque IDs for mutations and content streaming. The status page lives at `/status/`. Paged metadata supplies exact folder totals, and virtual list/grid views retain bounded rendering. Single clicks select folders or preview files in the right drawer. Double-click or press Enter to open the entry at its URL. Opening a file from the workspace or search shows the same fullscreen viewer as Photos, with navigation through the containing folder. Each browser caches authorized thumbnails by file revision. The server exposes current transfers to authorized clients on the same account. Background drag selection, modifier clicks, and keyboard controls update the selected count. The browser checks the server change journal and cached indexing progress while visible.

ArcDOS supports Keycloak OIDC for web and Android. The web server owns opaque, CSRF-protected sessions and refreshes short-lived tokens. Android uses a distinct public client and S256 PKCE. The server validates Android tokens through introspection and checks live group membership through UserInfo before allowing file requests. Keycloak runs independently. The earlier Cloudflare Access assertion mode remains selectable for existing installations and rollback. Synthetic testing can explicitly disable authentication. [Keycloak setup](../deployment/keycloak.md)

M5 extends the private SQLite catalog with observed revisions, file tags, durable index jobs, and an FTS5 keyword index. Filesystem notifications prioritize changed paths, while startup and periodic reconciliation discover missed changes. The indexer reads text through the confined filesystem root and search rechecks each hit's current revision before returning it. A separate vector crate stores versioned embeddings and can reconstruct an index for future semantic search. [Keyword search and indexing](../api/search-v1.md) · [Vector index evaluation](vector-index.md)

M6 starts with an optional local ONNX worker on a private network. It embeds bounded batches of indexed text without access to the shared filesystem. The server fuses keyword and semantic results after validating their file revisions, and falls back to keyword results when the worker is unavailable. [FilDOS implementation and licensing review](fildos-review.md) · [Local AI setup](../deployment/local-ai.md)

M6.2 adds a separate optional document-extraction worker for PDF, DOCX, and XLSX. The server opens supported files through the confined root, sends at most 16 MiB of raw file bytes over authenticated private HTTP, and checks the current source revision before committing derived text and passage locations. The worker has no shared-files mount or model dependency. Parsers run in resource-limited child processes with a timeout of at most 20 seconds; returned UTF-8 text is capped at 256 KiB, with at most 4,096 passages and a 1 MiB response. Failed extraction leaves metadata search and file operations available. Keyword search can use extracted text without the ONNX worker. Public Connect search still returns files, while page, paragraph, and sheet/cell locations remain private derived data. [Document extraction setup](../deployment/document-extraction.md) · [Extraction boundary decision](decisions.md#adr-015--isolate-document-parsers-from-file-storage-and-embedding-inference)

Document embeddings still use at most the first eight 1,024-character chunks, with tokenizer truncation. Scanned PDFs need a separate OCR increment.

Optional CLIP encoders match text queries against supported raster images in a separate embedding space. The server sends bounded image bytes from the confined root and checks the file revision before publishing or returning a match. Search fuses keyword, document, and image rankings. The result graph uses three-dimensional projections and same-model cosine links among authorized hits. [Image search setup](../deployment/local-ai.md#enable-image-search) · [Decision](decisions.md#adr-021--index-raster-images-with-local-clip-encoders)

Optional Florence-2 captioning adds image descriptions and region labels to a private, revision-checked keyword index. The background scanner backfills eligible images and keeps the existing CLIP vectors for similarity and the File map. [Caption setup](../deployment/local-ai.md#enable-searchable-image-descriptions)

The workspace file map pages through authorized live files and shows a three-dimensional projection of current embeddings. Files without embeddings remain browsable in the map. Text and image models occupy independent spaces. The Topics view groups images by a subject inferred from their existing local CLIP embeddings. Image connections in Embeddings view use the selected image’s full-vector similarity to its neighbors. [Search API](../api/search-v1.md) · [Decision](decisions.md#adr-024--project-workspace-embeddings-for-the-file-map)

Generated raster thumbnails also use a bounded per-workspace memory cache, with access and revision checks on every read. Browser thumbnail requests run concurrently; Photos renders placeholders before dimensions are known and shows each thumbnail as it becomes ready. [Thumbnail cache decision](decisions.md#adr-038--cache-generated-thumbnails-and-load-media-concurrently)

Future inference can propose file changes for user approval. The server owns validation, execution, and auditing.

Face recognition runs continuously after metadata discovery, independently of content indexing and the browser. The server sends current, visible supported images, documents and videos smaller than the configured `ARCDOS_AI_FACE_MAX_FILE_MB` limit (100 decimal MB by default) to the private worker. PDF/Office image extraction and video sampling run in bounded disposable child processes. Face vectors, small crops and page/time labels remain private workspace-derived state; authorized revision-checked reads expose them in the Faces tab. [Background face processing](../deployment/local-ai.md#prepare-and-recreate-the-background-face-worker)

Persistent file and folder rules independently pause content indexing (including embeddings) and face matching. Ancestor rules apply recursively at job selection and publication. Metadata discovery continues, while cached results and corrections remain available under existing authorization and revision checks. The browser exposes these controls in the context menu. [Processing options](../api/files-v1.md#processing-options) · [Decision](decisions.md#adr-037--pause-processing-with-persistent-file-and-folder-rules)

The face scanner maintains cached progress alongside native indexing: current-model processed, pending and failed files, detected faces and worker health. Private revision/model failure records survive restarts and clear after a successful retry. Background tasks refresh eligible visible totals independently of browser polling, with a visibility recheck for locked callers after vault changes. The footer displays both pipelines. [Progress API](../api/search-v1.md) · [Decision](decisions.md#adr-039--report-background-face-scanning-progress)

Photos groups current face detections under People and detected animal types under Pets. The private worker runs NanoDet alongside face recognition on the same bounded inputs. The server stores only distinct animal labels for a file revision and serves them in authorized gallery pages. [Decision](decisions.md#adr-040--browse-detected-people-and-animal-types-in-photos)

The Android client uses generated Connect bindings and a Room change journal. It signs in through Keycloak and uses an authentication-bound Android Keystore key to unlock its saved session. [Android setup](../android.md)

GitHub Actions runs the shared CI checks on pull requests, `main`, and release candidates. Version tags build and smoke-test Linux amd64 images with read-only permissions, then promote the exact tested images through a separate publishing job. GitHub Releases carry an image-only deployment bundle, checksums and immutable image references. Manual runs validate without publishing. VM upgrades remain an operator action. [Release pipeline](../deployment/releases.md)

Configured local workspaces have independent file and search state. The optional vault uses a preset password to control access to hidden files and folders. A server-validated browser session cookie keeps the vault unlocked across reloads until the user signs out or locks it. Discovery, search, trash, uploads and direct downloads never cross roots. Filesystem capacity is measured through anchored descriptors and displayed once per filesystem. Cloud connections remain deferred. [Workspace setup](../deployment/workspaces.md) · [Decision](decisions.md#adr-031--keep-the-vault-unlocked-for-the-browser-session)

## Architecture diagrams

Open the [HTML Mermaid diagrams](diagrams.html) for application components, storage/search, Cloudflare authentication, and Proxmox deployment. The page loads pinned Mermaid 12.4.1 from a CDN and retains readable source if it cannot load.
