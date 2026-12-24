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
//!
//! [`bounce`] drops the served ports' links for a moment, once the LAN has moved, so that a device
//! cabled to the box asks for an address in the new subnet.

pub mod dnsmasq;
pub mod mdns;
pub mod networkd;
pub mod nftables;
pub mod radius;
pub mod rules;
pub mod sysctl;
pub mod tc;
pub mod unbound;

use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

use crate::{
    interfaces::{self, SYSFS},
    links, readback,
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

/// How long [`bounce`] drops a served port's link: long enough for a device cabled to it to see its
/// link go, as a cable pulled and plugged in again.
pub const BOUNCE_FOR: Duration = Duration::from_secs(2);

/// Drops the link of every served port in `os` (the bridge's members, `ip link set down`) for
/// [`BOUNCE_FOR`], then brings each up again, so that a device cabled to one asks for an address
/// again: the LAN moved. Each is brought up even when another failed to go down. Then reads the
/// networks area back until networkd has them configured again.
pub async fn bounce(os: &Os) -> Result<(), String> {
    let members: Vec<&str> = os.bridge.members.iter().map(String::as_str).collect();
    if members.is_empty() {
        return Ok(());
    }
    tracing::info!("the LAN moved: dropping the links of {} for {} s", members.join(", "), BOUNCE_FOR.as_secs());
    let down = set_links(&members, "down").await;
    tokio::time::sleep(BOUNCE_FOR).await;
    let up = set_links(&members, "up").await;
    down.and(up)?;
    settled(os, Instant::now() + SETTLE_WITHIN).await
}

/// Drops the link of one served port, `link`, for a device alone on it that moved to another access
/// group: the first half of a port bounce, which [`link_back_up`] ends after [`BOUNCE_FOR`].
pub async fn link_down(link: &str) -> Result<(), String> {
    tracing::info!("a device moved: dropping the link of {link} for {} s", BOUNCE_FOR.as_secs());
    set_links(&[link], "down").await
}

/// Brings `link` up again after [`link_down`], then reads the networks area in `os` back until
/// networkd has it configured again.
pub async fn link_back_up(os: &Os, link: &str) -> Result<(), String> {
    set_links(&[link], "up").await?;
    settled(os, Instant::now() + SETTLE_WITHIN).await
}

/// `ip link set dev LINK STATE` for each of `links`, where its cable is, in one batch that goes on past a failure (a
/// NIC unplugged meanwhile).
async fn set_links(links: &[&str], state: &str) -> Result<(), String> {
    let set = |link: &&str| format!("link set dev {} {state}\n", interfaces::under(Path::new(SYSFS), link));
    let batch: String = links.iter().map(set).collect();
    tools::run_with_input("ip", &["-force", "-batch", "-"], Some(&batch)).await.map(|_| ())
}

/// How the networks area differs from `os` now, for the drift loop ([`readback::networks_drifted`]).
pub async fn networks_drifted(os: &Os) -> Result<Vec<String>, String> {
    Ok(readback::networks_drifted(os, &tools::seen().await?))
}

/// How the ruleset differs from `ruleset` now, for the drift loop, each difference with the area it
/// is reported in ([`readback::nftables::by_set`]). None before the HAL first loaded it in this run: until
/// then it stands as the HAL found it. The chains in `held` (a gone port's,
/// [`crate::render::black_hole::gone_chains`]) are left out, there or not.
pub async fn firewall_drifted(
    ruleset: &Ruleset,
    converged: &Converged,
    held: &BTreeSet<(String, String, String)>,
) -> Result<Option<Vec<(crate::drift::Area, String)>>, String> {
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
        // A VLAN a port carries no more, which networkd leaves: deleted at once.
        let extra = readback::extra_vlans(os, &seen);
        if !extra.is_empty() {
            let batch: String = extra
                .iter()
                .map(|(link, vlan)| match link.as_str() {
                    crate::render::BRIDGE => format!("vlan del dev {link} vid {vlan} self\n"),
                    _ => format!("vlan del dev {link} vid {vlan}\n"),
                })
                .collect();
            tracing::info!("taking VLANs off the bridge's ports: {}", batch.trim().replace('\n', "; "));
            tools::run_with_input("bridge", &["-force", "-batch", "-"], Some(&batch)).await?;
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        }
        let mislaid = readback::vlans(os, &seen);
        let mut unmanaged: Vec<&str> = seen
            .networkd
            .iter()
            .filter(|l| {
                os.networkd.links.get(&l.name).is_some_and(|ours| l.state == "unmanaged" || by_another(l, ours))
            })
            .map(|l| l.name.as_str())
            .chain(mislaid.iter().map(|(link, _)| link.as_str()).filter(|l| os.networkd.links.contains_key(*l)))
            .collect();
        unmanaged.sort_unstable();
        unmanaged.dedup();
        if !unmanaged.is_empty() && nudged.elapsed() > Duration::from_secs(1) {
            tracing::info!(
                "networkd left {} unmanaged, by another file or with other VLANs: reconfiguring",
                unmanaged.join(", ")
            );
            links::reconfigure(&unmanaged).await?;
            nudged = Instant::now();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
