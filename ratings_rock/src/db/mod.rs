// Copyright 2024 Canonical Ltd.
// See LICENSE file for licensing details.

use crate::Config;
use sqlx::{Connection, PgPool, postgres::PgPoolOptions};
use std::time::Instant;
use thiserror::Error;
use tokio::sync::OnceCell;
use tracing::{debug, info, warn};

mod categories;
mod user;
mod vote;

pub use categories::{Category, set_categories_for_snap, snap_has_categories};
pub use user::User;
pub use vote::{Timeframe, Vote, VoteSummary};

#[macro_export]
macro_rules! conn {
    { } => {
        &mut *($crate::db::acquire_connection().await?)
    }
}

pub type ClientHash = String;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Error, Debug)]
pub enum Error {
    #[error("failed to create user record")]
    FailedToCreateUserRecord,

    #[error("failed to delete user by instance id")]
    FailedToDeleteUserRecord,

    #[error("failed to get user vote")]
    FailedToGetUserVote,

    #[error("failed to cast vote")]
    FailedToCastVote,

    #[error(transparent)]
    Migration(#[from] sqlx::migrate::MigrateError),

    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),

    #[error(transparent)]
    Envy(#[from] envy::Error),
}

const MAX_POOL_CONNECTIONS: u32 = 5;

static POOL: OnceCell<PgPool> = OnceCell::const_new();

pub async fn init_pool_from_uri(postgres_uri: &str) -> Result<PgPool> {
    let options = PgPoolOptions::new().max_connections(MAX_POOL_CONNECTIONS);
    info!(
        max_connections = MAX_POOL_CONNECTIONS,
        acquire_timeout_ms = options.get_acquire_timeout().as_millis() as u64,
        "Initialising DB connection pool"
    );
    let started = Instant::now();
    let pool = options.connect(postgres_uri).await?;
    info!(
        elapsed_ms = started.elapsed().as_millis() as u64,
        "DB pool connected"
    );

    Ok(pool)
}

pub async fn init_pool_from_uri_and_migrate() -> Result<PgPool> {
    let config = Config::load()?;
    let pool = init_pool_from_uri(&config.postgres_uri).await?;
    info!("Running DB migrations");
    let started = Instant::now();
    sqlx::migrate!("sql/migrations").run(&pool).await?;
    info!(
        elapsed_ms = started.elapsed().as_millis() as u64,
        "DB migrations checked"
    );

    Ok(pool)
}

pub async fn get_pool() -> Result<&'static PgPool> {
    let pool = POOL.get_or_try_init(init_pool_from_uri_and_migrate).await?;

    Ok(pool)
}

pub async fn acquire_connection() -> Result<sqlx::pool::PoolConnection<sqlx::Postgres>> {
    let pool = get_pool().await?;
    let started = Instant::now();
    let size_before = pool.size();
    let idle_before = pool.num_idle();
    debug!(size_before, idle_before, "Waiting for DB connection");
    let result = pool.acquire().await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok(_) => debug!(elapsed_ms, "Acquired DB connection"),
        Err(err) => warn!(
            elapsed_ms,
            size_before,
            idle_before,
            size_after = pool.size(),
            idle_after = pool.num_idle(),
            max_connections = pool.options().get_max_connections(),
            pool_timed_out = matches!(err, sqlx::Error::PoolTimedOut),
            pool_closed = matches!(err, sqlx::Error::PoolClosed),
            "Failed to acquire DB connection"
        ),
    }
    result.map_err(Into::into)
}

