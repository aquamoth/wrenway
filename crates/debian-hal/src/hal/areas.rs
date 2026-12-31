//! What the core has handed this run, and converging it: every area handed so far rendered
//! together into the OS configuration ([`render::render`]), and each part of it ([`Part`], one per
//! tool) converged once the areas it needs have been handed ([`target`]).

use std::{collections::BTreeSet, io, net::Ipv4Addr, time::Duration, time::Instant};

use wrenway_hal::{Dhcp, HalError, NameFilters, Networks, Radius, RateLimits, Reachability};

use super::{DebianHal, failed};
use crate::{
    changeover::Changeover,
    clock::Timer,
    converge::{self, Converged},
    drift::{Invocations, Part},
    internet_off::Off,
    listening, platform,
    ports::Port,
    radius_disconnect, readback,
    render::{self, Desired, Os, name_filters::Filtered, nftables::Family},
    services, tools,
};

/// What a call of the networks or the DHCP area converges, in order: the networks, the DHCP server
/// on the LAN bridge, then the firewall and the shaping, since NAT, the internet and the WAN's
/// shaping go out of the WAN.
pub(super) const WITH_THE_NETWORKS: [Part; 4] = [Part::Networks, Part::Dhcp, Part::Firewall, Part::Shaping];

/// What a call of the DHCP area converges first when it has the box answer nobody on the LAN
/// untagged (#318): dnsmasq, then the firewall that blocks the other server, before the networks
/// put its port in the bridge.
pub(super) const QUIET_FIRST: [Part; 2] = [Part::Dhcp, Part::Firewall];

/// What a call of an area in the firewall or the shaping converges: the reachability, internet off
/// and rate limits areas, and the internet off area's own timer.
pub(super) const TRAFFIC: [Part; 2] = [Part::Firewall, Part::Shaping];

/// How soon [`DebianHal::keep_internet_off`] tries again when the firewall failed to converge.
pub const RETRY_EVERY: Duration = Duration::from_secs(1);

/// How long the resolver may take with other name filters, a few seconds as a rule, before it goes back to
/// those it had: less than the core waits for the call, or it would take the HAL for gone and never come to
/// the areas after this one.
const FILTERS_WITHIN: Duration = Duration::from_secs(45);

/// What the core has handed this run, and what the HAL remembers of converging it.
#[derive(Default)]
pub(super) struct Areas {
    /// The networks area, once handed: nothing is converged before it.
    pub(super) networks: Option<Networks>,
    /// The DHCP area, once handed: its ports form the LAN bridge. Until then the bridge keeps the
    /// ports it has.
    pub(super) dhcp: Option<Dhcp>,
    /// The DNS servers the WAN lease named when the HAL last looked: the resolver forwards to them.
    pub(super) forwarders: Vec<Ipv4Addr>,
    /// The reachability area, once handed: the firewall is converged once it and the networks area
    /// have been. Until then it stays as it is, closed at boot or as the HAL left it before a restart.
    pub(super) reachability: Option<Reachability>,
    /// The rate limits area, once handed: the shaping is converged once it and the networks area
    /// have been, and the maps that sort traffic into it once the firewall is too.
    pub(super) rate_limits: Option<RateLimits>,
    /// The internet off area, once handed, as the HAL keeps it: a group leaves it when its `until`
    /// comes. Until it is handed the firewall keeps the groups it has, as after a restart.
    pub(super) internet_off: Option<Off>,
    /// The name filters area, once handed, rendered, with its zones in their file. Until it is handed the
    /// resolver stays as it is while it filters, as after a restart.
    pub(super) name_filters: Option<Filtered>,
    /// The RADIUS area, once handed: FreeRADIUS answers nobody until then, and needs no other area.
    pub(super) radius: Option<Radius>,
    pub(super) converged: Converged,
    /// The `InvocationID` of each daemon's unit when the HAL last converged it or read it back.
    pub(super) invocations: Invocations,
    /// Whether the LAN moved under dnsmasq since the served ports' links last dropped: the call
    /// converging it drops them before it answers ([`DebianHal::bounce`]).
    pub(super) moved: bool,
    /// The box's address on each line, and the lines it has just left (#507).
    pub(super) changeover: Changeover,
}

