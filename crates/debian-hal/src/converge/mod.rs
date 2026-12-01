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

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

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

/// How the networks area differs from `os` now, for the drift loop ([`readback::networks_drifted`]).
pub async fn networks_drifted(os: &Os) -> Result<Vec<String>, String> {
    Ok(readback::networks_drifted(os, &tools::seen().await?))
}

/// How the ruleset differs from `ruleset` now, for the drift loop, each difference with the set it
/// is about ([`readback::nftables::by_set`]). None before the HAL first loaded it in this run: until
/// then it stands as the HAL found it. The chains in `held` (a gone port's,
/// [`crate::render::black_hole::gone_chains`]) are left out, there or not.
pub async fn firewall_drifted(
    ruleset: &Ruleset,
    converged: &Converged,
    held: &BTreeSet<(String, String, String)>,
) -> Result<Option<Vec<(Option<String>, String)>>, String> {
    let Some(loaded) = &converged.firewall else { return Ok(None) };
    let mut seen = tools::nft_listing().await?;
    seen.structure = seen.structure.without(held);
    Ok(Some(readback::nftables::by_set(ruleset, Some(&loaded.baseline.without(held)), &seen)))
}

/// Whether networkd configures `link` by a file other than the HAL's (`ours`): one put there by hand
/// and removed since, which networkd keeps until the link is reconfigured.
fn by_another(link: &readback::networkd::Link, ours: &crate::render::networkd::Link) -> bool {
    link.network_file
        .as_deref()
        .is_some_and(|file| file != format!("{}/{}", crate::render::networkd::DIRECTORY, ours.file))
}

/// Reads the networks area back until it matches `os`, or `deadline` passes. A link networkd left
/// unmanaged (as it may leave a port that just left the bridge), or configured by a file that
/// isn't the HAL's, is reconfigured.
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
            .filter(|l| {
                os.networkd.links.get(&l.name).is_some_and(|ours| l.state == "unmanaged" || by_another(l, ours))
            })
            .map(|l| l.name.as_str())
            .collect();
        if !unmanaged.is_empty() && nudged.elapsed() > Duration::from_secs(1) {
            tracing::info!("networkd left {} unmanaged or by another file: reconfiguring", unmanaged.join(", "));
            networkd::reconfigure(&unmanaged).await?;
            nudged = Instant::now();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
