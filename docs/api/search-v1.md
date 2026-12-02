# Keyword search and indexing

Use the generated `arcdos.search.v1.SearchService` client. Search and tag requests use the same Cloudflare authorization, exact-Origin checks, and custom browser request header as the file API. [Authentication conventions](conventions.md#authentication)

- `SearchFiles` accepts up to 256 characters and 12 terms. Keyword search matches Unicode-normalized terms across filenames, root-relative paths, tags, file type, extension, and extracted text. Terms with two or more characters match prefixes. Punctuation separates terms, and every term must match for a keyword hit. Optional semantic matches can use related wording. The default result limit is 40 and the maximum is 100. `has_more` means additional current matches were found.
- Each hit contains the normal file `Entry` with its opaque ID and revision, its display path, and its current tags. Search covers live files and folders. Trashed entries and obsolete revisions are omitted.
- `SetTags` replaces all tags for a live entry. Pass the current file revision to guard against editing a changed file, and send an empty list to clear the tags. ArcDOS trims, sorts, and deduplicates up to 24 labels of 48 characters each. When two requests replace tags on the same file revision, the last successful replacement wins.

Search indexes metadata for all supported entries. It also indexes validated UTF-8 text and source files of up to 256 KiB and stores a SHA-256 hash of the extracted bytes. Native text indexing works without either optional worker.

With the optional document-extraction worker enabled, PDF, DOCX, and XLSX files up to 16 MiB can contribute up to 256 KiB of extracted UTF-8 text to keyword search. This does not require the AI overlay or embedding model. The server sends bytes from confined file handles to the authenticated private worker and validates its bounded response. Parsers run in resource-limited child processes with a timeout of at most 20 seconds. At most 4,096 passages and a 1 MiB response are accepted. Page, paragraph, and sheet/cell locations are private derived metadata; `SearchFiles` continues to return the normal file hits rather than passage or citation objects. No public Protobuf schema changes are required. [Document extraction setup](../deployment/document-extraction.md)

PDF extraction reads an existing text layer and does not perform OCR; scanned or encrypted PDFs may have no searchable text. DOCX extracts document text. XLSX uses cached cell values without evaluating formulas or executing macros, so a formula without a cached result may contribute no value. Legacy XLS, images, video, unsupported formats, oversized inputs, and files whose extraction fails remain searchable by metadata. Exceeding extraction bounds rejects content indexing for that document rather than retaining a partial prefix.

If the operator enables local AI, `SearchFiles` blends keyword matches with semantic matches from indexed text, including supported extracted document content. The worker embeds up to eight chunks of up to 1,024 characters from the start of each file's indexed text, with tokenizer truncation at 256 tokens per chunk. This is prefix coverage, not full-document semantic indexing. A semantic hit can match even if the query terms are absent from the file. New or changed files gain semantic coverage as background indexing catches up. Search returns keyword results when the worker is busy, unavailable, or exceeds its one-second search budget. It also falls back to keyword search if the estimated semantic snapshot exceeds 32 MiB, equivalent to 16,384 chunks with the default model. [Local AI setup](../deployment/local-ai.md)

Semantic candidates must have cosine similarity of at least 0.30 (distance at most 0.70) before file deduplication and rank fusion. Nearest-neighbor ranking by itself always finds the closest documents, including weakly related ones in a small corpus. This absolute cutoff permits an empty result set and leaves keyword matches independent of embedding scores. The cutoff is a heuristic calibrated for the pinned MiniLM model, not a relevance probability or a guarantee for every corpus. Broader related concepts can fall below it. A keyword match can still come from a filename, path, tag, or type even when the words are absent from document text.

## Reconciliation and recovery

The catalog and index share `/data/state/metadata.db` in SQLite WAL mode. Catalog writes and their search jobs commit together. On startup, the worker reconciles the tree and resumes persisted jobs. Linux notifications accelerate updates. A bounded notification queue requests a full scan on overflow, and the worker also reconciles every two minutes. An out-of-band rename can appear as removal and discovery with a new opaque ID. Use ArcDOS moves to preserve the existing ID and its tags.

File revisions are verified before an index write and again before search returns a hit. Document extraction is committed only for the path and revision that supplied the bytes. Enabling extraction or changing the extraction version schedules existing supported documents for indexing without changing their opaque IDs or clearing tags. After a large external change or extraction upgrade, ranked results may temporarily omit content matches until indexing catches up. `ListChanges` reports observed additions, modifications, and removals alongside ArcDOS file operations.

To rebuild the keyword index, stop the server using the data directory, run `arcdos-server rebuild-search` with the same `ARCDOS_DATA_DIR`, then restart normally. The command acquires the normal storage lock, clears derived search rows, and schedules jobs without clearing file IDs, tags, or the journal. For a containerized Linux host with the image built as `arcdos:local`, run the following with the server stopped.

```sh
docker run --rm --read-only --cap-drop=ALL --security-opt=no-new-privileges \
  --mount type=bind,source=/srv/arcdos/data,target=/data \
  -e ARCDOS_DATA_DIR=/data arcdos:local rebuild-search
```

Treat the SQLite database and its backups as private file data because they contain filenames, tags, extracted text, and passage locations. [Vector index evaluation](../architecture/vector-index.md)
