# Set up a direct cross-model PostgreSQL connection

Use this checklist for a **new direct** relation from Ratings on Kubernetes to
an existing PostgreSQL 16 offer on Juju 3.6. The [charm](../charmcraft.yaml)
requires Juju 3.6.4 or later and supports **one** `postgresql_client` relation.
First identify which application actually consumes the offer.

## 1. Verify identity, endpoints and offer access

| Deployment | Ratings connects to | Cross-model relation (CMR) |
| --- | --- | --- |
| [Standard lab rollout](../dev/juju_rollout.py) | `postgresql:database` (`postgresql-k8s` in the same model) | None |
| [PS7 staging][stack] | `pgbouncer:database` in the Ratings model | `pgbouncer:backend-database` consumes the DBaaS offer |
| Direct example below | `database` on a consumed PostgreSQL offer | `ratings:database` consumes the offer itself |

**PS7 staging is not the direct example.** The operations stack sets
`config.database-name = local.db_name` (`dbaas-stg-app-center-rating`) and
`pool_mode = "session"`. It owns both `ratings_database` and
`pgbouncer_backend_database`; only the latter uses `local.db_offer_url`
(`<owner>/dbaas-stg-app-center-rating.postgresql`). Do not add a direct
relation, bypass the pooler, or duplicate managed resources with CLI commands.
Check the Ratings–PgBouncer relation and the backend CMR separately.

The [staging DBaaS definition][dbaas] lists `k8s-stg-desktop-managed-cluster-ratings`
and the desktop IAM group on `jaas-ps7`. [JAAS offer access][access] is group-based.
The definition has `metadata.suspend: true` and the [Ratings model entry][model]
has `gitops_model_management.enabled: false`. These are repository settings,
not evidence of a live grant, a suspended Juju relation or an applied deployment.
Confirm the approved state and change process with the operators.

For a **direct** setup:

1. Confirm controller-qualified model names, owners, `juju whoami`, agent
   versions, deployed charm revisions and a writable PostgreSQL primary.
   The integrating identity needs write access to the consumer model and
   **consume** access to the offer (or corresponding admin rights). Offer read
   allows discovery only. Provider diagnostics may require the provider operator.
2. Check `juju show-offer` for a **provides** endpoint `database` with interface
   `postgresql_client`, not legacy `db`/`db-admin`, a certificate endpoint or a
   pooler. The offer name, provider app and local SAAS alias may differ. There
   is no need to deploy a second PostgreSQL or a credential broker in Ratings.
