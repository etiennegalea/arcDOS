# Roadmap

## Current focus

Cloudflare Access is the implemented authentication path. Authentik is shelved, and the existing Android login needs a replacement before it can connect to the main server. The local text semantic-search worker is running on the Proxmox VM. Bounded PDF, DOCX, and XLSX extraction and optional visual image search are implemented. Their deployment acceptance is pending. OCR, video indexing, document chat, and AI-proposed changes remain deferred.

The status notes below distinguish implementation from deployment acceptance. Each deployment still needs its own authentication, resource, and recovery checks.

## M1 · Foundation and Protobuf

- Establish the Cargo workspace, SvelteKit app, and Buf module with pinned toolchains.
- Generate Rust, TypeScript, and Kotlin bindings for a unary Connect health check.
- Serve the prerendered site and binary RPC from Axum. Add integration tests and build a non-root container.

Exit when a clean build passes Rust and frontend checks, Buf regenerates all bindings, and a browser displays readiness from the packaged server.

## M2 · Filesystem engine

- Open the configured Linux storage root as a directory handle. Implement confined list, stat, create, rename, move, copy, trash, restore, and change history.
- Implement bounded HTTP streaming, byte ranges, and persistent resumable uploads with checksums, cancellation, retries, and atomic commits.
- Define revision preconditions and recovery behavior for concurrent updates, external edits, and cross-filesystem operations.

Exit when the essential operations pass backend-only tests for symlink races, Unicode, large directories, interrupted transfers, storage exhaustion, and concurrent changes.

## M3 · Svelte file manager

- [x] Use `/files` as the landing page, named file and folder routes, and `/status/` for health information.
- [x] Provide file/folder details in a right drawer, background drag selection, and exact folder totals with selected counts.
- [x] Expose the rubbish bin with restore and restart-safe automatic cleanup after 30 days.
- [x] Add explicitly configured local workspaces, password-protected private storage, and per-filesystem usage indicators. Cloud provider connections are deferred at the user's request.

- Build accessible responsive browsing, breadcrumbs and history, sorting, filtering, multi-selection, keyboard actions, and drag-and-drop.
- Add upload progress, file previews, recent files, favorites, and trash management.
- Virtualize the list and use cursor pagination, cancellable requests, cached thumbnails, and subscriptions.

UI should be similar to the FilDOS implementation.
Exit when essential file operations work in desktop and mobile layouts and a 100,000-entry directory renders only the visible window and overscan.

## M4 · Cloudflare Access authentication

**Status:** Implemented, with automated authentication and browser regression coverage. Confirm the deployment checks below when enabling Access on a real hostname.

- [x] Use Cloudflare Access as the main app's only production login. Cloudflare owns browser cookies, session duration, reauthentication, and logout; ArcDOS creates no additional login session.
- [x] Validate the `Cf-Access-Jwt-Assertion` RS256 signature, configured team issuer and application audience, expiry, not-before time, subject, and email. Reject unsigned identity headers and refresh cached signing keys with bounded requests and refresh throttling.
- [x] Protect metadata, mutations, search, tags, change-journal requests, uploads, previews, and direct downloads, including ranges and `HEAD`. Require exact Origin and a custom request header on browser writes.
- [x] Control authentication through `ARCDOS_AUTH_ENABLED`. The explicit testing overlay sets it to `false` and uses separate synthetic storage; normal deployment Compose files default it to `true`. Invalid enabled configuration fails startup without falling back to open access.
- [x] Shelf Authentik behind the non-default Rust `authentik` feature. Exclude it from normal builds, executable configuration, and browser login. No Authentik service, database, or OIDC client secret is needed for the current app.

All allowed Access users share read/write access. Per-user directories, read-only roles, and app-level administrator privileges are outside this increment. Development bearer tokens remain available for synthetic automation.

Exit when tests cover disabled testing mode, invalid/expired/wrong-audience assertions, signing-key rotation, and cross-origin writes, including direct file downloads. Cloudflare controls edge revocation; local token validation accepts an otherwise valid token until expiry.

