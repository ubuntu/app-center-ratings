// Copyright 2024 Canonical Ltd.
// See LICENSE file for licensing details.

use crate::{
    Context, conn,
    db::{Timeframe, VoteSummary},
    grpc::populate_chart_data_with_names,
    proto::{
        app::{
            GetBulkRatingsRequest, GetBulkRatingsResponse, GetRatingRequest, GetRatingResponse,
            app_server::{App, AppServer},
        },
        common::Rating as PbRating,
    },
    ratings::{Chart, Rating, get_snap_name},
};
use std::{error::Error, sync::Arc, time::Instant};
use tonic::{Request, Response, Status};
use tracing::{debug, error};

const MAX_BULK_RATINGS_IDS: usize = 250;

/// The general service governing retrieving ratings for the store app.
#[derive(Clone)]
pub struct RatingService {
    ctx: Arc<Context>,
}

impl RatingService {
    pub fn new_server(ctx: Arc<Context>) -> AppServer<RatingService> {
        AppServer::new(RatingService { ctx })
    }
}

#[tonic::async_trait]
impl App for RatingService {
    #[tracing::instrument(level = "debug", skip_all)]
    async fn get_rating(
        &self,
        request: Request<GetRatingRequest>,
    ) -> Result<tonic::Response<GetRatingResponse>, Status> {
        let GetRatingRequest { snap_id } = request.into_inner();
        if snap_id.is_empty() {
            return Err(Status::invalid_argument("snap id"));
        }

        // Return the connection before fetching the snap name over HTTP.
        let started = Instant::now();
        let summary = VoteSummary::get_by_snap_id(&snap_id, conn!()).await;
        debug!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "Rating DB read finished"
        );
        match summary {
            Ok(votes) => {
                let Rating {
                    snap_id,
                    total_votes,
                    ratings_band,
                } = Rating::from(votes);

                let snap_name = get_snap_name(
                    &snap_id,
                    &self.ctx.config.snapcraft_io_uri,
                    &self.ctx.http_client,
                )
                .await
                .map_err(|e| {
                    let mut err = &e as &dyn Error;
                    let mut error = format!("{err}");
                    while let Some(src) = err.source() {
                        error.push_str(&format!("\n\nCaused by: {src}"));
                        err = src;
                    }
                    error!(%error, "unable to fetch snap name");
                    Status::unknown("Internal server error")
                })?;

                Ok(Response::new(GetRatingResponse {
                    rating: Some(PbRating {
                        snap_id,
                        total_votes,
                        ratings_band: ratings_band as i32,
                        snap_name,
                    }),
                }))
            }

            Err(e) => {
                error!("Error calling get_votes_by_snap_id: {:?}", e);
                Err(Status::unknown("Internal server error"))
            }
        }
    }

    #[tracing::instrument(level = "debug", skip_all)]
    async fn get_bulk_ratings(
        &self,
        request: Request<GetBulkRatingsRequest>,
    ) -> Result<tonic::Response<GetBulkRatingsResponse>, Status> {
        let GetBulkRatingsRequest { snap_ids } = request.into_inner();

        if snap_ids.is_empty() {
            return Err(Status::invalid_argument("snap_ids cannot be empty"));
        }

        if snap_ids.len() > MAX_BULK_RATINGS_IDS {
            return Err(Status::invalid_argument(format!(
                "Too many snap_ids requested. The maximum is {}",
                MAX_BULK_RATINGS_IDS
            )));
        }

        const TIMEFRAME: Timeframe = Timeframe::Month;

        let started = Instant::now();
        let vote_summaries = VoteSummary::get_by_snap_ids(&snap_ids, TIMEFRAME, conn!())
            .await
            .map_err(|e| {
                error!("Error calling get_by_snap_ids: {:?}", e);
                Status::unknown("Internal server error")
            })?;

        debug!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            snap_count = snap_ids.len(),
            "Bulk ratings DB read finished"
        );
        let chart = Chart::new(TIMEFRAME, vote_summaries.into_iter().collect());

        let ratings = populate_chart_data_with_names(&self.ctx, chart.data).await?;

        Ok(Response::new(GetBulkRatingsResponse { ratings }))
    }
}

#[cfg(all(test, feature = "db_tests"))]
mod tests {
    use super::*;
    use crate::{Config, db::get_pool};
    use std::time::Duration;
    use tokio::{net::TcpListener, time::timeout};

    #[tokio::test]
    async fn get_rating_releases_connection_before_snap_store_response() {
        let pool = get_pool().await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = Config::load().unwrap();
        config.snapcraft_io_uri = format!("http://{}/", listener.local_addr().unwrap());
        let service = RatingService {
            ctx: Arc::new(Context::new(config).unwrap()),
        };
        let request = Request::new(GetRatingRequest {
            snap_id: "pool-regression-test".into(),
        });
        let request_task = tokio::spawn(async move { service.get_rating(request).await });
        let (_socket, _) = timeout(Duration::from_secs(5), listener.accept())
            .await
            .expect("GetRating did not start its HTTP lookup")
            .unwrap();

        // The mock server deliberately never sends a response.
        let result = timeout(Duration::from_secs(3), async {
            let mut connections = Vec::new();
            for _ in 0..pool.options().get_max_connections() {
                connections.push(pool.acquire().await.unwrap());
            }
        })
        .await;
        let was_pending = !request_task.is_finished();
        request_task.abort();
        assert!(
            was_pending,
            "GetRating finished before the pool was checked"
        );
        result.expect("GetRating held a DB connection while waiting for HTTP");
    }
}
