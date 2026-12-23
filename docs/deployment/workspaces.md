# Vault and local drives

Each configured local drive has its own file catalog, search index, uploads and rubbish bin. The optional vault hides selected files and folders in their existing drive and requires an operator-set password in addition to the normal ArcDOS sign-in.

The sidebar shows actual filesystem capacity, used bytes and a usage bar. Workspaces on the same filesystem share one disk card. Usage includes all contents of that filesystem, including other applications and reserved space; it is not the size of the selected folder. Only explicitly mounted storage is visible inside Docker. ArcDOS cannot discover unmounted Proxmox host disks.

## Set up the vault

```sh
sudo install -d -o root -g 10001 -m 0750 /etc/arcdos
```

In a source checkout, build the image and select it for the password helper:

```sh
sudo docker build -f deploy/Dockerfile.server -t arcdos:workspaces .
server_image=arcdos:workspaces
```

In an extracted release bundle that includes this feature, use its version instead:

```sh
server_image="ghcr.io/etiennegalea/arcdos/server:$(cat VERSION)"
sudo docker pull "$server_image"
```

Choose a vault password of at least 8 characters. Letters alone are accepted. Generate its Argon2id hash through standard input to keep the password out of process arguments and shell history. Run the following commands in Bash.

```sh
sudo install -o 10001 -g 10001 -m 0600 /dev/null /etc/arcdos/workspace-password.hash
read -r -s -p 'Vault password: ' workspace_password
printf '\n'
printf '%s' "$workspace_password" | sudo docker run --rm -i "$server_image" \
  hash-workspace-password | sudo tee /etc/arcdos/workspace-password.hash >/dev/null
unset workspace_password
sudo install -o root -g 10001 -m 0640 deploy/workspaces.example.json /etc/arcdos/workspaces.json
```

The configuration contains container paths. `deploy/compose.workspaces.yml` mounts the configuration and password hash read-only. Add this overlay to the same Compose command used for every subsequent operation:

```sh
arcdos() {
  sudo docker compose --env-file .env -f deploy/compose.tunnel.yml \
    -f deploy/compose.ai.yml -f deploy/compose.extract.yml \
    -f deploy/compose.workspaces.yml "$@"
}
arcdos config --quiet
arcdos up --build --detach --wait
```

Use the existing image-only release command with `--no-build` once a release containing the feature is available. The host paths can be overridden with `ARCDOS_WORKSPACES_CONFIG_PATH` and `ARCDOS_WORKSPACE_PASSWORD_HASH_PATH` in `.env`. Keep credentials and configuration outside every exposed storage root. Keep Cloudflare Access enabled for real data and retain the existing loopback tunnel endpoint.

Select the lock icon at the top right and enter the preset password. In the file or folder menu, select **Hide** to require the vault for that item, or **Unhide** to clear its hidden setting. Items uploaded or moved into a hidden folder inherit its visibility. Moving items from a hidden folder to a visible folder makes them visible again. Individually hidden descendants keep their settings when their parent moves. The browser vault stays unlocked across page reloads and server restarts for the same sign-in session. Select the open lock to revoke access immediately or use ArcDOS **Sign out** to end the session. Change an enabled vault password under **Settings** by supplying the current password. That change takes effect immediately and revokes existing vault access. ArcDOS saves the new hash in the private vault state database. To recover access as an operator, generate a fresh bootstrap hash in the configured file and recreate the server. A new bootstrap hash discards any password set in Settings and revokes old grants.

The server checks vault visibility for metadata, search, tags, the file map, Photos, the rubbish bin, direct downloads and uploads. The workspace also checks visibility before showing Favorites or Recent items. Configured private workers process eligible hidden files in the background. Search, embeddings, face detections, and indexing counts for those files are available to unlocked sessions. Files and derived results are readable by the VM administrator and included in storage backups.

## Bring over files from the former secure workspace

The current server leaves former `secure: true` mounts unserved. Keep the existing password hash or set a new one. On the new server, unlock the vault, create a folder in the drive, hide it, and verify that it disappears when you lock the vault. Then copy the old workspace's live files into that folder through ArcDOS while unlocked or through the VM filesystem. Copy from the old mount's `files/` directory and keep its `state/` directory with the backup of the old workspace. The new drive assigns its own IDs, and the old workspace's tags and rubbish bin stay in its backup. Remove the former mount entry from the workspace config after verifying the copy.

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

Append this entry to `workspaces` in `/etc/arcdos/workspaces.json`, retaining the password setting if the vault is enabled:

```json
{"name": "Archive drive", "data_dir": "/workspaces/archive"}
```

Merge that local overlay after `compose.workspaces.yml`, then recreate the server. It appears as a workspace and, if it is a separate filesystem, as another disk card. Up to 15 additional workspace entries are supported. Roots must be distinct siblings or unrelated paths; nested and duplicate roots fail startup. Each root's `files/` and `state/` must share a local Linux filesystem that supports ArcDOS operations. Files remain on their selected workspace; switching workspaces clears selections, clipboard, previews and the local transfer queue. Current server transfers for your account remain visible across workspaces.