Deployment acceptance: verify an allowed user can sign in and transfer a synthetic file, a disallowed user cannot pass Access, an unauthenticated direct origin request receives 401, and sign-out uses Cloudflare's logout route. Keep the upstream private. [Deployment and feature flag](deployment/cloudflare-tunnel.md) · [Decision and tradeoffs](architecture/decisions.md#adr-014--use-cloudflare-access-with-an-explicit-disabled-testing-mode)

## M5 · Metadata and search

- Add SQLite WAL migrations, FTS5, revision and event records, and persistent indexing jobs.
- Combine filesystem watching with periodic reconciliation and retry interrupted jobs.
- Benchmark USearch and keep vector metadata sufficient for index reconstruction.

Exit when keyword search works independently of AI and indexes recover after crashes and changes made outside ArcDOS.

## M6 · Local AI

**Status:** M6.1 provides local semantic search, and its worker is running on the target VM. M6.2 document extraction is implemented and passes automated checks. The embedding worker computes vectors for similarity search; the extraction worker reads supported document formats without a model. An LLM service, llama.cpp deployment, and generated answers are outside the current scope. Deployment acceptance and resource measurements still need to be recorded for each increment.

### M6.1 · Local semantic search

- [x] Review FilDOS implementation and licensing for extraction, retrieval, and inference components.
- [x] Implement a bounded CPU ONNX embedding worker and private Compose network with a separate credential, read-only model artifacts, resource limits, and no shared-files mount.
- [x] Store versioned embeddings, combine semantic and keyword results, recheck current file revisions, and fall back to keyword search when inference is busy or unavailable.
- [x] Filter weak semantic neighbors before rank fusion using a minimum cosine similarity of 0.30. Cover unrelated positive-similarity queries, semantic paraphrases, keyword retention, and empty results in RPC regressions.
- [x] Provide a semantic-search icon toggle, on by default, with a backward-compatible per-request keyword-only option that bypasses query inference.
- [x] Show cached background indexing progress in the workspace footer, including known item counts, scans, semantic updates, and retries, without starting work from UI polling.
- [x] Provide a rerunnable model/credential preparation helper and verify the pinned model in an isolated Docker smoke test: semantic-only retrieval, keyword fallback and downloads during worker outage, and recovery after worker restart.
- [ ] Record the pinned model/tokenizer checksum verification and deployment settings on the Proxmox VM. The worker is running through `deploy/compose.ai.yml` alongside the existing Cloudflare tunnel stack.
- [ ] Validate an authorized semantic-only match from a synthetic text document, restart recovery, and keyword search plus file transfers while the worker is stopped. Record CPU/RAM use and query latency on the actual VM.

M6.1 baseline: supported UTF-8 text files up to 256 KiB. Semantic indexing covers at most the first eight 1,024-character chunks per file, with 256-token truncation per chunk. Retrieval uses an exact in-memory index with a 32 MiB snapshot budget; larger snapshots fall back to keyword results. M6.2 adds document extraction below without increasing that semantic coverage. OCR, full-document semantic coverage, and multilingual model evaluation remain deferred.

Exit this increment when the target VM serves useful semantic matches and file operations plus keyword search remain available during worker restarts and outages. [Worker setup and validation](deployment/local-ai.md) · [Search limits](api/search-v1.md) · [FilDOS review](architecture/fildos-review.md)

### M6.2 · Document extraction and retrieval coverage

**Status:** Implemented with automated Rust integration and parser/protocol coverage. Deployment acceptance on the target VM remains outstanding.

- [x] Add an optional private extraction worker for PDF, DOCX, and XLSX, independent of the embedding worker and without a shared-files mount. Keyword content search works without model artifacts.
- [x] Bound input to 16 MiB, extracted UTF-8 text to 256 KiB, passage count to 4,096, and the response to 1 MiB. Run parsers in resource-limited child processes with a timeout of at most 20 seconds.
- [x] Preserve page, paragraph, and sheet/cell locations in private derived state. Recheck source revisions before publishing content or returning hits, and validate derived content hashes for semantic results. The public search API continues to return files.
- [x] Reindex existing supported documents when extraction is enabled or its version changes, preserving file IDs and tags. Keep native UTF-8 indexing unchanged.
- [x] Exercise malformed, oversized, encrypted, and empty documents, worker outages, source changes during extraction, and recovery using synthetic fixtures. A scanned PDF without a text layer may have no extracted content; OCR is deferred.
- [ ] Enable the extraction overlay on the target VM and record the synthetic acceptance checks and resource use from the deployment guide.

