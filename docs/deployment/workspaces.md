# Secure workspace and disk usage

ArcDOS can expose several independently configured local workspaces. Each has its own files, catalog, search index, uploads and rubbish bin. A secure workspace additionally requires an operator-set password, even when Cloudflare Access is already signed in or authentication is disabled for testing. Cloud connections remain deferred.

The sidebar shows actual filesystem capacity, used bytes and a usage bar. Workspaces on the same filesystem share one disk card. Usage includes all contents of that filesystem, including other applications and reserved space; it is not the size of the selected folder. Only explicitly mounted storage is visible inside Docker. ArcDOS cannot discover unmounted Proxmox host disks.

## Set up the secure workspace

This feature requires a build containing the workspace changes; the earlier `v0.1.0` release does not include them. Do not place the secure directory inside the existing `/srv/arcdos/data` tree.

```sh
sudo install -d -o 10001 -g 10001 -m 0750 /srv/arcdos/secure
sudo install -d -o root -g 10001 -m 0750 /etc/arcdos
```

In a source checkout, build the image and select it for the password helper:

```sh
docker build -f deploy/Dockerfile.server -t arcdos:workspaces .
server_image=arcdos:workspaces
```

In an extracted release bundle that includes this feature, use its version instead:

```sh
server_image="ghcr.io/etiennegalea/arcdos/server:$(cat VERSION)"
sudo docker pull "$server_image"
```

Choose a strong, unique password of at least 12 characters. Generate its Argon2id hash through standard input so the password is absent from process arguments and shell history. Run in Bash:

```sh
read -r -s -p 'Secure workspace password: ' workspace_password
printf '\n'
printf '%s' "$workspace_password" | sudo docker run --rm -i "$server_image" \
  hash-workspace-password | sudo tee /etc/arcdos/workspace-password.hash >/dev/null
unset workspace_password
sudo chown 10001:10001 /etc/arcdos/workspace-password.hash
sudo chmod 0600 /etc/arcdos/workspace-password.hash
sudo install -o root -g 10001 -m 0640 deploy/workspaces.example.json /etc/arcdos/workspaces.json
```

The configuration contains container paths. `deploy/compose.workspaces.yml` mounts both private files read-only and the secure data root read/write. Add this overlay to the same Compose command used for every subsequent operation:

```sh
arcdos() {
  sudo docker compose --env-file .env -f deploy/compose.tunnel.yml \
    -f deploy/compose.ai.yml -f deploy/compose.extract.yml \
    -f deploy/compose.workspaces.yml "$@"
}
arcdos config --quiet
arcdos up --build --detach --wait
```

Use the existing image-only release command with `--no-build` once a release containing the feature is available. The host paths can be overridden with `ARCDOS_SECURE_DATA_PATH`, `ARCDOS_WORKSPACES_CONFIG_PATH`, and `ARCDOS_WORKSPACE_PASSWORD_HASH_PATH` in `.env`. Keep credentials and configuration outside every exposed storage root. Keep Cloudflare Access enabled for real data and retain the existing loopback tunnel endpoint.

Select **Unlock secure workspace** and enter the preset password. Its name, files and capacity appear only after unlocking. The session expires after 15 minutes; **Lock secure workspace**, leaving the app, reloading the page or restarting the server requires unlocking again. Passwords and unlock tokens are never placed in URLs or browser storage. Secure recent/favorite preferences are kept only in memory. A password change takes effect after recreating the server and invalidates existing sessions.

Protection is enforced for metadata, search, tags, change history, previews, direct downloads and uploads. The secure root is excluded from all ordinary workspaces and has independent state. Its document text is never sent to the embedding or extraction workers; native text keyword indexing remains local. This is application access control, not encryption at rest. The VM administrator and storage backups can still read plaintext files. Include the separate secure disk/directory and its private state in your backup plan.

## Add another local drive

Mount the disk in the VM, give its ArcDOS directory to UID/GID 10001, and add an explicit bind mount to a local Compose overlay:

```yaml
services:
  server:
    volumes:
      - type: bind
        source: /mnt/archive/arcdos
        target: /workspaces/archive
        bind:
          create_host_path: false
```

Append this entry to `workspaces` in `/etc/arcdos/workspaces.json`, retaining the secure entry and password setting:

```json
{"name": "Archive drive", "data_dir": "/workspaces/archive", "secure": false}
```

Merge that local overlay after `compose.workspaces.yml`, then recreate the server. It appears as a workspace and, if it is a separate filesystem, as another disk card. At most 15 additional roots and one secure root are supported. Roots must be distinct siblings or unrelated paths; nested and duplicate roots fail startup. Each root's `files/` and `state/` must share a local Linux filesystem that supports ArcDOS operations. Files remain on their selected workspace; switching workspaces clears selections, clipboard, previews and transfer UI.
