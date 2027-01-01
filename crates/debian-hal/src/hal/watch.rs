//! What the HAL does on its own, for as long as it runs: it looks at what each port sees upstream
//! and what it runs at, probes for another router, hears every hardware address on the ports and the
//! tagged frames the bridge drops on them, refuses a renewal with a DHCP server the box isn't, and
//! follows the DHCP server's leases, the neighbour table, the WAN lease's DNS servers, the RADIUS
//! requests FreeRADIUS accepted, and the phones plugged in: whether each shares its internet, and whether
//! it is on the home's own network too.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use wrenway_hal::RadiusRequest;

use super::{AskedOfPhones, DebianHal, LOOK_UPSTREAM_EVERY};
use crate::{
    announced, at_home, changeover,
    drift::Part,
    hearing::{self, Frame, Hearing},
    holding::{self, Holding},
    interfaces,
    internet::{self, Schedule},
    link_speed::{self, LinkSettings},
    links,
    listening::{self, Listening},
    openwrt,
    phones::{self, Phones},
    platform,
    ports::Port,
    probe::{self, Heard, OnVlans},
    radius_requests, readback,
    render::{BRIDGE, radius::REQUEST_TAG},
    renewal, tools,
    upstream::{self, Held, LeaseId, Obtained},
};

impl DebianHal {
    /// Looks at what each port sees upstream, and what it runs at, every [`LOOK_UPSTREAM_EVERY`], and
    /// as each internet check ends, for as long as the HAL runs, and reports each change. The internet check runs
    /// over each lease when [`Schedule`] says. What the HAL knows of each lease is kept in `kept` (a
    /// file in its runtime directory) when there is one, so it survives the HAL's restarts.
    pub async fn watch_upstream(&self, kept: Option<PathBuf>, passing_every: Duration, failing_every: Duration) {
        let mut obtained: Obtained = kept
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut saved = obtained.clone();
        let mut schedule = Schedule::with_intervals(passing_every, failing_every);
        let mut checks: FuturesUnordered<BoxFuture<'static, (Held, Result<(), String>)>> = FuturesUnordered::new();
        // Why each port's check failed last, while it fails.
        let mut failing: BTreeMap<u32, String> = BTreeMap::new();
        let mut every = tokio::time::interval(LOOK_UPSTREAM_EVERY);
        loop {
            tokio::select! {
                _ = every.tick() => self.look_at_phones().await,
                Some((held, result)) = checks.next(), if !checks.is_empty() => {
                    let lease = LeaseId::from(&held.lease);
                    let passed = result.is_ok();
                    schedule.ended(held.port, lease, passed, Instant::now());
                    let changed = obtained.checked(held.port, lease, passed, self.clock.now().now);
                    // Each pass after a failure is logged, and each new reason for a failure.
                    match &result {
                        Ok(()) if changed => tracing::info!("line {}: the internet check passes", held.port),
                        Err(e) if failing.get(&held.port) != Some(e) => {
                            tracing::info!("line {}: the internet check fails: {e}", held.port);
                        }
                        _ => {}
                    }
                    match result {
                        Ok(()) => failing.remove(&held.port),
                        Err(e) => failing.insert(held.port, e),
                    };
                }
            }
            let links = match links::list().await {
                Ok(links) => links,
                Err(e) => {
                    // networkd isn't up yet, or is restarting: what the ports saw last stands.
                    tracing::debug!("can't read networkd's links: {e}");
                    continue;
                }
            };
            let ports = self.ports();
            let now = Instant::now();
            let up = ports.iter().map(|port| {
                let link = port.interface.as_ref().and_then(|i| links.iter().find(|l| &l.name == i));
                (port.number, link.is_some_and(|l| l.carrier))
            });
            if self.listening().links(up, now) {
                // A link came up: the probe asks there at once.
                self.ask_now.notify_one();
            }
            let speeds = ports.iter().map(|port| {
                let link = port.interface.as_ref().and_then(|i| links.iter().find(|l| &l.name == i));
                // Read with no carrier too: a port with no link still tells what it advertises.
                let settings = link.and_then(|l| link_settings(&l.name));
                link_speed::port_speed(port.number, link.is_some_and(|l| l.carrier), settings.as_ref())
            });
            self.observations.speeds(speeds.collect());
            let lines = self.lines();
            let held = upstream::held(&lines, &links);
            self.follow_leaving(&held).await;
            // Each port with a lease is checked, and of the phones only those the core asks for.
            let checked: Vec<Held> = {
                let asked = self.asked_of_phones();
                let is_asked = |line: u32| line < wrenway_hal::MOBILE_FROM || asked.checked.contains(&line);
                obtained.unchecked(|line| !is_asked(line));
                held.into_iter().filter(|h| is_asked(h.port)).collect()
            };
            for held in schedule.due(&checked, Instant::now()) {
                checks.push(Box::pin(async move {
                    let result = internet::check(&held).await;
                    (held, result)
                }));
            }
            let offers = self.heard().offers(Instant::now());
            let mut upstreams = obtained.upstreams(&lines, &links, &offers, self.clock.now().now);
            self.listening().mark(&mut upstreams, now);
            if let Some(path) = kept.as_ref().filter(|_| obtained != saved) {
                saved = obtained.clone();
                let json = serde_json::to_string(&obtained).expect("JSON");
                if let Err(e) = std::fs::write(path, json) {
                    tracing::warn!("{}: {e}", path.display());
                }
            }
            self.observations.upstreams(upstreams);
            self.follow_wan_dns(&lines, &links).await;
        }
    }

