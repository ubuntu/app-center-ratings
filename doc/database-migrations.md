# Database names and the initial migration

Set the [charm's `database-name`](../charmcraft.yaml) **before relating**
`ratings:database`. The lab default is `ratings`; the [PS7 staging stack](postgresql-cross-model.md#1-verify-identity-endpoints-and-offer-access)
requests **`dbaas-stg-app-center-rating`** through PgBouncer. This is the SQL
name, not an offer URL. Changing it while related blocks and stops Ratings;
restore the previous value and plan any move separately. Do not rename the
managed database or grant the application superuser privileges.

The [charm](../src/charm.py) builds `APP_POSTGRES_URI` from the configured name
and relation data. On each process start, [`check_db_conn()`](../ratings_rock/src/main.rs)
[initializes the pool, runs SQLx migrations and pings PostgreSQL](../ratings_rock/src/db/mod.rs)
before the gRPC listener opens. SQLx 0.8.6 serializes concurrent migrations with
PostgreSQL session advisory locks; there is no charm migration leader or
separate Job. **Use session pooling** with PgBouncer, not transaction or
statement pooling, to preserve those locks and prepared statements.

`sqlx::migrate!("sql/migrations")` embeds the [SQL files](../ratings_rock/sql/migrations/)
relative to the Rust crate. For SQL changes, rebuild the binary and
[workload rock](../ratings_rock/rockcraft.yaml) from `ratings_rock/`. Repacking
only the charm or replacing SQL files in a container does not update the binary.
The current [Terraform module](../terraform/main.tf) selects a charm revision,
not an independent image revision. Verify the associated `ratings-image` resource
contains the reviewed migrations before rollout.

## Fresh database

Let SQLx initialize an empty schema. **Do not insert or edit migration records.**
The provider owns database creation and `CONNECT`; the **Ratings relation user**
needs access to the intended schema and permission to create and use the
migration table, application tables, sequences and indexes. Do not test as
PgBouncer's privileged backend account.

Verify initial startup and a second startup through the intended connection path.
At INFO level, look for `DB pool connected`, `Running DB migrations`,
`DB migrations checked` and `starting server`, in order. Check TCP readiness
and an authenticated, database-backed gRPC request; a listening port alone does
not establish continued database health.

## Existing lab or restored staging database

SQLx validates applied migrations against the embedded SQL, including comments.
The [initial up migration](../ratings_rock/sql/migrations/20230829085908_ratings_init.up.sql)
previously granted `CONNECT` on a hardcoded `ratings` database. Removing that
grant and obsolete setup comments changed its SHA-384 checksum, not the table,
sequence or index definitions. The [down migration](../ratings_rock/sql/migrations/20230829085908_ratings_init.down.sql)
no longer revokes `CONNECT`. A later migration cannot fix an earlier failure;
do not run the destructive down script to repair metadata.

**Version `20230829085908`, up migration only:**

| Version of the SQL file | SHA-384 / SQLx checksum (hex) |
| --- | --- |
| Before removal of obsolete database setup | `a037200236f555d3f84b4e6660f577b62d13b1722759e92d6f2425691f6ce2c3579586a3dcd6785e0f84fd8e01d08d6b` |
| After removal | `a4edb898bdd26c184dcf0595a379c4e1557c588b1789e236bfaa900032d5f104d572f0556985da78895a9b45a8079ac2` |

Before rollout, confirm the approved environment and cluster independently of
the database name. Inspect the schema and **all** migration records using an
approved `psql` connection with the same schema search path as Ratings:

```sql
SELECT current_database(), current_user, current_schema(), current_schemas(false);
SELECT version, description, success, encode(checksum, 'hex') AS checksum
FROM _sqlx_migrations
ORDER BY version;
```

- **Current checksum and matching history:** no reconciliation needed.
- **Missing history on a populated schema, failed migrations, unknown checksums
  or schema differences:** stop. A PS6 restore without matching records needs a
  separately reviewed baseline. Never mark migrations applied just because
  tables exist.
- **Successful initial row with exactly the old checksum, otherwise consistent:**
  review and obtain explicit approval to reconcile **only that row**. Neither
  the charm nor the service repairs checksums automatically.

**Optional operator-run reconciliation for staging only.** Never run this on
the PS6 export source or production. Agree a maintenance window and rollback
plan, take a recoverable database backup and ensure all Ratings instances,
SQLx CLI sessions and other migrators are stopped and cannot restart. Recheck
identity, schema and history in the maintenance session. The database-name
guard alone cannot identify the cluster. The transaction takes an exclusive
lock and leaves an already-current checksum unchanged.

```sql
\set ON_ERROR_STOP on
BEGIN;
SET LOCAL lock_timeout = '5s';
DO $$
DECLARE
    recorded_checksum bytea;
    recorded_success boolean;
    old_checksum constant bytea := decode(
        'a037200236f555d3f84b4e6660f577b62d13b1722759e92d6f2425691f6ce2c3579586a3dcd6785e0f84fd8e01d08d6b', 'hex');
    new_checksum constant bytea := decode(
        'a4edb898bdd26c184dcf0595a379c4e1557c588b1789e236bfaa900032d5f104d572f0556985da78895a9b45a8079ac2', 'hex');
BEGIN
    IF current_database() <> 'dbaas-stg-app-center-rating' THEN
        RAISE EXCEPTION 'Refusing checksum reconciliation outside the staging database';
    END IF;

    LOCK TABLE _sqlx_migrations IN ACCESS EXCLUSIVE MODE;
    SELECT checksum, success INTO recorded_checksum, recorded_success
    FROM _sqlx_migrations WHERE version = 20230829085908;

    IF NOT FOUND THEN
        RAISE EXCEPTION 'No initial migration record; investigate baseline or use fresh-database setup';
    END IF;
    IF recorded_success IS DISTINCT FROM true
       OR recorded_checksum IS NULL
       OR recorded_checksum NOT IN (old_checksum, new_checksum) THEN
        RAISE EXCEPTION 'Unexpected initial migration history; no checksum changed';
    END IF;

    UPDATE _sqlx_migrations SET checksum = new_checksum
    WHERE version = 20230829085908 AND success AND checksum = old_checksum;
END $$;
COMMIT;
```

On error, roll back any open transaction and stop the rollout to investigate.
After commit, repeat the inspection and confirm only the expected checksum
changed. Deploy the reviewed workload and repeat the [startup checks](#fresh-database).
**Image rollback alone is unsafe:** an older binary can reject the new checksum;
review database recovery and image compatibility together.

For a **confirmed disposable local lab**, use an approved reset (data loss) or
obtain separate approval for a narrowly scoped local reconciliation. Do not
weaken the staging guard to accept `ratings`.
