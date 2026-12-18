# Ratings Terraform module

This directory follows the [MediaWiki charm module layout](https://github.com/canonical/mediawiki-k8s-operator/tree/main/terraform).
It deploys **only the Ratings Kubernetes sidecar application** into an existing
Juju model. PostgreSQL/DBaaS, PgBouncer, ingress, COS collectors, model lookup,
provider credentials and remote state belong to the consuming operations stack.
It does not publish a charm or rock, deploy those platform services, or manage
Ratings' application-owned JWT secret.

## Structure

- [main.tf](main.tf): the `juju_application.ratings` resource.
- [variables.tf](variables.tf): model UUID, application/charm name, channel,
  charm revision, units, constraints and charm config.
- [outputs.tf](outputs.tf): `application` (the provider's application object) and
  `requires` (relation endpoint names from [charmcraft.yaml](../charmcraft.yaml)).
- [versions.tf](versions.tf): Terraform >= 1.7 and the `juju/juju` provider
  `~> 1.5.7`. Check the consuming stack's constraints separately. The provider
  version is not the Juju controller version.
- [tests/module.tftest.hcl](tests/module.tftest.hcl): plan-only mock tests.

## Use in a higher-level stack

```hcl
module "ratings" {
  source = "git::https://github.com/ubuntu/app-center-ratings//terraform?depth=1"

  model_uuid = data.juju_model.service_model.uuid
  app_name   = "ratings"
  channel    = var.ratings_charm_channel
  revision   = var.ratings_charm_revision
  units      = 1

  config = {
    database-name = var.database_name
  }
}

resource "juju_integration" "ratings_database" {
  model_uuid = data.juju_model.service_model.uuid

  application {
    name     = module.ratings.application.name
    endpoint = module.ratings.requires.database
  }

  application {
    name     = juju_application.pgbouncer.name
    endpoint = "database"
  }
}
```

This example assumes an existing model lookup and PgBouncer application.
The Git source without `ref` follows the default branch. Review the module ref
separately from the charm revision. For [PS7 staging](../doc/deploy.md), use
the approved operations stack, not this example. The stack sets `database-name`
to `dbaas-stg-app-center-rating` before relating Ratings to PgBouncer in
**session** mode. Only PgBouncer consumes the DBaaS offer. A [direct cross-model
relation](../doc/postgresql-cross-model.md#terraform-alternative) is an alternative,
not an additional staging integration.

### Inputs

| Input | Default | Purpose |
| --- | --- | --- |
| `model_uuid` | required | Existing Juju Kubernetes model UUID |
| `app_name` | `ratings` | Application name, independent of the charm name |
| `charm_name` | `app-center-ratings` | Name declared by the sidecar; override for a verified compatible published charm |
| `channel` | required | Approved `track/risk` or `track/risk/branch` |
| `revision` | required | Non-negative integer Charmhub charm revision |

| `units` | `1` | Positive integer unit count |
| `constraints` | `arch=amd64` | Juju application constraints |
| `config` | `{}` | Charm configuration passed through unchanged |

The defaults for `charm_name`, base `ubuntu@24.04` and amd64 constraints match the
source charm/rock, **not a claim that a compatible revision is already published**.
The module sets the **charm revision only**. There is no `image_revision` input
or active `resources` map. [Publish and verify the charm/resource pair](../doc/publishing.md#4-release-an-explicit-charmresource-pair)
on the intended track. The two revisions have independent numbering. For an
image-only change, agree on a refresh plan with operations: changing the
released association alone may produce no Terraform change. [Verify both deployed
revisions](../doc/deploy.md#3-review-apply-and-verify-the-staging-change) in Juju.

Supported charm configuration includes `database-name`, `snap-store-url`,
`rust-log`, `rust-backtrace` (as `"true"` or `"false"`), and `external-hostname`.
Configuration defaults belong to the charm;
this module does not inject the staging SQL database or hostname. An empty
`config` leaves those defaults in effect (including database name `ratings`).
Set the approved [database name before relating](../doc/database-migrations.md);
changing it while related blocks and stops the workload. Do not put
backend credentials or JWT keys in config; the database relation and charm-owned
Juju secret provide them. There is no expose block and no blanket Juju trust.

### Outputs and integrations

- `application`: the complete Juju application object, including `name`,
  `model_uuid` and `id` for consumers.
- `requires.database`: `database` (`postgresql_client`, at most one relation).
- `requires.logging`: `logging` (`loki_push_api`, optional).
- `requires.traefik_route`: `traefik-route` (`traefik_route`, optional, at most one
  relation). Configure `external-hostname` and use a compatible ingress charm
  for native gRPC; this is not a conventional path-prefixed ingress endpoint.

There are no `provides` outputs: the charm declares none. The `ratings-peers`
endpoint is internal, not an externally required integration.

## Existing Terraform state

When replacing a root application resource, the **consuming root** must retain:

```hcl
moved {
  from = juju_application.ratings
  to   = module.ratings.juju_application.ratings
}
```

Keep application name, model, channel, charm revision, config and constraints unchanged
during the address migration. The move itself is not a destroy/redeploy, but a
separately reviewed real plan is still required to confirm the existing state's
addresses and provider behavior. Do not remove the block until all affected
states have migrated; fresh installations have no old address to move.

Terraform `replace_triggered_by` requires a managed-resource address; a module
output cannot be used directly. The staging consumer tracks `application.id`
with a `terraform_data` resource and references its `output` attribute. This
adds a state-only identity bridge without adding workload resources or tying
relation replacement to every config/charm/resource update.

**First extraction plan with existing state:** for an address-only refactor, the
expected actions are an application address move with no application replacement,
creation of the bridge, and no relation replacements solely because of that
creation. `replace_triggered_by` reacts to updates or replacements of its trigger;
a create-only trigger is not eligible. Referencing `.output` also requires an
attribute change on an eligible action. The bridge's initially unknown output
therefore should not, by itself, replace existing relations. This is a review of
Terraform lifecycle semantics, **not an executed existing-state plan**.

**Bootstrap limitation:** the first plan has no previous application identity in
the bridge's state. If Ratings is also replaced in that plan, the bridge is still
being created rather than updated, so it does not itself propagate the application
replacement to existing relations. Keep the extraction separate from application
replacement and review the application and every existing relation's planned
actions before any approved apply. The plan-only mock tests start without
existing resource state and do not exercise this bootstrap case.

Once the bridge is recorded in state, changes to its planned output can trigger
relation replacements. It tracks ID/output changes, not every replacement action
of the encapsulated Juju resource: a same-name recreation with a known, unchanged
ID/output need not be propagated. Review replacement plans carefully; mocks
cannot verify live-controller identity or existing-state migration.

## Offline validation

From `terraform/`, with Terraform and an **existing** Juju provider mirror
available, substitute its path below:

```sh
terraform init -backend=false -input=false -plugin-dir=/absolute/path/to/provider-cache
terraform fmt -check -recursive
terraform validate
terraform test
```

The [mock tests](tests/module.tftest.hcl) use `command = plan`, not a live Juju
controller. Some cases still reference the removed `image_revision` input and
expect an explicit `ratings-image` resource pin. These cases do not match the
current module contract. Do not add that input to the consuming stack.

A mock plan cannot verify a live deployment or an existing-state migration.
Use the [staging acceptance checklist](../doc/plan.md#staging-acceptance-checklist)
after an approved deployment.
