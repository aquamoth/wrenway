//! `/api/v1/speed-tests`: how fast the internet is from the router, and how fast each switch and access
//! point is reached at home (#417).

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, SpeedTest},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(list_speed_tests))
        .routes(routes!(get_speed_test))
        .routes(routes!(run_speed_tests, stop_speed_tests))
}

/// Every speed test.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SpeedTestList {
    pub items: Vec<SpeedTest>,
}

/// What to measure.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeedTestRun {
    /// The ids of the speed tests to run, in their order.
    #[schema(example = json!(["internet", "3"]))]
    pub targets: Vec<String>,
}

/// List the speed tests: the internet's first, then one for each switch and access point the router
/// trusts, those it can't measure among them, with why. Each has the speed of its port, the test under
/// way, and what the last one measured.
#[utoipa::path(get, path = "/speed-tests", tag = "speed-tests", responses((status = 200, body = SpeedTestList)))]
async fn list_speed_tests(State(engine): State<Arc<Engine>>) -> Result<Json<SpeedTestList>, Rejection> {
    Ok(Json(SpeedTestList { items: engine.speed_tests()? }))
}

/// Read one speed test.
#[utoipa::path(
    get,
    path = "/speed-tests/{id}",
    tag = "speed-tests",
    params(("id" = String, Path, description = "`internet`, or the id of a switch or an access point")),
    responses((status = 200, body = SpeedTest), (status = 404, body = ApiError))
)]
async fn get_speed_test(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<SpeedTest>, Rejection> {
    Ok(Json(engine.speed_test(&id)?))
}

/// Run speed tests, one after the other. Each fills the line it measures for 10 to 20 seconds, so the
/// household notices. It answers as the first begins; follow them on the `speed_tests` topic. The
/// internet is measured against the `server` its test names, over plain HTTP: that server learns the
/// household's public IP address, when the test ran and how fast the line is. A switch or an access point
/// is measured with `iperf3`, which its first test installs there from its own package feed.
#[utoipa::path(
    post,
    path = "/speed-tests/run",
    tag = "speed-tests",
    request_body = SpeedTestRun,
    responses(
        (status = 202, description = "The tests, running or waiting", body = SpeedTestList),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 404, description = "There is no such test (`no_speed_test`)", body = ApiError),
        (status = 409, description = "A test runs already (`testing`)", body = ApiError),
        (status = 422, description = "One can't be measured now (`cant_measure`), none is named (`no_targets`), or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn run_speed_tests(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(run): Json<SpeedTestRun>,
) -> Result<(StatusCode, Json<SpeedTestList>), Rejection> {
    let items = engine.start_speed_tests(&run.targets, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::ACCEPTED, Json(SpeedTestList { items })))
}

/// Stop the test that runs, and those that wait. What each measured before stands. It answers the same
/// when none runs.
#[utoipa::path(
    delete,
    path = "/speed-tests/run",
    tag = "speed-tests",
    responses(
        (status = 204, description = "No test runs"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError)
    )
)]
async fn stop_speed_tests(State(engine): State<Arc<Engine>>) -> StatusCode {
    engine.stop_speed_tests();
    StatusCode::NO_CONTENT
}
