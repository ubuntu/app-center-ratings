# App Center Ratings snap

This directory packages the [Ratings service](../README.md) as a standalone
snap. The [Kubernetes charm](../../README.md#ratings-kubernetes-sidecar-operator)
runs the [rock](../rockcraft.yaml) under Pebble, **not this snap**. For Juju,
follow the [Multipass lab](../../doc/charming.md) or [PS7 staging guide](../../doc/deploy.md).
[Charmhub publication](../../doc/publishing.md) releases a charm and OCI resource,
not a snap.

## Packaging and startup

The [snap manifest](snapcraft.yaml) uses `ratings_rock/` as the project root.
It declares the `ratings.ratings-svc` daemon disabled on installation and sets
`APP_HOST=0.0.0.0` and `APP_PORT=443`. The port number does not enable TLS.
The wrapper does not configure a certificate or private key.

**The current wrapper is missing a required setting.** The [Rust configuration](../src/config.rs)
requires `APP_SNAPCRAFT_IO_URI`, but neither the manifest nor the
[wrapper](local/ratings_wrapper) sets it. The snap options below are therefore
not enough to start the current binary on a fresh install. Do not expose a
plaintext listener to an untrusted network.

## Snap configuration

The [configure hook](hooks/configure) sets defaults. The wrapper reads these
options with `snapctl` when the service starts:

| Snap option | Environment variable | Default and current use |
| --- | --- | --- |
| `app-jwt-secret` | `APP_JWT_SECRET` | Generated from 30 random bytes, encoded with standard Base64. Changing it invalidates existing tokens. |
| `app-postgres-uri` | `APP_POSTGRES_URI` | Unset. Required for both startup migrations and normal queries. |
| `app-log-level` | `APP_LOG_LEVEL` | `info`. The [current logger](../src/main.rs) reads `RUST_LOG` instead. |
| `app-migration-postgres-uri` | `APP_MIGRATION_POSTGRES_URI` | Unset. The [database pool](../src/db/mod.rs) does not use a separate migration URI. |
| `app-env` | `APP_ENV` | `dev`. Not used by the current Rust configuration. |

Review the [database migration guide](../../doc/database-migrations.md) before
starting the service against an existing database. Snap settings are separate
from [Juju configuration and JWT rotation](../../README.md#jwt-ownership-and-rotation).
