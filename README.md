# ArcDOS

ArcDOS is an open-source, self-hosted file manager for a shared Linux filesystem. The web workspace supports browsing, previews, file operations, resumable transfers, and keyword search. An optional local AI worker adds semantic document ranking. [Local AI setup](docs/deployment/local-ai.md)

## Run locally

Install Rust through [rustup](https://rustup.rs/) with the native linker for your platform, and use Node.js 24.22.2 LTS. The workspace pins Rust 1.99.1. Run these commands from the repository root.

```sh
npm --prefix apps/web ci --no-audit --no-fund
npm --prefix apps/web run build
cargo run --locked --bin arcdos-server
```

Open [the workspace](http://127.0.0.1:8080/files) or [the status page](http://127.0.0.1:8080/status/). The server uses `apps/web/build` by default. File operations need a configured Linux data root.

| Variable | Native default | Purpose |
| --- | --- | --- |
| `ARCDOS_BIND` | `127.0.0.1:8080` | Socket address for the server |
| `ARCDOS_WEB_DIR` | `apps/web/build` | Directory containing the static web build |
| `ARCDOS_API_ORIGIN` | `http://127.0.0.1:8080` | Vite development proxy target |

## Run with Docker Compose

```sh
docker compose up --build --wait
```

Open [http://127.0.0.1:8080/](http://127.0.0.1:8080/). Run `docker compose down` to stop and remove the container. See [the deployment guide](docs/deployment/README.md) for port configuration and management commands.

## Development

The `crates/server` crate implements the service and serves the built frontend in `apps/web`. The `crates/protocol` crate and the generated browser bindings come from `proto/`. Use the [repository index](docs/repository-index.md) to trace features to their code and tests. See [the architecture overview](docs/architecture/overview.md) and [the development guide](docs/development.md) for design, checks, binding generation, and browser tests.

The default container provides the status service and public health check. `/` redirects to `/files`. To test the actual Linux workspace without login, use the [testing overlay](docs/deployment/cloudflare-tunnel.md#2-test-the-app-with-authentication-disabled), which sets `ARCDOS_AUTH_ENABLED=false` and mounts separate synthetic storage. Enable `ARCDOS_AUTH_ENABLED=true` with [Keycloak](docs/deployment/keycloak.md) or Cloudflare Access before serving real files. [Cloudflare setup](docs/deployment/cloudflare-tunnel.md) · [File manager guide](docs/file-manager.md) · [Roadmap](docs/roadmap.md)

ArcDOS is licensed under [MIT](LICENSE).

## Architecture and tunnel hosting

See the [HTML Mermaid architecture diagrams](docs/architecture/diagrams.html) and the [Proxmox installation guide for Cloudflare Tunnel](docs/deployment/cloudflare-tunnel.md). The tunnel stack keeps its upstream port on loopback. For web and Android sign-in with a shared identity service, see the [standalone Keycloak deployment](docs/deployment/keycloak.md). Cloudflare Access is also supported for existing deployments. The explicit testing overlay disables authentication for initial testing.

## GitHub releases

Pull requests and `main` run the build and test pipeline. Version tags run those checks, build and test the three Linux amd64 images, publish them to GitHub Container Registry, and create a GitHub Release with a deployment bundle, checksums and image digests. Manual workflow runs validate a release without publishing. See [release and upgrade instructions](docs/deployment/releases.md).
