# Local semantic search

Enable semantic ranking on an existing Linux file server configured for Cloudflare Access or isolated testing. ArcDOS sends bounded UTF-8 chunks, search queries, and optionally raster images to a private CPU worker. The worker authenticates requests with a shared bearer token and has read-only access to its model artifacts. Keyword search stays available during worker outages. [Cloudflare Access setup](cloudflare-tunnel.md)

This is the M6.1 semantic-search deployment. The small embedding model converts documents and queries into vectors. Optional Florence-2 generates searchable descriptions of images. No LLM service or GPU passthrough is required by this worker. Keyword search remains available independently.

## Deploy with the existing Cloudflare Compose stack

Run deployment commands from the repository root and keep the server settings in the ignored root `.env` file. Store models under `/srv/arcdos/models/minilm` on the VM's local disk. The worker's default Compose limits are two CPUs and 1,536 MiB RAM. Check actual usage with `docker stats` and set `ARCDOS_AI_MEMORY_LIMIT` if needed.

Prepare the pinned model and tokenizer with `curl` available in the VM:

From the updated repository root, the preparation helper downloads and checks the pinned text and face model artifacts, sets permissions for UID 10001, and creates the worker credential without overwriting an existing one:

```sh
sudo bash scripts/prepare-semantic-search.sh
```

