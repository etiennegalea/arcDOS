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

The M3 workspace at `/files/` loads paged file metadata, renders virtual list and grid views, and uses the HTTP routes for transfers and previews. Browser history stores the active collection and folder ID. The browser checks the server change journal while the page is visible.

M4 adds Authentik authorization code flow with PKCE and server-side browser sessions. The Axum file router checks current group access with Authentik before serving metadata, mutations, transfers, or content. The web uses a same-origin session cookie and CSRF token. An optional separate public client supplies bearer tokens for future Android integration. [Authentik setup](../deployment/authentik.md)

M5 extends the private SQLite catalog with observed revisions, file tags, durable index jobs, and an FTS5 keyword index. Filesystem notifications prioritize changed paths, while startup and periodic reconciliation discover missed changes. The indexer reads text through the confined filesystem root and search rechecks each hit's current revision before returning it. A separate vector crate stores versioned embeddings and can reconstruct an index for future semantic search. [Keyword search and indexing](../api/search-v1.md) · [Vector index evaluation](vector-index.md)

M6 starts with an optional local ONNX worker on a private network. It embeds bounded batches of indexed text without access to the shared filesystem. The server fuses keyword and semantic results after validating their file revisions, and falls back to keyword results when the worker is unavailable. [FilDOS implementation and licensing review](fildos-review.md) · [Local AI setup](../deployment/local-ai.md)

Future inference can propose file changes for user approval. The server owns validation, execution, and auditing.

The initial M8 Android app uses the generated Connect client and the same HTTP download route as the browser. It uses Authentik's native public client and stores a per-session change cursor and tombstones in Room. [Android setup](../android.md)

## Architecture diagrams

Open the [HTML Mermaid diagrams](diagrams.html) in a browser for the application components, storage and search paths, browser authentication sequence, and a Proxmox deployment behind Cloudflare Tunnel. The page loads pinned Mermaid 12.4.1 from a CDN and retains readable diagram source if it cannot load. The [tunnel deployment guide](../deployment/cloudflare-tunnel.md) describes the alternative ingress setup without changing application authentication or storage boundaries.
