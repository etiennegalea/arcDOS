# Sign in to ArcDOS with Keycloak

Keycloak owns accounts, passwords, and MFA. ArcDOS is an OpenID Connect client. The browser gets an ArcDOS session cookie, and Android presents a Keycloak access token to the file API. You can use the same Keycloak instance for other services. Each service gets its own client registration and access rules.

## Run Keycloak outside the ArcDOS project

Copy [the standalone Compose stack](../../deploy/keycloak/compose.yml) and [its environment example](../../deploy/keycloak/.env.example) to a directory such as `/srv/keycloak`. Use its own `.env`, Compose project, and PostgreSQL volume. The stack needs Docker Compose v2 and can start independently of the ArcDOS container and checkout. It pins the [Keycloak container](https://www.keycloak.org/downloads) and [PostgreSQL 17](https://www.postgresql.org/support/versioning/).

From the standalone directory, copy `.env.example` to `.env`, set permissions to `0600`, and fill in the values. Set `KEYCLOAK_PUBLIC_ORIGIN` to the final HTTPS origin, for example `https://auth.example.com`, with no path or trailing slash. Set a random database password and different bootstrap administrator credentials.

```sh
cd /srv/keycloak
sudo docker compose config --quiet
sudo docker compose up --detach --wait --wait-timeout 360
```

The stack binds Keycloak HTTP to `127.0.0.1:8180` by default. PostgreSQL and the health port are private. Set up a host reverse proxy or a `cloudflared` connector on the Keycloak VM to terminate HTTPS and route the auth hostname to `http://127.0.0.1:8180`. Configure forwarded headers according to the [Keycloak reverse proxy guide](https://www.keycloak.org/server/reverseproxy). Expose the public realm and static-resource paths, and restrict administrator paths at the proxy to your private management route. ArcDOS, users' browsers, and Android must be able to reach the realm's HTTPS discovery and sign-in endpoints. A Cloudflare Access login or browser challenge on those endpoints would block protocol requests. [Keycloak hostname settings](https://www.keycloak.org/server/hostname)

Create a permanent administrator and verify it before removing the temporary bootstrap administrator and deleting its two environment settings. Recreate the Keycloak container to drop the bootstrap values from its environment. Back up the independent PostgreSQL database and keep the deployment settings private. Do not remove the database volume during an upgrade.

## Use the ArcDOS login theme

Copy [the theme overlay](../../deploy/keycloak/compose.arcdos-theme.yml) and the [themes directory](../../deploy/keycloak/themes) beside the standalone Keycloak Compose file. Recreate Keycloak with the overlay.

```sh
cd /srv/keycloak
sudo docker compose -f compose.yml -f compose.arcdos-theme.yml up -d --wait --wait-timeout 360
```

In Keycloak, open each ArcDOS client and set **Settings → Login settings → Login theme** to **arcdos**. Use the same overlay on future Keycloak Compose commands. Test the password and Authy screens in a private browser window. The theme extends Keycloak's bundled login templates and follows the browser's light or dark preference. [Keycloak themes](https://www.keycloak.org/ui-customization/themes)

## Create the realm and require Authy

1. In Keycloak, create a realm such as `home`. Create top-level groups named `drive-users` and `drive-admins`. Assign ArcDOS users to at least one of these groups. Both groups can read and write shared files. The admin group also grants ArcDOS browser-session revocation.
2. Under **Authentication**, duplicate the built-in **Browser** flow. In the duplicate's forms subflow, add **OTP Form** as a **Required** execution directly after **Username Password Form**, and remove or disable the original conditional OTP subflow. Bind the duplicate as the browser flow for the realm if every app in this realm should require OTP. Otherwise, select it as the **Browser Flow** override on both ArcDOS clients below. Ensure that **Configure OTP** is an enabled required action, and assign it to users who still need enrollment. Use the realm's time-based OTP policy.
3. Sign in with an enrolled user and with a new test user in a private window. The new user should scan Keycloak's QR code in Authy, verify an Authy code, and be asked for a code after the password on a later sign-in. Verify you cannot complete either client's fresh sign-in with just the password. [Keycloak authentication flows and OTP policies](https://www.keycloak.org/docs/latest/server_admin/index.html#_authentication) · [Authy enrollment](https://help.twilio.com/articles/19753413823643)

## Register ArcDOS clients

Use the realm issuer from discovery, such as `https://auth.example.com/realms/home`. Web and Android use the same issuer. Create two **OpenID Connect** clients in the realm.

| Setting | Web | Android |
| --- | --- | --- |
| Client ID | `arcdos-web` | `arcdos-android` |
| Client authentication | On | Off |
| Standard flow | On | On |
| Implicit flow, direct access grants, and service accounts | Off | Off |
| PKCE code challenge method | S256 | S256 |
| Valid redirect URI | `https://drive.example.com/auth/callback` | `io.arcdos.mobile:/oauth2redirect` |

Use exact redirect URIs. The web client secret stays on the ArcDOS server. Leave **Web origins** empty for these flows, keep the realm's default RS256 signing, and leave UserInfo responses as JSON. Leave lightweight access tokens off for the Android client.

Create an OpenID Connect client scope named `arcdos`. Add a **Group Membership** protocol mapper with token claim name `arcdos_groups`, **Full group path** on, and **Add to userinfo** on. Attach the scope to both clients as **Optional**, with **Include in token scope** enabled. ArcDOS requests this scope. Keycloak resolves the current groups when ArcDOS calls UserInfo. Keep the standard `profile` scope attached as a default scope if you want usernames in the UI.

On the Android client's dedicated scope, add an **Audience** protocol mapper. Set **Included Client Audience** to `arcdos-web` (or your chosen web client ID), **Add to access token** on, and **Add to ID token** off. ArcDOS uses its confidential client's credentials to introspect the Android token. Keycloak requires that client in the token's audience. ArcDOS also verifies that the token was issued to the Android client for the right realm and scopes. Keep the built-in `offline_access` scope optional on the Android client so a device can resume a saved session. Grant the offline-access role to intended users and configure a finite offline session lifetime in the realm. [Keycloak OIDC endpoints](https://www.keycloak.org/securing-apps/oidc-layers) · [Introspection audience requirement](https://www.keycloak.org/docs/latest/upgrading/index.html#_token_introspection_now_validates_audience_claim)

## Configure ArcDOS and cut over

Save the confidential client secret outside all shared storage and web directories. Make the file readable by the ArcDOS container's UID 10001, for example with owner `10001:10001` and mode `0400`. In the **ArcDOS** environment file, set:

```dotenv
ARCDOS_AUTH_ENABLED=true
ARCDOS_PUBLIC_ORIGIN=https://drive.example.com
ARCDOS_OIDC_ISSUER=https://auth.example.com/realms/home
ARCDOS_OIDC_CLIENT_ID=arcdos-web
ARCDOS_OIDC_CLIENT_SECRET_PATH=/etc/arcdos/keycloak-client-secret
ARCDOS_ANDROID_CLIENT_ID=arcdos-android
```

From the ArcDOS root, append `deploy/compose.keycloak.yml` to your existing Compose command. Continue including your existing workspace and worker overlays. For example, with the tunnel stack:

```sh
sudo docker compose --env-file .env -f deploy/compose.tunnel.yml \
  -f deploy/compose.keycloak.yml config --quiet
sudo docker compose --env-file .env -f deploy/compose.tunnel.yml \
  -f deploy/compose.keycloak.yml up --build --detach --wait
```

For an image-only release bundle, use `up --detach --wait` without `--build`. The overlay selects `ARCDOS_AUTH_PROVIDER=keycloak` and mounts the secret as `/run/arcdos-oidc-secret`. Android can be disabled by setting `ARCDOS_ANDROID_CLIENT_ID=`. Set `ARCDOS_HOSTNAME` and keep the proxy service when using the production Traefik stack. Consume the same external HTTPS issuer from the ArcDOS container and the phone. The two Compose projects communicate through that URL and use separate Docker networks and storage.

First validate with a separate hostname and synthetic data. Confirm an unauthenticated direct-origin metadata request and direct content request both receive `401`, and that a signed-in account outside the ArcDOS groups cannot read or write files. Verify a web upload, download, sign-out, and continued use after a short-lived access token rotates. Remove a test user's group and confirm the next request denies access. Verify Android [sign-in and session unlock](../android.md) on a device.

For the live cutover, start ArcDOS in Keycloak mode and keep its upstream private. Remove the Cloudflare **Access** policy for the drive hostname once the Keycloak path is verified. Keep the **Tunnel** route and bypass edge caching for the drive hostname. Web users will sign in again. The file tree, workspaces, search indexes, and transfer records do not need a data migration. If you need to roll back, restore the previous Cloudflare Access application and policy, restore the original settings, and recreate ArcDOS without the Keycloak overlay.

ArcDOS web sessions have an eight-hour maximum and a 30-minute request idle limit. ArcDOS refreshes Keycloak access tokens on demand, subject to the realm's session policy. Sign-out clears the ArcDOS session and attempts to revoke its tokens at Keycloak. The Keycloak SSO cookie is separate and can remain available to other apps. Restart ArcDOS after a Keycloak signing-key rotation to reload the discovery keys.