/// One part of the OS configuration, rendered, as the HAL converges it and reads it back.
pub(super) enum Target<'a> {
    /// The routing rules, the bridge, networkd's links and files.
    Networks(&'a Os),
    /// dnsmasq's file and unit.
    Dhcp(&'a Os),
    /// The ruleset.
    Firewall(&'a render::nftables::Ruleset),
    /// The HTBs.
    Shaping(&'a render::rate_limits::Shaping),
    /// The names: Unbound on the LAN address, forwarding to the WAN lease's DNS servers, and
    /// the mDNS responder's file, answering `router.local` and `wrenway.local` on the LAN side.
    Resolver(render::unbound::Unbound, String),
    /// FreeRADIUS's files and unit.
    Radius(render::radius::FreeRadius),
}

/// What `part` converges to in `os`, rendered for `areas`: none until the areas it needs have been
/// handed. This is the one place that says which areas each part waits for (`os` itself waits for
/// the networks area).
pub(super) fn target<'a>(part: Part, areas: &Areas, os: &'a Os) -> Result<Option<Target<'a>>, HalError> {
    Ok(match part {
        Part::Networks => Some(Target::Networks(os)),
        // Until the DHCP area is handed, dnsmasq stays as it is.
        Part::Dhcp => areas.dhcp.is_some().then_some(Target::Dhcp(os)),
        // Rendered once the reachability area has been handed.
        Part::Firewall => os.firewall.as_ref().map(Target::Firewall),
        // Rendered once the rate limits area has been handed.
        Part::Shaping => os.shaping.as_ref().map(Target::Shaping),
        Part::Resolver => resolver(areas)?.map(|(unbound, mdns)| Target::Resolver(unbound, mdns)),
        Part::Radius => radius(areas)?.map(Target::Radius),
    })
}

impl DebianHal {
    /// Converges `parts` of what has been handed in `areas`, in order, each once the areas it needs
    /// have been handed ([`target`]). Before the networks area nothing is, so a HAL restart changes
    /// nothing until the core hands it.
    pub(super) async fn converge(&self, areas: &mut Areas, parts: &[Part]) -> Result<(), HalError> {
        let Some(os) = self.render(areas, &self.lines()).await? else { return Ok(()) };
        for &part in parts {
            let Some(target) = target(part, areas, &os)? else { continue };
            if let Target::Dhcp(os) = &target {
                // The call that moves the LAN under dnsmasq drops the served ports' links as it ends.
                areas.moved |= converge::dnsmasq::moves_lan(os);
            }
            self.converge_target(&target, areas).await?;
        }
        Ok(())
    }

    /// Converges one part, and remembers what converging it tells.
    pub(super) async fn converge_target(&self, target: &Target<'_>, areas: &mut Areas) -> Result<(), HalError> {
        match target {
            Target::Networks(os) => {
                let converged = converge::networks(os).await.map_err(failed);
                // The bridge may have new ports: the probe asks on them at once.
                self.ask_now.notify_one();
                converged
            }
            Target::Dhcp(os) => {
                let converged = converge::dnsmasq::converge(os).await.map_err(failed);
                note_invocation(&mut areas.invocations, render::dnsmasq::UNIT).await;
                converged
            }
            Target::Firewall(firewall) => converge::firewall(firewall, &mut areas.converged).await.map_err(failed),
            Target::Shaping(shaping) => converge::shaping(shaping).await.map_err(failed),
            Target::Resolver(unbound, mdns) => {
                let converged = converge::unbound::converge(unbound).await.map_err(failed);
                note_invocation(&mut areas.invocations, render::unbound::UNIT).await;
                let answering = converge::mdns::converge(mdns).await.map_err(failed);
                note_invocation(&mut areas.invocations, render::mdns::UNIT).await;
                converged.and(answering)
            }
            Target::Radius(radius) => {
                let converged = converge::radius::converge(radius).await.map_err(failed);
                note_invocation(&mut areas.invocations, render::radius::UNIT).await;
                converged
            }
        }
    }

    /// Converges the resolver, once the networks area has been handed: Unbound on the LAN address,
    /// forwarding to the WAN lease's DNS servers. It needs nothing else rendered.
    pub(super) async fn converge_resolver(&self, areas: &mut Areas) -> Result<(), HalError> {
        match resolver(areas)? {
            Some((unbound, mdns)) => self.converge_target(&Target::Resolver(unbound, mdns), areas).await,
            None => Ok(()),
        }
    }

    /// Converges the mDNS responder's file alone, once the networks area has been handed: which groups find
    /// which groups' devices, as the reachability area has it now.
    pub(super) async fn converge_discovery(&self, areas: &mut Areas) -> Result<(), HalError> {
        let Some((_, mdns)) = resolver(areas)? else { return Ok(()) };
        let converged = converge::mdns::converge(&mdns).await.map_err(failed);
        note_invocation(&mut areas.invocations, render::mdns::UNIT).await;
        converged
    }

    /// Converges the resolver and the firewall to the name filters `desired`. When the resolver doesn't
    /// take them, the household goes on with it as it was before, and the call fails.
    pub(super) async fn filter_names(&self, desired: NameFilters) -> Result<(), HalError> {
        // A list may be a million names: rendered beside the calls, and before the areas are locked.
        let rendered = tokio::task::spawn_blocking(move || {
            let (mut filtered, zones) = render::name_filters::render(&desired)?;
            if !filtered.groups.is_empty() {
                filtered.zones = converge::unbound::write_zones(&zones)?;
            }
            Ok(filtered)
        });
        let filtered = rendered.await.unwrap_or_else(|e| Err(e.to_string())).map_err(HalError::Failed);
        let mut areas = self.areas.lock().await;
        let taken = match filtered {
            Ok(filtered) => {
                let before = areas.name_filters.replace(filtered);
                let before = before.unwrap_or_else(converge::unbound::filtered_before);
                let taken = tokio::time::timeout(FILTERS_WITHIN, self.converge_resolver(&mut areas)).await;
                let taken = taken.unwrap_or_else(|_| Err(failed("the resolver took too long to start".into())));
                if let Err(e) = &taken {
                    tracing::error!("the resolver doesn't take the name filters, and answers as before: {e}");
                    areas.name_filters = Some(before);
                    services::reset_failed(render::unbound::UNIT).await.map_err(failed)?;
                    self.converge_resolver(&mut areas).await?;
                }
                taken
            }
            Err(e) => {
                // Handed in this run all the same: nothing waits for it any longer.
                areas.name_filters.get_or_insert_with(converge::unbound::filtered_before);
                self.converge_resolver(&mut areas).await?;
                Err(e)
            }
        };
        let filtered = areas.name_filters.clone().unwrap_or_default();
        if let Err(e) = converge::unbound::keep_filtered(&filtered) {
            tracing::warn!("a HAL that is started again won't know the name filters: {e}");
        }
        self.converge(&mut areas, &[Part::Firewall]).await?;
        taken
    }

    /// Converges FreeRADIUS, once the RADIUS area has been handed. It needs no other area.
    pub(super) async fn converge_radius(&self, areas: &mut Areas) -> Result<(), HalError> {
        match radius(areas)? {
            Some(radius) => self.converge_target(&Target::Radius(radius), areas).await,
            None => Ok(()),
        }
    }

    /// Drops the served ports' links for a moment ([`converge::bounce`]) when the LAN moved under
    /// dnsmasq since they last dropped, so that a device cabled to the box asks for an address in
    /// the new subnet. The call that converged the move does it, last, so the device finds the whole
    /// LAN moved when it asks. The link down is the HAL's own: the ports stay listened on, and the
    /// drift loop, which waits for the same lock, reads them back only once networkd has them
    /// configured again. A failure is logged: the areas are converged all the same.
    pub(super) async fn bounce(&self, areas: &mut Areas) {
        if !areas.moved {
            return;
        }
        let ports = self.lines();
        let os = match self.render(areas, &ports).await {
            Ok(Some(os)) => os,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!("can't drop the served ports' links: {e}");
                return;
            }
        };
        areas.moved = false;
        let served = ports
            .iter()
            .filter(|p| p.interface.as_ref().is_some_and(|i| os.bridge.members.contains(i)))
            .map(|p| p.number);
        let until = Instant::now() + converge::BOUNCE_FOR + listening::CARRIER_BACK_WITHIN;
        self.listening().bounced(served, until);
        if let Err(e) = converge::bounce(&os).await {
            tracing::warn!("dropping the served ports' links: {e}");
        }
    }

    /// Drops the link of the served port `number` for [`converge::BOUNCE_FOR`], so that the one
    /// device cabled to it asks for an address again: the core asks it when that device moved to
    /// another access group. It answers once the link is down; a task of its own brings it up again
    /// and waits for networkd to have it configured, holding the areas' lock all along, so the drift
    /// loop reads nothing back meanwhile and the next call waits. The port stays listened on, as at
    /// the HAL's own bounce. Refused for a port that isn't served now (the WAN, another router's, an
    /// unplugged NIC), and before the networks area is handed.
    pub(super) async fn bounce_port(&self, number: u32) -> Result<(), HalError> {
        let areas = self.areas.clone().lock_owned().await;
        let ports = self.lines();
        let not_served = || HalError::Failed(format!("port {number} isn't served, so its link isn't dropped"));
        let os = self.render(&areas, &ports).await?.ok_or_else(not_served)?;
        let link = ports
            .iter()
            .find(|p| p.number == number)
            .and_then(|p| p.interface.clone())
            .filter(|interface| os.bridge.members.contains(interface))
            .ok_or_else(not_served)?;
        let until = Instant::now() + converge::BOUNCE_FOR + listening::CARRIER_BACK_WITHIN;
        self.listening().bounced([number], until);
        converge::link_down(&link).await.map_err(failed)?;
        // The port no longer gets the searches and broadcasts of the group the device was in.
        let groups = areas.reachability.iter().flat_map(|r| &r.groups).map(|g| g.id.as_str());
        if let Err(e) = converge::nftables::forget_port(&link, groups).await {
            tracing::warn!("{link} still gets what its former group's devices send to everyone: {e}");
        }
        tokio::spawn(async move {
            tokio::time::sleep(converge::BOUNCE_FOR).await;
            if let Err(e) = converge::link_back_up(&os, &link).await {
                tracing::warn!("bringing {link} up again: {e}");
            }
            drop(areas);
        });
        Ok(())
    }

    /// Sends the switch or access point at `client`, one of the RADIUS area's clients, a RADIUS
    /// Disconnect for `hardware_address`, signed with the area's secret ([`converge::radius::disconnect`]),
    /// so that it lets the device go: the core asks it when that device moved to another access group.
    /// It answers once the request is sent; a task of its own logs what the switch answered. Refused
    /// for a client the RADIUS area doesn't name, a hardware address that isn't one, and before the
    /// area is handed.
    pub(super) async fn radius_disconnect(&self, client: &str, hardware_address: &str) -> Result<(), HalError> {
        let disconnect = {
            let areas = self.areas.lock().await;
            let radius = areas.radius.as_ref().ok_or_else(|| {
                HalError::Failed("the RADIUS area hasn't been handed, so no Disconnect is sent".into())
            })?;
            radius_disconnect::disconnect(radius, client, hardware_address).map_err(HalError::Failed)?
        };
        converge::radius::disconnect(&disconnect).await.map_err(failed)
    }

    /// The desired state of every area in `areas` on `ports` as they are now, reading from the box
    /// what the areas handed so far leave open (the bridge's ports, the groups whose internet is
    /// off), rendered ([`render::render`]): the OS configuration, once the networks area has been
    /// handed.
    pub(super) async fn render(&self, areas: &Areas, ports: &[Port]) -> Result<Option<Os>, HalError> {
        // Every area the core hands is named here, so none can be left out of the desired state.
        let Areas {
            networks,
            dhcp,
            reachability,
            rate_limits,
            internet_off,
            name_filters,
            radius: _,
            forwarders: _,
            converged: _,
            invocations: _,
            moved: _,
            changeover,
        } = areas;
        let Some(networks) = networks.clone() else { return Ok(None) };
        let dhcp = match dhcp {
            Some(dhcp) => dhcp.clone(),
            // dnsmasq waits for the DHCP area, so its hosts aren't needed until then.
            None => Dhcp {
                ports: readback::bridged(&tools::networkd_files().map_err(HalError::Failed)?, ports),
                ..Dhcp::default()
            },
        };
        let internet_off = match (internet_off, reachability) {
            (Some(off), _) => off.groups().map(render::nftables::mark).collect(),
            // No firewall is rendered yet.
            (None, None) => BTreeSet::new(),
            // Not handed in this run: the groups the firewall has stay off, so a HAL restart turns
            // nobody's internet on before the core hands the area again.
            (None, Some(_)) => kept_internet_off().await.map_err(failed)?,
        };
        let desired = Desired {
            networks,
            dhcp,
            reachability: reachability.clone(),
            internet_off,
            name_filters: name_filters.clone().unwrap_or_default(),
            radio: crate::interfaces::radio(&self.sysfs),
            rate_limits: rate_limits.clone(),
            ssh: self.ssh,
            reachable_for_ms: self.reachable_for_ms,
            dhcp_t1_t2: self.dhcp_t1_t2,
            leased: changeover.leased().clone(),
            left: changeover.left(),
        };
        let os = render::render(&desired, ports).map_err(HalError::Failed)?;
        Ok(Some(os.on(platform::now())))
    }

    /// Keeps the internet off area by the HAL's own `timer`, for as long as the HAL runs: it wakes
    /// when a group's `until` comes, or the clock jumps past it, and turns that group's internet
    /// back on, with no call from the core. A firewall that fails to converge then is tried again
    /// every [`RETRY_EVERY`]. It ends only when the timer fails.
    pub async fn keep_internet_off(&self, mut timer: impl Timer) -> io::Result<()> {
        let mut failing = false;
        loop {
            let next = {
                let mut areas = self.areas.lock().await;
                let ended = areas.internet_off.as_mut().map(|off| off.end(timer.now())).unwrap_or_default();
                for id in &ended {
                    tracing::info!("the internet of {id:?} is back on: its time came");
                }
                if !ended.is_empty() || failing {
                    failing = self.converge(&mut areas, &TRAFFIC).await.is_err();
                }
                let next = areas.internet_off.as_ref().and_then(Off::next_end);
                let retry = failing.then(|| timer.now() + RETRY_EVERY);
                next.into_iter().chain(retry).min()
            };
            timer.arm(next)?;
            tokio::select! {
                () = self.internet_off_handed.notified() => {}
                tick = timer.tick() => { tick?; }
            }
        }
    }
}

