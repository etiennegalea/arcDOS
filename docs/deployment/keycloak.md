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

The stack binds Keycloak HTTP to `127.0.0.1:8180` by default. PostgreSQL and the health port are private. For a private installation, use a host reverse proxy to terminate HTTPS on the LAN and Tailscale and route the auth hostname to `http://127.0.0.1:8180`. Resolve that hostname locally from the ArcDOS container so server-to-server traffic stays on the host. ArcDOS, users' browsers, and Android must be able to reach the realm's HTTPS discovery and sign-in endpoints. Restrict administrator paths to your management route. [Keycloak reverse proxy guide](https://www.keycloak.org/server/reverseproxy) · [Keycloak hostname settings](https://www.keycloak.org/server/hostname)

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

For the live cutover, start ArcDOS in Keycloak mode and keep its upstream private. Verify that the private origin's `/auth/login` redirects to the Keycloak realm and that unauthenticated file requests return `401`. Then remove the drive hostname from the Cloudflare Access application. Check for overlapping wildcard or path-specific Access applications that still cover the drive hostname. If the Tunnel route has **Protect with Access** enabled, turn it off for the drive route so the connector can forward requests without an Access JWT. Keep the Tunnel route and bypass edge caching for the drive hostname. In a private browser, confirm that ArcDOS reaches Keycloak. Web users will sign in again. The file tree, workspaces, search indexes, and transfer records do not need a data migration. If you need to roll back, restore the previous Cloudflare Access application and policy, restore the original settings, and recreate ArcDOS without the Keycloak overlay. [Cloudflare Access applications](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/self-hosted-public-app/) · [Tunnel origin parameters](https://developers.cloudflare.com/tunnel/reference/origin-parameters/)

ArcDOS web sessions have an eight-hour maximum and a 30-minute request idle limit. ArcDOS refreshes Keycloak access tokens on demand, subject to the realm's session policy. Sign-out clears the ArcDOS session and attempts to revoke its tokens at Keycloak. The Keycloak SSO cookie is separate and can remain available to other apps. Restart ArcDOS after a Keycloak signing-key rotation to reload the discovery keys.

## Remember Authy for up to 30 days

The optional ArcDOS provider gives each web browser and Android sign-in browser a 30-day window from its last successful Authy challenge. Keycloak still asks for the password at sign-in. It asks for Authy on a fresh browser, after that window expires, or when the reliable country differs from the last country verified with Authy on the account. If either country is unknown, the 30-day window applies. A request without an authentic ArcDOS country assertion requires Authy.

### Prepare the two deployments

1. Generate two independent 32-byte random values and encode them as base64url without padding. A shell pipeline for each value is `openssl rand -base64 32 | tr '/+' '_-' | tr -d '=\n'`. Redirect each value directly into its own private file. The **signing key** goes to both ArcDOS and Keycloak. The **edge token** goes to ArcDOS and the Cloudflare rule. Give each container read access only to its own files. The ArcDOS container runs as UID 10001. Keep these files outside ArcDOS storage.
2. On the ArcDOS Cloudflare zone, enable IP Geolocation. Add a request-header transform scoped to the ArcDOS hostname and the exact paths `/auth/login` and `/auth/android/login`. Use **Set static** on `X-ArcDOS-Edge-Token` with the edge token value so it replaces any copy provided by the caller. Keep the Tunnel's ArcDOS origin private and preserve `CF-IPCountry` from Cloudflare. ArcDOS sends a short-lived signed assertion to Keycloak in the normal browser redirect. The Keycloak hostname can stay on your LAN or Tailscale. [Cloudflare geolocation](https://developers.cloudflare.com/network/ip-geolocation/) · [Request-header transforms](https://developers.cloudflare.com/rules/transform/request-header-modification/)
3. Use an ArcDOS image that contains this feature. Set `ARCDOS_MFA_SIGNING_KEY_PATH` and `ARCDOS_MFA_EDGE_TOKEN_PATH` in the ArcDOS environment file. Append `-f deploy/compose.keycloak-mfa.yml` after the existing Keycloak overlay on your ArcDOS Compose command.
4. In the separate Keycloak directory, copy the [MFA source directory](../../deploy/keycloak/mfa) and the [MFA overlay](../../deploy/keycloak/compose.arcdos-mfa.yml). Build the provider with JDK 21 against the exact Keycloak 26.8.2 service libraries. With an already running standalone Keycloak, extract those libraries with `docker compose cp keycloak:/opt/keycloak/lib/lib/main ./keycloak-lib` and run `bash mfa/build-provider.sh ./keycloak-lib ./arcdos-mfa.jar`. Set `KEYCLOAK_ARCDOS_MFA_SIGNING_KEY_PATH` in the Keycloak environment to the copy readable by Keycloak. Keep the theme overlay in use.

```sh
cd /srv/keycloak
sudo docker compose -f compose.yml -f compose.arcdos-theme.yml \
  -f compose.arcdos-mfa.yml up -d --wait --wait-timeout 360
```

### Enable the policy on the two ArcDOS clients

1. In the `homelab` realm, add `arcdos_mfa_country` under **Realm settings → User profile**. Restrict its view and edit permissions to admins. Leave it optional and single-valued.
2. Duplicate the ArcDOS password-plus-OTP browser flow. In the copy, replace **OTP Form** with **ArcDOS remembered OTP**, set it to **Required**, and keep it immediately after the required **Username Password Form**. Keep the **Cookie**, identity provider redirect, and other sign-in alternatives disabled in this client flow. Leave the existing required OTP enrollment action enabled. Use the duplicate as the browser flow override for `arcdos-web` and `arcdos-android`.
3. Keep refresh tokens enabled for both clients and keep direct access grants, implicit flow, service accounts, and token exchange disabled. Set the client attribute `arcdos.mfa.enforce=true` on both clients. With an authenticated Keycloak Admin CLI, substitute each exact client's internal UUID:

```sh
kcadm.sh update "clients/$client_uuid" -r homelab -s 'attributes."arcdos.mfa.enforce"=true'
```

4. Verify first sign-in and repeat sign-in through the ArcDOS URL in the same browser. Verify a fresh browser still asks for Authy. Install the updated Android build so its browser sign-in starts at the same ArcDOS ingress. Existing sessions may need one fresh sign-in at cutover. A user who enrolls Authy for the first time receives a bounded session and establishes the remembered browser on their next Authy challenge.

Keycloak caps ArcDOS access and refresh tokens, including Android offline refresh tokens, at the original 30-day deadline. Its regular session limits can require earlier sign-in. An Android fingerprint unlock opens the locally encrypted session and leaves the deadline unchanged. Country changes are evaluated during a new interactive sign-in. A refreshed session uses its original country check and deadline.

To roll back, restore the original browser flow override and remove `arcdos.mfa.enforce` from both clients before removing the Keycloak overlay. Remove the ArcDOS MFA overlay and the Cloudflare request rule when retiring the country assertion.
