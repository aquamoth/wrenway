//! Convergers: each brings one tool's part of the box to what the renderer says, with the smallest
//! change, and changes nothing when it is already so. What to change is worked out purely (each
//! converger's `plan`, unit-tested); carrying it out is a thin edge.
//!
//! - [`networkd`]: writes only the files that differ and removes the ones that aren't the HAL's,
//!   then `networkctl reload`, and reconfigures the links whose files changed.
//! - [`rules`]: adds the HAL's missing rules first, then deletes every rule that isn't the HAL's
//!   (the kernel's three stay), so moving the WAN leaves no moment without one.
//! - [`sysctl`]: writes only the values that differ.
//! - [`nftables`]: one `nft -j` transaction: set elements added and deleted, never flushed, and the
//!   rules loaded again only when they change.
//! - [`tc`]: one `tc -batch`: the HAL's HTB on each interface it shapes, a class with its leaf per
//!   throttled device (a new limit is a `class change`), and an `fw` filter per class on the WAN.
//! - [`unbound`]: the resolver's file and unit, and its forwarders through `unbound-control`, then
//!   its readback.
//!
//! [`networks`] runs the first three in order, then reads the area back until it matches, within
//! the core's time limit for the call. [`firewall`] converges the ruleset, which the networks and
//! reachability areas share, and reads it back; [`shaping`] converges the rate limits' HTBs.
//!
//! - [`dnsmasq`]: the DHCP area's server. Its file is written only when it differs, and its unit
//!   started when it isn't running, or restarted when its file changed (only the LAN subnet changes
//!   it). Then it is read back.

pub mod dnsmasq;
pub mod networkd;
pub mod nftables;
pub mod rules;
pub mod sysctl;
pub mod tc;
pub mod unbound;

use std::time::{Duration, Instant};

use crate::{
    readback,
    render::{Os, nftables::Ruleset, rate_limits::Shaping},
    tools,
};

/// How long a convergence waits for networkd before it fails: inside the core's 10 seconds.
pub const SETTLE_WITHIN: Duration = Duration::from_secs(8);

/// What the HAL remembers of its own convergences in this run.
#[derive(Debug, Default)]
pub struct Converged {
    /// The nftables rules it loaded last, and nft's listing of them then.
    firewall: Option<nftables::Loaded>,
}

/// Converges the networks area to `os`, then reads it back until it matches. Fails, saying how
/// the box still differs, when it doesn't within [`SETTLE_WITHIN`]. The firewall is [`firewall`]'s.
pub async fn networks(os: &Os) -> Result<(), String> {
    let started = Instant::now();
    sysctl::converge(&os.sysctls)?;
    networkd::converge(&os.networkd).await?;
    rules::converge(&os.rules).await?;
    settled(os, started + SETTLE_WITHIN).await?;
    // Again, for an interface networkd has only just made: the LAN bridge, the first time.
    sysctl::converge(&os.sysctls)
}

/// Converges the nftables ruleset to `ruleset`, then reads it back.
pub async fn firewall(ruleset: &Ruleset, converged: &mut Converged) -> Result<(), String> {
    nftables::converge(ruleset, &mut converged.firewall).await
}

/// Converges the HTB on each interface to `shaping`, then reads it back.
pub async fn shaping(shaping: &Shaping) -> Result<(), String> {
    tc::converge(shaping).await
}

/// Reads the networks area back until it matches `os`, or `deadline` passes. A link networkd left
/// unmanaged (as it may leave a port that just left the bridge) is reconfigured.
async fn settled(os: &Os, deadline: Instant) -> Result<(), String> {
    let mut nudged = Instant::now();
    loop {
        let seen = tools::seen().await?;
        let differences = readback::networks(os, &seen);
        if differences.is_empty() {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("the networks area didn't converge: {}", differences.join("; ")));
        }
        let unmanaged: Vec<&str> = seen
            .networkd
            .iter()
            .filter(|l| l.state == "unmanaged" && os.networkd.links.contains_key(&l.name))
            .map(|l| l.name.as_str())
            .collect();
        if !unmanaged.is_empty() && nudged.elapsed() > Duration::from_secs(1) {
            tracing::info!("networkd left {} unmanaged: reconfiguring", unmanaged.join(", "));
            networkd::reconfigure(&unmanaged).await?;
            nudged = Instant::now();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
