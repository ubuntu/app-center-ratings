# Ratings local Juju deployment lab

Use a disposable Ubuntu 24.04 amd64 Multipass VM to run the
[Ratings sidecar charm](../README.md#ratings-kubernetes-sidecar-operator) and
[Rust service](../ratings_rock/README.md) on single-node Canonical Kubernetes.
Juju manages PostgreSQL, credentials, workload configuration and replicas.
Start with loopback gRPC; COS Lite logging and HAProxy ingress are optional.
This is not a production or HA deployment.

**Already prepared?** Start at [Deploy Ratings and use the API](#7-deploy-ratings-and-use-the-api).
Use the staged instructions: the current `just vm rollout` has a
[rock build path issue](#image-registry-build-paths-and-refreshes) and expects
an existing COS Lite deployment. If Ratings is already running, go straight to
[host access](#host-local-grpc-smoke-check).

## Contents

- [Scope and safety](#scope-and-safety)
- [1. Install host tools and clone](#1-install-host-tools-and-clone)
- [2. Create and prepare the VM](#2-create-and-prepare-the-vm)
- [3. Check access and record versions](#3-check-access-and-record-versions)
- [4. Build and test Ratings (optional)](#4-build-and-test-ratings-optional)
- [5. Database and optional observability dependencies](#5-database-and-optional-observability-dependencies)
- [6. Optional Kubernetes experiments](#6-optional-kubernetes-experiments)
- [7. Deploy Ratings and use the API](#7-deploy-ratings-and-use-the-api)
  - [Artifacts and refreshes](#image-registry-build-paths-and-refreshes)
  - [Charm interfaces](#charm-interfaces) and [configuration](#configuration-readiness-and-migrations)
  - [Plaintext gRPC](#host-local-grpc-smoke-check) or [TLS through HAProxy](#opt-in-haproxy-edge-ingress-same-stack-as-ps7)
  - [Scaling and JWT rotation](#scaling-and-jwt-rotation)
- [Daily workflow and recipe reference](#daily-workflow-and-recipe-reference)
- [Troubleshooting and references](#troubleshooting-and-references)

## Scope and safety

Run commands on the **host from the repository root** unless marked **VM**.
The [host `justfile`](../justfile) manages Multipass, credentials and forwarding.
Type `just vm <recipe> [args...]` on the host to run a
[`justfile.vm`](../justfile.vm) recipe in the mounted checkout as `ubuntu`.

- Use an Ubuntu 24.04 amd64 host with snapd, hardware virtualization and KVM.
  Allow **4 CPUs, 12G RAM and 60G disk** for the VM, plus capacity for the host
  and extra headroom for the optional LXD edge. Package, image, charm and build
  dependency downloads need network access. No public-cloud account or Docker
  daemon is required for the lab.
- Prepare **only the disposable VM**. Concierge runs as root, configures LXD,
  networking and group membership, and replaces the VM user's kubeconfig.
  LXD socket access is root-equivalent. Kubernetes admin credentials and Juju
  deployments with `--trust` are privileged.
- Multipass mounts the checkout **read-write**. VM builds can change host files;
  back up uncommitted work. A VM snapshot excludes the mounted checkout and
  is not a substitute for a PostgreSQL backup.
- Keep kubeconfigs, private keys, passwords, JWTs, Pebble plans and unredacted
  logs out of commits and issue reports. Use only loopback forwards.

## 1. Install host tools and clone

If you already have this checkout, skip the clone. Otherwise set `RATINGS_REF`
to the branch or tag containing this guide. A service-only checkout without
`justfile.vm`, `charmcraft.yaml` and `ratings_rock/` cannot run the lab.

```sh
sudo apt-get update
sudo apt-get install -y git
git clone --branch "${RATINGS_REF:?Set the branch or tag containing the lab}" \
  https://github.com/ubuntu/app-center-ratings.git
cd app-center-ratings
```

Install `just` first if missing, then run the host setup:

```sh
sudo snap install just --classic --channel=latest/stable
just host-install
just --list
```

`host-install` installs APT prerequisites (including Python 3, OpenSSH client,
OpenSSL and `cpu-checker`), enables the snapd socket, installs missing Multipass
and kubectl snaps, and runs `kvm-ok`. Resolve KVM failures before launch. If
`just` is not on `PATH`, start a new login shell or use `/snap/bin/just`.
The recipe does not rechannel existing snaps; to match the VM's Kubernetes
version, use `sudo snap refresh kubectl --channel=1.32/stable` if necessary.

## 2. Create and prepare the VM

These environment variables show the defaults. Size settings apply at launch
only; keep the same `RATINGS_VM` in subsequent host shells.

```sh
export RATINGS_VM=ratings-lab
export RATINGS_VM_CPUS=4
export RATINGS_VM_MEMORY=12G
export RATINGS_VM_DISK=60G
just create
just bootstrap
just vm rust
```

`create` launches Ubuntu 24.04 or starts the named VM. It mounts this checkout
at `/home/ubuntu/app-center-ratings` using classic SSHFS, reuses a matching
mount and refuses to replace a different source. It calls `just operator-mount`
to check the root charm name. No sibling checkout or branch switch is needed.

For an existing lab, use `just up` and `just operator-mount` instead of
bootstrapping again. Unset `RATINGS_OPERATOR_REPO` for the root charm. Only set
it to a different host checkout for a compatible Kubernetes sidecar; the recipes
mount that checkout at `/home/ubuntu/ratings-operator` and pass the **VM path**
to the VM recipes. The name check alone does not establish compatibility.

`bootstrap` installs the VM prerequisites and `just`, then runs `prepare`.
That recipe installs build tools (including `protoc`, `rsync`, `jq` and
`skopeo`), runs Concierge with [**`dev/concierge.yaml`**](../dev/concierge.yaml),
aligns kubectl and installs tox with tox-uv. Do not substitute the root
`concierge.yaml` or add a preset. `host:` in the lab config means the VM.
After Concierge is installed, `just vm prepare-plan` previews its changes only.

| VM component | Lab configuration |
| --- | --- |
| Juju | `3.6/stable`, controller `ratings-k8s`, cloud `k8s`; test mode on, automatic hook retries off |
| Canonical Kubernetes | `1.32-classic/stable`; network, DNS, local storage and L2 load balancer (`10.43.45.0/28`) |
| Standalone kubectl | `1.32/stable`; `just vm kubectl` uses the integrated `k8s kubectl` instead |
| LXD | `5.21/stable` for craft builds; no LXD Juju controller at this stage |
| Concierge, Charmcraft, Rockcraft, `astral-uv`, `just`, `rustup` | `latest/stable` in the lab setup |
| Rust | `just vm rust` installs stable, minimal profile, rustfmt and Clippy as `ubuntu` |

Use a fresh VM shell for updated groups and `PATH`. Preparation does not deploy
Ratings. The load-balancer pool is not necessarily routable from the host over
Multipass NAT; the access methods below do not require such a route.

## 3. Check access and record versions

```sh
just info
just vm status
just vm versions
snap list just multipass kubectl
just vm juju controllers
just vm juju models -c ratings-k8s
just kubeconfig
just kubectl get nodes
just kubectl get pods -A
```

`status` waits for Kubernetes readiness (270-second timeout), then lists nodes,
storage classes and Juju models. Record resolved versions for reproducibility:
snap channels are not revision pins.

`just kubeconfig` exports VM admin credentials for `https://<VM-IP>:6443` to
**`~/.kube/ratings-local.yaml`**. `just kubectl` and the host port-forwards
select that file explicitly, leaving `~/.kube/config` and its context alone.
Re-export after an IP change, restore, recreation or switch between labs:
all VM names share this one host file. A failed, timed-out or empty export
leaves the previous file in place, so **do not use it after a failed switch**.

The VM inspection and noninteractive `sudo -n k8s config` steps each have a
30-second timeout plus a 5-second kill grace period. For a known slow VM,
try `RATINGS_KUBECONFIG_TIMEOUT=60s just kubeconfig`. Use the recipe rather
than redirecting snapped Multipass directly to a file: its pipe avoids an
AppArmor `file_inherit` denial and `pipefail` catches export errors.

To save a prepared baseline, run `just snapshot prepared`, then `just up`.
The snapshot recipe stops the VM and leaves it stopped.

## 4. Build and test Ratings (optional)

Choose the checks you need. None of these commands deploys Ratings.

```sh
just lab-test
just vm build
just vm test
just vm charm-test
just vm charm-pack
```

- `just lab-test` runs host Python `unittest` discovery under [`dev/`](../dev/),
  including recipe tests that invoke `just` with stand-in tools. It needs no
  running lab or Python package downloads.
- `just vm build` and `just vm test` run `cargo build --locked --release` and
  `cargo test --locked --lib` in `ratings_rock/`, with VM-local target directory
  `~/.cache/ratings/target`. They do not enable `db_tests` or start PostgreSQL.
  The target directory does **not** isolate the sources: [`build.rs`](../ratings_rock/build.rs)
  generates `src/proto/` and synchronizes the rock version with Cargo in the
  mounted crate. `just build` and `just test` run on the host without `--locked`.
- `just vm charm-test` installs `requirements-dev.txt` into
  `~/ratings-lab-artifacts/test-venv` in the VM. It runs `pytest -q`
  ([`tests/unit` by default](../pyproject.toml)), `ruff check src tests` and
  `ruff format --check src tests`. Installing dependencies can require network
  access; the tests use simulated Juju/Pebble state.
- `just vm charm-pack` packs the operator, **not** the workload image. See
  [build paths](#image-registry-build-paths-and-refreshes) for the separate rock.

Two integration suites are separate from this lab:

- [Rust/Compose](../CONTRIBUTING.md#building-and-running-the-server): `just compose-up`
  starts the local stack with a Snap Store mock. `just integration-test` clears
  test database data before running; `just ci-test` builds, waits, runs database
  and integration tests and tears down the stack. Stop a local stack with
  `just down`. Free port 8080 before forwarding Ratings.
- [Charm integration](../tests/integration/README.md): `tox -e integration` needs
  built opcli artifacts and a disposable MicroK8s environment. It creates and
  destroys a temporary Juju model and storage. It is not part of `charm-test`.

## 5. Database and optional observability dependencies

PostgreSQL is required. From the host:

```sh
just vm postgres
just vm ratings-status
```

`postgres` depends on `just vm models`, which creates missing `ratings-dev` and
`cos-lite` models on `ratings-k8s` without switching the active model. An empty
`cos-lite` model does **not** mean COS is installed. `postgres` reuses an
application named `postgresql` or deploys one trusted `postgresql-k8s` unit
from `16/stable` in `ratings-dev`. It does not upgrade the provider or create
the database relation; `ratings-deploy` handles integration.

**Without COS**, skip to [deployment](#7-deploy-ratings-and-use-the-api).
**For logging**, deploy the `cos-lite` `latest/stable` bundle with `--trust`
once and check that `loki` (`loki-k8s`) is present. If already deployed, run
only the status command; reapplying the bundle can change relations.

```sh
just vm cos
just vm juju status -m ratings-k8s:cos-lite --relations
```

After deploying Ratings, `just vm ratings-observability` creates or reuses the
`ratings-logs` offer for `loki:logging`, consumes it as `ratings-loki` in
`ratings-dev`, and integrates `ratings:logging` with `ratings-loki:logging`.
It rejects an unrelated offer or mismatched alias. You can add logging later
without rebuilding Ratings.

**Lab-only side effect:** the helper removes `loki:ingress` ↔
`traefik:ingress-per-unit` if present so Loki advertises an in-cluster endpoint
instead of a potentially unreachable load-balancer address. This removes Loki's
external route, not Grafana's. Do not run it against shared COS. If reapplying
the bundle restores that relation, rerun `just vm ratings-observability`.

Pebble forwards workload stdout/stderr with Juju labels. Removing the logging
relation disables forwarding. [Ratings](../ratings_rock/src/main.rs) emits JSON
logs, not application Prometheus metrics or OTLP traces. Review logs for
sensitive data before sharing them.

Once Grafana is ready, with the [host kubeconfig](#3-check-access-and-record-versions) exported:

```sh
just vm grafana-password
just vm cos-endpoints
just grafana
```

Treat the action password as a secret. The discovered URLs may only work inside
the lab. Leave `just grafana` running and sign in as `admin` at
<http://127.0.0.1:3000/cos-lite-grafana/>. Keep the path prefix even through
the forward. Ctrl-C stops it. `just vm cos-forward` instead binds to the **VM's**
loopback, not the host's.

## 6. Optional Kubernetes experiments

Skip this section for a normal rollout. These recipes neither deploy Ratings
nor autoscale it.

```sh
just vm metrics-server
just vm kubectl top nodes
just vm sandbox
just kubectl get namespace ratings-sandbox --show-labels
```

`metrics-server` applies upstream v0.8.0 and waits up to 180 seconds for its
rollout. It supplies Kubernetes CPU/memory metrics, not Ratings metrics. On
failure, check `just vm kubectl -n kube-system logs deployment/metrics-server`
and pod events. Only for diagnosed kubelet certificate failures in this
disposable lab, `just vm metrics-server-local-tls` adds `--kubelet-insecure-tls`,
waits for rollout and runs `top nodes`. This weakens TLS verification; prefer
fixing certificate trust.

`sandbox` labels `ratings-sandbox` for restricted Pod Security **warnings and
auditing**, not enforcement. It creates no Deployment, HPA, RBAC isolation or
NetworkPolicy. Keep independently managed experiments out of Juju namespaces.

## 7. Deploy Ratings and use the API

### Roll out from the existing environment

Resume a stopped VM with `just up`. Keep the same VM and operator settings.
Do not repeat bootstrap or redeploy COS for a source change. For an existing
database, review [migration history](database-migrations.md#existing-lab-or-restored-staging-database)
before deploying a new image.

The `just vm rollout` dependency order is `postgres` → `rock` → `charm-pack` →
`ratings-image` → `ratings-deploy` → `ratings-observability` → `ratings-wait`.
It **always** attempts logging but never installs COS. For a clean VM, use the
following stages instead, with or without COS:

1. Run `just vm postgres` if you skipped [section 5](#5-database-and-optional-observability-dependencies).
2. [Build the rock in the VM](#image-registry-build-paths-and-refreshes), then
   return to the host. Skip this if the intended archive is already built.
3. Pack the charm, publish the image and deploy or refresh Ratings:

   ```sh
   just vm charm-pack
   just vm ratings-image
   just vm ratings-deploy
   ```

4. **Only with COS:** run `just vm ratings-observability`. Omitting this step
   skips integration; it does not remove any existing logging relation.
5. Wait for the applications and inspect the relations:

   ```sh
   just vm ratings-wait 600
   just vm ratings-status
   ```

The 600-second default applies to readiness polling, not builds or deployment.
Both `ratings` and `postgresql` must be active, with the requested number of
units, active workloads and idle agents. A unit error fails the wait early.
After diagnosing a timeout, retry only the wait (for example,
`just vm ratings-wait 900`). Active/idle does not prove gRPC, Snap Store or Loki
connectivity. Continue with the [gRPC smoke check](#host-local-grpc-smoke-check).

### Image registry, build paths, and refreshes

**Current rock build caveat:** `just vm rock` copies only `ratings_rock/` to
`~/.cache/ratings/rock-src` and runs `just build` there before `rockcraft pack`.
The copied crate has no `justfile`, and the repository root is not an ancestor
of that VM directory. On a clean lab the nested `just build` cannot find the
recipe. This also affects `just rock`, `just local` and `just vm rollout`.
Running `just vm build` first does not remove the nested call.

For a VM-local build, open `just shell` on the host. **VM, as `ubuntu`:**
use the same source copy but invoke Cargo directly so `build.rs` sets the
version before packing. `rsync --delete` targets the disposable build tree;
do not keep work there.

```sh
(
  set -e
  cd /home/ubuntu/app-center-ratings
  dest="$HOME/.cache/ratings/rock-src"
  mkdir -p "$dest"
  rsync -a --delete --exclude '/.git/' --exclude '/.jj/' \
    --exclude '/target/' --exclude '/mock_server/target/' \
    --exclude '*.rock' --exclude '*.charm' --exclude '/.local/' \
    ratings_rock/ "$dest/"
  cd "$dest"
  CARGO_TARGET_DIR="$HOME/.cache/ratings/target" cargo build --locked --release
  rockcraft pack
  ls -l ratings_*_amd64.rock
)
```

Check that packing succeeded and note the archive name. Type `exit` to return
to the host and [continue with the deployment stages](#roll-out-from-the-existing-environment).
The [rock](../ratings_rock/rockcraft.yaml) runs `/bin/ratings` as `_daemon_`
under Pebble. Packing alone neither publishes nor deploys it.

| VM path | Contents |
| --- | --- |
| `~/.cache/ratings/rock-src/` | VM-local crate and `.rock` archive(s) |
| `~/.cache/ratings/charm-src/` | VM-local operator source and native pack output |
| `~/ratings-lab-artifacts/app-center-ratings_amd64.charm` | Deployment copy readable by snapped Juju |
| `~/ratings-lab-artifacts/image.json` | OCI reference, source archive path and archive SHA-256 |
| `/var/lib/ratings-registry/` | Registry data, local to the VM |

`just vm charm-pack` (also `just charm`) copies the operator, excluding the
crate, Terraform, `dev/build/` and build caches. In that copy it runs
`sudo -n charmcraft pack --destructive-mode --platform amd64`. This can install packages on
the VM; do not run destructive mode on the workstation. Keep Juju's handoff in
`~/ratings-lab-artifacts/`: the strictly confined snap cannot read archives
under `~/.cache`.

[`dev/juju_rollout.py`](../dev/juju_rollout.py) handles publication and deployment:

- `just vm ratings-image` runs `ratings-registry` first. The helper requires one
  Kubernetes node and containerd's existing `config_path=/etc/containerd/hosts.d`.
  It masks the default service when installing the `docker-registry` APT package,
  manages `ratings-registry.service` and configures only the registry entry
  `/etc/containerd/hosts.d/127.0.0.1:5000/hosts.toml`. The registry uses **HTTP
  without authentication on VM loopback**. Do not expose it on the network.
- The recipe expects exactly one `ratings_*_amd64.rock` in `rock-src`. Older
  archives can survive the sync. If several exist, pass the desired **absolute
  VM path** as the argument to `just vm ratings-image`, not a host-expanded `~`.
  `skopeo` preserves digests and inspects the published manifest. The reference
  recorded in `image.json` is `127.0.0.1:5000/ratings@sha256:…`, not a mutable tag.
- `just vm ratings-deploy` checks the recorded image and PostgreSQL provider,
  deploys one `ratings` unit or refreshes the existing application with the
  archive and `ratings-image` resource, then ensures the database relation.
  It does not build anything or replace an unrelated app or database relation.

**Refresh only what changed.** For Rust, SQL or rock changes, repeat the VM
build above and `just vm ratings-image`. For charm changes, run `just vm charm-pack`.
If both changed, do both. The unchanged artifact must still be available.
Then run:

```sh
just vm ratings-deploy
just vm ratings-wait
```

### Charm interfaces

The [charm metadata](../charmcraft.yaml) requires Kubernetes and Juju 3.6.4+
for Ubuntu 24.04 amd64. The charm is `app-center-ratings`; the lab application,
workload container and Pebble service are all `ratings`.

| Endpoint | Lab use |
| --- | --- |
| `database` | One required `postgresql_client` relation to `postgresql:database` |
| `logging` | Optional `loki_push_api` relation for Pebble log forwarding |
| `traefik-route` | At most one optional `traefik_route` relation for native gRPC |
| `ratings-peers` | Peer data for the JWT secret reference, rotation and database name |

If managing a missing relation manually, the equivalent integration is:

```sh
just vm juju integrate -m ratings-k8s:ratings-dev ratings:database postgresql:database
```

Use relation credentials, not PostgreSQL admin credentials. Removing the database
relation stops the workload. For a separate database model, see the
[cross-model PostgreSQL guide](postgresql-cross-model.md); the rollout helper
expects a local provider in `ratings-dev`.

### Configuration, readiness, and migrations

- `database-name` defaults to `ratings`. The helper integrates immediately, so
  use the default here. Set a different name **before** relating in a manual
  deployment. Changing a requested name while related blocks and stops the
  workload; restore the previous value. If the provider enables TLS, it must
  supply `tls-ca` for `verify-full`. CA changes restart the service.
- `snap-store-url` defaults to `https://api.snapcraft.io/v2/`, not the Compose
  mock. Use a workload-reachable absolute HTTP(S) base URL ending in `/`, with
  no credentials, query or fragment. Workload localhost is not host localhost.
  On a proxied model the charm forwards non-empty Juju charm proxy settings
  as `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` to the Pebble service.
- `rust-log` defaults to `info,sqlx=warn,hyper=warn,reqwest=warn`.
  `rust-backtrace` defaults to `false` and controls panic backtraces. Changing
  the workload environment restarts Ratings. For temporary debugging, use
  `just vm juju config -m ratings-k8s:ratings-dev ratings rust-log=debug`.
  Restore the previous filter afterwards; verbose logs can expose sensitive
  data, including to COS.
- `external-hostname` defaults to empty. It is required only with `traefik-route`.
  An invalid hostname clears the route and blocks unit status without stopping
  an otherwise healthy backend.

[The charm](../src/charm.py) waits for database credentials and the shared JWT
secret. It checks that Pebble is running the service and `ratings-ready` is up.
If the check has no recorded success yet, it probes TCP port 8080 directly.
This tests the listener, not ongoing database or Snap Store health.

[The service](../ratings_rock/src/db/mod.rs) runs embedded SQLx migrations before
listening. Rebuild the **rock**, not just the charm, for SQL changes. PostgreSQL
advisory locks serialize migrations; PgBouncer needs session pooling if used.
The provider owns `CONNECT`. Back up data before schema changes and follow the
[checksum procedure](database-migrations.md) for affected existing databases;
do not bypass a mismatch.

### Host-local gRPC smoke check

After readiness, export the [dedicated kubeconfig](#3-check-access-and-record-versions).
For a forward **without restarting the workload**, leave this host terminal open:

```sh
just kubeconfig
just kubectl -n ratings-dev port-forward --address=127.0.0.1 service/ratings 8080:8080
```

**`just ratings` is not just a forward.** Its `clean-cache` dependency first
runs `pebble restart ratings` in the `ratings` container of `ratings-0`, which
can interrupt requests. It then starts the same foreground Service forward.
`just ratings 18080` also restarts that unit; for a different port without a
restart, change the mapping above to `18080:8080`.

This is **plaintext gRPC**, not a web page. The charm does not configure TLS
on port 8080. Keep it on loopback. Stop with Ctrl-C; restart the forward if
the selected pod is replaced during scaling or refresh.

In another host terminal, with [uv](https://docs.astral.sh/uv/getting-started/installation/)
installed on the **host** (not included in `host-install`), run:

```sh
just grpc-smoke
```

Use `just grpc-smoke 127.0.0.1:18080` for the alternate port. `uv` fetches the
pinned Python gRPC tools for [`dev/grpc_smoke.py`](../dev/grpc_smoke.py). The
script generates clients in a temporary directory, authenticates a random
identity, expects an empty authenticated `GetBulkRatings` result and checks
that a call without authorization fails. It attempts `User/Delete` in `finally`
after authentication and does not print the token. This **writes to the lab
database** but casts no votes and does not test Snap Store connectivity.

**Manual alternative:** install [grpcurl](https://github.com/fullstorydev/grpcurl/releases)
on the host. The server does not register reflection, so use the local
[User](../ratings_rock/proto/ratings_features_user.proto) and
[App](../ratings_rock/proto/ratings_features_app.proto) protos. In a trusted
host Bash shell, authenticate with a disposable 64-byte ASCII `id`:

```bash
grpcurl -plaintext -max-time 10 \
  -import-path ratings_rock/proto -proto ratings_features_user.proto \
  -d "{\"id\":\"$(openssl rand -hex 32)\"}" \
  127.0.0.1:8080 ratings.features.user.User/Authenticate
```

`Authenticate` creates or updates a user and prints a JWT. Paste only the token
at the prompt below, not into shell history. For other RPCs, send
`authorization: Bearer <token>`. The token is visible in grpcurl's process arguments while it
runs. Expect an empty result (usually `{}`) for an unused snap ID. Delete only
the disposable identity created above:

```bash
read -r -s -p 'Paste the returned token: ' RATINGS_TOKEN
printf '\n'
grpcurl -plaintext -max-time 10 \
  -import-path ratings_rock/proto -proto ratings_features_app.proto \
  -H "authorization: Bearer $RATINGS_TOKEN" \
  -d '{"snap_ids":["ratings-lab-smoke-check"]}' \
  127.0.0.1:8080 ratings.features.app.App/GetBulkRatings
grpcurl -plaintext -max-time 10 \
  -import-path ratings_rock/proto -proto ratings_features_user.proto \
  -H "authorization: Bearer $RATINGS_TOKEN" -d '{}' \
  127.0.0.1:8080 ratings.features.user.User/Delete
unset RATINGS_TOKEN
```

Use actual snap IDs, not names, for real queries. Tokens expire after one day;
authenticate again after expiry or key rotation.

### Opt-in HAProxy edge ingress (same stack as PS7)

This separate workflow uses the [same proxy layout](../README.md#optional-native-grpc-ingress)
as PS7 but deploys its own LXD machine applications and private CAs. It does
not use the COS Traefik or require a host route to the load-balancer pool.

```text
Host ratings.localhost:8443 (127.0.0.1)
  → SSH tunnel through Multipass, carrying client TLS unchanged
  → LXD HAProxy:443 (terminates TLS, ALPN h2)
  → HTTPS/HTTP2 to model-local Traefik websecure via NodePort
  → h2c://ratings:8080 (plaintext native gRPC)
```

Deploy Ratings first. If an older charm lacks `traefik-route` or
`external-hostname`, [refresh the charm](#image-registry-build-paths-and-refreshes).
Allow extra VM memory and disk for a controller and two machine applications.
Then, on the host:

```sh
just vm ingress-bootstrap
just vm ingress-deploy
just vm ingress-wait 900
just vm ingress-status
```

`ingress-bootstrap` explicitly bootstraps or reuses `ratings-lxd` on the VM's
local LXD cloud without switching controllers. Neither rollout nor
`ingress-deploy` bootstraps it implicitly. [`dev/juju_ingress.py`](../dev/juju_ingress.py)
creates the edge model if missing and deploys these pins:

| Model | Application | Charm revision / channel | Ubuntu base | Trust |
| --- | --- | --- | --- | --- |
| `ratings-k8s:ratings-dev` | `traefik` | `traefik-k8s` 377 / `latest/stable` | 20.04 | Yes |
| `ratings-k8s:ratings-dev` | `ingress-configurator` | `ingress-configurator` 95 / `latest/stable` | 24.04 | Yes |
| `ratings-k8s:ratings-dev` | `self-signed-certificates` | `self-signed-certificates` 586 / `1/stable` | 24.04 | No |
| `ratings-lxd:ratings-edge` | `edge` | `haproxy` 551 / `2.8/stable` | 24.04 | No |
| `ratings-lxd:ratings-edge` | `edge-certificates` | `self-signed-certificates` 586 / `1/stable` | 24.04 | No |

The helper reuses matching apps and relations rather than upgrading them.
Inspect conflicts in revisions, config, relations, offers or aliases before
rerunning; partial progress is not rolled back. `ingress-wait` checks Ratings
and the ingress apps in both models, not the end-to-end TLS or gRPC path.

```text
ratings-dev:
  ratings:traefik-route             → traefik:traefik-route
  traefik:upstream-ingress          → ingress-configurator:ingress
  traefik:certificates              → self-signed-certificates:certificates
  ingress-configurator:haproxy-route → edge:haproxy-route (offer ratings-edge)
ratings-edge:
  edge:certificates                 → edge-certificates:certificates
  edge:receive-ca-certs             → traefik-ca:send-ca-cert (offer ratings-traefik-ca)
```

`ingress-configurator` manages routing and NodePort exposure, not another proxy
hop. It uses `hostname=ratings.localhost`, `paths=/`, `backend-protocol=https`
and `allow-http=false`. Leave `external-grpc-port` unset. Traefik uses
`routing_mode=path` and `external_hostname=ratings.localhost`, but the Ratings
route matches the host on `websecure` **without a path prefix or rewrite**.
Native method paths such as `/ratings.features.user.User/Authenticate` must
arrive unchanged.

The edge and Traefik use separate private CAs. HAProxy 551 verifies the backend
CA chain but does not configure backend SNI or hostname verification. Keep that
CA dedicated to Traefik. The host checks both the edge CA and hostname; this
is not end-to-end TLS to the Ratings listener.

**Host access:** check `getent ahostsv4 ratings.localhost`. If necessary, add
`127.0.0.1 ratings.localhost` to the host's `/etc/hosts`. Export the public edge
CA and keep the tunnel running:

```sh
just ingress-ca
just ingress
```

[`dev/ingress_access.py`](../dev/ingress_access.py) exports the public certificate
from `edge-certificates/leader get-ca-certificate` to
`dev/build/ingress/edge-ca.pem`, not the system trust store. Re-export after
recreating the lab or rotating its CA. Failed exports leave the old file intact.

`just ingress` pins the VM's SSH host key via Multipass and creates or reuses
an unencrypted `tunnel-ed25519` key in that same ignored directory. Protect it
(mode 0600 or stricter). The VM authorization restricts local forwarding to the
current edge IP on port 443 and denies shell access. `permitopen` does not
restrict reverse listeners; the recipe requests only a local forward. Restart
the tunnel after an edge IP change. To revoke access, remove the corresponding
`ratings-lab-ingress` entry from the VM user's `~/.ssh/authorized_keys` and the
dedicated host key pair. Ctrl-C alone only stops the tunnel.

In another host terminal, choose a check:

```sh
just ingress-tls-check
just ingress-smoke
```

The first uses OpenSSL to verify the edge CA, `ratings.localhost` and ALPN `h2`.
The second repeats that check and runs the [API smoke client](#host-local-grpc-smoke-check)
with host `uv` and the exported CA. For another port, pair `just ingress 18443`
with `just ingress-smoke 18443`. For manual grpcurl calls, replace `-plaintext`
with `-cacert dev/build/ingress/edge-ca.pem` and use `ratings.localhost:8443`.
Do not use `-insecure`, override the hostname or add a URL prefix.

### Scaling and JWT rotation

```sh
just vm scale 3
just vm ratings-wait
just vm ratings-status
```

`scale` uses `juju scale-application` for Ratings. Use `just vm scale 1` to
return to one unit. Do not attach an HPA or use `kubectl scale` on Juju-managed
replicas. Scaling does not make the single-node cluster or database HA.

A Service forward can stay on one pod. To check cross-unit JWT use, forward
**two distinct ready pods** in separate terminals (adjust names from
`just kubectl -n ratings-dev get pods`), then run the smoke client in a third:

```sh
# Terminal 1
just kubectl -n ratings-dev port-forward --address=127.0.0.1 pod/ratings-0 18080:8080
# Terminal 2
just kubectl -n ratings-dev port-forward --address=127.0.0.1 pod/ratings-1 18081:8080
# Terminal 3
uv run dev/grpc_smoke.py --target 127.0.0.1:18080 --verify-target 127.0.0.1:18081
```

The leader creates an application-owned `ratings-jwt` secret and shares its
reference via `ratings-peers`. Restarts, refreshes, scaling and leadership
changes reuse it. **Only to deliberately invalidate existing tokens**, run:

```sh
just vm juju run -m ratings-k8s:ratings-dev ratings/leader rotate-jwt-secret
```

The action returns no secret. Units restart as changes propagate; there is no
dual-key grace period. Authenticate again afterwards. Deleting a published
secret is not rotation: the charm stops the workload and waits for restoration.

## Daily workflow and recipe reference

```sh
just up
just vm status
just vm ratings-status
just vm ratings-logs 100
```

`ratings-logs` defaults to the last 100 lines from one workload container, not
all replicas or the Juju agent. For changes, use the [refresh steps](#image-registry-build-paths-and-refreshes).

| Host command | Use |
| --- | --- |
| `just --list` / `just vm default` | List host / VM recipes from the current checkout |
| `just info` / `just shell` | Inspect the VM / open a VM shell; `exit` returns to the host |
| `just stop` | Stop the VM without deleting it |
| `just snapshot prepared` | Stop, snapshot and leave stopped; `prepared` is the default name |
| `just restore prepared` | Stop, prompt for restore and restart; discards later VM data and credentials, not mounted source changes |
| `just delete` | Confirm the configured VM name and permanently purge that VM and its snapshots |

In a VM shell, change to `/home/ubuntu/app-center-ratings` and use
`just -f justfile.vm <recipe>`; bare `just` selects the host file. Prefer the
host wrapper so it sets the VM tool path and operator override for you.
After a restore, re-export the kubeconfig and check status. Deletion leaves
the host checkout, exported kubeconfig and any local ingress files behind.

## Troubleshooting and references

- **Mount or build failures:** check `just info` and `RATINGS_VM` before
  rerunning `just create`. For craft provider issues, open a fresh VM shell
  and inspect `lxc info` and `lxc profile show default`. For a missing justfile
  in `rock-src`, use the [VM build instructions](#image-registry-build-paths-and-refreshes).
- **API or export failure:** use the last `just kubeconfig` progress message
  to distinguish VM inspection from credential export. Check `just info`, VM
  `sudo -n k8s status --timeout=10s`, and host firewall/VPN access to TCP 6443.
  Do not disable Kubernetes API TLS verification.
- **Pending pods or blocked Ratings:** inspect the commands below for storage,
  image pulls, PostgreSQL readiness, relation/configuration errors and hook
  failures. Use the actual pod name with `just kubectl -n ratings-dev describe pod <pod-name>`.

  ```sh
  just vm ratings-status
  just vm ratings-logs
  just kubectl -n ratings-dev get pods
  just kubectl -n ratings-dev get events
  just vm juju debug-log -m ratings-k8s:ratings-dev --replay --no-tail
  ```

- **Artifact or registry errors:** repack with `just vm charm-pack` for the
  non-hidden archive. For publication failures, check the selected `.rock` and
  inspect `sudo journalctl -u ratings-registry.service` inside the VM. Do not
  weaken snap confinement or expose the registry.
- **gRPC failures:** check the foreground forward, port, transport, proto and
  token expiry. For real snap lookups, check workload egress and `snap-store-url`.
  For ingress, inspect `just vm ingress-status`, the NodePort, certificate
  relations, LXD connectivity and route before retrying the TLS check.

Tool references: [Concierge configuration](https://canonical.com/juju/docs/concierge/reference/configuration/),
[Canonical Kubernetes commands](https://documentation.ubuntu.com/canonical-kubernetes/latest/snap/reference/commands/)
and [Charmcraft pack](https://canonical.com/juju/docs/charmcraft/4/reference/commands/pack/).
For other environments, see [Charmhub publication](publishing.md),
[PS7 staging](deploy.md) and the [Terraform module](../terraform/main.tf).
