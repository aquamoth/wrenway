//! PROTOTYPE. `hal-mock [--schedules]`: the mock HAL served on the HAL socket.

use std::sync::Arc;

use hal_mock::Mock;
use wrenway_hal_varlink::{HalDispatch, hal_socket, serve};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut mock = Mock::new().verbose();
    if std::env::args().any(|a| a == "--schedules") {
        mock = mock.taking_over_schedules();
    }
    let d = HalDispatch { product: "hal-mock".into(), hal: Arc::new(mock) };
    serve(Arc::new(d), &hal_socket()).await
}
