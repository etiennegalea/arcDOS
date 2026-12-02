# Threat model

## Default exposure

The Axum process serves the bundled status page, file workspace shell, and public health RPC by default. It binds to loopback by default for native development. The Docker image runs as a numeric non-root user, and the documented port mapping binds to loopback on the Docker host.

The browser uses the same origin as the API. Build outputs are public to clients that can reach the application. Store application state and secrets outside the static asset directory.

## Opt-in Linux file API

Set a private data directory to enable file operations on Linux. `ARCDOS_AUTH_ENABLED=false` enables direct unauthenticated testing; use the explicit loopback-only testing overlay and synthetic data. With the flag true, the Axum router verifies Cloudflare Access assertions for metadata, mutations, changes, uploads, and downloads. Development-token mode remains available for synthetic automation and is mutually exclusive with enabled Cloudflare authentication. [Setup](../deployment/cloudflare-tunnel.md)

Cloudflare Access protects login and owns browser sessions. ArcDOS accepts only RS256-signed assertions from the configured team with the application's audience, valid expiry/not-before claims, and a nonempty subject/email. Unsigned identity headers do not authorize requests. Signing keys refresh from a fixed team endpoint with bounded bodies, timeouts, disabled redirects, and refresh throttling. Expired key-cache refresh failure denies access. Local JWT validation does not detect edge revocation immediately: otherwise valid copied tokens can be accepted until expiry, so keep the origin private. An already authorized response can finish streaming.

Browser writes require exact Origin and a custom request header; cross-site fetch metadata is denied and the server grants no cross-origin CORS access. Disabled testing mode retains the custom-header and fetch-metadata checks but does not check identity. Every enabled human identity can modify the shared drive. Authentik code is shelved behind a non-default feature, and old session databases remain sensitive even though normal builds do not read them. Keep all private state and any worker or development credentials outside web assets.

Keyword search uses the same authorized router as file metadata. The indexer opens paths relative to the storage root, limits text extraction, and checks the revision before publishing an index row. Search checks live entries before returning results. The private metadata database contains extracted text and tags. Protect it and its backups like file contents.

The optional embedding worker receives bounded document chunks and authorized search queries over a private connection authenticated with a separate credential. Its container has read-only model and token mounts. Keep the worker port unpublished and use trusted model artifacts. ArcDOS validates semantic results against the current file revision before returning them. Protect the embedding database and backups like other derived file data. [Local AI setup](../deployment/local-ai.md)

The file workspace keeps the development token in page memory. The media worker handles only preview URLs and requests ranges through the tab that owns the preview. Preview reads are bounded when using in-memory buffers. Text and code render as escaped text, and the PDF viewer receives a validated PDF blob.

The filesystem engine validates names, resolves paths relative to opened roots, and excludes symlinks, hardlinked regular files, special files, and nested mounts. The catalog and transfer directories are private to the server. All writable storage belongs on a single dedicated mount. Host processes with direct write access to that mount are trusted. In particular, a local writer can change a file during streaming or move a parent directory after the server has opened it.

## Before exposing file operations

| Trust boundary | Required controls |
| --- | --- |
| Browser or Android client to API | Verify identity and authorization at every data endpoint. Protect cookie-authenticated writes against CSRF. Cover revocation and role changes in tests. |
| API to shared storage | Use directory-relative handles and Linux confinement primitives. Test symlink replacement, traversal, concurrent writes, and external changes. |
| Client to upload and download endpoints | Bound resource use, check revision preconditions, verify transfer integrity, and commit uploads atomically. |
| API to workers and indexes | Treat extracted text and model output as untrusted. Keep inference isolated. Validate proposals and audit user-approved changes. |
| Backups and operations | Protect user data, metadata, identity records, and secrets. Test restoration against synthetic data. |
