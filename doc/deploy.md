# Deploy Ratings to PS7 staging

Use the [Ratings operations stack][stack] in
`canonical/ubuntu-engineering-terraform-models` for staging. The
[local Multipass lab](charming.md) and its `just vm` recipes do not target PS7.
This procedure does not require a PS6 export or a production traffic change.

## 1. Confirm the target and prerequisites

Work from the approved operations ref, under
`models/ps7/desktop/k8s-stg-desktop-managed-cluster/ratings/`. Links to that
repository require access and point to `main`; check the files at the ref you
intend to apply. The stack **looks up** an existing model. It does not create
one or provision a PostgreSQL cluster.

- Confirm access to `jaas-ps7` and the model named
  `k8s-stg-desktop-managed-cluster-ratings` with the owner in `main.tf`.
  Set `RATINGS_MODEL` to its full `controller:owner/model` identifier for the
  commands below. Check the [model and DBaaS definitions](postgresql-cross-model.md#1-verify-identity-endpoints-and-offer-access)
  with the platform owners; a definition is not proof of live access.
- Compare the stack's `versions.tf` with the [module requirements](../terraform/versions.tf).
  The module requires `juju/juju ~> 1.5.7`. A stack requiring `~> 3.6.0`
  cannot resolve that constraint. Stop and agree on a compatible operations
  ref; the Juju provider version is not the Juju controller version.
- Check `providers.tf` and `backend.tf`. Use the approved Vault identity for
  Juju and the Ratings staging S3 state backend with locking. Do not initialize
  a replacement state or put credentials in this checkout. `variables.tf`
  contains Vault AppRole inputs, not release pins.
- Confirm the backend offer, PgBouncer permissions, TLS and backup plan with
  DBaaS. Review [migration history](database-migrations.md) **before** starting
  a new workload against an existing database. Each unit runs migrations on
  startup, not in a separate post-deploy step.

## 2. Verify the Charmhub release

Use the [publication guide](publishing.md) to check or publish a compatible
amd64 `app-center-ratings` charm and `ratings-image` OCI resource. The operator
archive does not contain the rock. No separate GHCR image reference is needed.

**Check the track as well as the revision.** The [edge workflow](../.github/workflows/publish_charm.yaml)
targets `1.46/edge`, while the [staging configuration][main] selects
`latest/edge`. A successful workflow run is not proof that the intended pair
is available on the staging channel. Record the previous and proposed charm
and resource revisions separately.

## 3. Review, apply and verify the staging change

Review these files in the operations checkout:

| File | What to check |
| --- | --- |
| [main.tf][main] | `local.ratings` supplies the charm name, channel and revision. Review the module source `ref` separately; a branch can move. Check the selected charm supports all keys in `config`. |
| [main.tf][main] | `local.db_name` sets `database-name` to `dbaas-stg-app-center-rating` before integration. Ratings uses local PgBouncer in session mode. Only PgBouncer consumes `local.db_offer_url`. |
| [ingress.tf][ingress] | `ratings.staging.ubuntu.com`, shared HAProxy offers, Traefik, ingress-configurator and the certificate relations. |
| [cos.tf][cos] | `ratings:logging` → `otelcol:receive-loki-logs`, with CA and OTLP integrations to the shared aggregator. |

The [application module](../terraform/main.tf) accepts a [charm revision](../terraform/variables.tf),
**not an independent image revision**. Do not add a resource revision
from the CI summary to a `.tfvars` file. For an image-only change, agree how
operations will refresh the resource; a channel change alone may leave the
Terraform plan empty.

Review the plan with operations, including any trusted applications and
replacements. Stop on an unexpected model, state, database change or relation
replacement. Apply through the approved operations process, not by manually
editing Juju-managed pods. Publishing a release does not apply the stack.

Check the actual deployed revisions and relations:

```sh
juju status -m "$RATINGS_MODEL" --relations
juju resources -m "$RATINGS_MODEL" ratings --details
```

Compare the charm revision in status and the `ratings-image` revision in
resources with the release record. Confirm all expected units are active and
idle. Check the [startup logs](database-migrations.md#fresh-database) and
[database handshake](postgresql-cross-model.md#4-verify-the-relation-handshake).

For an **approved staging write test**, run the [smoke client](../dev/grpc_smoke.py)
from this repository's root with `uv`. Set `CA_FILE` to a trusted PEM bundle
for the **public edge certificate**, not Traefik's internal CA or the lab CA.
Omitting `--ca-file` selects plaintext, even on port 443.

```sh
uv run dev/grpc_smoke.py --target ratings.staging.ubuntu.com:443 \
  --ca-file "${CA_FILE:?Set CA_FILE to the trusted edge CA bundle}"
```

The client authenticates a random identity, checks an authenticated database
read and rejection without a token, then attempts to delete the identity.
It does not vote or contact the Snap Store. Complete the remaining
[staging checks](plan.md#staging-acceptance-checklist) before signing off.

## 4. Inspect Ratings charm decisions in Juju

Select a unit from status (replace `0` as needed). To inspect recorded logs
without following the stream:

```sh
juju debug-log -m "$RATINGS_MODEL" --include unit-ratings-0 --level INFO --replay --no-tail
```

In the [charm logs](../src/charm.py), follow `dispatch path=` and `hook event=`
through `database_request`, `database_data`, `ingress decision=` and
`reconcile result=`. Correlate relation IDs **within** a model. Presence flags
show what the charm received, not whether SQL login succeeded. If INFO lines
are absent, check the model's `logging-config`; filtering cannot recover
messages that were never recorded. Keep logs, secrets and connection details
out of public reports.

[stack]: https://github.com/canonical/ubuntu-engineering-terraform-models/tree/main/models/ps7/desktop/k8s-stg-desktop-managed-cluster/ratings
[main]: https://github.com/canonical/ubuntu-engineering-terraform-models/blob/main/models/ps7/desktop/k8s-stg-desktop-managed-cluster/ratings/main.tf
[ingress]: https://github.com/canonical/ubuntu-engineering-terraform-models/blob/main/models/ps7/desktop/k8s-stg-desktop-managed-cluster/ratings/ingress.tf
[cos]: https://github.com/canonical/ubuntu-engineering-terraform-models/blob/main/models/ps7/desktop/k8s-stg-desktop-managed-cluster/ratings/cos.tf
