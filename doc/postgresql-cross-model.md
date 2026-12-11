# Set up a direct cross-model PostgreSQL connection

This procedure covers a new PostgreSQL 16 integration on Juju **3.6**, with a
client charm in one model and Charmed PostgreSQL in another. Start with a
same-controller setup; check the additional requirements below if using separate
controllers or mixing machine and Kubernetes models. Ratings is the example
client. Substitute the actual application, endpoint, models and database name
for your deployment.

## 1. Verify identity, endpoints and offer access

- [ ] If `postgresql` is already deployed in the provider model, keep it there.
  Wait for it to have a writable primary. You do **not** deploy `postgresql-k8s`
  in the consumer model. In that model, use a Kubernetes-deployable charm whose
  `requires` endpoint uses the `postgresql_client` interface:
  - **Run Ratings:** use `app-center-ratings`. Its endpoint is `ratings:database`
    (assuming the application is named `ratings`). It requests credentials and
    uses them in the Ratings workload. [Ratings metadata](../charmcraft.yaml).
  - **Test relation provisioning or request credentials for a separate client:**
    use Canonical's `data-integrator`. Its endpoint is
    `data-integrator:postgresql`. Configure its `database-name` before relating.
    It requests credentials; it is not a SQL proxy or a substitute for testing
    connectivity from the actual application. [Data Integrator endpoints and config](https://charmhub.io/data-integrator/integrations).
- [ ] If starting without a provider, deploy `postgresql` in a machine model or
  `postgresql-k8s` in a Kubernetes model. Follow the PostgreSQL instructions for
  storage, cloud credentials and charm-specific trust. [PostgreSQL integration guide][pg-integrate].
- [ ] Confirm the controller/model identities, model owners, effective Juju
  login (`juju whoami`), Juju patch level on the controller/agents, and the
  deployed provider charm/channel/revision. Use
  `juju status --format yaml` in both models and `juju show-application` for the
  actual provider. The identity that integrates needs **write** (or admin) in
  the consumer model and **consume** (or admin) **on the offer**. Offer `read`
  only allows discovery; offer admin manages grants and connections. Access to
  the provider model is not required to consume an offer, but provider-side
  diagnostics may require its operator. Neither cloud credentials nor `juju
  trust` substitutes for offer access. Check using the identity that made the
  connection, not just a different admin account. [Juju user access][users],
  [offer workflow][offers], [application API][app-api].
- [ ] Confirm that Ratings `database` **requires** `postgresql_client` and the
  offered `database` **provides** it. Do not select a legacy `db`/`db-admin`
  (`pgsql`) endpoint, a certificate endpoint, or a pooler offer. The offer name,
  provider application name, and consumer-side SAAS alias need not match. Check
  `show-offer` for endpoints/roles, and `show-application` for endpoint bindings.
  [PostgreSQL 16 integration guide][pg-integrate], [machine metadata][pg-meta],
  [Juju offer workflow][offers], [Ratings metadata](../charmcraft.yaml).
- [ ] Check the networking requirements in section 2 before running the setup
  commands. Configure the intended database name **before** relating. Ratings accepts one
  `database` relation and rejects changing `database-name` while related.
  [CLI `offer`][offer-cli], [CLI `grant`][grant], [CLI `consume`][consume],
  [CLI `integrate`][integrate], [Ratings request/configuration code][ratings].

```sh
# Set these to verified values before use:
# CTRL is the controller name; PG_MODEL and RATINGS_MODEL are model selectors
# PG_MODEL_PATH is <provider-model-owner>/<provider-model-name> for `juju offer`
# PG_APP, OFFER_NAME, CONSUMER_USER, PG_SAAS and DB_NAME are the approved values
# OFFER_PATH is <provider-model-owner>/<provider-model-name>.<offer-name>
# OFFER_URL is the controller-qualified form: <controller>:<owner>/<model>.<offer>

# Provider operator only, if the offer or grant is missing:
juju offer -c "$CTRL" "$PG_MODEL_PATH.$PG_APP:database" "$OFFER_NAME"
juju grant -c "$CTRL" "$CONSUMER_USER" consume "$OFFER_PATH"

# Verify with the consuming identity:
juju show-offer "$OFFER_URL" --format yaml
juju find-offers --interface postgresql_client "$CTRL:"

# New consumer integration only:
juju config -m "$RATINGS_MODEL" ratings database-name="$DB_NAME"
juju consume -m "$RATINGS_MODEL" "$OFFER_URL" "$PG_SAAS"
juju integrate -m "$RATINGS_MODEL" ratings:database "$PG_SAAS:database"
# If required, append --via "$EGRESS_CIDRS" to the integrate command; see below.
```

`consume` alone creates a SAAS proxy, not a database request. The alternative
is one `juju integrate -m "$RATINGS_MODEL" ratings:database
"$OFFER_URL:database"` command, which implicitly consumes the offer. A grant
revocation can suspend existing connections; after restoring the grant, the
provider offer admin resumes each affected relation with `juju resume-relation
-m "$PG_MODEL" "$PG_RID"`, using the **provider-side** ID. Inspect the reason
before resuming. [Manage offers][offers], [resume CLI][resume].

### Terraform alternative

Use Terraform to create the integration instead of also running the CLI
`consume` and `integrate` commands. With Juju provider `1.5.7`, the local
`application` block names Ratings and its `database` endpoint. The remote block
uses the offer URL, not `name = "postgresql"`. The provider rejects `name` with
`offer_url`, but its implementation supports an explicit `endpoint` with
`offer_url` despite conflicting text in the generated schema documentation.
`offering_controller` is for a separate controller, not a different model on
the same controller. [Provider schema and implementation][tf-integration].

```hcl
resource "juju_integration" "ratings_database" {
  model_uuid = data.juju_model.service_model.uuid

  application {
    name     = module.ratings.application.name
    endpoint = module.ratings.requires.database
  }

  application {
    offer_url = var.postgresql_offer_url
    endpoint  = "database"
  }
}
```

Set `var.postgresql_offer_url` to the approved `<owner>/<model>.<offer>` URL
and ensure the Terraform identity has the access described above. Set `via`
if the offer requires explicit egress CIDRs. Run `terraform validate`, review
`terraform plan` for the expected integration and endpoints, then apply the
reviewed plan. [Terraform integration docs][tf-docs].

## 2. Check the control plane and SQL network separately

- [ ] **Relation path:** Juju agents/controllers exchange relation data. On the
  same controller there is no second controller API to make reachable; do not
  treat bootstrap flags as a fix for same-controller SQL reachability. With
  **different controllers**, use the offering controller prefix, verify client
  identity/access there and controller-to-controller API reachability and trust.
  Juju documents `--controller-external-ips` / `--controller-external-name` for
  non-flat controller networking; these are bootstrap-time/read-only settings,
  not `--via` alternatives. Check the exact 3.6 patch: for example, **3.6.29**
  fixes missing CMR `secret-changed` notifications for new revisions (a
  regression introduced in 3.6.11), not a diagnosis of wholly absent first-time
  provider fields. [CMR reference][cmr], [consume CLI][consume],
  [Juju 3.6 release notes][juju-release].
- [ ] **SQL path:** the Ratings workload must reach the **advertised write
  `endpoints` host:port**, ordinarily a machine PostgreSQL primary address on
  `5432/tcp`; Juju is not a SQL proxy. Verify routing and return traffic, DNS if
  applicable, Kubernetes egress policy and source NAT, cloud/provider firewall
  and host listener, and PostgreSQL host-based authentication. Ensure a new
  primary would also be reachable and certificate-valid after failover; do not
  hardcode the current unit, Juju leader, or `read-only-endpoints`. Inspect
  machine-side `database` binding/address selection (`juju show-application`,
  `juju spaces` where supported, and `network-get` below); changing a space is
  not a substitute for a route. The machine source derives the write address
  from the primary unit, whereas the K8s implementation uses a primary Service.
  [Juju CMR][cmr], [spaces][spaces], [PostgreSQL 16 machine source][pg-hotfix],
  [PostgreSQL 16 shared implementation][pg-kernel].
- [ ] **NAT and `--via`:** supply the actual source CIDRs the provider sees
  (comma-separated, `/32` for a single IPv4 address) at `juju integrate` time
  when needed. Do not assume the pod CIDR is the source. `--via` requests
  provider-side firewall ingress from those subnets; it does not configure NAT,
  add routes, change the endpoint address, or make a PostgreSQL listener or
  `pg_hba.conf` accept the traffic. `juju model-config -m "$RATINGS_MODEL"
  egress-subnets` shows the consumer model default for CMRs. The provider
  checks `juju firewall-rules -m "$PG_MODEL"`, including the
  `juju-application-offer` whitelist, and `juju offers -m "$PG_MODEL"
  "$OFFER_NAME"` for the connection's ingress subnets/status. A request outside
  the whitelist can put the relation in error; a whitelist change applies to
  subsequently created relations, not existing ones. Do not widen it or recreate
  the relation without the provider operator. [Juju firewall workflow][offers],
  [`integrate --via`][integrate], [network-get][network-get].
- [ ] **Deployment distinctions:** provider VM diagnostics use the machine
  charm, snap and Patroni, not `postgresql-k8s` Pods/Services/Pebble. The
  PostgreSQL 16 docs direct cross-hybrid/cross-controller Juju cases to the Data
  team for deployment-specific options; the separate external-client VIP
  recipes use PgBouncer and are not this direct CMR. The local Ratings lab
  relates `ratings:database` to `postgresql:database` in the same model (the
  app is named `postgresql`, but its charm is `postgresql-k8s`): no offer,
  consume grant, SAAS proxy or `--via`. Lab success tests the
  interface, not the DBaaS CMR, machine routing or DBaaS TLS. A lab intended to
  prove CMR should use two models, an actual offer and suitable network/TLS.
  [PostgreSQL external access][pg-external], [machine/K8s integration][pg-integrate],
  [Juju same-model relations][relations], [local lab](charming.md).

## 3. Know what should be published and when

1. Juju creates relation databags; `database-relation-created` does not mean
   remote data is present. For each remote unit, `relation-joined` precedes its
   first `relation-changed`. Ratings' leader sends `database` and
   `requested-secrets` in its **application** bag. A `decision=publish` log
   precedes the write in Ratings, and Juju synchronizes data at successful hook
   completion; the log does not prove a commit or remote delivery. Juju copies
   app and unit bags separately; seeing `private-address` is not proof of a
   database response. [Juju hooks][hooks], [relation databags][cmr], [Ratings][ratings].
2. On the provider leader the sampled Data Platform library emits
   `database_requested` when `database` is **added**, not every time the same
   name is written. The machine handler defers if the cluster is not
   initialized, local Patroni is not started, or no primary endpoint is known.
   The newer shared implementation can also defer with `Not all units have
   synced configuration`. It provisions the database and relation user, then
   publishes credentials, version, database name and write/read-only endpoints
   plus TLS metadata as applicable. Provisioning errors can leave all or some
   fields missing; look for the provider's blocked status, e.g. `Failed to
   initialize database relation` or `Failed to initialize relation database`,
   or a more specific DB/user error. Juju application leader and Patroni
   primary are different roles. These details are from a 16/stable hotfix
   source snapshot and the `v16/1.425.0` machine wrapper's pinned shared
   implementation, **not** a claim about the deployed DBaaS revision. Match the
   deployed revision before relying on exact status or event behavior.
   [Older machine handler][pg-hotfix], [newer machine wrapper][pg-wrapper],
   [pinned dependency][pg-pin], [shared source archive][pg-kernel]
   (`events/database.py`, `managers/database.py`, vendored `data_interfaces.py`).
3. The consumer library interprets credentials or references on
   `relation-changed` (for example, `database_created` / `endpoints_changed`);
   that event does not constitute an SQL login test. With negotiated Juju
   secrets, `secret-user` / `secret-tls` are references in the app bag rather
   than plaintext `username` / `password` or `tls` / `tls-ca`. The provider
   grants access to the related application; the observer resolves the secret
   through Juju. Depending on versions/negotiation some fields can be inline.
   **`endpoints` and `database` are ordinary app data** in the sampled code;
   secrets alone do not explain their absence. Offer ACLs, charm-secret grants,
   and PostgreSQL login are separate. No manual `grant-secret`, admin DB role,
   or Ratings JWT rotation is part of the normal database handshake.
   [Juju secret reference][secrets], [provider library source][pg-lib],
   [shared source archive][pg-kernel], [Ratings accessor][ratings].
4. PostgreSQL client TLS is provider-managed. For the machine charm the 16
   guide uses `postgresql:client-certificates`; K8s uses
   `postgresql-k8s:certificates`. Those are provider-side certificate relations,
   not a second relation for Ratings. Confirm the published `tls` flag and
   usable `tls-ca`, and that the certificate is valid for the **exact host/IP**
   in the write endpoint. Ratings normalizes the flag case, requires a CA when
   `true`, and uses `sslmode=verify-full` with the supplied CA; `false` or absent
   selects `disable` in current code. Do not interpret absence as approved
   plaintext or weaken verification to work around a bad SAN or CA. Controller
   API TLS and Ratings ingress TLS are independent of DB TLS.
   [PostgreSQL 16 TLS guide][pg-tls], [PostgreSQL 16 client TLS source][pg-ssl],
   [Ratings URI builder][ratings].

## 4. Verify the relation handshake

Run these only in the authorized environment. `PG_LEADER` and `RATINGS_LEADER`
are **actual unit names** from status (not assumed `/0`). `PG_RID` is the
provider-model ID for the same connection: match the offer, consuming model
UUID, and endpoints using `juju offers --format yaml` and provider status.
Set `CONSUMER_RID` to the ID returned by `relation-ids database` on the Ratings
unit. Do not assume the IDs match across models or infer the SQL role from the
consumer-side ID.
The provider can see a `remote-…` application name; Ratings sees its local
SAAS alias. Capture timestamps, revisions, connection state and field
**presence**, not credentials, raw bags, URIs or secret contents.
[Manage offers][offers], [CMR naming and IDs][cmr], [Juju `show-unit`][show-unit].

```sh
juju status -m "$RATINGS_MODEL" --relations
juju status -m "$PG_MODEL" --relations
juju offers -m "$PG_MODEL" "$OFFER_NAME" --format yaml

# show-unit application-data is the REMOTE app's bag from that model's view.
# Print only keys. Use $PG_RID to narrow the second result after mapping it.
juju show-unit -m "$RATINGS_MODEL" "$RATINGS_LEADER" --endpoint database --format json |
  jq --argjson id "$CONSUMER_RID" '[.[]."relation-info"[]? | select(."relation-id" == $id) |
    {id: ."relation-id", cmr: ."cross-model", remote_keys: ((."application-data" // {}) | keys)}]'
juju show-unit -m "$PG_MODEL" "$PG_LEADER" --endpoint database --format json |
  jq --argjson id "$PG_RID" '[.[]."relation-info"[]? | select(."relation-id" == $id) |
    {id: ."relation-id", cmr: ."cross-model", remote_keys: ((."application-data" // {}) | keys)}]'

juju debug-log -m "$RATINGS_MODEL" --include ratings --utc --limit 300
juju debug-log -m "$PG_MODEL" --include "$PG_LEADER" --utc --limit 300
juju debug-log -m "$PG_MODEL" --include-label cmr --utc --limit 300
```

`show-unit` is not a view of the selected unit's **own app** bag. To distinguish
an unpublished bag from a CMR delivery problem, an authorized model admin can
read that app's own bag from its leader with `juju exec` in hook context. Use
`--operator` on K8s and an explicit app name and relation ID; the commands below
only print a requested database name or response key names. Keep raw relation
JSON and log output restricted; CMR logs may also require controller operator
help if model logs do not show the failure. [Juju `show-unit` API source][app-api],
[`relation-get` source][relation-get], [exec CLI][exec], [debug-log CLI][debug-log].

```sh
juju exec -m "$RATINGS_MODEL" --operator --unit ratings/leader --wait 30s -- \
  relation-get --app -r "$CONSUMER_RID" database ratings
# Filter on the unit so the Juju exec task never returns raw bag values.
juju exec -m "$PG_MODEL" --unit "$PG_APP/leader" --wait 30s -- \
  python3 -c 'import json, subprocess, sys; print(json.dumps(sorted(json.loads(subprocess.check_output(["relation-get", "--app", "-r", sys.argv[1], "--format", "json", "-", sys.argv[2]])))))' \
  "$PG_RID" "$PG_APP"
# Provider-side binding diagnostics in the relation's context:
juju exec -m "$PG_MODEL" --unit "$PG_LEADER" --wait 30s -- \
  network-get -r "$PG_RID" database
```

| Observation | Next check |
| --- | --- |
| SAAS only, missing/mismatched connection, suspended or ingress rejected | Check exact offer URL/interface, consuming identity and grant, relation status message, provider connection status and accepted ingress CIDRs. A subsequent ACL grant alone does not resume a suspension. |
| No `database` in Ratings' own bag | Check current Ratings leader, valid/frozen `database-name`, and whether the hook containing the publish log completed successfully. A missing value is not an SQL connectivity result. |
| Ratings' own request exists but the provider's **remote** app bag lacks it | Check provider-side matching ID, remote units in scope (`show-unit`), agent errors, suspended/failed CMR, and CMR logs on both models; escalate request-delivery evidence. |
| Provider sees the request, but its **own** response is absent | Check provider leader's `database-relation-changed` and deferred/failed provisioning: cluster initialized, Patroni member started, current primary, peer configuration convergence if applicable, and database/user/extension or provider-policy errors. Ask the provider operator to correlate the first request with PostgreSQL/Patroni logs. Rewriting the same `database` value is not a reliable retrigger. |
| Provider has response keys but Ratings' remote bag lacks them | Compare the same connection and time window; check provider hook completion, relation scope/suspension and CMR replication. If plaintext keys are absent but `secret-user` exists, treat that as negotiated credentials, not as a missing publication. |
| Ratings sees `database`, `endpoints` and secret references, but `database_data` still reports missing values | Inspect Ratings hook/library errors, secret reference/grant delivery, secret backend health and versions on both sides. Validate resolution in the observing unit's hook context, not with an admin's `show-secret` result. See the probe below. |
| Ratings has credentials and endpoint, but startup fails | Test the actual workload network path, TLS, authentication, database and migration permissions in that order. This is downstream of relation publication. |

If secret access is suspect, an authorized model admin can substitute the exact
`secret-user` or `secret-tls` reference seen by Ratings as `SECRET_REF` and run
this from the Ratings unit that reported the failure. `--peek` tests access to
latest content without explicitly advancing the tracked revision. The probe
suppresses secret content **on the unit**; use the task exit/error, not the
contents, as evidence. A successful peek does not show which revision the
charm normally reads. [Juju `secret-get`][secret-get], [exec CLI][exec].

```sh
juju exec -m "$RATINGS_MODEL" --operator --unit "$RATINGS_LEADER" --wait 30s -- \
  sh -c 'secret-get --peek "$1" >/dev/null && printf "%s\n" "secret readable"' sh "$SECRET_REF"
```

For provider readiness, use `juju actions -m "$PG_MODEL" "$PG_APP"` to
confirm `get-primary`, then `juju run -m "$PG_MODEL" "$PG_APP/leader"
get-primary` if available. With provider approval, machine-side read-only checks
include `snap services charmed-postgresql` and `sudo patronictl -c
/var/snap/charmed-postgresql/current/etc/patroni/patroni.yaml topology`; compare
with the machine snap's PostgreSQL and Patroni logs. If a unit is in a **failed
hook** state, fix the cause before using `juju resolved -m <model> <unit>` to
retry that hook. A deferred event or a charm `blocked` status is not necessarily
an errored hook. Removing/recreating may revoke secret access and delete or
replace the relation user; do not use it as a first diagnostic, and plan any
retry that requires a new relation with the DBaaS operator.
[Machine actions][pg-actions], [PostgreSQL troubleshooting][pg-troubleshoot],
[Patroni CLI][pg-cli], [resolved CLI][resolved], [charm cleanup][pg-hotfix].

## 5. Verify the data plane from Ratings

Use `juju ssh -m "$RATINGS_MODEL" --container ratings "$RATINGS_LEADER"`
if authorized, or an approved probe with the same workload network policies
and egress. A laptop, provider VM or arbitrary debug pod is not an equivalent
vantage point. Check the advertised host's DNS (if applicable), TCP to the
advertised port, then PostgreSQL STARTTLS/certificate and an actual SQL login
as the **relation user**, not `operator` or a superuser. For a TLS deployment,
use the relation CA and `psql` with `sslmode=verify-full`, using a protected
passfile or an interactive password prompt, not a password-bearing URI in a
command or transcript. For example, from the verified network path:

```sh
psql "host=$PG_HOST port=$PG_PORT dbname=$DB_NAME user=$RELATION_USER sslmode=verify-full sslrootcert=$CA_FILE connect_timeout=5" \
  -X -v ON_ERROR_STOP=1 -c 'SELECT current_database(), current_user, pg_is_in_recovery();'
```

A timeout suggests routing, ingress/egress or a listener problem; a certificate
error is a TLS/identity problem; `no pg_hba.conf entry` or password rejection
requires provider-side authentication checks. Successful login to the correct
DB with `pg_is_in_recovery() = false` still does not prove the role has the
necessary schema/migration privileges. Confirm Ratings startup and migration
logs, then its readiness and a normal application smoke test. Do not bypass
SQLx migration checks or edit DBaaS access rules by hand.
[Juju K8s SSH][ssh], [PostgreSQL 16 TLS diagnostics][pg-tls],
[PostgreSQL 16 client TLS source][pg-ssl], [Ratings migration notes](database-migrations.md).

[users]: https://documentation.ubuntu.com/juju/3.6/reference/user/
[offers]: https://documentation.ubuntu.com/juju/3.6/howto/manage-offers/
[relations]: https://documentation.ubuntu.com/juju/3.6/howto/manage-relations/
[cmr]: https://documentation.ubuntu.com/juju/3.6/reference/relation/#cross-model-relation
[hooks]: https://documentation.ubuntu.com/juju/3.6/reference/hook/
[secrets]: https://documentation.ubuntu.com/juju/3.6/reference/secret/
[spaces]: https://documentation.ubuntu.com/juju/3.6/reference/space/
[offer-cli]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/offer/
[grant]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/grant/
[consume]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/consume/
[integrate]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/integrate/
[resume]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/resume-relation/
[show-unit]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/show-unit/
[exec]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/exec/
[debug-log]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/debug-log/
[resolved]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/resolved/
[ssh]: https://documentation.ubuntu.com/juju/3.6/reference/juju-cli/list-of-juju-cli-commands/ssh/
[network-get]: https://documentation.ubuntu.com/juju/3.6/reference/hook-command/list-of-hook-commands/network-get/
[secret-get]: https://documentation.ubuntu.com/juju/3.6/reference/hook-command/list-of-hook-commands/secret-get/
[relation-get]: https://github.com/juju/juju/blob/3.6/internal/worker/uniter/runner/jujuc/relation-get.go
[app-api]: https://github.com/juju/juju/blob/3.6/apiserver/facades/client/application/application.go
[juju-release]: https://documentation.ubuntu.com/juju/3.6/releasenotes/juju_3.6.x/#cross-model-secret-change-notifications
[pg-integrate]: https://canonical.com/data/postgresql/docs/16/how-to/integrate/
[pg-external]: https://canonical.com/data/postgresql/docs/16/how-to/network-and-encryption/external-network-access/
[pg-tls]: https://canonical.com/data/postgresql/docs/16/how-to/network-and-encryption/enable-tls/
[pg-troubleshoot]: https://canonical.com/data/postgresql/docs/16/how-to/troubleshooting/overview/
[pg-cli]: https://canonical.com/data/postgresql/docs/16/how-to/troubleshooting/cli-helpers/
[pg-meta]: https://github.com/canonical/postgresql-operator/blob/v16/1.425.0/metadata.yaml
[pg-actions]: https://github.com/canonical/postgresql-operator/blob/v16/1.425.0/actions.yaml
[pg-hotfix]: https://github.com/canonical/postgresql-operator/blob/606c7a610420bc1cf8f9faff9d3dee6dfba392e3/src/relations/postgresql_provider.py
[pg-lib]: https://github.com/canonical/postgresql-operator/blob/606c7a610420bc1cf8f9faff9d3dee6dfba392e3/lib/charms/data_platform_libs/v0/data_interfaces.py
[pg-wrapper]: https://github.com/canonical/postgresql-operator/blob/v16/1.425.0/src/charm.py
[pg-pin]: https://github.com/canonical/postgresql-operator/blob/v16/1.425.0/pyproject.toml
[pg-kernel]: https://files.pythonhosted.org/packages/a4/e4/607be24f9bf39d29abb63e26020ae01dcbe53ad204ce5ea4cd117dbf9fa8/postgresql_charms_single_kernel-16.3.30.tar.gz
[pg-ssl]: https://github.com/postgres/postgres/blob/REL_16_STABLE/doc/src/sgml/libpq.sgml
[ratings]: ../src/charm.py
[tf-integration]: https://github.com/juju/terraform-provider-juju/blob/v1.5.7/internal/provider/resource_integration.go
[tf-docs]: https://github.com/juju/terraform-provider-juju/blob/v1.5.7/docs/resources/integration.md