The helper does not start or restart the app. It can be rerun after an interrupted download and reuses checksum-verified artifacts. If you use custom paths, pass the same `ARCDOS_AI_MODEL_DIR` and `ARCDOS_AI_TOKEN_PATH` values to the helper and Compose. After it succeeds, continue to [Start the worker with Compose](#start-the-worker-with-compose).

If the VM checkout does not yet include the helper, copy it from the updated workstation checkout with `scp scripts/prepare-semantic-search.sh egalea@your-vm:arcdos-prepare-semantic-search.sh`, then run `sudo bash ~/arcdos-prepare-semantic-search.sh` in the VM. SSH passwords stay in your terminal, not in configuration files or chat.

### Manual preparation alternative

Skip this subsection when the helper succeeded.

```sh
sudo install -d -o 10001 -g 10001 -m 0750 /srv/arcdos/models/minilm/onnx
sudo curl --fail --location --retry 3 \
  --output /srv/arcdos/models/minilm/onnx/model.onnx \
  https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/1110a243fdf4706b3f48f1d95db1a4f5529b4d41/onnx/model.onnx
sudo curl --fail --location --retry 3 \
  --output /srv/arcdos/models/minilm/tokenizer.json \
  https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/1110a243fdf4706b3f48f1d95db1a4f5529b4d41/tokenizer.json
sudo chown -R 10001:10001 /srv/arcdos/models/minilm
```

Verify both SHA-256 checksums in [Prepare the worker](#prepare-the-worker) before starting it. The model revision and expected hashes are pinned; downloading a different export can change inputs, outputs, or the embedding space.

Create the shared worker credential once. The command refuses to overwrite an existing token:

```sh
sudo install -d -m 0755 /etc/arcdos
sudo sh -ec 'umask 077; set -C; openssl rand -hex 32 > /etc/arcdos/ai-token'
sudo chown 10001:10001 /etc/arcdos/ai-token
sudo chmod 0400 /etc/arcdos/ai-token
```

### Start the worker with Compose

From the repository root, use the same Compose files for every subsequent stack operation:

```sh
arcdos() {
  sudo docker compose --env-file .env \
    -f deploy/compose.tunnel.yml -f deploy/compose.ai.yml "$@"
}
arcdos config --quiet
arcdos up --build --detach --wait --wait-timeout 180
arcdos ps
arcdos logs --tail 100 server ai-worker
```

Compose attaches the server to the private worker network automatically. No manual `docker network connect`, public worker port, extra Cloudflare hostname, or Authentik service is needed. The worker loads local artifacts and has no shared-files mount. Keep the Cloudflare authentication settings enabled.

### Enable image search

Prepare the optional CLIP text and vision encoders, then set `ARCDOS_AI_IMAGE_SEARCH=true` in the same `.env` file and rerun the Compose startup command above. If you use custom paths, pass the same `ARCDOS_AI_MODEL_DIR` and `ARCDOS_AI_TOKEN_PATH` to the helper. [Pinned CLIP export](https://huggingface.co/Xenova/clip-vit-base-patch32/tree/07f731b0c5a8788359c7d34d35f248f341159dbb)

```sh
sudo env ARCDOS_AI_IMAGE_SEARCH=true bash scripts/prepare-semantic-search.sh
```

ArcDOS indexes existing and new JPEG, PNG, WebP, GIF, BMP, TIFF, and AVIF files in the background. The worker uses the first frame and accepts up to 16 MiB and 16 million pixels per image. Date, folder, extension, and tag filters also apply to image matches. Search for a description of a synthetic image whose filename omits those words. Choose **Images** to limit results to image files, and open a point in the relationship graph to preview its file.

In **File map**, choose **View → Topics** to group images by their predicted subject. The server uses the configured CLIP text encoder and existing image vectors. Existing image embeddings are reused after an upgrade. To check the feature, import the synthetic yellow bicycle, blue bicycle, and yellow kayak fixtures. The two bicycles should share a topic and the kayak should appear under its own topic. In **Embeddings** view, selecting a bicycle should show the other bicycle under **Visual matches** without linking the kayak.

Select an image and choose **Edit topic** to assign a label, leave the image unclassified, or restore its automatic topic. In Topics view, use **Select images** to apply one decision to a batch. Manually assigned topics are searchable as keywords and can be set while the embedding worker is offline.

The private image vectors live in `/data/state/image-semantic.db` and its WAL. Set `ARCDOS_AI_IMAGE_SEARCH=false` and recreate the worker to turn off visual matching. Keyword results and document semantic search remain available.

### Enable searchable image descriptions

Set `ARCDOS_AI_IMAGE_CAPTIONS=true` in the Compose `.env`. Prepare the pinned quantized Florence-2 artifacts on the Docker host. Use the same model and credential paths as your running stack if you customized them.

```bash
sudo env ARCDOS_AI_IMAGE_CAPTIONS=true bash scripts/prepare-semantic-search.sh
docker compose up --build -d --wait --wait-timeout 180 server ai-worker
docker compose logs --tail=30 ai-worker
```

Look for `Image caption model ready` in the worker log. Keep the existing Compose overlays in your command or `COMPOSE_FILE`. If you already enable CLIP, keep its image-search setting and model artifacts. Florence-2 can also run with CLIP disabled. Its quantized artifacts use about 275 MB of disk. Measure memory on the Docker VM and increase `ARCDOS_AI_MEMORY_LIMIT` if you run several models together and hit the container limit.

Hover over or click the bottom-left indexing indicator to see **Florence-2** worker status and processed, pending, skipped, and failed photo counts. The totals cover discovered photos visible to the current session and can grow as discovery continues.

The background scanner describes existing and new indexed JPEG, PNG, WebP, GIF, BMP, TIFF, and AVIF images up to 16 MiB and 16 megapixels. It generates an image description and region labels on the private CPU worker. Search files can match those words with semantic search enabled or disabled. In Photos, keep **Match image content** enabled to include indexed descriptions. Generated descriptions remain separate from manual tags, and results follow the source revision, vault visibility, and indexing rules. Try descriptive queries such as `blue pants`, `blue jeans`, or `black glove on a hand`. The words a model generates can vary with pose, lighting, and the size of the detail in the image. [Microsoft Florence-2 model card](https://huggingface.co/microsoft/Florence-2-base-ft) · [Pinned quantized ONNX artifacts](https://huggingface.co/onnx-community/Florence-2-base-ft/tree/c08885ed6e828ef96fa098377b8e028a166e6c4f)

### Enable local face matching

Rerun the preparation helper and rebuild the worker to enable individual pet groups and appearance matching. The helper also prepares the pinned CLIP vision encoder when face matching is enabled. ArcDOS reuses the loaded vision encoder if CLIP image search is active. The worker backfills detections and supports manual pet grouping if the vision artifact is unavailable.

Human face matching is enabled by default with the AI worker. The standard preparation helper includes the pinned YuNet detector and SFace encoder:

```sh
sudo bash scripts/prepare-semantic-search.sh
```

Run the helper with the same `ARCDOS_AI_MODEL_DIR` and `ARCDOS_AI_TOKEN_PATH` values as Compose if you use custom paths. Compose mounts the model directory at `/models`. The helper creates `faces/` under that directory, verifies both ONNX files, and sets permissions for the worker's UID 10001.

For an existing deployment, run the helper once to prepare the face models, remove any `ARCDOS_AI_FACE_MATCHING=false` override from `.env` (or set it to `true`), and repeat the [Compose startup command](#start-the-worker-with-compose) to rebuild and recreate the worker. A restart alone does not apply changed environment settings. Release bundles use their existing image-only upgrade command instead of building from source.

To opt out, set `ARCDOS_AI_FACE_MATCHING=false` in `.env` and recreate the worker. Pass `sudo env ARCDOS_AI_FACE_MATCHING=false bash scripts/prepare-semantic-search.sh` when preparing a deployment that should omit face artifacts; the helper does not read `.env` automatically.

The worker processes supported images, document images, and sampled video frames in configured workspaces that use the AI overlay, including vaulted files. The scanner runs independently of the browser and continuously discovers newly indexed files, including files copied into storage outside ArcDOS. Initial indexing runs in the background and can take time on a large library. Use **Refresh photos** in the Photos view to pick up completed scans.

Set `ARCDOS_AI_FACE_MAX_FILE_MB=100` in the root `.env` file to scan files smaller than 100 decimal MB (100,000,000 bytes). This is the default; accepted settings are integers from 1 to 256. Compose passes the same setting to the server and worker, and each enforces it before processing file contents. Changing it and recreating both services makes previously size-limited files eligible for another scan. This limit applies to face processing; text extraction and CLIP image search retain their separate limits.

Supported face inputs are JPEG, PNG, WebP, GIF, BMP, TIFF, AVIF and HEIC/HEIF, plus embedded raster images in PDF, DOCX, XLSX, PPTX, ODT, ODS and ODP documents and sampled frames in MP4/M4V/MOV, WebM/MKV, AVI, OGV, MPEG/MPG and TS video. Text-only documents have no faces to detect. Legacy binary Office files and unsupported or encrypted documents do not produce detections.

Document decoding examines at most 32 embedded images, with PDF traversal limited to 256 pages. Video processing takes up to 16 frames distributed through clips of at most 24 hours, targeting one sample per ten seconds for short clips. Faces visible only between samples can be missed. Repeated matches within a file share one representative. Each file returns at most 16 detections and small JPEG crops for the Faces tab. Video crops include timestamps and document crops include page/image labels. HEIF primary images can contain up to 50 million pixels and are resized to fit 1,024 pixels before inference. Other image and video dimensions remain bounded to 16 million pixels. Decoder children have memory, CPU and wall-clock limits. Decoding and inference do not block file operations.

The Photos total includes everything in the current gallery view. The face scanner considers open files across the active workspace, including supported documents, and the footer lists unsupported formats, oversized and empty files, and paused items separately. Open a file's **Faces** tab to see its scan status or exclusion reason. Face matching continues in the background. Rebuild both the server and worker to enable HEIC and HEIF scanning for existing files and new uploads.

### Prepare and recreate the background face worker

From an updated **source checkout** on the VM, set these values in `.env`:

```dotenv
ARCDOS_AI_FACE_MATCHING=true
ARCDOS_AI_FACE_MAX_FILE_MB=100
```

Use the same Compose project and overlays as the running stack. For the documented tunnel, AI and document-extraction setup:

```sh
arcdos() {
  sudo docker compose --env-file .env \
    -f deploy/compose.tunnel.yml -f deploy/compose.ai.yml \
    -f deploy/compose.extract.yml "$@"
}
arcdos config --quiet
sudo bash scripts/prepare-semantic-search.sh
arcdos up --build --force-recreate --detach --wait --wait-timeout 180 server ai-worker
arcdos ps server ai-worker
arcdos logs --tail 50 ai-worker
```

Keep any existing Keycloak or workspace overlays in the function. If `.env` uses custom model/token paths, pass the same `ARCDOS_AI_MODEL_DIR` and `ARCDOS_AI_TOKEN_PATH` values explicitly to the preparation helper. Release deployments must first use images containing document/video face support, then use their normal `pull` and image-only `up --no-build` commands. A published older image does not gain these features just by setting the new variable.

The detached worker runs in the background with `restart: unless-stopped`. The server starts its scanner automatically and rechecks file revisions before publishing faces. No open browser, manual indexing button, separate cron job or model download at worker startup is required. After a container restart, unprocessed indexed files are rediscovered from catalog state.

Face recognition automatically scans supported new uploads and existing files; opening Photos or a file is not required to schedule it. Use the **Face group** filter to browse photo/video matches. Open a supported file from Files or Photos and choose **Faces** in its details pane to see detected face crops. Pictures show borders only while Faces is open. Select a face to name or rename its group, move it to an existing group, start a new group, or hide and restore it. Unnamed detections remain visible in the grid. Switching to **Details**, closing the mobile details pane, or navigating to another file removes the borders. Named groups are also searchable from Photos and appear under **People and pets**. Pet names use the manual photo labels.

The preparation helper also fetches the pinned OpenCV NanoDet animal detector. Re-run the helper and recreate both the server and worker using the commands above to populate **Photos → Pets**. The scanner revisits existing eligible files when the detector becomes available. Pets groups by detected animal type, such as cat or dog. Animal detection shares the face scanner's visibility, size and pause settings and uses the same bounded image extraction and frame sampling. If the detector cannot load, face recognition continues and the worker logs an animal model warning. [OpenCV NanoDet model card](https://huggingface.co/opencv/object_detection_nanodet)

The pilot compares cosine scores with up to 4,096 current group representatives. Its initial threshold is 0.50 with a minimum 0.08 gap over the runner-up. It starts a separate group when the match is ambiguous. Evaluate group precision, missed faces, backfill time and memory on the target VM before indexing a larger collection. The private workspace catalog stores boxes and vectors. Turning off face matching pauses inference. Permanently removing a photo removes its stored detections. [OpenCV YuNet and SFace guide](https://docs.opencv.org/4.13.0/d0/dd4/tutorial_dnn_face.html)

#### Recover from a face model startup error

If the worker logs `Face matching unavailable` or OpenCV reports `Can't read ONNX file: /models/faces/...`, rerun the preparation command above on the Docker host. It checks existing files, replaces missing or invalid artifacts, and repairs permissions. Face artifacts are included by default.

Once preparation succeeds, restart just the worker using the same Compose files and environment as the running stack.

```sh
arcdos restart ai-worker
arcdos logs --since 2m --tail 30 ai-worker
arcdos ps ai-worker
```

When optional face artifacts cannot load, the worker logs the affected path and continues serving text and any configured image embeddings. Face scanning resumes after the worker starts with readable models.

### Validate M6.1

The sparkle icon beside **Search files** toggles semantic search for the current workspace page. It starts on. Turn it off to use keyword-only search, then turn it back on to include related concepts again. Changing it reruns the current query and leaves indexing and worker services running. Reloading the page restores the on default.

The bottom-left icons show content indexing and face-worker status. Hover or click to see discovery, semantic updates, retries, and counts of processed, pending, failed, and skipped files and detected faces. A ready worker with unavailable or disabled face models is distinguished from an unreachable worker. Failed file reads and decodes retry automatically. Worker outages leave files pending. Totals cover eligible observed files visible to the session for the current model and revision. Completed scans with zero faces count as processed. The page polls cached background state while visible, more frequently while work or retries remain. Rebuild and recreate the server to deploy this indicator and its status API.

1. Through the authenticated web UI, upload a small UTF-8 `orchard-notes.txt` containing: `Apple trees grow in the orchard. The branches produce ripe fruit in autumn.` Give background indexing time to catch up.
2. Search for `growing food`. Neither search term appears in the fixture, so a returned fixture is evidence of a semantic match. Ranking quality is model-dependent; use several representative documents and queries when assessing usefulness. Existing keyword and semantic candidates appear together in the normal search results.
   Also search for `work` and `money`. The orchard fixture should be absent unless its filename, path, tags, or other indexed content independently match. This checks that the worker can reject unrelated queries as well as rank related ones.
3. Run `arcdos stop ai-worker`, search for `orchard`, and verify that the fixture still appears and can be downloaded. File browsing, writes, and keyword search must continue during the outage.
4. Run `arcdos start ai-worker`. Verify worker health and that semantic matches return after indexing resumes. Recreate/restart the stack once to check that stored embeddings recover without losing file IDs or tags.
5. Record a small document/query set, expected matches, search latency, and observed CPU/RAM use. A healthy process alone does not demonstrate useful retrieval quality.

An isolated local Docker smoke test using the pinned real model ranked the orchard fixture first for `growing food`, preserved keyword search and downloads while the worker was stopped, and recovered semantic retrieval after worker restart. This validates the packaged baseline; acceptance on the target Proxmox VM and a representative document corpus is still required.

Native text indexing covers supported UTF-8 files up to 256 KiB. Semantic text indexing takes at most eight 1,024-character chunks from each file's beginning and truncates each chunk at 256 tokens. Each semantic snapshot has a 32 MiB memory budget. If one snapshot exceeds its budget, search can still use the other snapshot and keyword matches. OCR, video search, full-document semantic coverage, and chat are deferred. [Document extraction overlay](document-extraction.md) · [Search behavior](../api/search-v1.md) · [M6.1 acceptance](../roadmap.md#m61--local-semantic-search)

Semantic-only results require cosine similarity of at least 0.30 before rank fusion. In a checksum-verified local run of the pinned model, the orchard text scored 0.053 for `work`, -0.003 for `money`, 0.317 for `growing food`, and 0.588 for `fruit cultivation`. The cutoff rejects weak neighbors while retaining the documented paraphrase. These scores are not probabilities; broad related queries may be omitted and retrieval quality still needs evaluation against your own documents. Keyword results are retained regardless of semantic score. This filtering change requires a server rebuild/restart, with no model download or index rebuild.

A real-model RPC regression also stored that sentence in TXT, PDF, DOCX, and XLSX fixtures. `fruit cultivation` found all four; `work` found none; `money` found only a separate payroll fixture. Keyword search remained available with the AI worker stopped. `growing food` found TXT/PDF/DOCX but missed the XLSX version after its sheet/header context changed the embedding, illustrating the cutoff's recall tradeoff.

To disable semantic search for the deployment rather than an individual search session, stop the worker, remove the AI overlay from the function, and run the base stack with `up --detach --remove-orphans`. Keep the model/token files private for reuse. Removing the overlay returns the server to keyword-only search and does not remove shared files.

## Prepare the worker

Place `onnx/model.onnx` and `tokenizer.json` from the pinned all-MiniLM-L6-v2 release in `/srv/arcdos/models/minilm`. The model is Apache-2.0 licensed. Acquire and verify the model files before deployment. Give UID 10001 read access to both files. The worker loads these local artifacts at startup. [Pinned model artifacts and license](https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/tree/1110a243fdf4706b3f48f1d95db1a4f5529b4d41) · [ONNX Runtime Python API](https://onnxruntime.ai/docs/api/python/api_summary.html)

```sh
sudo sha256sum --check <<'EOF'
6fd5d72fe4589f189f8ebc006442dbb529bb7ce38f8082112682524616046452  /srv/arcdos/models/minilm/onnx/model.onnx
be50c3628f2bf5bb5e3a7f17b1f74611b2561a3a27eeab05e5aa30f411572037  /srv/arcdos/models/minilm/tokenizer.json
EOF
```

For a manual Docker deployment, generate a worker credential separately from any development credential. Skip these manual container/network commands when using the Compose setup above. Store the credential outside shared data and static web directories.

```sh
sudo install -d -m 0755 /etc/arcdos
openssl rand -hex 32 | sudo sh -c 'umask 077; cat > /etc/arcdos/ai-token'
sudo chown 10001:10001 /etc/arcdos/ai-token
sudo chmod 0400 /etc/arcdos/ai-token

docker build -f deploy/Dockerfile.ai-worker -t arcdos-ai:local .
docker network create --internal arcdos-ai
docker run -d --name arcdos-ai-worker --network arcdos-ai --network-alias ai-worker \
  --read-only --cap-drop=ALL --security-opt=no-new-privileges --restart unless-stopped \
  --cpus 2 --memory 1536m --pids-limit 64 \
  --mount type=bind,source=/srv/arcdos/models/minilm,target=/models,readonly \
  --mount type=bind,source=/etc/arcdos/ai-token,target=/run/arcdos-ai-token,readonly \
  -e ARCDOS_AI_BIND_HOST=0.0.0.0 \
  -e ARCDOS_AI_TOKEN_FILE=/run/arcdos-ai-token \
  -e ARCDOS_AI_MODEL_PATH=/models/onnx/model.onnx \
  -e ARCDOS_AI_TOKENIZER_PATH=/models/tokenizer.json \
  -e ARCDOS_AI_MODEL=all-MiniLM-L6-v2@1110a243fdf4706b3f48f1d95db1a4f5529b4d41:mean-l2-v1 \
  arcdos-ai:local
```

Keep the worker port unpublished. The worker's only runtime mounts are the model directory and token file. [Docker internal networks](https://docs.docker.com/reference/cli/docker/network/create/#network-internal-mode---internal) · [Docker resource constraints](https://docs.docker.com/engine/containers/resource_constraints/)

## Enable ranking on the file server

Add the following arguments to the existing ArcDOS server container command. Use the newly built `arcdos:local` image.

```sh
--mount type=bind,source=/etc/arcdos/ai-token,target=/run/arcdos-ai-token,readonly \
-e ARCDOS_AI_TOKEN_FILE=/run/arcdos-ai-token \
-e ARCDOS_AI_WORKER_URL=http://ai-worker:8081
```

Attach the server container to the worker's network in addition to its normal network. Replace `arcdos` with the server container name.

```sh
docker network connect arcdos-ai arcdos
```

ArcDOS retries indexing in the background. After indexing a synthetic text file, search for a related phrase and check that the file appears. Run `docker stop arcdos-ai-worker`, then check that a literal keyword still finds the file and that it opens. Run `docker start arcdos-ai-worker` to resume semantic indexing.

The server accepts the private `ai-worker` service name or `127.0.0.1` for a same-host worker outside Docker. Point both processes at the same token file. Leave both server settings unset to use keyword search alone. Treat `/data/state/semantic.db` and its WAL as private derived file data. Change `ARCDOS_AI_MODEL` when changing the model or tokenizer artifacts so the server can rebuild embeddings in the correct space.
