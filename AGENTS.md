# AGENTS.md - OpenCode guidance for app-center-ratings

This monorepo contains a Rust gRPC service, its Kubernetes sidecar charm, Terraform module, and orchestration tooling. Key facts:

## Quick start commands

All root-level commands run from the repository root unless otherwise specified:

| Command | Purpose |
|---------|---------|
| `just build` | Build Rust service (outputs `ratings_rock/target/release/ratings`) |
| `just test` | Run Rust unit tests (offline, no DB) |
| `just integration-test` | Run Rust integration tests (requires Compose stack) |
| `just compose-up` / `just down` | Start/stop local PostgreSQL + Ratings stack |
| `just vm charm-pack` | Build the Python charm (outputs `app-center-ratings_amd64.charm`) |
| `just vm rock` | Build the workload rock (`.rock` OCI archive) |
| `just vm rollout` | Full deploy: rock, charm, PostgreSQL, COS, wait for readiness |

**Important**: `just` recipes auto-select `ratings_rock/` working directory. Manual Rust commands require `cd ratings_rock`.

## Architecture overview

- **Rust service** (`ratings_rock/`): gRPC backend with PostgreSQL storage, JWT auth, Snap Store API. Entrypoint: `ratings_rock/src/main.rs`.
- **Sidecar charm** (`src/charm.py`): K8s operator managing the Ratings rock container via Pebble. Charm name: `app-center-ratings`, application: `ratings`.
- **Terraform module** (`terraform/`): Reusable Ratings application deployment. Consuming stacks own credentials, DBaaS, ingress.
- **Orchestration**: `justfile` (host Multipass lab), `justfile.vm` (VM recipes), `dev/` scripts.

## Required dependencies

| Tool | Where | Version |
|------|-------|---------|
| Rust | Host | 1.69+ (toolchain pinned in `ratings_rock/rust-toolchain.toml`) |
| charmcraft | VM | 4.5+ (`4.x/stable` channel) |
| juju | VM | 3.6.4+ (`3.6/stable`) |
| kubectl | Host/VM | 1.32 (`1.32/stable`) |
| just | Host | latest/stable |
| PostgreSQL client | VM | 16/stable (`postgresql-k8s`) |

## Database and configuration

- **Database**: PostgreSQL via `database` endpoint (limit 1). The charm does NOT provision DB.
- **Database name**: Defaults to `ratings`. For PS7 staging, see `doc/database-migrations.md` and set `database-name` **before** relating.
- **JWT**: 48-byte random, standard Base64 encoded, stored in **application-owned Juju secret** (`ratings-jwt` label). Rotate with `rotate-jwt-secret` action on leader.
- **Service port**: 8080/TCP (plaintext gRPC). TLS must terminate at ingress edge.

## Endpoints

| Endpoint | Interface | Required | Purpose |
|----------|-----------|----------|---------|
| `database` | `postgresql_client` | Yes | SQL credentials and `ratings` database |
| `logging` | `loki_push_api` | No | Pebble stdout/stderr to COS Loki |
| `traefik-route` | `traefik_route` | No | Native gRPC ingress via Traefik |
| `ratings-peers` | `ratings_peers` | Internal | JWT secret sharing between units |

## Testing workflow

**Unit tests (offline)**:
```sh
python3 -m venv .venv
.venv/bin/python -m pip install -r requirements-dev.txt
.venv/bin/python -m pytest -q --cov=charm --cov-report=term-missing
.venv/bin/ruff check src tests
.venv/bin/ruff format --check src tests
```

**Integration tests (live)**:
- Requires built charm + rock, PostgreSQL, and Traefik
- Locally via `just integration-test` (Compose stack)
- Remotely via `.github/workflows/integration_test.yaml` (MicroK8s, opcli)

**CI gates**: unit tests + Ruff lint/format + integration tests must all pass.

## Monorepo layout

```
app-center-ratings/
  src/, lib/, tests/           # Python charm code
  charmcraft.yaml              # Charm metadata (single source)
  requirements*.in, requirements*.txt  # Dependency locks
  pyproject.toml, tox.ini      # Python tooling
  justfile, justfile.vm, dev/  # Orchestration
  ratings_rock/                # Rust service + rock
    Cargo.toml, src/, proto/, sql/
    rockcraft.yaml, docker-compose.yml
  terraform/                   # Reusable application module
  doc/                         # Lab, deploy, migration guides
```

## Common gotchas

1. **Rust vs Python directory separation**: Rust commands run from `ratings_rock/`, charm commands run from root.
2. **Database name is immutable while related**: Changing `database-name` blocks the workload until restored.
3. **Charm does NOT include the rock image**: The `.charm` archive is the operator only. Deploy requires `ratings-image` OCI resource.
4. **JWT secret must be restored if deleted**: It invalidates all tokens; there's no recovery mechanism.
5. **CA rotation restarts the workload**: Even if the URI is unchanged.
6. **PgBouncer requires session pooling**: Statement/transaction pooling breaks SQLx's migration locks.
7. **Multipass mounts use classic SSHFS**: `~/.cache` is not accessible by snapped Juju. Use `~/ratings-lab-artifacts` for deployment archives.

## Deployment paths

**Local lab ( Multipass)**:
1. `just create` / `just bootstrap` → prepare VM
2. `just vm rollout` → deploy everything
3. `just kubeconfig` / `just ratings` → port-forward gRPC
4. `just grpc-smoke` → API smoke test

**PS7 staging (managed cluster)**:
1. Build + upload charm: `charmcraft pack` → `charmcraft upload`
2. Build + upload rock: `charmcraft upload-resource ... ratings-image ...`
3. Release channel: `charmcraft release <app> <revision> --channel=<track/risk>`
4. Deploy via Terraform module in consuming operations stack

## TLS scope

- **Workload listener**: Plaintext (no `APP_TLS_KEY_PATH`). Port 8080 opened via `unit.set_ports(8080)`.
- **Ingress path**: Client → HAProxy edge (TLS) → Traefik websecure (TLS/h2c) → Ratings h2c (plaintext).
- **Database TLS**: Configurable via `tls` flag; CA written to `/etc/ratings/postgresql-ca.crt`.

## Migration behavior

- Migrations embedded in Rust binary (`sql/migrations/`).
- SQLx 0.8.6 uses PostgreSQL advisory locks (session pooling required).
- Initial migration checksum changed (removed hardcoded `CONNECT` grant). Rebuild rock for fix.
- For existing databases: manually reconcile checksum per `doc/database-migrations.md` before deploying.

## Code organization

- **Rust**: Uses `tonic` for gRPC, `sqlx` for DB, `jsonwebtoken` for JWT. Release profile: `opt-level=3`, `lto=true`.
- **Charm**: Uses `ops` library, vendored canonical libraries pinned in `libraries.lock.json`.
- **Testing**: 99% offline charm coverage; integration tests verify auth/rating queries.

## Labels

```
ratings-jwt  → application JWT signing secret
ratings      → Pebble service name
ratings-ready → Pebble TCP readiness check on port 8080
```

## References

- Root README: full service overview
- `CONTRIBUTING.md`: setup and development
- `doc/charming.md`: Multipass lab setup (detailed)
- `doc/deploy.md`: PS7 staging deployment
- `doc/publishing.md`: Charmhub publication
- `terraform/README.md`: Module contract
