// Copyright 2024 Canonical Ltd.
// See LICENSE file for licensing details.

use crate::{
    Context, conn,
    db::{Category, Timeframe, VoteSummary},
    grpc::populate_chart_data_with_names,
    proto::{
        chart::{
            GetChartRequest, GetChartResponse,
            chart_server::{self, ChartServer},
        },
        common::{Rating as ProtobufRating, RatingsBand as ProtobufRatingsBand},
    },
    ratings::{Chart, Rating, RatingsBand},
};
#[cfg(not(feature = "skip_cache"))]
use cached::proc_macro::cached;
use std::sync::Arc;
use tonic::{Request, Response, Status};
use tracing::error;

#[derive(Clone)]
pub struct ChartService {
    ctx: Arc<Context>,
}

impl ChartService {
    pub fn new_server(ctx: Arc<Context>) -> ChartServer<ChartService> {
        ChartServer::new(Self { ctx })
    }
}

#[tonic::async_trait]
impl chart_server::Chart for ChartService {
    #[tracing::instrument(level = "debug", skip_all)]
    async fn get_chart(
        &self,
        request: Request<GetChartRequest>,
    ) -> Result<Response<GetChartResponse>, Status> {
        let GetChartRequest {
            timeframe,
            category,
        } = request.into_inner();

        let category = match category {
            Some(c) => Some(
                Category::from_repr(c).ok_or(Status::invalid_argument("invalid category value"))?,
            ),
            None => None,
        };

        let timeframe = Timeframe::from_repr(timeframe).unwrap_or(Timeframe::Unspecified);

        let chart = get_chart_cached(category, timeframe).await;

        match chart {
            Ok(chart) if chart.data.is_empty() => {
                Err(Status::not_found("Cannot find data for given timeframe."))
            }

            Ok(chart) => {
                let ordered_chart_data =
                    populate_chart_data_with_names(&self.ctx, chart.data).await?;

                let payload = GetChartResponse {
                    timeframe: timeframe as i32,
                    category: category.map(|c| c as i32),
                    ordered_chart_data,
                };

                Ok(Response::new(payload))
            }

            Err(e) => {
                error!("unable to fetch vote summary: {e}");
                Err(Status::unknown("Internal server error"))
            }
        }
    }
}

#[cfg_attr(not(feature = "skip_cache"), cached(
    time = 86400, // 24 hours
    sync_writes = true,
    key = "String",
    convert = r##"{format!("{:?}{:?}", category, timeframe)}"##,
    result = true,
))]
async fn get_chart_cached(
    category: Option<Category>,
    timeframe: Timeframe,
) -> Result<Chart, crate::db::Error> {
    let summaries = VoteSummary::get_for_timeframe(timeframe, category, conn!()).await?;

    Ok(Chart::new(timeframe, summaries))
}

impl From<ProtobufRating> for Rating {
    fn from(r: ProtobufRating) -> Self {
        Self {
            snap_id: r.snap_id,
            total_votes: r.total_votes,
            ratings_band: RatingsBand::from_repr(r.ratings_band).unwrap(),
        }
    }
}

impl From<RatingsBand> for ProtobufRatingsBand {
    fn from(rb: RatingsBand) -> Self {
        match rb {
            RatingsBand::VeryGood => Self::VeryGood,
            RatingsBand::Good => Self::Good,
            RatingsBand::Neutral => Self::Neutral,
            RatingsBand::Poor => Self::Poor,
            RatingsBand::VeryPoor => Self::VeryPoor,
            RatingsBand::InsufficientVotes => Self::InsufficientVotes,
        }
    }
}
