//! An adopted OpenWrt's end of a speed test (#417): `iperf3` from OpenWrt's feed, as one server for each
//! direction, which the router measures against. It is installed at the first test, not on sight: most
//! are never measured. Root's session can't run it over ubus, so it is started as the forwarding table is
//! read, as a command kept in `luci` ([`crate::table`]).

use wrenway_adoption::{Failure, Reach};

use crate::{
    OpenWrt,
    table::{self, Command},
};

/// The packages it takes, each with its file that tells it is installed.
pub const PACKAGES: [(&str, &str); 2] = [("iperf3", "/usr/bin/iperf3"), table::READER[1]];

/// The port the server listens on: iperf3's own.
pub const PORT: u16 = 5201;

/// The server: in the background, for one run, and gone after a minute when none comes: the router may
/// first wait for a burst that locates a device to end.
pub const SERVE: Command = Command {
    section: "wrenway_speed",
    name: "Speed test (Wrenway)",
    line: "/usr/bin/iperf3 -s -1 -D --idle-timeout 60",
    what: "its speed test",
    arguments: false,
};

/// Starts the server at `reach`, signed in with `password`, with what it lacks installed first.
pub async fn serve(driver: &OpenWrt, reach: &Reach, password: &str) -> Result<u16, Failure> {
    let ubus = table::ready(driver, reach, password, &PACKAGES, &SERVE).await?;
    table::run(&ubus, reach.at, password, &SERVE).await?;
    Ok(PORT)
}
