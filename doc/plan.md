# Ratings PS7 staging plan

**Goal:** validate the Kubernetes sidecar, database, native gRPC ingress and
upgrade path in staging. Start with empty or synthetic data. A restore from PS6
is a separate, optional exercise, not a deployment prerequisite. This plan does
not cover production cutover, replication or decommissioning.

For the procedure, see [Deploy Ratings to PS7 staging](deploy.md). The design
below describes checked-in configuration, **not** a report of what is running.

## What the repositories define

| Owner | Configuration |
| --- | --- |
| `ubuntu/app-center-ratings` | [Kubernetes charm](../charmcraft.yaml), [Rust workload](../ratings_rock/), [rock](../ratings_rock/rockcraft.yaml), [lab](charming.md) and [Terraform application](../terraform/main.tf) with [relation outputs](../terraform/outputs.tf). |
| `canonical/infrastructure-services` | The [Desktop staging cluster][cluster] on `jaas-ps7` lists `ratings` and `mediawiki` as **separate models**. The [PostgreSQL 16 definition][database] lists the Ratings staging model and Desktop IAM group. |
| `canonical/ubuntu-engineering-terraform-models` | The [Ratings stack][stack] looks up `k8s-stg-desktop-managed-cluster-ratings`, selects the charm and configures PgBouncer, ingress and log forwarding. It owns the deployment settings and remote state, not the cluster or DBaaS service. |

The cluster definition has GitOps model management **disabled** for Ratings.
The DBaaS definition has `metadata.suspend: true`. Confirm actual provisioning,
access and the apply process with operations. Neither a merge nor a
[Charmhub release](publishing.md) proves staging has updated.

## Ingress, database and logging

- **Native gRPC:** clients use `ratings.staging.ubuntu.com:443`. The intended
  path is TLS/HTTP2 to the shared HAProxy edge, a new TLS/HTTP2 connection to
  model-local Traefik, then plaintext HTTP/2 (`h2c`) to `ratings:8080`.
  `ingress-configurator` configures the edge, not another proxy hop. The
  [charm](../src/charm.py) matches the hostname on `websecure` without rewriting
  RPC paths. The [lab edge](charming.md#opt-in-haproxy-edge-ingress-same-stack-as-ps7)
  uses its own hostname and CAs; it cannot validate the shared edge.
- **PostgreSQL:** three Ratings units connect to three internal PgBouncer units
  in **session** mode. PgBouncer consumes the DBaaS offer for
  `dbaas-stg-app-center-rating`. This preserves session affinity for SQLx
  migration locks; it does not guarantee session survival during failover.
  [Direct cross-model PostgreSQL](postgresql-cross-model.md) is an alternative
  topology, not an extra staging relation.
- **Logs:** Pebble forwards workload stdout/stderr over the Loki interface to
  the model's OpenTelemetry collector, which sends to the shared aggregator.
  This is not application metrics or tracing. Ingress and logging are optional
  [charm endpoints](../charmcraft.yaml), but the staging stack declares both.

## Staging acceptance checklist

Record results against the actual operations commit, module ref, charm and
resource revisions. Do not include credentials, tokens or raw relation data.

- [ ] Verify the model, state backend, permissions, quotas and support owners.
      Confirm the DBaaS operator permits the pooler's backend database and role
      requirements. Ratings itself must not receive administrative credentials.
- [ ] Verify both database connections, TLS policy and schema permissions with
      the appropriate users. Confirm [startup migrations](database-migrations.md)
      and a second start through PgBouncer. Check connection limits during
      rollout and recovery: the [Rust pool](../ratings_rock/src/db/mod.rs) allows
      five connections per process, up to 15 across three steady-state units.
- [ ] Check DNS, edge certificates, backend CA trust and HTTP/2 on both TLS
      hops. Restrict access to the plaintext listener. Run the
      [authenticated smoke test](deploy.md#3-review-apply-and-verify-the-staging-change)
      through the public name. Verify JWT acceptance across units separately;
      one persistent HTTP/2 connection need not exercise every replica.
- [ ] Test a Snap Store lookup separately. Verify workload DNS, HTTPS egress
      and any Juju proxy settings for `https://api.snapcraft.io/v2/`. The
      [charm](../src/charm.py) passes non-empty `JUJU_CHARM_HTTP_PROXY`,
      `JUJU_CHARM_HTTPS_PROXY` and `JUJU_CHARM_NO_PROXY` values to the workload
      as `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`.
- [ ] Confirm logs reach the aggregator and agree who owns alerts, scaling
      and incident response. Test a unit restart and planned refresh. Three
      application replicas do not make a single Traefik replica redundant.
- [ ] Rehearse rollback with the previous release and a compatible database.
      A charm or image rollback does not undo SQL migrations. Keep replica
      count and refreshes under the agreed Terraform/Juju process; do not
      independently update the StatefulSet or attach a competing autoscaler.

## Optional PS6 restore exercise

The legacy machine deployment is not an in-place upgrade target for the
[Kubernetes operator](../README.md#ratings-kubernetes-sidecar-operator).
Coordinate any export with the source owners. Use only an approved, protected
and appropriately sanitised copy in an **isolated** restore target. Never point
staging at the production database, reuse production signing keys or commit a
dump to this repository.

Before allowing the new binary to start, compare schema, constraints, row
counts, sequences and [SQLx history](database-migrations.md#existing-lab-or-restored-staging-database).
Stop on an unknown baseline. Verify representative RPC results after migration,
record the outcome and follow the agreed retention and disposal policy.

[cluster]: https://github.com/canonical/infrastructure-services/blob/main/services/definitions/compute/k8s-stg-desktop-managed-cluster.yaml
[database]: https://github.com/canonical/infrastructure-services/blob/main/services/definitions/storage/dbaas-stg-app-center-rating.yaml
[stack]: https://github.com/canonical/ubuntu-engineering-terraform-models/tree/main/models/ps7/desktop/k8s-stg-desktop-managed-cluster/ratings