/// The names for `areas`, once the networks area has been handed: Unbound on the LAN address and
/// the appliance's address in each group subnet, forwarding to the WAN lease's DNS servers; and
/// the mDNS responder's file, answering on the bridge and each group VLAN's device.
pub(super) fn resolver(areas: &Areas) -> Result<Option<(render::unbound::Unbound, String)>, HalError> {
    let Some(networks) = &areas.networks else { return Ok(None) };
    if areas.name_filters.is_none() && converge::unbound::filters() {
        return Ok(None);
    }
    let lan = render::lan(networks).map_err(HalError::Failed)?;
    let groups = render::group_subnets(networks).map_err(HalError::Failed)?;
    let groups: Vec<(String, Ipv4Addr)> = groups.into_iter().map(|(id, group)| (id, group.address)).collect();
    let vlans = render::group_vlans(networks).map_err(HalError::Failed)?;
    let lan_side = render::nftables::LanSide::of(&vlans);
    let views = groups.iter().map(|(id, _)| (id.clone(), render::unbound::group_view(id))).collect();
    let addresses = render::group_addresses(networks).map_err(HalError::Failed)?;
    let filtered = areas.name_filters.as_ref();
    let listeners = filtered.map(|f| render::name_filters::listeners(f, &addresses, &views)).unwrap_or_default();
    let unbound = render::unbound::render(lan.address, &groups, &areas.forwarders);
    let unbound = unbound.filtering(&listeners).on(platform::now());
    let subnets = render::subnets_by_group(networks).map_err(HalError::Failed)?;
    let (between, unlisted) = match &areas.reachability {
        Some(reachability) => {
            (render::mdns::groups_of(reachability, &subnets), render::mdns::unlisted_of(reachability, &subnets))
        }
        // Not handed in this run: the groups the file names stay, as the firewall's do.
        None => converge::mdns::groups_now().map_err(failed)?,
    };
    Ok(Some((unbound, render::mdns::config(&lan_side.interfaces(), &between, &unlisted))))
}

