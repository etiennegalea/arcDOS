# Roadmap

## Current focus

Cloudflare Access is the implemented authentication path. Authentik is shelved, and the existing Android login needs a replacement before it can connect to the main server. The next focus is M6.1: deploy and validate the existing local semantic-search worker on the Proxmox VM. This scope uses local document/query embeddings; it does not include an LLM, text generation, or chat. Richer extraction, document chat, and AI-proposed changes remain deferred.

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

**Status:** M6.1 is the active scope. Its semantic-search implementation exists; deploying and evaluating it on the target VM is the next step. The worker computes local embeddings for similarity search. An LLM service, llama.cpp deployment, and generated answers are not required for this increment. Later increments below are deferred and are not part of the current deployment task.

### M6.1 · Local semantic search

- [x] Review FilDOS implementation and licensing for extraction, retrieval, and inference components.
- [x] Implement a bounded CPU ONNX embedding worker and private Compose network with a separate credential, read-only model artifacts, resource limits, and no shared-files mount.
- [x] Store versioned embeddings, combine semantic and keyword results, recheck current file revisions, and fall back to keyword search when inference is busy or unavailable.
- [x] Provide a rerunnable model/credential preparation helper and verify the pinned model in an isolated Docker smoke test: semantic-only retrieval, keyword fallback and downloads during worker outage, and recovery after worker restart.
- [ ] Prepare the pinned model and tokenizer on the Proxmox VM, verify checksums, and enable the worker through `deploy/compose.ai.yml` alongside the existing Cloudflare tunnel stack.
- [ ] Validate an authorized semantic-only match from a synthetic text document, restart recovery, and keyword search plus file transfers while the worker is stopped. Record CPU/RAM use and query latency on the actual VM.

Current scope: supported UTF-8 text files up to 256 KiB. Semantic indexing covers at most the first eight 1,024-character chunks per file, with 256-token truncation per chunk. Retrieval uses an exact in-memory index with a 32 MiB snapshot budget; larger snapshots fall back to keyword results. PDF/DOCX extraction, OCR, full-document coverage, and multilingual model evaluation are not covered by this baseline.

Exit this increment when the target VM serves useful semantic matches and file operations plus keyword search remain available during worker restarts and outages. [Worker setup and validation](deployment/local-ai.md) · [Search limits](api/search-v1.md) · [FilDOS review](architecture/fildos-review.md)

### M6.2 · Document extraction and retrieval coverage (deferred)

- Add bounded PDF and DOCX text extraction, preserve source locations for citations, and validate source revisions before publishing extracted content.
- Extend chunk coverage and index capacity based on a representative corpus and measured memory/latency. Evaluate language coverage before changing the embedding model.

Exit when representative text documents, PDFs, and DOCX files produce searchable passages with current source references, and failed or oversized extraction cannot block file operations.

### M6.3 · Local document chat (deferred)

- Add an independently restartable local generation service, such as llama.cpp, with a pinned model selected for the available hardware and document languages.
- Stream bounded, read-only answers with citations to authorized, current file passages. Treat retrieved content as untrusted input and handle cancellation, context limits, model outages, and questions without supporting evidence.

Exit when a user can ask questions about their indexed documents, open supporting citations, and continue normal file operations during generation or worker failure.

### M6.4 · Confirmed changes and later media work (deferred)

- Represent AI-proposed file changes as data. Require explicit user confirmation before server-side validation, execution, and auditing.
- Add OCR and photo indexing, a separate face subsystem, and file relationship visualization in later increments with their own acceptance checks.

The current deployment target is the M6.1 exit criterion above: useful local semantic search, independent keyword search, and uninterrupted file operations during worker outages. Future chat and mutation increments require a separate scope decision before implementation.

## M7 · Docker and Proxmox

- Package the server and worker with non-root users, restricted networks and mounts, limits, health checks, and controlled shutdown.
- Document Cloudflare Access and Tunnel setup, HTTPS, storage placement, backups, restore, and the isolated testing overlay.

A directory on the VM's existing local Linux disk is supported; a separate virtual data disk is optional. Keep `files/` and `state/` together and include the disk containing them in the VM backup. Add the AI Compose overlay to the same tunnel stack when starting M6.1; do not reintroduce Authentik or publish the worker port.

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
