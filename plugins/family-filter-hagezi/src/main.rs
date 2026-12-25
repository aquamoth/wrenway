//! The family filter's program: see the library beside it.

use std::process::ExitCode;

use wrenway_plugin_family_filter_hagezi::FamilyFilter;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    wrenway_plugin::run(FamilyFilter::new(env!("CARGO_PKG_VERSION"))).await
}
