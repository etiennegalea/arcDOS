# Proxmox with Cloudflare Tunnel

This deployment runs Docker inside a dedicated x86-64 Linux VM on Proxmox. A host-installed `cloudflared` service connects outbound to Cloudflare and forwards two HTTPS hostnames to loopback HTTP services. ArcDOS still uses Authentik for application authentication and authorization. The [HTML architecture diagrams](../architecture/diagrams.html) show the components and login flow.

Use the standalone [tunnel Compose file](../../deploy/compose.tunnel.yml) instead of `compose.production.yml`. The latter publishes Traefik ports 80/443 and uses an inbound Let's Encrypt HTTP challenge. This tunnel deployment needs neither Traefik nor inbound port forwarding. These instructions describe a published application tunnel; private WARP routing is a separate configuration. [Cloudflare tunnel setup](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/)

## 1. Prepare the guest and storage

Create a Debian VM with four vCPUs, 8 GiB RAM, a system disk with space for Docker builds, and a separate data disk sized for your files. This is a starting allocation for ArcDOS, Authentik, PostgreSQL, and local builds, not a measured minimum. Enable the QEMU guest agent and time synchronization. Install Docker Engine and its Compose v2 plugin using the [official Debian instructions](https://docs.docker.com/engine/install/debian/). Run Docker inside the guest; manage Proxmox separately.

Follow [VM and disk preparation](production.md#prepare-the-vm): mount the data disk at `/srv/arcdos`, persist it by UUID, and add `RequiresMountsFor=/srv/arcdos` to Docker's systemd unit. Use a local ext4 filesystem and Linux 5.6 or newer. Keep `files/` and `state/` on the same mount, without nested mounts. ArcDOS relies on Linux confinement, directory synchronization, and atomic renames.

After verifying the mounted disk, run in the VM:

```sh
mountpoint -q /srv/arcdos &&
  sudo install -d -o 10001 -g 10001 -m 0750 /srv/arcdos/data
sudo install -d -m 0755 /etc/arcdos
git clone https://github.com/etiennegalea/arcDOS.git
cd arcDOS
git rev-parse HEAD
```

Use the reviewed revision you intend to deploy and record its hash. The Dockerfile builds the frontend and backend with pinned toolchains, so Node and Rust do not need to be installed in the VM. ArcDOS creates `/srv/arcdos/data/files` for shared files and `/srv/arcdos/data/state` for private databases, trash, and transfer staging. Import existing files into `files/` after initialization and give UID/GID 10001 the necessary access. Mounting a directory full of documents at `/data` does not automatically make those documents the shared root. Run one ArcDOS server against this data directory.

## 2. Bootstrap Authentik privately

If you already operate Authentik at a reachable HTTPS origin, use it and skip installation. Otherwise follow [Install and start Authentik with Compose](authentik.md#install-and-start-authentik-with-compose). That guide generates `/etc/arcdos/authentik/compose.env`, starts PostgreSQL plus the Authentik server and worker, and uses an SSH forward to `127.0.0.1:9000` to set the initial `akadmin` password. Complete setup before publishing its hostname. Retain the generated secret key and database password for restarts and backups.

Use two hostnames in your Cloudflare-managed zone, for example:

| Public HTTPS hostname | Service URL on this VM |
| --- | --- |
| `drive.example.com` | `http://127.0.0.1:8081` |
| `auth.example.com` | `http://127.0.0.1:9000` |

## 3. Connect the tunnel

Create a remotely managed Cloudflare Tunnel. Select the Linux connector installation instructions and install `cloudflared` as a system service **on this VM**. Use the dashboard's service installation command, keep the tunnel credential private, and verify that the connector is healthy. Allow the connector's required outbound connectivity, including TCP/UDP 7844. Do not open inbound 80/443 on your router or Proxmox firewall for this deployment. [Create a tunnel](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/)

Add the two published application routes above, with no path filter or rewrite. On the Authentik route set **HTTP Host Header** to `auth.example.com`; on the ArcDOS route use `drive.example.com`. Preserve the HTTPS forwarded scheme and allow Authentik's WebSocket connections. The local hop is HTTP over loopback while clients use HTTPS. There is no origin certificate to disable verification for. Authentik must trust the actual connector/proxy peer for forwarded headers; if needed, configure `AUTHENTIK_LISTEN__TRUSTED_PROXY_CIDRS` in the Authentik Compose environment for that peer or dedicated proxy network. Avoid trusting arbitrary clients. [Tunnel origin parameters](https://developers.cloudflare.com/tunnel/reference/origin-parameters/) · [Authentik proxy requirements](https://docs.goauthentik.io/install-config/reverse-proxy/)

These loopback addresses work only with `cloudflared` running on the VM host. In a separate connector container, `127.0.0.1` refers to that container. Such a deployment needs explicit Docker network connectivity and service names instead. A connector on another machine likewise cannot reach this VM's loopback listeners.

Require HTTPS at Cloudflare. Add a Cache Rule that bypasses cache for both hostnames, and avoid challenge rules that interrupt OIDC back-channel or API requests. ArcDOS sends `Cache-Control: no-store` on protected responses. Do not apply a rule that overrides it, or cache `/auth/*`, Connect RPC, previews, or file contents. [Cloudflare cache rules](https://developers.cloudflare.com/cache/how-to/cache-rules/)

## 4. Configure application authentication

In Authentik, configure the [ArcDOS provider and claims](authentik.md#users-groups-and-live-claims) using the final public hostnames:

1. Create `drive-users` and `drive-admins`. Both groups can read and modify the shared files; administrators can additionally revoke ArcDOS browser sessions. This is a shared drive, without per-user home directories or read-only group roles.
2. Create the `arcdos` OAuth2 scope mapping with the exact `arcdos_active`, `arcdos_groups`, and `arcdos_display_name` claims in the linked guide. Add it to the provider. Plain default `groups` claims are insufficient.
3. Configure the documented group/PKCE expression policy, bind it to the application, and select an authentication flow requiring password plus TOTP or WebAuthn. Enroll a normal test user in `drive-users`; reserve the administrator group for people who need session revocation.
4. Create an OAuth2/OIDC **confidential** web provider and application with slug `arcdos-web`, Authorization Code, an RS256 signing key, and the strict redirect URI `https://drive.example.com/auth/callback`. Use a stable subject identifier and per-provider issuer mode.
5. Copy the client ID and secret. Check `https://auth.example.com/application/o/arcdos-web/.well-known/openid-configuration` and copy its exact `issuer`, including its trailing slash.

Use a private editor or secret manager to write the client secret into `/etc/arcdos/oidc-client-secret`. Then set its permissions:

```sh
sudo chown 10001:10001 /etc/arcdos/oidc-client-secret
sudo chmod 0400 /etc/arcdos/oidc-client-secret
sudoedit /etc/arcdos/tunnel.env
```

Put the following non-secret configuration in `tunnel.env`:

```dotenv
ARCDOS_HOSTNAME=drive.example.com
ARCDOS_OIDC_ISSUER=https://auth.example.com/application/o/arcdos-web/
ARCDOS_OIDC_CLIENT_ID=replace-with-confidential-web-client-id
```

The Compose file derives `ARCDOS_PUBLIC_ORIGIN=https://drive.example.com`. Keep `ARCDOS_DEV_TOKEN_FILE` unset. The root `.env.example` is an example of application settings, not a complete tunnel or production Compose configuration. The default root Compose file starts only the status service.

### Cloudflare Access is an optional outer gate

Cloudflare Tunnel supplies connectivity; an Access application supplies an additional edge access policy. ArcDOS does not accept Cloudflare identity headers or Access JWTs as its application login. Keep Authentik enabled even if Access protects `drive.example.com`. [Cloudflare Access policies](https://developers.cloudflare.com/cloudflare-one/access-controls/policies/)

For initial setup, leave `auth.example.com` outside interactive Cloudflare Access protection and let Authentik protect its own login and administration. ArcDOS must fetch discovery and signing keys at startup and call token, UserInfo, and revocation endpoints without a browser. Its provider HTTP client does not send Cloudflare Access service-token headers and refuses redirects. Putting an interactive Access login in front of those endpoints breaks authentication. The same issue applies to a wildcard Access application covering the auth hostname. Verify any path-specific exception covers the endpoints advertised in discovery.

After native ArcDOS sign-in works, optionally add a self-hosted Access application for `drive.example.com` with an Allow policy limited to your users. Expect the additional edge login and session lifetime to affect browser transfers. If you use Authentik as Access's identity provider, keep the Authentik origin reachable independently to avoid a login dependency loop. The Android client currently has no separate Cloudflare Access login or service-token support; verify a suitable private network or edge policy before enabling it. An Access service token is not an ArcDOS bearer token.

## 5. Start and verify

Run from the repository root in the VM:

```sh
arcdos() {
  sudo docker compose --env-file /etc/arcdos/tunnel.env \
    -f deploy/compose.tunnel.yml "$@"
}

arcdos config --quiet
arcdos build
curl --fail --silent --show-error \
  https://auth.example.com/application/o/arcdos-web/.well-known/openid-configuration
arcdos up --detach --wait --wait-timeout 180
arcdos ps
arcdos logs --tail 100 server
curl --fail --silent --show-error \
  -H 'Content-Type: application/json' -H 'Connect-Protocol-Version: 1' \
  --data '{}' http://127.0.0.1:8081/arcdos.account.v1.HealthService/Check
```

Confirm that the discovery request returns JSON without an Access redirect and that its issuer matches the configured value. The ArcDOS container also needs DNS and outbound HTTPS access to that hostname; host curl alone does not establish container connectivity. If startup reports provider discovery errors, check the container's DNS, egress, certificate trust, and Access policies. The public readiness RPC checks the process, not end-to-end file access or ongoing Authentik health.

Open `https://drive.example.com/files/` and select **Sign in with Authentik**. Check MFA, upload/download a synthetic file, and trash/restore it. Verify a user without either allowed group is denied. Copy a direct content URL and check it in a private window: it must not return file bytes without an ArcDOS session, including after any Access login. Remove a test user's group access and confirm their next protected request fails.

Browser login uses Authorization Code with S256 PKCE. The backend retains Authentik tokens in private SQLite state and issues a Secure, HttpOnly, SameSite=Lax session cookie; browser writes require the matching origin and a CSRF token. Every protected request checks current Authentik UserInfo. Authentik outages therefore deny file access, and tunneling the issuer adds Cloudflare/network availability and latency to that check. Sessions expire at provider token expiry, 30 minutes idle, or eight hours total, whichever comes first.

## Transfer limits and maintenance

The web client uploads in 8 MiB HTTP requests; the server caps chunks at 16 MiB. The total file can exceed Cloudflare's per-request upload limit because ArcDOS splits it into requests. Check your zone's configured Maximum Upload Size, which can be lowered below the plan default. Slow requests can still hit Cloudflare's edge timeouts; the server's 90-second upload-chunk timeout does not override them. Test large transfers over your actual connection. [Cloudflare request size limits](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/4xx-client-error/error-413/) · [Cloudflare timeout behavior](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/cloudflare-5xx-errors/error-524/)

The current web UI requires a browser exposing `showSaveFilePicker` for downloads above 64 MiB. This limit is in the application, independent of the tunnel. Verify the browser and device you plan to use.

Keep optional AI off until browsing and authentication work. To add it later, prepare the model and distinct credential in [local AI setup](local-ai.md), then include `-f deploy/compose.ai.yml` after `-f deploy/compose.tunnel.yml` in every `arcdos` command. The worker has no shared-files mount and its inference network is internal. Keep `compose.production.yml` and the Traefik Authentik overlay out of this deployment.

Use the same Compose files for maintenance. Before an upgrade, stop ArcDOS and take a [cold whole-VM backup](backup-restore.md) including both disks; preserve `files/` and `state/` together. Back up Authentik's PostgreSQL data and secret key, `/etc/arcdos`, the deployed Git revision, and the tunnel configuration/credential in protected backups. A restore must clear old ArcDOS browser sessions and check filesystem identity as described in the restore guide. Restart ArcDOS after provider signing-key rotation. The Docker restart policy restarts exited containers; it does not repair an unhealthy but running process.