    /// Looks which phones are plugged in, reports them, and gives each that shares its internet for the
    /// first time a DHCP client. It looks again a second later when an area is being converged, since the
    /// drift loop may not read the box back between the two.
    async fn look_at_phones(&self) {
        let sys = &self.sysfs;
        let mut now = if platform::openwrt() { Vec::new() } else { phones::plugged_in(sys) };
        now.extend(self.phone_stand_in.as_deref().and_then(|value| phones::stand_in(sys, value)));
        let Ok(mut areas) = self.areas.try_lock() else { return };
        let (changed, report) = {
            let mut phones = self.phones();
            let before = phones.lines();
            phones.see(now);
            (phones.lines() != before, phones.report())
        };
        self.observations.mobile(report);
        if changed {
            // A failure is logged, and the drift loop converges it again.
            let _ = self.converge(&mut areas, &[Part::Networks, Part::Firewall, Part::Shaping]).await;
        }
    }

    /// Follows the box's address on each line by the leases `held`, and ends what is open on a line it has
    /// just left ([`changeover`]). A call converging now is waited for by looking again a second later.
    async fn follow_leaving(&self, held: &[Held]) {
        let Ok(mut areas) = self.areas.try_lock() else { return };
        let lines = areas.networks.as_ref().map(|n| [n.wan, n.leaving]).unwrap_or_default();
        let readdressed = areas.changeover.leases(held, lines);
        let due = areas.changeover.due(Instant::now());
        #[cfg(target_os = "linux")]
        if due != changeover::Due::default()
            && let Err(e) = changeover::end(&due).await
        {
            tracing::warn!("can't end the connections of a line the box left: {e}");
        }
        if readdressed || !due.everything.is_empty() {
            let _ = self.converge(&mut areas, &[Part::Networks, Part::Firewall]).await;
        }
    }

