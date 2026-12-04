# Proxmox with Cloudflare Access

This guide covers the Cloudflare Access mode. You can keep the loopback tunnel route and use [standalone Keycloak](keycloak.md) for direct web and Android sign-in.

ArcDOS uses Cloudflare Access directly. Authentik, PostgreSQL, OIDC client secrets, and a second auth hostname are unnecessary. The old Authentik library integration is shelved behind the non-default Rust `authentik` feature for reference and regression tests; the server executable does not select it.

## 1. Prepare the guest

Create an x86-64 Debian VM in Proxmox, enable the QEMU guest agent and time synchronization, and install [Docker Engine and Compose v2](https://docs.docker.com/engine/install/debian/). Four vCPUs and 8 GiB RAM are a starting allocation for local image builds, not a measured runtime minimum. Run Docker inside the guest.

Use `/srv/arcdos` as a directory on the VM's existing local Linux disk, or optionally mount a separate ext4 data disk there by UUID. ArcDOS needs Linux 5.6 or newer, confined file operations, and atomic renames. Keep each data root's `files/` and `state/` on the same filesystem without nested mounts. If using a separate mount, configure `RequiresMountsFor=/srv/arcdos` in a Docker systemd drop-in and reload systemd so Docker waits for it. Include whichever disk holds the data in VM backups.

```sh
git clone https://github.com/etiennegalea/arcDOS.git
cd arcDOS
git rev-parse HEAD
```

Record the Git revision you deploy. The Dockerfile builds the frontend and backend, so host Node/Rust installations are unnecessary.

## 2. Test the app with authentication disabled

The runtime feature key is **`ARCDOS_AUTH_ENABLED=false`**. With a data root configured, `/files/` opens directly without a token prompt or identity provider. The explicit testing overlay disables authentication and mounts separate synthetic storage. The production and tunnel Compose defaults keep authentication enabled. The root Compose file remains status-only.

```sh
sudo install -d -o 10001 -g 10001 -m 0750 /srv/arcdos/test-data
sudo docker compose -f deploy/compose.tunnel.yml -f deploy/compose.testing.yml \
  up --build --detach --wait --wait-timeout 180
```

Open `http://127.0.0.1:8081/files/` in the VM. From your workstation, first forward the port:

```sh
ssh -N -L 127.0.0.1:8081:127.0.0.1:8081 user@your-vm
```

Then open `http://127.0.0.1:8081/files/` locally. The sidebar displays **Authentication disabled**. Create a folder, upload a synthetic file, preview/download it, and trash/restore it. Anyone who reaches this unauthenticated service can change shared files, so keep testing on loopback or a trusted private route. Disabling ArcDOS authentication does not disable an existing Cloudflare Access edge policy.

Set `ARCDOS_TEST_DATA_PATH` to change the default `/srv/arcdos/test-data`. ArcDOS initializes `files/` and private `state/` beneath it. For direct API writes send `X-ArcDOS-Request: 1`; the browser does this automatically. Development-token mode remains available for automated synthetic tests, but no token is needed for this overlay.

## 3. Prepare Cloudflare authentication

Create a remotely managed Cloudflare Tunnel and install `cloudflared` as a system service **on the VM host** using the dashboard's Linux instructions. Keep its credential private and permit the required outbound connectivity, including TCP/UDP 7844. Add a published application route with no path filter:

| Public hostname | Private service URL |
| --- | --- |
| `drive.example.com` | `http://127.0.0.1:8081` |

Use your real hostname. If overriding HTTP Host Header, set it to that hostname. Public traffic uses HTTPS and the connector uses loopback HTTP. No inbound web ports, Traefik, or origin certificate challenge are needed. A connector in a different container or VM cannot use these loopback addresses unchanged. [Tunnel setup](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/)

Create a **self-hosted Access application** covering the entire drive hostname, including API, upload, download, preview, and auth paths. Configure an Allow policy for your intended users and select your login method. An existing identity provider or Cloudflare's email one-time PIN can handle login without Authentik. All authorized human users receive read/write access to the shared drive; per-user directories and administrator roles are not implemented. [Access policies](https://developers.cloudflare.com/cloudflare-one/access-controls/policies/) · [Email one-time PIN](https://developers.cloudflare.com/cloudflare-one/integrations/identity-providers/one-time-pin/)

Copy the application audience (AUD) tag and your team's HTTPS origin. ArcDOS verifies `Cf-Access-Jwt-Assertion` using RS256, a matching signing key, exact issuer, application audience, expiry, not-before time, subject, and email. Unsigned identity headers and cookies alone are insufficient at the origin. Service tokens without a human subject/email are unsupported. Signing keys come only from the configured team endpoint, are cached for 15 minutes, and refresh for unknown key IDs at most once per 30 seconds. Stale-key refresh failures deny access. [Token verification](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/validating-json/)

Create or update the ignored `.env` file in the repository root:

```dotenv
ARCDOS_AUTH_ENABLED=true
ARCDOS_PUBLIC_ORIGIN=https://drive.example.com
ARCDOS_CF_ACCESS_TEAM_DOMAIN=https://your-team.cloudflareaccess.com
ARCDOS_CF_ACCESS_AUD=replace-with-application-audience-tag
```

The public origin is the exact application HTTPS origin without a path. The team domain is the `cloudflareaccess.com` origin, not your app hostname. Incomplete/invalid settings fail startup when authentication is enabled; they never fall back to open access. Remove old `ARCDOS_OIDC_*`, `ARCDOS_ANDROID_*`, and development-token settings from the server environment. The authentication flag accepts only `true` and `false`; typos are errors.

## 4. Enable authentication and switch to real storage

Stop testing with the same Compose files, prepare a real data root, and launch without the testing overlay:

```sh
sudo docker compose -f deploy/compose.tunnel.yml -f deploy/compose.testing.yml stop
sudo install -d -o 10001 -g 10001 -m 0750 /srv/arcdos/data

arcdos() {
  sudo docker compose --env-file .env \
    -f deploy/compose.tunnel.yml "$@"
}
arcdos config --quiet
arcdos up --build --detach --wait --wait-timeout 180
arcdos ps
arcdos logs --tail 100 server
```

Open `https://drive.example.com/files/`. Access stores its browser cookie. ArcDOS verifies the forwarded signed assertion on every data request without another login or local session database. Writes require the exact configured Origin and the custom application request header, which the UI supplies. Missing/invalid assertions receive 401; cross-origin writes receive 403. The public readiness RPC remains public at the ArcDOS origin, although your edge policy may protect it.

Verify login, upload/download, and a copied direct content URL in a private browser window. A disallowed account must be denied by Access. A direct request to `http://127.0.0.1:8081/api/files/v1/<entry-id>/content` without an assertion must return 401 even with an email identity header. Allow the server container outbound HTTPS and DNS to your team domain for signing-key refresh.

Cloudflare controls session duration and revocation. **Sign out** navigates to `/cdn-cgi/access/logout`. Expired API sessions clear the workspace and offer a full-page **Sign in with Cloudflare Access** navigation. Origin validation is local: a copied, still-valid token can remain valid until expiry, so keep the origin private and use Access as the only ingress. [Access sessions](https://developers.cloudflare.com/cloudflare-one/access-controls/access-settings/session-management/)

## Migration and maintenance

You may stop the former Authentik project with its original Compose file and environment file. Keep its volumes if you want to retain the shelved setup. Remove its old tunnel hostname and OIDC secret mount from ArcDOS; the current tunnel Compose file needs neither. Existing private `state/auth.sqlite3` files can remain unused. Shared files and the catalog need no migration.

Require HTTPS and bypass Cloudflare caching for the drive hostname. Keep protected responses' `Cache-Control: no-store`. The browser uploads in 8 MiB requests; the server caps chunks at 16 MiB. Check the zone's per-request upload limit and test large/slow transfers for edge timeouts. Downloads above 64 MiB currently require a browser with `showSaveFilePicker`. [Request limits](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/4xx-client-error/error-413/) · [Timeouts](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/cloudflare-5xx-errors/error-524/)

To enable local semantic search for M6.1, follow the [Compose worker setup](local-ai.md#deploy-with-the-existing-cloudflare-compose-stack), then include `-f deploy/compose.ai.yml` in the tunnel Compose command. The embedding worker receives no shared-files mount and does not provide chat or generated answers. Native Android sign-in uses the [Keycloak deployment](keycloak.md).

Take [cold VM backups](backup-restore.md) including the system disk and any additional disk holding ArcDOS data, keeping `files/` and `state/` together. Preserve settings, tunnel credentials, and the deployed Git revision. Use the same Compose files for maintenance. See [development checks](../development.md) for builds and tests.