pub async fn check_db_conn() -> Result<()> {
    let result = conn!().ping().await;
    result.map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256, Sha384};
    use sqlx::types::time::OffsetDateTime;
    use tracing_subscriber::EnvFilter;

    #[test]
    fn initial_migrations_leave_database_access_to_the_deployment() {
        for script in [
            include_str!("../../sql/migrations/20230829085908_ratings_init.up.sql"),
            include_str!("../../sql/migrations/20230829085908_ratings_init.down.sql"),
        ] {
            let sql = script
                .lines()
                .map(|line| line.split("--").next().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_uppercase();
            assert!(!sql.contains("ON DATABASE"));
            assert!(!sql.contains("CREATE DATABASE"));
            assert!(!sql.contains("DROP DATABASE"));
        }
    }

    #[test]
    fn initial_schema_is_unchanged_by_removing_the_database_grant() {
        let script = include_str!("../../sql/migrations/20230829085908_ratings_init.up.sql");
        let sql = script
            .lines()
            .map(|line| line.split("--").next().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        let normalized = sql.split_whitespace().collect::<Vec<_>>().join(" ");
        // Fingerprint of the original schema, excluding comments and the obsolete CONNECT grant.
        assert_eq!(
            format!("{:x}", Sha256::digest(normalized.as_bytes())),
            "af1e80a8aa83b573fb0d92c4471500103f21924953a5cd080b8422eca9c313bc"
        );
    }

    #[test]
    fn initial_migration_checksum_matches_the_upgrade_runbook() {
        let migrator = sqlx::migrate!("sql/migrations");
        let initial = migrator
            .iter()
            .find(|migration| {
                migration.version == 20230829085908 && migration.migration_type.is_up_migration()
            })
            .unwrap();
        let checksum = Sha384::digest(initial.sql.as_bytes());
        assert_eq!(initial.checksum.as_ref(), checksum.as_slice());
        assert!(
            include_str!("../../../doc/database-migrations.md").contains(&format!("{checksum:x}"))
        );
    }

    #[cfg_attr(not(feature = "db_tests"), ignore)]
    #[tokio::test]
    async fn save_and_read_votes() -> Result<()> {
        let client_hash_1 = "0000000000000000000000000000000000000000000000000000000000000001";
        let client_hash_2 = "0000000000000000000000000000000000000000000000000000000000000002";
        let snap_id_1 = "00000000000000000000000000000001";
        let snap_id_2 = "00000000000000000000000000000002";

        tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::from_default_env())
            .init();

        let test_users = [client_hash_1, client_hash_2];

        let test_votes = [
            vote::Vote {
                client_hash: String::from(client_hash_1),
                snap_id: String::from(snap_id_1),
                vote_up: true,
                timestamp: OffsetDateTime::from_unix_timestamp(123).unwrap(),
                snap_revision: 1,
            },
            vote::Vote {
                client_hash: String::from(client_hash_2),
                snap_id: String::from(snap_id_2),
                vote_up: false,
                timestamp: OffsetDateTime::from_unix_timestamp(456).unwrap(),
                snap_revision: 2,
            },
        ];

        let conn = conn!();

        for client_hash in test_users.into_iter() {
            User::create_or_seen(client_hash, conn).await?;
        }

        for vote in test_votes.into_iter() {
            vote.save_to_db(conn).await?;
        }

        let votes_client_1 =
            vote::Vote::get_all_by_client_hash(client_hash_1, Some(String::from(snap_id_1)), conn)
                .await
                .unwrap();

        let votes_client_2 =
            vote::Vote::get_all_by_client_hash(client_hash_2, Some(String::from(snap_id_2)), conn)
                .await
                .unwrap();

        assert_eq!(votes_client_1.len(), 1);
        let first_vote = votes_client_1.first().unwrap();
        assert_eq!(first_vote.snap_id, snap_id_1);
        assert_eq!(first_vote.client_hash, client_hash_1);
        assert_eq!(first_vote.snap_revision, 1);
        assert!(first_vote.vote_up);

        let second_vote = votes_client_2.first().unwrap();
        assert_eq!(votes_client_2.len(), 1);
        assert_eq!(second_vote.snap_id, snap_id_2);
        assert_eq!(second_vote.client_hash, client_hash_2);
        assert_eq!(second_vote.snap_revision, 2);
        assert!(!second_vote.vote_up);

        Ok(())
    }

    #[cfg_attr(not(feature = "db_tests"), ignore)]
    #[tokio::test]
    async fn update_categories() -> Result<()> {
        let conn = conn!();
        let snap_id = "00000000000000000000000000000001";
        let cats = vec![categories::Category::ArtAndDesign];

        assert!(
            !categories::snap_has_categories(snap_id, conn)
                .await
                .unwrap()
        );
        categories::set_categories_for_snap(snap_id, cats, conn)
            .await
            .unwrap();
        assert!(
            categories::snap_has_categories(snap_id, conn)
                .await
                .unwrap()
        );

        Ok(())
    }
}
