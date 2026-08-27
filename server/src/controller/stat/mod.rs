mod dashboard;
mod overview;
mod usage;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::routing::get;

use crate::service::app_state::{AppState, StateRouter, create_state_router};

fn configured_timezone(app_state: &Arc<AppState>) -> Option<String> {
    app_state.timezone().map(ToOwned::to_owned)
}

pub(super) fn routes() -> StateRouter {
    create_state_router()
        .route("/system/dashboard", get(dashboard::system_dashboard))
        .route("/system/overview", get(overview::system_overview_stats))
        .route(
            "/system/today_record_stats",
            get(overview::today_request_record_stats),
        )
        .route("/system/usage_stats", get(usage::system_usage_stats))
}