XLSX uses cached cell values and does not execute formulas or macros. Legacy XLS, images, and video are outside this increment. The existing semantic prefix limit still applies to extracted text. Extending chunk coverage, index capacity, or language support needs representative measurements before changing the embedding baseline.

Exit when representative text documents, PDFs, DOCX files, and XLSX workbooks produce searchable content tied to current source revisions; keyword content search works without the AI overlay; and failed or oversized extraction cannot block file operations. [Document extraction setup and validation](deployment/document-extraction.md) · [Search limits](api/search-v1.md)

### M6.3 · Local document chat (deferred)

- Add an independently restartable local generation service, such as llama.cpp, with a pinned model selected for the available hardware and document languages.
- Stream bounded, read-only answers with citations to authorized, current file passages. Treat retrieved content as untrusted input and handle cancellation, context limits, model outages, and questions without supporting evidence.

Exit when a user can ask questions about their indexed documents, open supporting citations, and continue normal file operations during generation or worker failure.

### M6.4 · Confirmed changes and later media work (deferred)

- Represent AI-proposed file changes as data. Require explicit user confirmation before server-side validation, execution, and auditing.
- Add OCR, video indexing, and a separate face subsystem in later increments with their own acceptance checks.

### M6.5 · Image search and result relationships

- [x] Match descriptions against supported raster images with optional local CLIP encoders and a separately versioned image index.
- [x] Show an interactive graph of semantic results with query distances and links between related files.
- [ ] Enable the pinned CLIP models on the target VM and record retrieval quality, CPU and RAM usage, and keyword fallback during worker outages.

[Image search setup](deployment/local-ai.md#enable-image-search)

## M7 · Docker and Proxmox

- [x] Add GitHub CI and version-tag releases with tested Linux amd64 images, deployment bundles, checksums and image digests. Manual runs validate without publishing; VM upgrades remain explicit.
- Package the server and worker with non-root users, restricted networks and mounts, limits, health checks, and controlled shutdown.
- Document Cloudflare Access and Tunnel setup, HTTPS, storage placement, backups, restore, and the isolated testing overlay.

A directory on the VM's existing local Linux disk is supported; a separate virtual data disk is optional. Keep `files/` and `state/` together and include the disk containing them in the VM backup. Add the AI and document-extraction Compose overlays to the same tunnel stack as needed. Do not reintroduce Authentik or publish worker ports.

Exit when a clean VM can follow the deployment guide, serve authorized users, and restore a tested backup.

## M8 · Android and synchronization

- Adapt the retained Kotlin/Compose client to Cloudflare Access login. Its earlier Authentik integration is shelved; keep Keystore, biometric unlock, file operations, and previews for future integration.
- Use Room and WorkManager for offline state, persistent transfer retries, and automatic camera backup through MediaStore.
- Add sync cursors, revisions, checksums, tombstones, and preserved conflict copies before enabling bidirectional folders.

The retained first increment includes the native client and a durable read-only change journal. Its Authentik sign-in is shelved, so it is not currently compatible with the main Cloudflare-only server. Cloudflare authentication must be integrated and tested before resuming synchronization acceptance. [Android status](android.md)

Exit when an Android device can browse, transfer, and back up photos across interrupted connections and conflicting changes are recoverable.

## M9 · Performance

- Build repeatable 10,000- and 100,000-file workloads, deep trees, media and PDF collections, and concurrent clients.
- Measure cold and warm latency, memory, throughput, browser frame rate, and impact of background inference.
- Target cached 100-entry lists below 50 ms p95, indexed filename search below 100 ms p95, 100,000-vector retrieval below 200 ms p95 excluding embedding time, and 60 FPS desktop scrolling.

[Reproduce the Linux, browser, and vector measurements](performance.md).

Exit when results are reproducible, regressions are checked in CI, and each optimization is supported by profiling and before-and-after measurements.
