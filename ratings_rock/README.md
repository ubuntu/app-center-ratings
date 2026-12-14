# Welcome to Ratings

[![Rust CI](https://github.com/ubuntu/app-center-ratings/actions/workflows/ci.yaml/badge.svg)](https://github.com/ubuntu/app-center-ratings/actions/workflows/ci.yaml)
[GPL-3.0-only](../LICENSE)

This is the code repository for **Ratings**, the backend service responsible
for managing the new vote and rating system used in [App Center](https://github.com/ubuntu/app-center)


This service lives in `ratings_rock/` within the [App Center Ratings monorepo](../README.md).
The crate, `build.rs`, protos, SQL migrations, rock, Docker/Compose files, mock
server, [standalone snap](snap/README.md), and `.env_files/` are all in this
directory. Run manual Cargo or `rockcraft pack` commands here (`cd ratings_rock`
from the root); root `just build`,
`just test`, and Compose recipes select this working directory automatically.
The Python charm, its requirements/tox files, and charm packing live at the
repository root; `terraform/` contains the reusable application module.

## Local Juju deployment

Follow the [Multipass lab guide](../doc/charming.md) and its
[staged rollout](../doc/charming.md#7-deploy-ratings-and-use-the-api) with or
without COS Lite. On a clean VM, `just vm rollout` cannot find the root
`justfile` during the [rock build](../doc/charming.md#image-registry-build-paths-and-refreshes)
and always attempts logging integration. Rebuild the rock for Rust or SQL
changes. Review [migration history](../doc/database-migrations.md) before
starting a new binary against an existing database.

For an already deployed lab, run from the repository root on the host:

```sh
just up
just vm ratings-status
just kubeconfig
just kubectl -n ratings-dev port-forward --address=127.0.0.1 service/ratings 8080:8080
```

Leave the **plaintext gRPC** forward open. Unlike `just ratings`, this does
not restart the service on `ratings-0`. In another host terminal, run
`just grpc-smoke` with `uv` installed. The [smoke check](../doc/charming.md#host-local-grpc-smoke-check)
uses the [local protos](proto/), writes a temporary identity and attempts to
delete it. It checks authentication and a database read, not Snap Store access.

The Ratings sidecar operator lives at the [repository root](../README.md).
`just create` mounts this single checkout; `just operator-mount` validates its
root charm by default. `RATINGS_OPERATOR_REPO` is an optional compatible-operator
override, not a requirement for a sibling checkout. The charm name is
`app-center-ratings`, while the lab Juju application remains `ratings`. See the
[root README](../README.md) for endpoints, configuration, JWT rotation, and charm
development, and the [Terraform module](../terraform/README.md) for the reusable
application contract. [Publish the charm and rock](../doc/publishing.md) and
[deploy to PS7 staging](../doc/deploy.md) separately; lab recipes do not target PS7.

## Workload diagnostics

To trace a failing request in Juju, temporarily set the Ratings charm's
`rust-log` to `info,ratings=debug`, then reproduce the failure once. Restore the
previous filter afterward. Read the Ratings workload logs from Pebble or Loki.
`Waiting for DB connection` and `Acquired DB connection` bracket SQLx acquisition;
failed acquisitions log pool size and idle counts even at `info`. The rating
DB read timings include acquisition; Snap Store HTTP timings are logged separately.
The added diagnostics omit URLs, credentials, and request payloads.

A Rust panic emits a JSON error to stderr independently of `RUST_LOG`, with its
thread and source location. The panic payload is omitted because it can contain
secrets. Run `juju config ratings rust-backtrace=true` to include a backtrace in
panic logs. This restarts the workload; use `rust-backtrace=false` to turn it
back off. When running the binary outside Juju, set `RUST_BACKTRACE=1` instead.
A panic in the main task exits the binary and triggers Pebble's restart policy;
a panic in a spawned Tokio task can kill only that task, so check the log even
if the process stays up.

## Dependencies

For a native build on Ubuntu, install Rust, `gcc`, `libssl-dev`, `pkg-config`
and `protobuf-compiler`. See [Ubuntu setup](../CONTRIBUTING.md#setup-on-ubuntu)
and [building and running the server](../CONTRIBUTING.md#building-and-running-the-server)
for the `just` and Compose workflows.

## Get involved

This is an [open source](../LICENSE) project and we warmly welcome community
contributions, suggestions, and constructive feedback. If you're interested in
contributing, please take a look at our [Contribution guidelines](../CONTRIBUTING.md) first.

- To report an issue, please file a bug report against our repository.
- For suggestions and constructive feedback, please file a feature request or a bug report.

## Get in touch

We're friendly! We have a community forum at [https://discourse.ubuntu.com](https://discourse.ubuntu.com)
where we discuss feature plans, development news, issues, updates and troubleshooting.

For news and updates, follow the [Ubuntu twitter account](https://twitter.com/ubuntu)
and on [Facebook](https://www.facebook.com/ubuntu).