3. Check [both network paths](#2-check-the-control-plane-and-sql-network-separately).
   Set the approved SQL `database-name` **before** integrating. The default is
   `ratings`; use 1–63 ASCII letters, digits, underscores or hyphens, with no
   leading hyphen. Changing an existing request blocks and stops Ratings.
   Restore the previous value; plan a database move separately.

For a new **CLI-managed**, same-controller integration only, use the actual
`RATINGS_MODEL` (`controller:owner/model`), `OFFER_URL`
(`controller:owner/model.offer`), unused local alias `PG_SAAS` and approved
`DB_NAME`. The examples assume the application is named `ratings`. Ask the
provider operator to resolve missing offers or access through the approved
[offer workflow][offers].

```sh
juju show-offer "$OFFER_URL" --format yaml
juju status -m "$RATINGS_MODEL" --relations
```

Only after confirming no existing integration and obtaining approval:

```sh
juju config -m "$RATINGS_MODEL" ratings database-name="$DB_NAME"
juju consume -m "$RATINGS_MODEL" "$OFFER_URL" "$PG_SAAS"
juju integrate -m "$RATINGS_MODEL" ratings:database "$PG_SAAS:database"
```

`consume` creates a local SAAS proxy, not a database request. Reuse an existing
verified alias instead of consuming twice. If needed, add `--via "$EGRESS_CIDRS"`
to [integrate][integrate] as described below.

### Two-model lab example

The [root justfile](../justfile) also has a **disposable lab only** example.
After [packing the charm and publishing the lab image](charming.md#image-registry-build-paths-and-refreshes),
enter `just shell` and work in `/home/ubuntu/app-center-ratings` **inside the VM**.
Use the root justfile for these two recipes, not `justfile.vm`:

1. `just relate-setup` creates `ratings-cmr-db` and `ratings-cmr-app` on
   `ratings-k8s`, deploys PostgreSQL and Ratings separately, and offers the
   `database` endpoint. It expects fresh models and does not wait for readiness.
2. Check the provider and offer. Only if the offer matches
   `ratings-k8s:admin/ratings-cmr-db.postgresql`, run `just relate-consume` to
   consume it and integrate Ratings. These recipes do not configure PgBouncer
   or remove the models afterwards.

### Terraform alternative

For a **new direct** integration managed by Terraform, skip the CLI mutations.
The [Ratings module](../terraform/main.tf) deploys the application only. Pass
`database-name` in its `config` map and use its [outputs](../terraform/outputs.tf)
in the consuming stack. This example assumes an existing model lookup, module
and a `local.db_offer_url` set to the approved `<owner>/<model>.<offer>` for a
single compatible endpoint on the same controller. It is **not** a replacement
for either staging resource.

```hcl
resource "juju_integration" "ratings_direct_database" {
  model_uuid = data.juju_model.service_model.uuid

  application {
    name     = module.ratings.application.name
    endpoint = module.ratings.requires.database
  }

  application {
    offer_url = local.db_offer_url
  }
}
```

Do not set a remote application `name` alongside `offer_url`. Check the
[provider constraint](../terraform/versions.tf) and the [integration schema][tf]
for the selected version, including `via` if required. Review the plan with the
operations owner for the expected model, identity and endpoints. Stop on
unexpected application or relation replacements.

## 2. Check the control plane and SQL network separately

- **Juju:** A [CMR][cmr] transports relation data and secret references, not
  PostgreSQL traffic. For separate controllers, also confirm the offering
  controller identity, API reachability and trust between controllers. Controller
  networking settings do not repair a missing SQL route.
- **SQL:** Check DNS, routing in both directions, pod egress policy, NAT,
  firewalls, listener and PostgreSQL authentication for the advertised write
  host and port. Include failover addresses and certificate identities. A
  Kubernetes Service name may not resolve outside its cluster. In staging,
  check Ratings → PgBouncer and PgBouncer → PostgreSQL **from their respective
  clients**. Success in the same-model lab proves neither path.
- **CMR ingress:** If required, use the approved comma-separated source CIDRs
  seen by the provider after NAT, not assumed pod addresses. Check the consumer
  model's `egress-subnets` and ask the provider operator to compare the offer's
  ingress subnets and `juju-application-offer` firewall rules. `--via` requests
  ingress; it cannot configure NAT, routes, DNS, a listener or `pg_hba.conf`.
  Do not widen access or recreate a relation as a diagnostic shortcut.

## 3. Know what should be published and when

These are the [Ratings charm's](../src/charm.py) expectations for its immediate
provider, **not** a specification for PgBouncer's backend request.

1. The leader writes `database` and `requested-secrets` in the local application
   bag using the v0 wire contract. Followers wait for `database-name` confirmation
   via `ratings-peers`. `database_request decision=publish` precedes the write;
   verify hook completion. Relation creation or a unit address does not prove
   delivery of application data.
2. The provider must provision access and publish a response. Ratings reconciles
   on relation events and reads fields via `OpsRelationRepository`. It waits for
   **`username`, `password` and `endpoints`**. A returned `database` is optional
   but must match the configured name. Ratings uses the **first** comma-separated
   write endpoint (`host:port`, bracketed IPv6), not `read-only-endpoints` or a
   provider URI. It does not try the remaining hosts on failure.
3. `secret-user` and `secret-tls` references take precedence over inline values
   for their respective groups (`username`/`password`, `tls`/`tls-ca`). Missing
   fields in a referenced secret are not filled from stale inline data. Ratings
   refreshes a referenced database secret on `secret-changed`. Offer access,
   [secret access][secrets] and SQL authentication are separate. Do not manually
   grant secrets, request admin roles or rotate the unrelated Ratings JWT.
4. `tls=true` (case-insensitive) requires `tls-ca`. Ratings writes it to
   `/etc/ratings/postgresql-ca.crt` and uses `sslmode=verify-full`; CA changes
   restart the workload even if the path is unchanged. An invalid flag or a
   missing required CA blocks startup. `false` or an absent flag selects
   `disable`, **not** permission to use plaintext. Verify policy, CA and the
   exact advertised host/IP on each hop independently of ingress or Juju TLS.

## 4. Verify the relation handshake

Use authorized read access. Record UTC times, revisions, relation state and
**field presence only**. Keep logs restricted; never share raw bags, secret
contents, Pebble environments, tokens or connection URIs.

For a direct CMR, get the actual `RATINGS_LEADER` and `PG_LEADER` unit names
from status, not an assumed `/0`. Ask the provider operator to match `PG_MODEL`,
`OFFER_NAME`, consuming model UUID and endpoints. The provider may see a
`remote-…` name rather than the consumer's SAAS alias. Identify **numeric**
`CONSUMER_RID` and `PG_RID` separately; relation IDs are model-local. For
staging use the **PgBouncer** leader and `backend-database` on the consumer
side of the CMR, not the ID of the local Ratings relation.

```sh
juju status -m "$RATINGS_MODEL" --relations
juju status -m "$PG_MODEL" --relations
juju offers -m "$PG_MODEL" "$OFFER_NAME" --format yaml
```

[`show-unit`][show-unit] shows the **remote** application bag. In a trusted
shell with `jq`, list IDs and keys only, then compare the matched entries. For
staging inspect `ratings` on `database` and `pgbouncer` on **both** `database`
and `backend-database` separately.

```sh
remote_keys() {
  juju show-unit -m "$1" "$2" --endpoint "$3" --format json |
    jq '[.[]."relation-info"[]? | {id: ."relation-id", cmr: ."cross-model",
          remote_keys: ((."application-data" // {}) | keys)}]'
}
remote_keys "$RATINGS_MODEL" "$RATINGS_LEADER" database
remote_keys "$PG_MODEL" "$PG_LEADER" database
```

To distinguish publication from delivery, a model admin can check
Ratings' **own** request on its leader in hook context. For a direct CMR this
uses `CONSUMER_RID`; for staging use the local Ratings relation ID instead.

```sh
juju exec -m "$RATINGS_MODEL" --operator --unit "$RATINGS_LEADER" --wait 30s -- \
  relation-get --app -r "$CONSUMER_RID" database ratings
```

Ask the provider operator to check its own response on the leader with the
provider-side ID. Filter **on the unit** before returning results. For example,
inside an authorized provider hook context with `PG_RID` and `PG_APP` set:

```sh
relation-get --app -r "$PG_RID" --format json - "$PG_APP" |
  python3 -c 'import json, sys; print(sorted(json.load(sys.stdin).keys()))'
```

Correlate [Ratings hook logs](deploy.md#4-inspect-ratings-charm-decisions-in-juju)
with provider events for the same time window. Check in order:

| Observation | Next check |
| --- | --- |
| SAAS only, rejected or suspended connection | Check integration, offer ACL and ingress. Restoring access may not resume a suspended relation; involve the offer admin with the provider-side ID. |
| No local request | Check leadership, `database_request`, frozen name and hook success. `skip_publish` is expected on followers. |
| Local request or response exists but is missing remotely | Recheck the matched IDs, hook completion, relation scope and CMR status. Escalate replication or agent errors to the controller operator. |
| Request arrived but no provider response | Check provider leader logs for deferred or failed provisioning, cluster readiness, writable primary and database/user policy. Juju leader and PostgreSQL primary can differ. Rewriting the same name may not trigger a new request. |
| Response arrived but Ratings waits | Check peer/JWT readiness, `database_data` presence flags, secret grants, revision delivery and backend health. Secret lookup can fail before flags are logged. |
| `database_uri` logged but workload fails | Check `reconcile result`, Pebble and workload logs, then the SQL path below. Building a URI does not test login. |

If needed, an authorized operator can test a referenced secret **in the affected
Ratings unit's hook context** with `secret-get --peek "$SECRET_REF" >/dev/null`.
Keep redirection on the unit, not on the workstation. Check only exit status;
[peek][peek] tests access to the latest revision, not which revision Ratings
read. If initial delivery worked but rotations are missed, check the exact
Juju patch: [3.6.29 fixed missing cross-model secret change notifications][rotation]
introduced in 3.6.11. This does not explain an absent initial request.

A blocked status or deferred event is not a failed hook. Fix the cause
before retrying a failed hook. Removing a relation can stop Ratings, revoke
secret access and replace or delete the SQL user; coordinate with DBaaS first.

## 5. Verify the data plane from Ratings

The [bare workload rock](../ratings_rock/rockcraft.yaml) does not install a
shell or `psql`. Use an approved probe with equivalent DNS, network policy and
egress, not a laptop or an arbitrary debug pod. Check DNS and TCP first. For a
TLS deployment, use the **Ratings relation user**, configured SQL name, first
write endpoint and corresponding CA. In staging this is the PgBouncer endpoint,
not the DBaaS primary or PgBouncer's backend account. Use a protected passfile
or interactive password prompt, never a password in command arguments.

```sh
psql -X -v ON_ERROR_STOP=1 \
  "host=$PG_HOST port=$PG_PORT dbname=$DB_NAME user=$RELATION_USER sslmode=verify-full sslrootcert=$CA_FILE connect_timeout=5" \
  -c 'SELECT current_database(), current_user, pg_is_in_recovery();'
```

Investigate timeouts as network/listener issues, [certificate errors][ssl] as
CA or identity issues, and authentication failures with the provider. Do not
weaken verification or edit DBaaS access rules. A successful login with
`pg_is_in_recovery() = false` does not prove schema privileges. Follow the
[migration and startup checks](database-migrations.md#fresh-database); for an
existing database [review history before rollout](database-migrations.md#existing-lab-or-restored-staging-database).

[stack]: https://github.com/canonical/ubuntu-engineering-terraform-models/blob/main/models/ps7/desktop/k8s-stg-desktop-managed-cluster/ratings/main.tf
[dbaas]: https://github.com/canonical/infrastructure-services/blob/main/services/definitions/storage/dbaas-stg-app-center-rating.yaml
[model]: https://github.com/canonical/infrastructure-services/blob/main/services/definitions/compute/k8s-stg-desktop-managed-cluster.yaml
[access]: https://github.com/canonical/infrastructure-services/blob/main/scripts/infrastructure/templates/stable/terraform/database.tf.j2
[offers]: https://canonical.com/juju/docs/juju-cli/3.6/howto/manage-offers/
[integrate]: https://canonical.com/juju/docs/juju-cli/3.6/reference/juju-cli/list-of-juju-cli-commands/integrate/
[cmr]: https://canonical.com/juju/docs/juju-cli/3.6/reference/relation/
[secrets]: https://canonical.com/juju/docs/juju-cli/3.6/reference/secret/
[show-unit]: https://canonical.com/juju/docs/juju-cli/3.6/reference/juju-cli/list-of-juju-cli-commands/show-unit/
[peek]: https://canonical.com/juju/docs/juju-cli/3.6/reference/hook-command/list-of-hook-commands/secret-get/
[rotation]: https://canonical.com/juju/docs/juju-cli/3.6/releasenotes/juju_3.6.x/#cross-model-secret-change-notifications
[tf]: https://github.com/juju/terraform-provider-juju/blob/v1.5.7/docs/resources/integration.md
[ssl]: https://www.postgresql.org/docs/16/libpq-ssl.html
