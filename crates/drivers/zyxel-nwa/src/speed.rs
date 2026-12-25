//! A unit's end of a speed test (#417): the `iperf3` server its own CLI starts, `iperf server`, at the
//! privileged prompt alone. It takes run after run until its session ends, and goes with it
//! (`transcripts/v7.12-acge.1/iperf.txt`), so the session is held for one run and then closed.

use std::time::Duration;

use wrenway_adoption::{Failure, Reach};

use crate::{ZyxelNwa, sign_in_failed, ssh::Shell};

/// The port the server listens on: iperf3's own.
pub const PORT: u16 = 5201;

/// Starts the server.
pub const SERVER: &str = "iperf server";
/// What it says once it takes a run.
pub const STANDS: &str = "Server listening on 5201 (test #1)";
/// What it says once a run ended, however it did: it takes the next.
pub const RAN: &str = "(test #2)";
/// What a server says that finds another one there.
pub const TAKEN: &str = "Address in use";

/// How long the session is held for its run, which may first wait for a burst that locates a device.
const HELD: Duration = Duration::from_secs(90);
/// How long until it is tried again where another server stands.
const AGAIN: Duration = Duration::from_millis(250);

/// Starts the server at `reach`, signed in with `password`, and leaves it there for one run.
pub async fn serve(driver: &ZyxelNwa, reach: &Reach, password: &str) -> Result<u16, Failure> {
    let mut shell = driver.signed_in(reach, password).await.map_err(sign_in_failed)?;
    if let Err(why) = started(&mut shell, driver.timing.answer).await {
        shell.close().await;
        return Err(why);
    }
    tokio::spawn(async move {
        let _ = shell.goes_on_until(RAN, HELD).await;
        shell.close().await;
    });
    Ok(PORT)
}

/// Starts it, waiting up to `wait` for the one of the run before to go with its session.
async fn started(shell: &mut Shell, wait: Duration) -> Result<(), Failure> {
    shell.run("enable").await?;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let told = shell.start_running(SERVER, STANDS).await?;
        if told.contains(STANDS) {
            return Ok(());
        }
        if !told.contains(TAKEN) || tokio::time::Instant::now() >= deadline {
            let why = told.lines().map(str::trim).find(|l| l.starts_with("iperf3: ") || l.starts_with('%'));
            return Err(Failure::new(format!("`{SERVER}` didn't start: {}", why.unwrap_or("it said nothing of why"))));
        }
        tokio::time::sleep(AGAIN).await;
    }
}
