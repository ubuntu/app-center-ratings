// Copyright 2026 Canonical Ltd.
// See LICENSE file for licensing details.

pub mod app {
    include!("ratings.features.app.rs");
}
pub mod user {
    include!("ratings.features.user.rs");
}
pub mod common {
    include!("ratings.features.common.rs");
}
pub mod chart {
    include!("ratings.features.chart.rs");
}
