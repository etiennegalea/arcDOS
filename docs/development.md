# Development

Run commands from the repository root. Use the version in `rust-toolchain.toml` and Node.js 24.22.2. On Windows, install the linker that matches your Rust host toolchain.

## Build and check

```sh
npm --prefix apps/web ci --no-audit --no-fund
npm --prefix apps/web run lint
npm --prefix apps/web run check
npm --prefix apps/web run build
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Normal builds include Keycloak OIDC and Cloudflare Access. On Linux, `cargo test --locked -p arcdos-server --test auth` exercises the OIDC paths with a synthetic provider, including token refresh and live group authorization. Use the [standalone Keycloak guide](deployment/keycloak.md) for deployment acceptance.

Run the remembered MFA regression against a disposable Keycloak 26.8.2 distribution. Use JDK 21, Node.js 24 and the web project's Playwright Chromium installation. The fixture uses an in-memory database and creates a synthetic realm. Run the server from one terminal, then run the test from the repository root in another.

```sh
fixture_key=$(mktemp)
node -e 'process.stdout.write(Buffer.alloc(32, 1).toString("base64url"))' > "$fixture_key"
bash deploy/keycloak/mfa/build-provider.sh "$KEYCLOAK_DIR/lib/lib/main" "$KEYCLOAK_DIR/providers/arcdos-mfa.jar"
ARCDOS_MFA_SIGNING_KEY_FILE="$fixture_key" KC_BOOTSTRAP_ADMIN_USERNAME=smoke-admin \
  KC_BOOTSTRAP_ADMIN_PASSWORD=synthetic-admin-only "$KEYCLOAK_DIR/bin/kc.sh" \
  start-dev --http-host=127.0.0.1 --http-port=18180 --db=dev-mem
```

```sh
node deploy/keycloak/mfa/test-provider.mjs
```

For live UI changes, run `cargo run --locked --bin arcdos-server` and `npm --prefix apps/web run dev` in separate terminals. Open the URL printed by Vite. Its proxy forwards Connect requests to Axum.

## Regenerate Protobuf bindings

Use Linux x86-64 or WSL with Bash, Java 17 or later, curl, unzip, and the Rust and Node toolchains. Generation uses pinned local plugins. Routine builds use the checked-in Rust and TypeScript output.

```sh
npm --prefix apps/web ci --no-audit --no-fund
bash scripts/install-codegen.sh
export PATH="$PWD/.local-tools/bin:$PATH"
buf format --diff --exit-code
buf lint
buf generate
buf breaking --against '.git#branch=main'
```

Run the breaking check once the comparison branch contains the Buf module. Commit updated Rust and TypeScript bindings with the schema. The Kotlin and Java Lite output is generated under `gen/android/`.

## Browser integration test

Build the frontend and run the server, or start the Docker image on loopback port 8080. Install Chromium and run Playwright against the running application.

```sh
cd apps/web
npx playwright install chromium
npm run test:e2e
```

Playwright defaults to `http://127.0.0.1:8080`. Set `ARCDOS_E2E_URL` to test another instance. Set `ARCDOS_E2E_BROWSER_CHANNEL=msedge` to use an installed Microsoft Edge browser. On a fresh Linux CI host use `npx playwright install --with-deps chromium`.

To run the file manager's live tests, enable the Linux file API on a disposable instance with synthetic storage and set `ARCDOS_E2E_DEV_TOKEN` to that instance's development token. The tests create, upload, move to trash, and restore their own fixtures. The health and isolated frontend tests also run against the status-only image.

Alternatively, run the disposable server with `ARCDOS_AUTH_ENABLED=false` and set `ARCDOS_E2E_AUTH_DISABLED=true` for Playwright. This tests the real no-login workspace and file operations using synthetic storage. Never point these mutation tests at personal data.

GitHub Actions validates schema format and compatibility, regenerates bindings, runs Rust and Svelte checks, builds the Linux image, and runs Playwright against it.

## Release checks

Run `bash scripts/test-package-release.sh` on Linux with Python 3 and Docker Compose available. It checks reproducible packaging, allowed inputs, invalid versions and isolated image-only Compose configurations using synthetic settings. It does not start containers. GitHub CI runs this suite, and the release workflow reuses all CI checks before building and promoting images. See [GitHub releases](deployment/releases.md) for dry runs, publishing and VM updates.

## Local embedding worker

Run the worker protocol tests with `python -B -m unittest worker.test_server`. Document/video face tests also require the pinned Pillow, pypdf and FFmpeg dependencies. Run both suites in the worker image:

```sh
docker build -f deploy/Dockerfile.ai-worker -t arcdos-ai-worker:check .
docker run --rm --entrypoint python --mount "type=bind,source=$PWD,target=/src,readonly" \
  --workdir /src arcdos-ai-worker:check -B -m unittest worker.test_server worker.test_face_media -v
```

These tests generate synthetic document and video inputs without model files. See [local AI setup](deployment/local-ai.md) for deployment.

For document extraction changes, install the pinned parser dependencies with `python -m pip install --only-binary=:all: -r extractor/requirements.lock` and run `python -B -m unittest discover -s extractor -t . -v` on Linux with Python 3.14.2. These tests generate synthetic PDF/DOCX/XLSX fixtures and check parser limits, authentication, process timeouts, and recovery. Build `deploy/Dockerfile.extract-worker` and validate the optional Compose overlay. See [document extraction setup](deployment/document-extraction.md).

## Android client

After generating the bindings, run `apps/android/gradlew -p apps/android :app:testDebugUnitTest :app:assembleDebug` with JDK 21 and Android SDK Platform 37. CI installs the platform and runs Android checks before the server build. See [Android setup](android.md) for Keycloak configuration and device checks.

After updating an Android dependency, regenerate the lock with `apps/android/gradlew -p apps/android :app:dependencies --write-locks` and rerun the Android checks.