/// FreeRADIUS's files for the RADIUS area, once it has been handed.
pub(super) fn radius(areas: &Areas) -> Result<Option<render::radius::FreeRadius>, HalError> {
    let files = areas.radius.as_ref().map(render::radius::render).transpose().map_err(HalError::Failed)?;
    Ok(files.map(|files| files.on(platform::now())))
}

/// Remembers the run `unit` is in now, after the HAL converged it.
async fn note_invocation(invocations: &mut Invocations, unit: &str) {
    if let Ok(id) = services::invocation(unit).await {
        invocations.seen(unit, &id);
    }
}

/// Logs it when `unit` was started again since the HAL last looked: by systemd after a crash, or by
/// a person. Not a drift by itself: what it runs is read back next.
pub(super) async fn restarted(invocations: &mut Invocations, unit: &str) {
    if let Ok(id) = services::invocation(unit).await
        && invocations.seen(unit, &id)
    {
        tracing::info!("{unit} was started again behind the HAL's back: reading it back");
    }
}

/// The marks of the groups whose internet is off in the firewall now: none before the HAL first
/// converged it.
async fn kept_internet_off() -> Result<BTreeSet<u32>, String> {
    let listing = tools::nft_listing().await?;
    let key =
        (Family::Inet.as_str().to_string(), render::nftables::TABLE.to_string(), render::internet_off::NAME.into());
    let elements = listing.elements.get(&key).into_iter().flatten();
    Ok(elements.filter_map(|e| e.address.parse().ok()).collect())
}
