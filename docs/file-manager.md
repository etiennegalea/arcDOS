# File manager

Open `/files`, the landing page. With `ARCDOS_AUTH_ENABLED=false` and a data root configured, the workspace opens directly and displays **Authentication disabled**. With authentication enabled, Cloudflare Access handles login and all allowed users can read and modify shared files. **Sign out** opens Cloudflare's logout route. Use the [test and Cloudflare setup guide](deployment/cloudflare-tunnel.md). Development-token mode remains available for synthetic automation and keeps its token in page memory.

## Browse and organize

Select a disk in the storage sidebar to view a color-coded breakdown by file type and available space. The lock icon at the top right controls the vault. Enter the preset password to see hidden files and folders in their usual locations. While unlocked, right-click an item and choose **Hide** or **Unhide**. For multiple items, select them and right-click one of the selected items. Each action applies to the items in the selection whose visibility would change. Items inside a hidden folder inherit its visibility. Moving an item out of a hidden folder into a visible one makes it visible again. The vault stays unlocked across reloads while you are signed in. Select the open lock to lock it immediately or sign out to end the session. [Vault setup](deployment/workspaces.md)

- By default, single-click an entry to select it. Double-click or press Enter to open it. Use **Open files and folders** in Settings to switch to one-click opening. The preference also applies to Photos and search results. Right-click an entry or press Shift+F10 for **Info**, **Rename**, or **Delete**. **Info** opens a resizable panel with file metadata and a small image preview when available. **Delete** opens the rubbish bin confirmation. Renaming or moving an item changes its URL.
- Drag the sidebar divider left or right to resize it on desktop, or focus it and use the arrow keys. The browser remembers the width.
- Switch between list and grid. Filtering and sort order apply to the loaded pages. Scroll toward the end or choose **Load more** to continue the directory listing.
- Use Ctrl/Cmd-click, Shift-click, or a selection rectangle from the list background to select multiple items. Shift-selection includes the entries between the current item and the previous selection. The bottom-right counter shows the folder total and the selected count in parentheses.
- Choose **Copy** for regular files or **Cut** for files and folders from the toolbar or item menu. Right-click a selected item to use the whole selection. Open the destination folder and choose **Paste** from the toolbar or by right-clicking empty space. You can also drag selected entries onto a folder. Folders with the same name merge recursively. File replacements prompt for confirmation and send the previous files to the rubbish bin.
- Use **New folder**, **Rename**, and **Trash** for changes. Open **Rubbish bin**, select an entry, and choose **Restore** to return it to its original location. To remove specific items immediately, select them and click **Delete permanently** above the file list. The same action is available when you right-click a selected item. Choose **Clean trash** and confirm **Delete permanently** to empty the visible bin immediately, including folders and their contents. Contents otherwise expire 30 days after entering the bin and are permanently deleted automatically. Restoring cancels expiry. Existing bin contents receive a fresh 30-day grace period when retention is first enabled.
- Star files and folders to see them under **Favorites**. **Recent** tracks files opened, downloaded, or uploaded from this browser. Both views keep opaque IDs in browser preferences.
- The workspace checks the server change journal while the page is visible and offers a refresh when it detects a change.

Use the magnifying glass in the toolbar to open **Search files**. Click outside the dialog or press Escape to close it. Open a file or folder result using the configured click gesture. Choose **Edit tags** on a result and enter one label per line. **Filter files** narrows the loaded rows in the current folder. [Keyword search and indexing](api/search-v1.md)

The **Semantic search** icon starts on. Turn it off to use only keyword matches for the current search. This preference lasts while the workspace is open and does not stop background indexing. The bottom-left icons show the status of content indexing and the face worker. Hover over the icons or click them to see indexing progress and face scanning counts.

The face scanning details show processed, pending and failed files, detected faces, and reasons files were skipped. A successful scan with no faces still counts as processed. Failed files retry automatically and move to processed after recovery. Worker outages keep new files pending. Paused face processing, unsupported formats and files at or above the size limit exclude files from the scan queue. Totals cover files visible to the session and grow as files are discovered. The face progress bar tracks processed files against processed, pending and failed files.

Right-click a file or folder and choose **Disable indexing** or **Disable face matching** to pause either kind of automatic processing independently. Existing results and face names are kept. Folder settings apply to all descendants, including new files. A child shows when its parent disables processing; enable it on the parent first. Choose **Enable indexing** or **Enable face matching** to resume. Right-click the folder background to change the current folder, including the workspace root. File browsing and metadata discovery continue while processing is paused.

| Shortcut | Action |
| --- | --- |
| Ctrl or Command + K | Open global search |
| Arrow keys, Page Up, Page Down, Home, End | Move focus within file entries |
| Enter | Open the focused entry |
| Space | Toggle selection for the focused entry |
| Ctrl or Command + A | Select the filtered entries on loaded pages |
| Ctrl or Command + C, X, V | Copy, cut, or paste |
| F2 | Rename a selected entry |
| Delete | Open the trash confirmation |
| Escape | Close a dialog or clear the selection |

## Transfer and preview

Select **Upload** or drop local files onto the workspace or a folder. The transfer panel shows hashing, acknowledged upload bytes, publication, and download progress. It also shows active uploads and downloads from your other devices and browser tabs. Interrupted uploads can retry from the server's committed offset while the page is open. Large downloads stream to a file picker on supported browsers. Other browsers use a bounded 64 MiB download buffer.

Open a regular file to view raster images, PDFs up to 24 MiB, text and code, or browser-supported audio and video in the full-screen viewer. Use the left and right buttons to move between files. Open a UTF-8 `.txt` file up to 128 KiB to start editing immediately. Other supported text formats offer **Edit text**. Saving keeps the previous version in the rubbish bin. Grid thumbnails load concurrently and appear as they become ready. Photos uses placeholders while dimensions are unknown, so a slow file cannot hide later photos. Your browser can reuse thumbnails across reloads, and the server keeps a bounded in-memory cache of generated raster thumbnails for each workspace. Vaulted thumbnails stay in browser memory while you browse.

Use the **All**, **Open**, and **Vaulted** visibility filter in Photos. Hover over a video tile in the file grid or Photos to play up to four seconds of muted video. Turn this off with **Play video previews on hover** in **Settings**. You can also choose Light, Dark, or System appearance, set GIF playback to Always, On hover only, or Off, and change the password of an enabled vault.

Open **People** under **Photos** to browse detected faces. Named groups appear first. Within each set, groups with more matching files appear first. Open a face to see its matching photos, or return to **All people**. Right-click a named group to rename it or ungroup the faces you can access into individual unnamed entries. To merge groups, select tiles with Ctrl-click, Command-click, Shift-click, or **Select people**. Right-click a selected tile, choose **Merge into named group**, and enter a name. **Pets** works the same way for browsing detected animal types such as cats, dogs, and birds. Search and photo filters apply to the files counted in each group and the files shown when you open it. Each file counts once per person or animal type. Name a person from the photo's **Faces** tab.

Audio and video stream and seek with HTTP range requests when the browser supports service workers and transferable streams. This requires HTTPS or a trusted loopback origin. The worker relays requests through the open preview and stores no credentials or file bytes. In browsers without those capabilities, the preview uses a bounded in-memory copy.
