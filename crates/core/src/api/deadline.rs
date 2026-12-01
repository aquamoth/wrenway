//! Writes that arrive too late: a client that gives a request up after a while (the web UI does after
//! 8 seconds) may still have its bytes reach the appliance later, as when a cable was out and is
//! back, or the core was stalled. Acting on them then would change the appliance behind the back of
//! a client that has already said it failed.
//!
//! So a write may carry a deadline ([`DEADLINE`]): the core refuses it, and does nothing, when it
//! arrives later than that. The deadline is told by the core's own clock, so the client's clock never
//! has to agree with the appliance's: every heartbeat on the live socket says what the core's clock
//! reads ([`now`]), the client keeps the difference to its own, and states each deadline in the
//! core's time. The clock is a stopwatch, not a time of day: milliseconds since the core started,
//! moving at the pace of real time whatever the wall clock does (a time zone, a clock set or synced).
//! That is why it isn't the HAL's clock, which every time of day the core tells comes from. A core
//! that starts again starts it from naught, but a request can't outlive the core it was sent to:
//! its connection goes with it.
//!
//! A write without the header is taken as before: the CLI, an agent or a script that waits for its
//! answer however long it takes needs none.

use std::{sync::OnceLock, time::Instant};

use axum::{
    extract::Request,
    http::{Method, StatusCode},
    middleware::Next,
    response::Response,
};

use super::error::Rejection;

/// The header a write's deadline goes in: milliseconds on the core's clock, as a heartbeat gives it.
pub const DEADLINE: &str = "Wrenway-Deadline";

/// What the core's clock reads: milliseconds since it was first read, which is as the core starts.
pub fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis().try_into().unwrap_or(u64::MAX)
}

/// Refuses a write that arrives after its deadline, before anything else looks at it.
///
/// - Past its deadline: 412 `too_late`, and nothing is done.
/// - A deadline that is no number: 400 `invalid_deadline`.
/// - No deadline, or a read: as before.
pub(super) async fn refuse_late(request: Request, next: Next) -> Result<Response, Rejection> {
    let write = !matches!(*request.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if let Some(deadline) = request.headers().get(DEADLINE).filter(|_| write) {
        let Some(deadline) = deadline.to_str().ok().and_then(|d| d.trim().parse::<u64>().ok()) else {
            return Err(Rejection::new(
                StatusCode::BAD_REQUEST,
                "invalid_deadline",
                format!("The {DEADLINE} header is milliseconds on the core's clock, as a heartbeat gives it."),
            ));
        };
        let now = now();
        if now > deadline {
            // Said, since the client that sent it won't: it has already given up.
            tracing::info!(
                "refused a write that arrived {} ms after its deadline: {} {}",
                now - deadline,
                request.method(),
                request.uri().path()
            );
            return Err(Rejection::new(
                StatusCode::PRECONDITION_FAILED,
                "too_late",
                "This request reached the router after its deadline, so nothing was done.",
            ));
        }
    }
    Ok(next.run(request).await)
}
