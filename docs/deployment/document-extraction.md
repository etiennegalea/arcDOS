# Document content search

Enable local content extraction for PDF, DOCX, and XLSX on the existing Linux ArcDOS deployment. This M6.2 increment is implemented and tested locally; VM deployment acceptance remains to be recorded. It adds keyword content search without a model. If the [local semantic-search worker](local-ai.md) is enabled, extracted text can also supply its existing bounded embedding input.

The extraction worker runs separately from the server and AI worker. It receives file bytes over authenticated private HTTP, has no shared-files mount, and needs no GPU, embedding model, or additional Cloudflare hostname. Keep Cloudflare Access and the current data directory settings in the ignored repository-root `.env` file.

## Start the extraction worker

Run these commands from the updated repository root on the VM. If local semantic search is already running, reuse its private token and keep its overlay:

```sh
arcdos() {
  sudo docker compose --env-file .env \
    -f deploy/compose.tunnel.yml \
    -f deploy/compose.ai.yml \
    -f deploy/compose.extract.yml "$@"
}
arcdos config --quiet
arcdos up --build --detach --wait --wait-timeout 180
arcdos ps
arcdos logs --tail 100 server extract-worker
```

Use this same function for later stack operations so Compose keeps the selected services and networks together. The overlay supplies `ARCDOS_EXTRACT_WORKER_URL=http://extract-worker:8082` and `ARCDOS_EXTRACT_TOKEN_FILE=/run/arcdos-ai-token` to the server. It mounts the existing `ARCDOS_AI_TOKEN_PATH` token into both services. The default host path is `/etc/arcdos/ai-token`; keep any custom path in `.env`. Port 8082 stays private and must not be added to the tunnel.

For extraction and keyword search without semantic search, omit `-f deploy/compose.ai.yml` from the function. No model files are required. If no worker token exists yet, create one before starting Compose; skip these commands when reusing an existing token. The creation command refuses to overwrite a file:

```sh
sudo install -d -m 0755 /etc/arcdos
sudo sh -ec 'umask 077; set -C; openssl rand -hex 32 > /etc/arcdos/ai-token'
sudo chown 10001:10001 /etc/arcdos/ai-token
sudo chmod 0400 /etc/arcdos/ai-token
```

Use your configured host path instead if `ARCDOS_AI_TOKEN_PATH` is set. Keep the token outside the repository and shared file tree.

Existing supported documents are queued for background extraction when the server enables the extractor or detects a changed extraction version. This preserves opaque file IDs and tags. Allow the queue to catch up after the first start; a healthy worker alone does not mean every document is indexed.

## Supported content and limits

| Format | Extracted content | Limitations |
| --- | --- | --- |
| PDF | Text layer, with page locations | No OCR. Scanned PDFs may have no text. Encrypted or malformed files can fail extraction. |
| DOCX | Body paragraphs and tables, with paragraph or table/row locations | Layout, headers/footers, and embedded images are not indexed. |
| XLSX | Cached cell values grouped by row, with sheet/cell locations | Later rows retain the first nonempty row as header context. No formula evaluation or macro execution. A formula without a cached value may contribute no result. Legacy XLS is unsupported. |
| Native text/source files | Existing validated UTF-8 text | Unchanged 256 KiB source-file limit; no extraction worker required. |

Document input is limited to 16 MiB. Extracted UTF-8 text is capped at 256 KiB, with at most 4,096 passages and a 1 MiB response. Each parser runs in a resource-limited child process with a timeout of at most 20 seconds. Unsupported, oversized, empty, or failed extraction leaves filename, path, tags, and type search available. Exceeding these bounds rejects the document's content extraction rather than retaining a partial prefix. Source files are not changed by extraction.

Additional parser bounds protect against compressed or unusually complex files: PDF accepts at most 256 pages and limits decoded content to 4 MiB per page and 32 MiB total. DOCX/XLSX ZIP containers accept at most 2,048 members, 16 MiB per member, 64 MiB total expanded data, and a 250:1 member compression ratio. XLSX accepts at most 32 sheets, 10,000 rows per sheet, 256 columns, and 100,000 inspected cells. A file can be below the input-size limit and still exceed one of these bounds.

Keyword search covers the extracted text that fits those bounds. Semantic indexing still uses at most the first eight 1,024-character chunks, with tokenizer truncation at 256 tokens per chunk. A keyword match later in the extracted text may therefore have no corresponding semantic embedding. Full-document semantic coverage, OCR, images, audio, video, and generated answers are deferred.

This update rebuilds existing semantic embeddings once to track changes to derived text as well as source revisions. Allow background indexing to catch up after upgrading.

The server stores extracted text and locations privately, such as `page:1`, `paragraph:1`, `table:1/row:1`, or `sheet:Sheet1!A2:C2`, and verifies the source revision before publishing them. Current search results still open the file; they do not expose passage citations or jump directly to a page or cell. Treat `/data/state/` and its backups as private file data.

## Validate on the VM

Local validation passed the Rust workspace checks, frontend checks/build, 21 synthetic parser/protocol tests, and a Docker smoke test with real PDF/DOCX/XLSX parsing. The smoke test verified backfill with preserved IDs, stored source locations, search and downloads during worker outage, and queued-document recovery after restart. These checks do not replace measurements and acceptance on the target VM.

Use synthetic files through the authenticated web UI. Keep words in document bodies distinct from filenames and tags so a hit demonstrates content indexing.

1. Upload a small PDF with a text layer, a DOCX, and an XLSX workbook. Put a different unusual keyword inside each file, such as `cedarharbor`, `lilacstation`, and `mapleledger`. Wait for background indexing, then search each body keyword and open/download its file.
2. Rename or update one fixture through ArcDOS. Confirm its tags and identity are preserved, its new body content is eventually found, and obsolete content disappears after indexing catches up.
3. If the AI overlay is enabled, run `arcdos stop ai-worker` and repeat the literal body searches and downloads. They must work independently of model inference. Run `arcdos start ai-worker` afterwards.
4. Run `arcdos stop extract-worker`. Browse, upload/download a small text fixture, and search its contents and existing indexed document contents. Start the extractor with `arcdos start extract-worker`, then verify newly queued documents become searchable.
5. Try a scanned PDF, an invalid file with a supported extension, and a document above 16 MiB. Confirm metadata search and file operations remain usable even when no content can be indexed. Record worker CPU/RAM use with `arcdos stats --no-stream` and time a representative extraction queue.

If expected content is absent, check `arcdos ps` and `arcdos logs --tail 100 server extract-worker`, then verify the format, size, text layer/cached values, and background queue delay. An XLSX formula result must have been saved by spreadsheet software that writes a cached value. No public worker endpoint is needed for diagnosis.

To disable extraction, stop its service, remove the extraction overlay from the function, and run the remaining stack with `up --detach --remove-orphans`. Files and tags remain in storage. [Search recovery and index rebuild](../api/search-v1.md#reconciliation-and-recovery) · [M6.2 acceptance](../roadmap.md#m62--document-extraction-and-retrieval-coverage)
