# File API

The Linux file API requires `ARCDOS_DATA_DIR`. With authentication enabled, Cloudflare Access assertion verification covers file metadata, changes, transfers, and direct download or preview requests, including ranges and `HEAD`. Explicitly disabled authentication is available for isolated testing. [Authentication conventions](conventions.md#authentication) · [Cloudflare setup](../deployment/cloudflare-tunnel.md)

Use the generated clients for `arcdos.files.v1.FileService` and `arcdos.files.v1.TransferService`. Both services accept unary binary Protobuf or ProtoJSON. With ProtoJSON, send `Content-Type: application/json` and `Connect-Protocol-Version: 1`.

## Entries and changes

- Call `GetEntry` with an empty request to get the root ID and revision. Use `ListEntries` with an empty parent ID to list the root.
- Use `GetEntry.path` with exact name segments to resolve an entry below the supplied ID or the storage root.
- Use the returned IDs to fetch metadata or address a mutation. Use the returned revision as the mutation precondition. To rename an entry, use `MoveEntry` with its current parent ID and a new name.
- Use `next_page_token` to continue the same listing. The default page size is 100 and the maximum is 500. Restart the listing if a directory change invalidates its token.
- `ListEntries` and `ListTrash` include optional `total_entries`: all supported children in that listing, including entries before or after the current page. It does not recursively count descendants. The workspace shows this total at bottom right and appends the selected count in parentheses.
- `CopyEntry` copies a regular file. Directory moves and trash operations preserve descendant IDs. Use `ListTrash` to discover trashed entries and `RestoreEntry` to return them to their original parent and name.
- Creating a folder that already exists returns that folder. Moving or restoring a folder to an occupied folder merges their contents recursively, keeping the destination folder ID. A file and a folder with the same name conflict.
- An unconfirmed file replacement returns `already_exists` with a `ReplacementRequired` detail containing each affected path and revision. After user confirmation, pass the listed revisions in `replace_revisions` for moves and restores or `replace_revision` for copies and uploads. The server verifies the revisions again before moving displaced files to the rubbish bin. A stale mutation precondition returns `aborted`.
- A folder merge can review up to 100 file replacements in one request.
- Persist the `next_sequence` from `ListChanges` and send it as `after_sequence` on the next call. This journal records ArcDOS mutations and observed external changes. Listings and metadata reads consult the live filesystem. [Keyword search and indexing](search-v1.md)

## Processing options

`FileService.SetProcessingOptions` pauses or resumes automatic content indexing and face matching independently for a live file or folder. Send `entry_id`, `expected_revision`, and at least one of the optional booleans `indexing_disabled` and `face_matching_disabled`. An omitted option is unchanged. The returned `Entry` includes the effective options and their `*_disabled_by_parent` flags.

Folder rules apply recursively, including newly discovered descendants. A disabled ancestor takes precedence; enabling a child requires first enabling that ancestor. Settings persist across restarts, saved text edits, renames and moves. Moving an entry out of a paused folder removes that inherited restriction. Changes require the same authorization and revision checks as file mutations; locked callers cannot change a folder containing hidden descendants.

Pausing preserves existing indexed text, embeddings, face detections and group corrections. Metadata discovery and file operations continue. Queued work is skipped, and work already running cannot publish while paused. Indexing controls native content extraction and text/image embeddings; face matching uses its own rule and can continue while indexing is paused. Resuming schedules eligible work again. Cached results remain subject to the usual authorization and current-revision checks.

## Vault

When `ListWorkspaces` reports `secure_workspace_enabled`, use `WorkspaceService.UnlockWorkspace` with the vault password. Browsers set `browser_session` and use the server-issued session cookie on same-origin requests. `ListWorkspaces.vault_unlocked` reports whether the cookie grants access. Calling `LockWorkspace` with an empty request revokes the browser grant and clears the cookie.

Other clients can hold the short-lived token returned by `UnlockWorkspace` in memory and send it as `X-ArcDOS-Workspace-Token` on metadata, search and transfer requests. Requests without vault credentials see the locked view. A supplied invalid or expired header token returns unauthenticated. Send the token in `LockWorkspace` to revoke it.

`SetEntriesHidden` sets or clears the explicit hidden flag on up to 500 live entries in the selected workspace. `Entry.hidden` also reflects hidden ancestors. Locked listings, totals and journal entries omit hidden items. A `VISIBILITY_CHANGED` journal event identifies the workspace root and signals that clients should refresh cached views.

## Rubbish bin

The **Rubbish bin** uses `TrashEntry`, `ListTrash`, and `RestoreEntry`. By default, items remain restorable for 30 days from the time they were moved into the bin. Source modification times do not set the deadline. The server persists deadlines and resumes background cleanup after a restart. Restoring an item before cleanup removes it from the expiry queue; trashing it again starts a new 30-day period.

**Clean trash** snapshots all pages in the current workspace’s visible rubbish bin and asks for confirmation. It calls `DeleteTrashEntry` for each confirmed ID and revision. The server verifies that the item is still a top-level bin entry and that the caller can change its entire subtree. Successful removal immediately ends restore eligibility and uses the same durable staging and background disk cleanup as expiry.

Expired items are permanently removed. Cleanup first moves an expired item into private staging and records its removal, then deletes staged contents in bounded background steps through confined filesystem handles. An interrupted purge resumes after restart. Legacy bin items without a recorded deadline receive a persisted 30-day grace period when this version first sees them.

Expiry is checked on startup and roughly once a minute while the server runs. Blocked items keep their original deadline and receive an individual retry delay, allowing other expired items to proceed. Deletion refuses foreign-device mounts and trees deeper than 256 levels rather than crossing confinement limits. A rollback is persisted before returning an unexpired staged item to the bin, so interruption does not make it unrestorable.

## Download

`GET /api/files/v1/{entry_id}/content` streams the open file. `HEAD` returns size and the revision ETag. Requests can select a single byte range using `Range: bytes=START-END`, `bytes=START-`, or `bytes=-LENGTH`. A satisfiable range returns `206` and `Content-Range`. An unsatisfiable range returns `416` and `Content-Range: bytes */SIZE`. A matching strong `If-Range` ETag lets a client resume the same revision. Other `If-Range` values receive the full representation.

## Upload

1. Call `BeginUpload` with the destination parent, name, parent revision, total byte length, and raw SHA-256 digest. In ProtoJSON, encode the digest as base64 and send the length as a decimal string.
2. Send each chunk as the body of `PATCH /api/files/v1/uploads/{upload_id}`. Include `Upload-Offset` and `Content-Length`. A successful chunk returns `204` and the new `Upload-Offset`. Each chunk can carry up to 16 MiB.
3. Call `GetUpload` after interruption to recover the committed offset. If a chunk uses a stale offset, `409` includes the authoritative `Upload-Offset` header. Resume from that offset.
4. Call `CommitUpload` to verify the whole-file SHA-256 and publish the staged inode. If the parent revision changed, check the destination and retry with the current revision in `expected_parent_revision`. If a file now occupies the name or its revision changed, confirm the new revision before sending it in `replace_revision`. Retrying a successful commit returns the published entry without writing a duplicate.

`CancelUpload` discards unpublished staging data. A confirmed upload replacement publishes a new entry and preserves the previous file in the rubbish bin.

## Workspace previews and progress

- `FileService.SaveText` replaces a live UTF-8 file of up to 128 KiB after checking its opaque ID and revision. The response carries the new entry. ArcDOS keeps the old version in the rubbish bin and preserves vault visibility on the new version.
- `FileService.GetStorageBreakdown` returns the largest observed file extensions by logical bytes in the selected workspace. Locked callers receive only totals for visible live files.
- `GET /api/files/v1/{entry_id}/thumbnail` generates a bounded WebP for supported raster files and includes `X-ArcDOS-Source-Revision` and `Cache-Control: no-store`. A per-workspace memory cache retains up to 512 generated thumbnails or 32 MiB, evicting least recently used images. Every read, including cache hits, checks current source access and revision. The cache is disposable and starts empty after a server restart. Generation remains limited to two workers; requests wait at most two seconds for a worker before HTTP 429 with `Retry-After: 1`. Clients can keep the image in their local cache and use authorized file metadata to check the revision before reuse.
- `TransferService.ListActiveTransfers` returns recently active server-observed transfers for the authenticated account in the workspace. A per-tab UUID in `X-ArcDOS-Transfer-Client` excludes transfers owned by that tab. Set `X-ArcDOS-Transfer: download` on explicit full downloads to distinguish them from previews.
- `WorkspaceService.ChangeVaultPassword` checks the current password, stores the new hash in private state, and revokes existing browser and bearer vault grants.
