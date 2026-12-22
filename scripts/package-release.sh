#!/usr/bin/env bash
# Package only deployment inputs. Images are built and published separately.
set -euo pipefail

if [[ $# != 3 ]]; then
  printf 'Usage: bash %s VERSION IMAGE_NAMESPACE OUTPUT_DIR\n' "$0" >&2
  exit 2
fi
python=${PYTHON3:-python3}
command -v "$python" >/dev/null || { printf 'Python 3 is required.\n' >&2; exit 1; }
repository=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)

"$python" - "$repository" "$@" <<'PY'
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile


def fail(message):
    raise ValueError(message)


def package():
    repository = Path(sys.argv[1]).resolve()
    version, namespace, destination = sys.argv[2:]
    number = r"(?:0|[1-9][0-9]*)"
    identifier = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
    semver = rf"v{number}\.{number}\.{number}(?:-{identifier}(?:\.{identifier})*)?"
    if not re.fullmatch(semver, version) or len(version) > 128:
        fail("VERSION must be v-prefixed SemVer, optionally with a prerelease; build metadata is not a Docker tag.")
    component = r"[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*"
    if not re.fullmatch(rf"ghcr\.io/{component}/{component}(?:/{component})*", namespace):
        fail("IMAGE_NAMESPACE must be a lowercase ghcr.io/owner/repository path.")
    if len(namespace + "/extract-worker") > 255:
        fail("IMAGE_NAMESPACE is too long.")
    if not destination.strip() or any(character in destination for character in "\r\n\x00"):
        fail("OUTPUT_DIR must be a directory path.")
    output = Path(destination).resolve()
    if output == repository or output == Path(output.anchor) or output in repository.parents:
        fail("OUTPUT_DIR must not be the repository root, its ancestors, or a filesystem root.")
    if output.exists() and not output.is_dir():
        fail("OUTPUT_DIR is not a directory.")
    archive_name = f"arcdos-{version}-linux-amd64.tar.gz"
    archive_path, checksum_path = output / archive_name, output / "SHA256SUMS"
    if archive_path.exists() or archive_path.is_symlink() or checksum_path.exists() or checksum_path.is_symlink():
        fail("Release archive or SHA256SUMS already exists; choose an empty output directory.")

    epoch_value = os.environ.get("SOURCE_DATE_EPOCH")
    if epoch_value is None:
        try:
            epoch_value = subprocess.check_output(
                ["git", "-C", str(repository), "log", "-1", "--format=%ct"],
                stderr=subprocess.DEVNULL, text=True,
            ).strip()
        except (OSError, subprocess.CalledProcessError):
            epoch_value = "0"
    if not re.fullmatch(r"[0-9]+", epoch_value) or int(epoch_value) > 0xFFFFFFFF:
        fail("SOURCE_DATE_EPOCH must be an integer from 0 to 4294967295.")
    epoch = int(epoch_value)

    # Never enumerate the checkout: ignored settings, models and file data stay out.
    allowlist = (
        "LICENSE",
        "scripts/prepare-semantic-search.sh",
        "deploy/compose.workspaces.yml",
        "deploy/compose.keycloak.yml",
        "deploy/compose.keycloak-mfa.yml",
        "deploy/keycloak/compose.yml",
        "deploy/keycloak/compose.arcdos-theme.yml",
        "deploy/keycloak/compose.arcdos-mfa.yml",
        "deploy/keycloak/mfa/build-provider.sh",
        "deploy/keycloak/mfa/src/io/arcdos/keycloak/MfaRefreshTokenFactory.java",
        "deploy/keycloak/mfa/src/io/arcdos/keycloak/RememberedOtp.java",
        "deploy/keycloak/mfa/src/io/arcdos/keycloak/RememberedOtpFactory.java",
        "deploy/keycloak/mfa/src/io/arcdos/keycloak/SignedMfa.java",
        "deploy/keycloak/mfa/resources/META-INF/services/org.keycloak.authentication.AuthenticatorFactory",
        "deploy/keycloak/mfa/resources/META-INF/services/org.keycloak.protocol.oidc.refresh.RefreshTokenProviderFactory",
        "deploy/keycloak/themes/arcdos/login/theme.properties",
        "deploy/keycloak/themes/arcdos/login/messages/messages_en.properties",
        "deploy/keycloak/themes/arcdos/login/resources/css/arcdos.css",
        "deploy/keycloak/themes/arcdos/login/resources/js/arcdos-flow.js",
        "deploy/keycloak/.env.example",
        "deploy/workspaces.example.json",
        "docs/deployment/cloudflare-tunnel.md",
        "docs/deployment/local-ai.md",
        "docs/deployment/document-extraction.md",
        "docs/deployment/backup-restore.md",
        "docs/deployment/releases.md",
        "docs/deployment/workspaces.md",
        "docs/deployment/keycloak.md",
        "docs/android.md",
    )
    files = {}

    def read_source(relative):
        path = repository / relative
        components = [repository.joinpath(*Path(relative).parts[:index]) for index in range(1, len(Path(relative).parts) + 1)]
        if any(part.is_symlink() for part in components):
            fail(f"Release source must not be a symlink: {relative}")
        if not path.is_file() or not path.resolve().is_relative_to(repository):
            fail(f"Missing regular release source: {relative}")
        return path.read_text(encoding="utf-8").encode("utf-8")

    for relative in allowlist:
        files[relative] = read_source(relative)

    def compose(relative, image_service):
        lines = read_source(relative).decode("utf-8").splitlines()
        transformed = []
        section = service = None
        found_image_service = removed_build = False
        index = 0
        while index < len(lines):
            line = lines[index]
            top = re.fullmatch(r"([a-zA-Z][a-zA-Z0-9_-]*):\s*", line)
            if top:
                section, service = top.group(1), None
            heading = re.fullmatch(r"  ([a-zA-Z][a-zA-Z0-9_-]*):\s*", line)
            if section == "services" and heading:
                service = heading.group(1)
                transformed.append(line)
                if service == image_service:
                    found_image_service = True
                    transformed.append(
                        f'    image: "${{ARCDOS_IMAGE_NAMESPACE:-{namespace}}}/{service}:${{ARCDOS_VERSION:-{version}}}"'
                    )
                index += 1
                continue
            if section == "services" and service == image_service:
                if re.match(r"    image:", line):
                    index += 1
                    continue
                if re.fullmatch(r"    build:\s*", line):
                    removed_build = True
                    index += 1
                    while index < len(lines) and (not lines[index].strip() or lines[index].startswith("      ")):
                        index += 1
                    continue
            transformed.append(line)
            index += 1
        result = "\n".join(transformed) + "\n"
        if not found_image_service or not removed_build or re.search(r"^\s*(build|context|dockerfile):", result, re.MULTILINE):
            fail(f"Unexpected Compose build layout; update the release packager: {relative}")
        return result.encode("utf-8")

    for relative, image_service in (
        ("deploy/compose.tunnel.yml", "server"),
        ("deploy/compose.ai.yml", "ai-worker"),
        ("deploy/compose.extract.yml", "extract-worker"),
    ):
        files[relative] = compose(relative, image_service)

    files[".env.example"] = f"""# Copy to .env in this extracted bundle's root. Keep .env private.
ARCDOS_IMAGE_NAMESPACE={namespace}
ARCDOS_VERSION={version}
ARCDOS_AUTH_ENABLED=true
ARCDOS_PUBLIC_ORIGIN=https://drive.example.com
ARCDOS_CF_ACCESS_TEAM_DOMAIN=https://your-team.cloudflareaccess.com
ARCDOS_CF_ACCESS_AUD=replace-with-application-audience-tag
ARCDOS_HOST_PORT=8081
ARCDOS_DATA_PATH=/srv/arcdos/data
# Keycloak alternative. See docs/deployment/keycloak.md.
# ARCDOS_OIDC_ISSUER=https://auth.example.com/realms/home
# ARCDOS_OIDC_CLIENT_SECRET_PATH=/etc/arcdos/keycloak-client-secret
# Optional workers. Keep token and models outside the shared file tree.
ARCDOS_AI_TOKEN_PATH=/etc/arcdos/ai-token
ARCDOS_AI_MODEL_DIR=/srv/arcdos/models/minilm
# Human face recognition defaults on with the AI worker. Set false to opt out.
# ARCDOS_AI_FACE_MATCHING=false
ARCDOS_AI_FACE_MAX_FILE_MB=100
# Optional vault and local drive overlay. Create the private configuration and hash first.
ARCDOS_WORKSPACES_CONFIG_PATH=/etc/arcdos/workspaces.json
ARCDOS_WORKSPACE_PASSWORD_HASH_PATH=/etc/arcdos/workspace-password.hash
""".encode("utf-8")
    files["VERSION"] = (version + "\n").encode("utf-8")
    files["RELEASE.json"] = (json.dumps({
        "version": version,
        "platform": "linux/amd64",
        "image_namespace": namespace,
        "source_date_epoch": epoch,
        "images": {name: f"{namespace}/{name}:{version}" for name in ("server", "ai-worker", "extract-worker")},
    }, indent=2, sort_keys=True) + "\n").encode("utf-8")
    files["README.md"] = f"""# ArcDOS {version}

This bundle runs the published Linux amd64 images with Docker Engine and Compose v2.
No source checkout, Rust, Node.js, Python, or image build is needed on the VM.
Images are downloaded from `{namespace}`. Model files are downloaded separately.

## Configure and start

Run all commands from this extracted directory. Copy `.env.example` to `.env`,
then edit the public HTTPS origin, Cloudflare Access team origin and application
audience. Keep authentication enabled for real files. Configure Cloudflare Tunnel
on the VM host to forward your protected hostname to `http://127.0.0.1:8081`.
See [Cloudflare setup](docs/deployment/cloudflare-tunnel.md) for Access and Tunnel steps.

```sh
cp .env.example .env
chmod 600 .env
# Edit .env before starting. Use an editor, not 'source .env'.
sudo install -d -o 10001 -g 10001 -m 0750 /srv/arcdos/data
arcdos() {{
  sudo docker compose --env-file .env -f deploy/compose.tunnel.yml "$@"
}}
arcdos config --quiet
arcdos pull
arcdos up --no-build --detach --wait --wait-timeout 180
arcdos ps
```

If you change `ARCDOS_DATA_PATH` or `ARCDOS_HOST_PORT` in `.env`, create that
data directory with the same ownership and update the tunnel's local port.
The origin listens only on loopback. Keep the data root's `files/` and `state/`
together on a Linux filesystem. See [backups](docs/deployment/backup-restore.md).

## Optional search workers

For semantic search and default human face recognition, prepare the pinned models
and private worker credential:

```sh
sudo bash scripts/prepare-semantic-search.sh
```

For custom paths in `.env`, pass the same values explicitly to the helper:

```sh
sudo env ARCDOS_AI_MODEL_DIR=/your/private/models/minilm \\
  ARCDOS_AI_TOKEN_PATH=/your/private/ai-token \\
  bash scripts/prepare-semantic-search.sh
```

Enable workers by including their overlays in the same function for every
subsequent operation. Both workers share the private credential; only the
AI worker mounts models. Their ports stay private.

```sh
arcdos() {{
  sudo docker compose --env-file .env -f deploy/compose.tunnel.yml \\
    -f deploy/compose.ai.yml -f deploy/compose.extract.yml "$@"
}}
arcdos config --quiet
arcdos pull
arcdos up --no-build --detach --wait --wait-timeout 180
```

Omit either worker overlay when it is not needed. Extraction alone needs a
private token but no model. Follow [document extraction](docs/deployment/document-extraction.md)
for token preparation, and [semantic search](docs/deployment/local-ai.md) for
model verification and acceptance checks. In these source deployment guides,
use this bundle's Compose function and `up --no-build` for all image operations.

## Updates

For password-protected storage and additional local disks, follow
[workspace setup](docs/deployment/workspaces.md) and add `-f deploy/compose.workspaces.yml`
after preparing its private configuration and password hash. Secure storage is
separate from the shared data root. No password is supplied in this bundle.

Download and verify the next release in a new directory, then copy your private
`.env` into it and change `ARCDOS_VERSION` to that directory's `VERSION`. Keep
the namespace, data, token and model paths. Back up before changing versions.
Use the same Compose files and project name for stop, pull and start operations.
Keep the previous bundle and exact version for recovery. `RELEASE.json` records
this bundle's images; the release's `images.json`, when present, records their digests.

This bundle contains configuration, helper scripts, documentation and `LICENSE`.
It contains no credentials, model files, user data or container images.
""".encode("utf-8")

    output.mkdir(parents=True, exist_ok=True)
    root = f"arcdos-{version}"
    # Normalize headers and gzip metadata, independent of host user, checkout mtimes and paths.
    with tempfile.TemporaryDirectory(prefix=".arcdos-package-", dir=output) as temporary:
        staged = Path(temporary) / archive_name
        with staged.open("wb") as raw:
            with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=epoch) as compressed:
                with tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as archive:
                    directories = {root}
                    for relative in files:
                        parent = Path(relative).parent
                        while parent != Path("."):
                            directories.add(root + "/" + parent.as_posix())
                            parent = parent.parent
                    entries = {name: None for name in directories}
                    entries.update({root + "/" + name: contents for name, contents in files.items()})
                    for name, contents in sorted(entries.items()):
                        info = tarfile.TarInfo(name)
                        info.uid = info.gid = 0
                        info.uname = info.gname = "root"
                        info.mtime = epoch
                        if contents is None:
                            info.type, info.mode = tarfile.DIRTYPE, 0o755
                            archive.addfile(info)
                        else:
                            info.mode = 0o755 if name.endswith(".sh") else 0o644
                            info.size = len(contents)
                            archive.addfile(info, io.BytesIO(contents))
        digest = hashlib.sha256(staged.read_bytes()).hexdigest()
        # Exclusive creates also prevent overwriting a file created after preflight.
        with archive_path.open("xb") as target, staged.open("rb") as source:
            target.write(source.read())
        with checksum_path.open("x", encoding="utf-8", newline="\n") as checksums:
            checksums.write(f"{digest}  {archive_name}\n")
    print(archive_path)
    print(checksum_path)


try:
    package()
except (OSError, ValueError) as error:
    print(f"package-release: {error}", file=sys.stderr)
    sys.exit(1)
PY
