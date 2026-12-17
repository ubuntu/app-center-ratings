// Copyright 2024 Canonical Ltd.
// See LICENSE file for licensing details.

//! Business logic building on top of the db layer
mod categories;
mod charts;
mod rating;

#[cfg(not(feature = "skip_cache"))]
use cached::proc_macro::cached;
pub use categories::update_categories;
pub use charts::{Chart, ChartData};
pub use rating::{Rating, RatingsBand, calculate_band};
use serde::{Deserialize, de::DeserializeOwned};
use std::time::Instant;
use tracing::debug;

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error(transparent)]
    Db(#[from] crate::db::Error),

    #[error(transparent)]
    Envy(#[from] envy::Error),

    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),

    #[error(transparent)]
    Strum(#[from] strum::ParseError),

    #[error("invalid url: {0}")]
    InvalidUrl(String),

    #[error(transparent)]
    SnapcraftIo(#[from] reqwest::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

#[inline]
async fn get_json<T: DeserializeOwned>(
    url: reqwest::Url,
    query: &[(&str, &str)],
    client: &reqwest::Client,
) -> Result<T, Error> {
    let started = Instant::now();
    debug!("Starting Snap Store HTTP request");
    let result: Result<T, Error> = async {
        let response = client
            .get(url)
            .header("User-Agent", "ratings-service")
            .header("Snap-Device-Series", 16) // FIXME: Magic number.
            .query(query)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)?;
        let body = response.text().await.map_err(reqwest::Error::without_url)?;
        Ok(serde_json::from_str(&body)?)
    }
    .await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok(_) => debug!(elapsed_ms, "Snap Store HTTP request completed"),
        Err(Error::SnapcraftIo(err)) => debug!(
            elapsed_ms,
            status = err.status().map(|status| status.as_u16()),
            timed_out = err.is_timeout(),
            connect_error = err.is_connect(),
            "Snap Store HTTP request failed"
        ),
        Err(_) => debug!(elapsed_ms, "Snap Store response could not be decoded"),
    }
    result
}

#[cfg_attr(
    not(feature = "skip_cache"),
    cached(
        key = "String",
        convert = r##"{String::from(snap_id)}"##,
        result = true
    )
)]
pub(crate) async fn get_snap_name(
    snap_id: &str,
    base: &str,
    client: &reqwest::Client,
) -> Result<String, Error> {
    let base_url = reqwest::Url::parse(base).map_err(|e| Error::InvalidUrl(e.to_string()))?;
    let assertions_url = base_url
        .join(&format!("assertions/snap-declaration/16/{snap_id}")) // FIXME: Same magic number.
        .map_err(|e| Error::InvalidUrl(e.to_string()))?;

    let AssertionsResp {
        headers: Headers { snap_name },
    } = get_json(assertions_url, &[], client).await?;

    return Ok(snap_name);

    // serde structs
    //
    #[derive(Debug, Deserialize)]
    struct AssertionsResp {
        headers: Headers,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    struct Headers {
        snap_name: String,
    }
}
