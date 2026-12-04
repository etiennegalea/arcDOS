# Local semantic search

Enable semantic ranking on an existing Linux file server configured for [Cloudflare Access or isolated testing](cloudflare-tunnel.md). ArcDOS sends bounded UTF-8 chunks and search queries to a separate local CPU worker. The worker requires a shared bearer token and the deployment below gives it a private network and read-only access to model artifacts. Search stays usable during worker outages.

This is the M6.1 semantic-search deployment. The small embedding model converts documents and queries into vectors; it does not generate answers or run a chat model. No LLM service or GPU passthrough is required by this worker. Keyword search remains available independently.

## Deploy with the existing Cloudflare Compose stack

Run deployment commands from the repository root and keep the current server settings in the ignored root `.env` file. Models live separately under `/srv/arcdos/models/minilm`; they do not belong in the repository or shared files. The directory can use the VM's existing local disk. The worker's current Compose limits are two CPUs and 768 MiB RAM; check actual usage with `docker stats` after enabling it.

Prepare the pinned model and tokenizer with `curl` available in the VM:

From the updated repository root, the preparation helper downloads and checks the pinned artifacts, sets permissions for UID 10001, and creates the worker credential without overwriting an existing one:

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

### Validate M6.1

The sparkle icon beside **Search files** toggles semantic search for the current workspace page. It starts on. Turn it off to use keyword-only search, then turn it back on to include related concepts again. Changing it reruns the current query and leaves indexing and worker services running. Reloading the page restores the on default.

The bottom-left indexing indicator replaces the former "Shared filesystem" label. It shows observed document progress, scanning, semantic updates, or retry waits, and reads "Index up to date" when background work is idle. Scans and semantic work use an indeterminate bar when a reliable total is unavailable. The page polls cached server state while visible; leaving semantic search off does not pause indexing.

1. Through the authenticated web UI, upload a small UTF-8 `orchard-notes.txt` containing: `Apple trees grow in the orchard. The branches produce ripe fruit in autumn.` Give background indexing time to catch up.
2. Search for `growing food`. Neither search term appears in the fixture, so a returned fixture is evidence of a semantic match. Ranking quality is model-dependent; use several representative documents and queries when assessing usefulness. Existing keyword and semantic candidates appear together in the normal search results.
   Also search for `work` and `money`. The orchard fixture should be absent unless its filename, path, tags, or other indexed content independently match. This checks that the worker can reject unrelated queries as well as rank related ones.
3. Run `arcdos stop ai-worker`, search for `orchard`, and verify that the fixture still appears and can be downloaded. File browsing, writes, and keyword search must continue during the outage.
4. Run `arcdos start ai-worker`. Verify worker health and that semantic matches return after indexing resumes. Recreate/restart the stack once to check that stored embeddings recover without losing file IDs or tags.
5. Record a small document/query set, expected matches, search latency, and observed CPU/RAM use. A healthy process alone does not demonstrate useful retrieval quality.

An isolated local Docker smoke test using the pinned real model ranked the orchard fixture first for `growing food`, preserved keyword search and downloads while the worker was stopped, and recovered semantic retrieval after worker restart. This validates the packaged baseline; acceptance on the target Proxmox VM and a representative document corpus is still required.

Current limits: native text indexing covers supported UTF-8 files up to 256 KiB. The optional [document extraction overlay](document-extraction.md) adds PDF, DOCX, and XLSX content. Semantic indexing takes at most eight 1,024-character chunks from each file's beginning and truncates each chunk at 256 tokens. The semantic snapshot has a 32 MiB memory budget; larger snapshots fall back to keyword results. OCR, full-document semantic coverage, media analysis, and chat are deferred. [Search behavior](../api/search-v1.md) · [M6.1 acceptance](../roadmap.md#m61--local-semantic-search)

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
  --cpus 2 --memory 768m --pids-limit 64 \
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
