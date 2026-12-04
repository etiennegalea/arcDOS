# GitHub builds and releases

Pull requests and pushes to `main` run [CI](../../.github/workflows/ci.yaml): schema compatibility and generation, Rust, web, worker, browser, deployment configuration, and Android checks. The [release workflow](../../.github/workflows/release.yml) runs the same checks before packaging a version.

A pushed tag such as `v0.1.0` publishes a GitHub Release and three Linux amd64 images:

| Image | Purpose |
| --- | --- |
| `ghcr.io/etiennegalea/arcdos/server:v0.1.0` | Server and web app |
| `ghcr.io/etiennegalea/arcdos/ai-worker:v0.1.0` | Optional local semantic search |
| `ghcr.io/etiennegalea/arcdos/extract-worker:v0.1.0` | Optional PDF, DOCX and XLSX extraction |

Stable versions also update `latest`. Prerelease tags such as `v0.2.0-rc.1` produce a prerelease and leave `latest` unchanged. Use exact version tags in deployment configuration. Images and bundles contain no personal files, credentials or model artifacts.

## First repository setup

Enable GitHub Actions for the repository. The publishing job requests `contents: write` and `packages: write` from the automatic `GITHUB_TOKEN`; no personal access token or VM credential is needed in Actions. Organization policies must allow those permissions.

After the first successful publication, open each of the three packages under the repository owner's **Packages**, then **Package settings**, and change its visibility to **Public** if anonymous pulls are wanted. GitHub initially creates container packages as private, even for public source repositories. Private packages require an authenticated Docker client with package read permission. [GitHub Container Registry documentation](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry)

The workflow builds and smoke-tests images without a publishing credential. A separate publishing job loads and pushes those exact image archives after all checks pass. It publishes the GitHub Release only after the images and checksums are ready. Failed builds do not create a release. The workflow does not connect to or update your Proxmox VM.

## Test and create a release

Once the workflow is on GitHub's default branch, open **Actions → Release → Run workflow** to perform a dry run. This builds and validates the release assets without pushing images or creating a GitHub Release. Download its workflow artifacts to inspect the result.

For publication, commit the intended changes, get CI green, and push a new version tag at the reviewed commit on `main`. The workflow rejects tags whose commit is not on `main`:

```sh
git tag -a v0.1.0 -m "ArcDOS v0.1.0"
git push origin v0.1.0
```

Choose an unused version. Tags must be `v` followed by SemVer, optionally with a prerelease suffix. Build metadata with `+` is not accepted because Docker tags do not support it. Do not move published version tags. Watch **Actions → Release**, then open [GitHub Releases](https://github.com/etiennegalea/arcDOS/releases).

Each release provides `arcdos-VERSION-linux-amd64.tar.gz`, `SHA256SUMS`, and `images.json` with the published image digests. The bundle contains image-only Compose files, `.env.example`, a model preparation helper, deployment instructions, and the license. It does not need a source checkout or compiler on the VM.

To inspect packaging locally on Linux with Bash and Python 3:

```sh
bash scripts/package-release.sh v0.1.0 ghcr.io/etiennegalea/arcdos /tmp/arcdos-release-check
```

Use a fresh output directory. Packaging only reads an explicit allowlist. It normalizes archive timestamps and ownership, and writes a checksum. Docker images are built separately by the release workflow.

## Install on the Proxmox VM

Use a Linux amd64 VM with Docker Engine and Compose v2. Create a versioned directory beside your data, download the bundle and checksum from the chosen GitHub Release, and verify them before extraction. For example, after that version has been published:

```sh
version=v0.1.0
mkdir -p "$HOME/arcdos-releases/$version"
cd "$HOME/arcdos-releases/$version"
release="https://github.com/etiennegalea/arcDOS/releases/download/$version"
curl --fail --location --remote-name "$release/arcdos-$version-linux-amd64.tar.gz"
curl --fail --location --remote-name "$release/SHA256SUMS"
sha256sum --check SHA256SUMS --ignore-missing
tar -xzf "arcdos-$version-linux-amd64.tar.gz"
cd "arcdos-$version"
cp .env.example .env
chmod 600 .env
```

Edit `.env` with the existing Cloudflare public origin, team domain and audience. Keep `ARCDOS_AUTH_ENABLED=true` for real files. Set `ARCDOS_DATA_PATH=/srv/arcdos/data`, or the existing data root you already use. Keep the model and private worker-token paths if the workers are enabled. Do not run `source .env`; Compose reads it with `--env-file`.

The current VM's all-worker function becomes:

```sh
arcdos() {
  sudo docker compose --env-file .env \
    -f deploy/compose.tunnel.yml -f deploy/compose.ai.yml \
    -f deploy/compose.extract.yml "$@"
}
arcdos config --quiet
arcdos pull
arcdos up --no-build --detach --wait --wait-timeout 180
arcdos ps
```

Omit either worker overlay if it is not needed. For a fresh install, follow the bundle README to create the data directory as UID/GID 10001 and prepare the worker credential and pinned model. Existing installations can reuse those paths. The loopback port remains 8081 by default, so the existing host `cloudflared` service still forwards to `http://127.0.0.1:8081`. For the Keycloak login option, apply the [Keycloak overlay and standalone service setup](keycloak.md).

Open the protected hostname at `/files`. Check `/status/` for readiness. Test a synthetic upload, preview, folder link and search before relying on the new version.

## Upgrade an existing source-based deployment

Back up first using the [backup and restore guide](backup-restore.md). Download the new release into a separate directory and verify it as above. Copy the old private `.env` into the extracted directory, set `ARCDOS_VERSION` to its `VERSION` value, and keep the data, token, model and host port settings.

Use the same Compose project name and overlay set for all commands. The tunnel file defaults to `arcdos-tunnel`; preserve any existing `COMPOSE_PROJECT_NAME` or `-p` override. Run `pull` before stopping the old stack so a registry failure leaves the old app running. Then stop the old stack from its original directory, and start the new stack from the bundle with `up --no-build --detach --wait --wait-timeout 180`. Only one server may use the data root at a time.

Keep the previous bundle and backup. A container downgrade alone is not a guaranteed rollback after a state migration; use the matching backup and version when necessary. The current rubbish bin automatically deletes expired contents after 30 days, so back up before deploying that change if you need to preserve old bin contents.
