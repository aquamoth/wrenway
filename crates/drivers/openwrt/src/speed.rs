//! An adopted OpenWrt's end of a speed test (#417): `iperf3` from OpenWrt's feed, as one server for each
//! direction, which the router measures against. It is installed at the first test, not on sight: most
//! are never measured. Root's session can't run it over ubus, so it is started as the forwarding table is
//! read, as a command kept in `luci` ([`crate::table`]).

use wrenway_adoption::{Failure, Reach, Unread};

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
};

/// Starts the server at `reach`, signed in with `password`, with what it lacks installed first. It waits
/// its turn while its settings change.
pub async fn serve(driver: &OpenWrt, reach: &Reach, password: &str) -> Result<u16, Failure> {
    let at = reach.at;
    let changing = table::changing(driver.key(at));
    let _changing = changing.lock().await;
    let signed_in = async || match driver.signed_in(reach, password).await {
        Ok(ubus) => Ok(ubus),
        Err(Unread::Password) => Err(Failure::refused("it refuses the password the router gave it")),
        Err(Unread::OtherPin) => Err(Failure::new("it shows another identity key")),
        Err(Unread::NoAnswer(why)) => Err(Failure::new(why)),
    };
    let mut ubus = signed_in().await?;
    let missing = table::missing(&mut ubus, at, &PACKAGES).await?;
    if !missing.is_empty() {
        let packages: Vec<_> = PACKAGES.into_iter().filter(|(package, _)| missing.contains(package)).collect();
        table::installing(&mut driver.manager(reach), at, password, &packages).await?;
        tracing::info!("the OpenWrt at {at}: {} installed for its speed test", missing.join(", "));
        // The install reloads rpcd, which may forget the session.
        ubus = signed_in().await?;
    }
    if !table::is_kept(&mut ubus, at, &SERVE).await? {
        table::keep(&mut ubus, at, &SERVE).await?;
    }
    table::run(&ubus, at, password, &SERVE).await?;
    Ok(PORT)
}