    /// Tells whether the phone in use, and each other one that is tried during an outage, is on the home's
    /// own network too, for as long as the HAL runs ([`at_home`]).
    #[cfg(target_os = "linux")]
    pub async fn find_the_phone_at_home(&self) {
        use std::hash::BuildHasher;

        use crate::packet::PacketSocket;

        /// How often it asks: until it knows, and from then on, as the phone may join under another
        /// hardware address.
        const EVERY: Duration = Duration::from_secs(2);
        const KNOWN_EVERY: Duration = Duration::from_secs(10);

        let run = std::hash::RandomState::new().hash_one(Instant::now());
        let mut heard: Option<PacketSocket> = None;
        // When each was asked last, by its line, and the interface it is on by index: what comes back in
        // on one of those was never at home.
        let mut asked: BTreeMap<u32, (Instant, Option<String>)> = BTreeMap::new();
        let mut every = tokio::time::interval(EVERY);
        loop {
            // The socket is there only while a phone is in use or tried.
            let received = async {
                match &heard {
                    Some(socket) => socket.receive().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = every.tick() => {}
                received = received => {
                    match received {
                        Ok((received, frame)) if !received.outgoing => {
                            let on = Some(received.index.to_string());
                            let outside = asked.values().any(|(_, interface)| *interface == on);
                            if let Some((from, line)) = at_home::sender(&frame, run).filter(|_| !outside) {
                                let mut phones = self.phones();
                                if phones.is_at_home(line, from.to_string()) {
                                    tracing::info!("the phone of line {line} is on the home's own network, as {from}");
                                    self.observations.mobile(phones.report());
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            tracing::warn!("the packet socket the phones are looked for on: {e}");
                            heard = None;
                        }
                    }
                    continue;
                }
            }
            let checked = self.asked_of_phones().checked.clone();
            let tried: Vec<(u32, String, bool)> = {
                let phones = self.phones();
                let lines = phones.lines().into_iter().filter(|phone| checked.contains(&phone.number));
                lines.filter_map(|p| Some((p.number, p.interface?, phones.known_at_home(p.number)))).collect()
            };
            asked.retain(|line, _| tried.iter().any(|(tried, ..)| tried == line));
            if tried.is_empty() {
                heard = None;
                continue;
            }
            if heard.is_none() {
                match PacketSocket::open(&at_home::FILTER) {
                    Ok(socket) => heard = Some(socket),
                    Err(e) => tracing::warn!("can't open the packet socket to look for the phones on: {e}"),
                }
            }
            for (line, interface, known) in tried {
                if known && asked.get(&line).is_some_and(|(at, _)| at.elapsed() < KNOWN_EVERY) {
                    continue;
                }
                asked.insert(line, (Instant::now(), interfaces::index(&self.sysfs, &interface)));
                if let Err(e) = ask_through(&interface, &at_home::payload(run, line)).await {
                    tracing::debug!("can't send through {interface}: {e}");
                }
            }
        }
    }

    pub(super) fn phones(&self) -> std::sync::MutexGuard<'_, Phones> {
        self.phones.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn asked_of_phones(&self) -> std::sync::MutexGuard<'_, AskedOfPhones> {
        self.asked_of_phones.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Asks for an address on each served port every [`probe::ASK_EVERY`], and at once when the
    /// bridge or a link may have changed, and on each port the HAL listens on every
    /// [`listening::ASK_EVERY`], for as long as the HAL runs; and remembers each offer from another
    /// router that answers, for [`Self::watch_upstream`] to report. It never takes one. On the same
    /// socket it refuses each renewal on a served port with a DHCP server that isn't the box, in that
    /// server's name ([`crate::renewal`]), and hears each device that asks again for an address, so
    /// that the lease dnsmasq grants it next is told as asked again ([`crate::renewal::asking`], #182),
    /// and what every device's DHCP client sends as it asks, which its lease carries (#224). And on
    /// each port where the DHCP area has it hold an address in another server's range, it asks for
    /// that server's lease, renews it and drops it ([`crate::holding`], #318).
    #[cfg(target_os = "linux")]
    pub async fn probe(&self) {
        use crate::{packet::PacketSocket, probe::Look, readback::ip};

        let socket = loop {
            match PacketSocket::open_telling_tags(&crate::packet::DHCP_REPLIES_AND_REQUESTS) {
                Ok(socket) => break socket,
                Err(e) => tracing::warn!("can't open the probe's packet socket: {e}"),
            }
            tokio::time::sleep(probe::ASK_EVERY).await;
        };
        let mut look = Look::default();
        // When the HAL last logged refusing each device's renewal with each server.
        let mut refused = BTreeMap::new();
        let mut every = tokio::time::interval(listening::ASK_EVERY);
        // When it last asked on every port, the served ones too.
        let mut asked_all: Option<Instant> = None;
        let mut xid =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        // The bridge's addresses, as last listed.
        let mut on_bridge = Vec::new();
        loop {
            let mut all = false;
            tokio::select! {
                _ = every.tick() => {}
                () = self.ask_now.notified() => all = true,
                received = socket.receive() => {
                    match received {
                        Ok((received, frame)) if !received.outgoing => {
                            // An offer on a VLAN the box uses, tagged, is that VLAN's (#319), never
                            // the port's lease.
                            if let Some(vlan) = probe::vlan_of(received.tag) {
                                let offer = probe::offer(&frame);
                                if let Some((port, offer)) = offer.and_then(|o| Some((look.port_of(received.index, &o)?, o))) {
                                    tracing::debug!("port {port}, VLAN {vlan}: {} offers {}", offer.server, offer.address);
                                    self.on_vlans().heard(port, vlan, offer, Instant::now());
                                }
                            }
                            let offer = probe::offer(&frame).filter(|_| received.tag.is_none());
                            if let Some((port, offer)) = offer.and_then(|o| Some((look.port_of(received.index, &o)?, o))) {
                                tracing::debug!("port {port}: {} offers {}", offer.server, offer.address);
                                self.heard().heard(port, offer, Instant::now());
                            }
                            // The answer to a request for the address held on a port (#318).
                            let answer = probe::answer(&frame).filter(|_| received.tag.is_none());
                            if let Some((port, answer)) = answer.and_then(|a| Some((look.asked_on(received.index, &a)?, a))) {
                                let changes = self.holding().answered(port, &answer, Instant::now(), self.clock.now().now);
                                if !changes.is_empty() {
                                    self.hold(changes).await;
                                }
                            }
                            let renewal = renewal::renewal(&frame);
                            if let Some(((port, from), renewal)) =
                                renewal.and_then(|r| Some((look.refuses(received.index, &r)?, r)))
                            {
                                refuse(&socket, &mut refused, received.index, port, from, &renewal).await;
                            }
                            // What its DHCP client sent goes with its lease (#224); a device that
                            // asks again for an address, maybe plugged in elsewhere, has the lease
                            // dnsmasq grants it next told as such (#182).
                            if let Some(request) = renewal::asking(&frame) {
                                let now = wrenway_hal::Time(jiff::Timestamp::now());
                                let client = request.client.to_string();
                                self.observations.client_sent(&client, request.sent, now);
                                if request.asking == renewal::Asking::Again {
                                    self.observations.asked_again(&client, request.xid, now);
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            tracing::warn!("the probe's packet socket: {e}");
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                    }
                    continue;
                }
            }
            let now = Instant::now();
            let (listening, up) = {
                let listening = self.listening();
                (listening.listening(now), listening.up())
            };
            match tools::run("ip", &["-j", "address", "show"]).await.and_then(|json| ip::links(&json)) {
                Ok(links) => {
                    look = Look::new(&self.ports(), &links, &listening).quiet(self.holding().quiet());
                    on_bridge = links.iter().find(|l| l.name == BRIDGE).map(|l| l.ipv4.clone()).unwrap_or_default();
                    // The bridge may have come up since the HAL began to hear (#443).
                    let box_address = self.hearing().box_address(&links);
                    self.observations.box_address(box_address);
                }
                Err(e) => tracing::debug!("can't list the links: {e}"),
            }
            self.heard().keep_only(&up);
            self.on_vlans().keep_only(&up);
            all |= asked_all.is_none_or(|at| now.saturating_duration_since(at) >= probe::ASK_EVERY);
            if all {
                asked_all = Some(now);
            }
            for (index, hardware) in look.asking(all) {
                xid = xid.wrapping_add(1);
                if let Err(e) = socket.send(index, &probe::discover(hardware, xid)).await {
                    tracing::debug!("can't ask for an address as {hardware}: {e}");
                }
            }
            // On each VLAN the box uses, on each served port (#319).
            let vlans = self.on_vlans().vlans().to_vec();
            for (index, hardware) in look.asking_tagged().filter(|_| all) {
                for vlan in &vlans {
                    xid = xid.wrapping_add(1);
                    if let Err(e) = socket.send(index, &probe::tagged(&probe::discover(hardware, xid), *vlan)).await {
                        tracing::debug!("can't ask for an address on VLAN {vlan} as {hardware}: {e}");
                    }
                }
            }
            let on_vlans = self.on_vlans().report(now);
            self.observations.vlan_servers(on_vlans);
            // The addresses held in another server's range (#318): what ended, what to ask for, and
            // what something took off the bridge.
            let offers = self.heard().offers(now);
            let (asks, changes) = {
                let mut holding = self.holding();
                let mut changes = holding.ended(now, |port| look.served(port));
                let client = |port| look.port(port).map(|(_, hardware)| hardware);
                let asks = holding.asks(&offers, now, client, || {
                    xid = xid.wrapping_add(1);
                    xid
                });
                changes.extend(holding.missing(&on_bridge, now));
                (asks, changes)
            };
            for ask in asks {
                let Some((index, hardware)) = look.port(ask.port) else { continue };
                tracing::debug!("port {}: asking {} for {}", ask.port, ask.server, ask.address);
                if let Err(e) = socket.send(index, &probe::request(hardware, ask.xid, ask.address, ask.server)).await {
                    tracing::debug!("can't ask for {} as {hardware}: {e}", ask.address);
                }
            }
            if !changes.is_empty() {
                self.hold(changes).await;
            }
        }
    }

    /// Puts each address held in another DHCP server's range on the LAN bridge, for what is left of
    /// its lease, or takes it off (#318), and reports what is held then.
    async fn hold(&self, changes: Vec<holding::Change>) {
        for change in changes {
            match change {
                holding::Change::Hold { address, prefix, seconds } => {
                    let (held, lasts) = (format!("{address}/{prefix}"), seconds.to_string());
                    let args =
                        ["address", "replace", &held, "dev", BRIDGE, "valid_lft", &lasts, "preferred_lft", &lasts];
                    match tools::run("ip", &args).await {
                        Ok(_) => {
                            tracing::info!("holding {held} on the LAN for {seconds} s, another DHCP server's lease")
                        }
                        Err(e) => tracing::warn!("can't hold {held} on the LAN: {e}"),
                    }
                }
                holding::Change::Drop { address, prefix } => {
                    let held = format!("{address}/{prefix}");
                    // The kernel took it off at its lease's end already, as a rule.
                    let _ = tools::run("ip", &["address", "del", &held, "dev", BRIDGE]).await;
                    tracing::info!("no longer holding {held} on the LAN");
                }
            }
        }
        let report = self.holding().report();
        self.observations.held(report);
    }

    /// Keeps hairpin on each interface of the box's own radio in the LAN bridge, for as long as the
    /// HAL runs, whoever started hostapd last ([`super::wifi::keep_hairpin`]).
    pub async fn keep_hairpin(&self) {
        super::wifi::keep_hairpin(&self.sysfs).await;
    }

    /// Sees a radio that comes or goes after the handshake, for as long as the HAL runs: a card may take
    /// seconds to load its firmware, and a USB one is plugged in and out (#504). The handshake alone tells
    /// of the radio, so once that is no longer what it told, the observation streams end, and the core
    /// connects again, which hands over every area as ever.
    pub async fn watch_radios(&self) {
        let mut there = None;
        let mut every = tokio::time::interval(super::wifi::LOOK_AT_RADIOS_EVERY);
        loop {
            every.tick().await;
            let now = super::wifi::there(&self.sysfs);
            if there.as_ref() == Some(&now) {
                continue;
            }
            let came_or_went = there.replace(now).is_some();
            let radio = super::wifi::told(&self.sysfs).await;
            let told = *self.told_radio.lock().unwrap_or_else(|p| p.into_inner());
            if came_or_went || told.is_some_and(|told| told != radio) {
                tracing::info!("the box's own radio isn't as the core was told: it connects again");
                self.observations.end();
            }
        }
    }

    /// Hears every hardware address a frame comes in from on the box's ports and on its own Wi-Fi, for
    /// as long as the HAL runs, and reports what it heard: once as soon as it listens, with nobody in
    /// it, and again each time it hears someone new, or someone heard already somewhere else
    /// ([`crate::hearing`]). The links are listed again when a frame comes in on an interface the HAL
    /// doesn't know, which a NIC plugged in since makes, or the radio as it starts serving a Wi-Fi; and
    /// every [`LOOK_AT_VLANS_EVERY`], since the filter drops such a frame from someone heard already.
    #[cfg(target_os = "linux")]
    pub async fn hear(&self) {
        use crate::{packet::PacketSocket, readback::ip};

        let list = || async {
            match tools::run("ip", &["-j", "address", "show"]).await.and_then(|json| ip::links(&json)) {
                Ok(links) => self.hearing().links(&self.ports(), &crate::interfaces::radio(&self.sysfs), &links),
                Err(e) => {
                    tracing::warn!("hearing can't list the links: {e}");
                    false
                }
            }
        };
        list().await;
        let socket = loop {
            match PacketSocket::open(&self.hearing().filter()) {
                Ok(socket) => break socket,
                Err(e) => tracing::warn!("can't open the packet socket to hear the ports on: {e}"),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        self.observations.heard(self.hearing().report());
        let mut every = tokio::time::interval(LOOK_AT_VLANS_EVERY);
        loop {
            let received = tokio::select! {
                _ = every.tick() => {
                    if list().await
                        && let Err(e) = socket.set_filter(&self.hearing().filter())
                    {
                        tracing::warn!("can't tell the packet socket where it hears now: {e}");
                    }
                    continue;
                }
                received = socket.receive() => received,
            };
            let (received, frame) = match received {
                Ok(received) => received,
                Err(e) => {
                    tracing::warn!("the packet socket the ports are heard on: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            let Some(source) = hearing::source(&frame).filter(|_| !received.outgoing) else { continue };
            let mut heard = self.hearing().frame(received.index, source);
            if heard == Frame::NoPort {
                list().await;
                heard = self.hearing().frame(received.index, source);
                if heard == Frame::NoPort {
                    self.hearing().elsewhere(source);
                }
            }
            match heard {
                Frame::New => tracing::info!("heard {source} {}", self.hearing().whereabouts(source)),
                Frame::Moved => tracing::info!("heard {source} {}: it moved", self.hearing().whereabouts(source)),
                Frame::Known | Frame::NoPort => {}
            }
            if matches!(heard, Frame::New | Frame::Moved) {
                self.observations.heard(self.hearing().report());
            }
            if heard != Frame::Known
                && let Err(e) = socket.set_filter(&self.hearing().filter())
            {
                tracing::warn!("can't tell the packet socket whom it has heard: {e}");
            }
        }
    }

    /// Hears the tagged frames the bridge drops on a served port that doesn't carry their VLAN, for
    /// as long as the HAL runs ([`crate::dropped_vlans`]): logs each port and VLAN (a warning, again
    /// every so often while it goes on), and reports them, once as soon as it listens and again each
    /// time they change. It reads what each served port carries from the bridge every
    /// [`LOOK_AT_VLANS_EVERY`].
    #[cfg(target_os = "linux")]
    pub async fn hear_dropped_vlans(&self) {
        use crate::{
            dropped_vlans::{Dropping, Said},
            packet::PacketSocket,
            readback::ip,
        };

        let mut dropping = Dropping::default();
        let socket = loop {
            match PacketSocket::open_telling_tags(&dropping.filter(Instant::now())) {
                Ok(socket) => break socket,
                Err(e) => tracing::warn!("can't open the packet socket to hear dropped VLANs on: {e}"),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        let log = |said: Said| match said {
            Said::Dropping { .. } => tracing::warn!("{said}"),
            Said::Carried { .. } | Said::Quiet { .. } => tracing::info!("{said}"),
        };
        let mut every = tokio::time::interval(LOOK_AT_VLANS_EVERY);
        // Whether it has told the bridge's VLANs it can't read, since it last could.
        let mut unread = false;
        loop {
            tokio::select! {
                _ = every.tick() => {
                    let listed = async {
                        let links = ip::links(&tools::run("ip", &["-j", "address", "show"]).await?)?;
                        let vlans = ip::bridge_vlans(&tools::run("bridge", &["-j", "vlan", "show"]).await?)?;
                        Ok::<_, String>((links, vlans))
                    };
                    match listed.await {
                        Ok((links, vlans)) => {
                            unread = false;
                            dropping.links(&self.ports(), &links, &vlans).into_iter().for_each(log);
                        }
                        Err(e) if !unread => {
                            unread = true;
                            tracing::warn!("can't read which VLANs the served ports carry, for the dropped VLANs: {e}");
                        }
                        Err(_) => {}
                    }
                    dropping.forget(Instant::now()).into_iter().for_each(log);
                }
                received = socket.receive() => match received {
                    Ok((received, frame)) => {
                        let (Some(tag), Some(source)) = (received.tag, hearing::source(&frame)) else { continue };
                        if received.outgoing {
                            continue;
                        }
                        match dropping.frame(received.index, tag, source, Instant::now()) {
                            Some(said) => log(said),
                            None => continue,
                        }
                    }
                    Err(e) => {
                        tracing::warn!("the packet socket dropped VLANs are heard on: {e}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                },
            }
            self.observations.dropped_vlans(dropping.report());
            if let Err(e) = socket.set_filter(&dropping.filter(Instant::now())) {
                tracing::warn!("can't tell the packet socket which dropped VLANs it has heard: {e}");
            }
        }
    }

    /// Hears each neighbour's LLDP on the ports, for as long as the HAL runs ([`crate::lldp`]): logs
    /// each that comes, tells something else or goes, and reports them, once as soon as it listens and
    /// again each time they change. It lists the links every [`LOOK_AT_VLANS_EVERY`], to tell which
    /// interface is which port and the box's own hardware addresses, and has each port take in LLDP's
    /// group address, which a NIC outside the bridge otherwise drops.
    #[cfg(target_os = "linux")]
    pub async fn hear_lldp(&self) {
        use std::collections::BTreeSet;

        use crate::{
            lldp::{FILTER, NEAREST_BRIDGE, Neighbours},
            packet::PacketSocket,
            readback::ip,
        };

        let mut neighbours = Neighbours::default();
        let socket = loop {
            match PacketSocket::open(&FILTER) {
                Ok(socket) => break socket,
                Err(e) => tracing::warn!("can't open the packet socket to hear LLDP on: {e}"),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        // The interfaces that take in LLDP's group address for this socket.
        let mut taking_in = BTreeSet::new();
        let mut every = tokio::time::interval(LOOK_AT_VLANS_EVERY);
        // Whether it has told the links it can't list, since it last could.
        let mut unlisted = false;
        loop {
            tokio::select! {
                _ = every.tick() => {
                    match tools::run("ip", &["-j", "address", "show"]).await.and_then(|json| ip::links(&json)) {
                        Ok(links) => {
                            unlisted = false;
                            neighbours.links(&self.ports(), &links);
                            let indexes: BTreeSet<u32> = neighbours.indexes().collect();
                            taking_in.retain(|index| indexes.contains(index));
                            for index in indexes {
                                if !taking_in.contains(&index) {
                                    match socket.take_in(index, NEAREST_BRIDGE.0) {
                                        Ok(()) => { taking_in.insert(index); }
                                        Err(e) => tracing::warn!("interface {index} can't take in LLDP's group address: {e}"),
                                    }
                                }
                            }
                        }
                        Err(e) if !unlisted => {
                            unlisted = true;
                            tracing::warn!("can't list the links, for LLDP: {e}");
                        }
                        Err(_) => {}
                    }
                    neighbours.forget(Instant::now()).into_iter().for_each(|said| tracing::info!("{said}"));
                }
                received = socket.receive() => match received {
                    Ok((received, frame)) => {
                        if received.outgoing {
                            continue;
                        }
                        match neighbours.frame(received.index, &frame, Instant::now()) {
                            Some(said) => tracing::info!("{said}"),
                            None => continue,
                        }
                    }
                    Err(e) => {
                        tracing::warn!("the packet socket LLDP is heard on: {e}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                },
            }
            self.observations.lldp(neighbours.report());
        }
    }

    pub(super) fn hearing(&self) -> std::sync::MutexGuard<'_, Hearing> {
        self.hearing.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn heard(&self) -> std::sync::MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn listening(&self) -> std::sync::MutexGuard<'_, Listening> {
        self.listening.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn holding(&self) -> std::sync::MutexGuard<'_, Holding> {
        self.holding.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn on_vlans(&self) -> std::sync::MutexGuard<'_, OnVlans> {
        self.on_vlans.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Follows the leases dnsmasq hands out, for as long as the HAL runs, and reports each one.
    #[cfg(target_os = "linux")]
    pub async fn follow_leases(&self) {
        match platform::openwrt() {
            true => openwrt::leases::follow(&self.observations).await,
            false => crate::bus::follow_leases(&self.observations).await,
        }
    }

    /// Reads the names the devices announce for themselves, as the mDNS responder tells them
    /// ([`crate::announced`], #506), once a second for as long as the HAL runs, and reports each with its
    /// device's hardware address.
    #[cfg(target_os = "linux")]
    pub async fn follow_announced(&self) {
        let mut named = announced::Named::default();
        let mut every = tokio::time::interval(Duration::from_secs(1));
        // Why the file couldn't be read, so that is said once.
        let mut failing: Option<String> = None;
        loop {
            every.tick().await;
            match announced_file() {
                Ok(file) => {
                    failing = None;
                    for announced in named.new_in(announced::read(&file), |at| self.observations.device_at(at)) {
                        self.observations.announced(announced);
                    }
                }
                Err(e) => {
                    let e = e.to_string();
                    if failing.as_ref() != Some(&e) {
                        tracing::warn!("{}: {e}", announced::FILE);
                        failing = Some(e);
                    }
                }
            }
        }
    }

    /// Follows the journal of FreeRADIUS's unit, for as long as the HAL runs, and reports each request
    /// it accepted ([`crate::radius_requests`]), as the HAL's clock tells when. `journalctl` is started
    /// again a second after it ends.
    #[cfg(target_os = "linux")]
    pub async fn follow_radius(&self) {
        use tokio::io::AsyncBufReadExt;

        loop {
            let started = match platform::openwrt() {
                true => openwrt::log::follow(REQUEST_TAG),
                false => tokio::process::Command::new("journalctl")
                    .args(radius_requests::JOURNALCTL)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .spawn(),
            };
            match started {
                Ok(mut journal) => {
                    if let Some(out) = journal.stdout.take() {
                        let mut lines = tokio::io::BufReader::new(out).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            let request = match platform::openwrt() {
                                true => radius_requests::in_log(&line),
                                false => radius_requests::request(&line),
                            };
                            let Some(request) = request else { continue };
                            self.observations.radius(RadiusRequest {
                                client: request.client.to_string(),
                                hardware_address: request.hardware_address,
                                port: request.port,
                                port_id: request.port_id,
                                seen: self.clock.now().now,
                            });
                        }
                    }
                    let _ = journal.wait().await;
                    tracing::warn!("following FreeRADIUS's log ended");
                }
                Err(e) => tracing::warn!("can't follow FreeRADIUS's log: {e}"),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Has each port's DHCP client follow its cable, for as long as the HAL runs, where the HAL configures
    /// the links itself ([`openwrt::links`]). On Debian networkd does.
    pub async fn follow_carrier(&self) {
        match platform::openwrt() {
            true => openwrt::links::follow_carrier().await,
            false => std::future::pending().await,
        }
    }

    /// Follows the neighbour table on the LAN, for as long as the HAL runs, and reports each
    /// hardware address that comes onto the LAN or leaves it ([`crate::presence`]).
    #[cfg(target_os = "linux")]
    pub async fn follow_presence(&self, grace: Duration) {
        crate::neighbours::follow(&self.observations, grace).await
    }

    /// Points the resolver at the DNS servers the WAN lease names in `links`, when they changed.
    /// A call converging now reads them itself, so this waits for nothing.
    pub(super) async fn follow_wan_dns(&self, ports: &[Port], links: &[readback::networkd::Link]) {
        let Ok(mut areas) = self.areas.try_lock() else { return };
        let Some(networks) = &areas.networks else { return };
        let forwarders = upstream::wan_dns(ports, networks.wan, links);
        if forwarders == areas.forwarders {
            return;
        }
        areas.forwarders = forwarders;
        // A failure is logged; the next change, or the core's next call, converges it again.
        let _ = self.converge_resolver(&mut areas).await;
    }
}

/// Sends `payload` to [`at_home::TO`] out of `interface`.
#[cfg(target_os = "linux")]
async fn ask_through(interface: &str, payload: &[u8]) -> std::io::Result<()> {
    let socket = tokio::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.bind_device(Some(interface.as_bytes()))?;
    socket.set_ttl(at_home::HOPS)?;
    socket.send_to(payload, at_home::TO).await.map(drop)
}

/// How often the HAL reads which VLANs each served port carries, for the dropped VLANs.
const LOOK_AT_VLANS_EVERY: Duration = Duration::from_secs(5);

/// How often the HAL logs refusing one device's renewals with one server, at most: a device that
/// heeds no refusal renews every few seconds.
const LOG_REFUSALS_EVERY: Duration = Duration::from_secs(60);

/// Refuses `renewal`, which came in on the served `port` (the interface `index`), in the name of the
/// server it renewed with, from `from` ([`crate::renewal`]), and logs it, at most once every
/// [`LOG_REFUSALS_EVERY`] for one device and one server (`refused` holds when each was last).
#[cfg(target_os = "linux")]
async fn refuse(
    socket: &crate::packet::PacketSocket,
    refused: &mut BTreeMap<(probe::HardwareAddress, std::net::Ipv4Addr), Instant>,
    index: u32,
    port: u32,
    from: probe::HardwareAddress,
    renewal: &renewal::Renewal,
) {
    let sent = socket.send(index, &renewal::refusal(renewal, from)).await;
    let now = Instant::now();
    let key = (renewal.client, renewal.server);
    if refused.get(&key).is_some_and(|at| now.saturating_duration_since(*at) < LOG_REFUSALS_EVERY) {
        return;
    }
    refused.retain(|_, at| now.saturating_duration_since(*at) < LOG_REFUSALS_EVERY);
    refused.insert(key, now);
    let (client, address, server) = (renewal.client, renewal.address, renewal.server);
    match sent {
        Ok(()) => tracing::warn!(
            "port {port}: {client} renewed its lease of {address} with {server}, a DHCP server that isn't the box: \
             refused it (a DHCPNAK in {server}'s name), so it asks the box again"
        ),
        Err(e) => tracing::warn!(
            "port {port}: {client} renewed its lease of {address} with {server}, a DHCP server that isn't the box, \
             and the box couldn't refuse it: {e}"
        ),
    }
}

/// What the kernel tells of `interface`'s link, or `None` when it can't be read (logged at debug,
/// since a NIC that tells nothing is no fault).
fn link_settings(interface: &str) -> Option<LinkSettings> {
    #[cfg(target_os = "linux")]
    let read = crate::interfaces::link_settings(interface);
    #[cfg(not(target_os = "linux"))]
    let read: std::io::Result<LinkSettings> = Err(std::io::Error::other("Linux only"));
    read.map_err(|e| tracing::debug!("{interface}: can't read its link: {e}")).ok()
}

/// What the mDNS responder tells in its file, nothing before it wrote one. The responder is unprivileged and
/// the directory its own, so only a plain file is read, never what a link leads to, and never more than it
/// ever takes.
#[cfg(target_os = "linux")]
fn announced_file() -> std::io::Result<String> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};

    let how = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = match std::fs::OpenOptions::new().read(true).custom_flags(how).open(announced::FILE) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a file"));
    }
    let mut told = Vec::new();
    file.take(announced::MOST_TOLD).read_to_end(&mut told)?;
    Ok(String::from_utf8_lossy(&told).into_owned())
}
