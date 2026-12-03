//! The drift loop ([`crate::drift`]): every part of what the core handed in this run read back on
//! its own, converged back when it differs, and reported as one drift per area.

use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

use super::{
    DebianHal,
    areas::{Areas, Target, restarted, target},
};
use crate::{
    converge,
    drift::{Area, Change, Found, Part, Scope},
    ports::Port,
    render,
};

impl DebianHal {
    /// The drift loop, for as long as the HAL runs ([`crate::drift`]): it reads back every area the
    /// core has handed in this run `every` so often, the firewall at once on any change to the
    /// ruleset, and the networks area, the firewall and the rate limits when a link appears (a NIC
    /// plugged in again), each event after a second of quiet. What differs is converged back and
    /// reported.
    #[cfg(target_os = "linux")]
    pub async fn watch_drift(&self, every: Duration) {
        use crate::{drift::Pending, events};

        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let follow = async {
            tokio::join!(events::follow_nftables(&sender), events::follow_links(&sender));
        };
        let watch = async {
            let mut pending = Pending::default();
            let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let due = pending.due();
                let (scope, by) = tokio::select! {
                    _ = timer.tick() => (Scope::ALL, None),
                    Some(event) = events.recv() => {
                        pending.add(event, Instant::now());
                        continue;
                    }
                    () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now).into()), if due.is_some() => {
                        pending.take()
                    }
                };
                self.read_back(scope, by.as_ref()).await;
            }
        };
        tokio::select! {
            () = follow => {}
            () = watch => {}
        }
    }

    /// Reads back what `scope` names of the areas the core has handed in this run, converges each
    /// part that differs back, and sends one drift per area that did; `by` changed the ruleset
    /// last, when the kernel said. Under the areas' lock, so it never reads an area half converged,
    /// nor races a call of the core or the internet off area's timer.
    pub async fn read_back(&self, scope: Scope, by: Option<&Change>) {
        let mut areas = self.areas.lock().await;
        let ports = self.ports();
        let os = match self.render(&areas, &ports).await {
            Ok(Some(os)) => os,
            Ok(None) => return,
            Err(e) => {
                tracing::debug!("can't read back: {e}");
                return;
            }
        };
        let mut found = Found::default();
        for part in Part::ALL.into_iter().filter(|part| scope.covers(*part)) {
            let target = match target(part, &areas, &os) {
                Ok(Some(target)) => target,
                Ok(None) => continue,
                Err(e) => {
                    tracing::debug!("can't read {} back: {e}", part.what());
                    continue;
                }
            };
            match drifted(&target, &mut areas, &ports).await {
                Ok(differences) if !differences.is_empty() => {
                    let repaired = self.converge_target(&target, &mut areas).await.is_ok();
                    let mut by_area: BTreeMap<Area, Vec<String>> = BTreeMap::new();
                    for (area, difference) in differences {
                        by_area.entry(area).or_default().push(difference);
                    }
                    for (area, differences) in by_area {
                        found.add(area, differences, repaired, part == Part::Firewall);
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("can't read {} back: {e}", part.what()),
            }
        }
        for drift in found.drifts(self.clock.now().now, by) {
            self.observations.drift(drift);
        }
    }
}

/// How one part differs from `target` on the box now, each difference with the area it is reported
/// in; empty when it doesn't. A daemon started again behind the HAL's back is logged first.
async fn drifted(target: &Target<'_>, areas: &mut Areas, ports: &[Port]) -> Result<Vec<(Area, String)>, String> {
    let in_area = |area: Area, differences: Vec<String>| differences.into_iter().map(|d| (area, d)).collect();
    Ok(match target {
        Target::Networks(os) => in_area(Area::Networks, converge::networks_drifted(os).await?),
        Target::Dhcp(os) => {
            restarted(&mut areas.invocations, render::dnsmasq::UNIT).await;
            in_area(Area::Dhcp, converge::dnsmasq::drifted(os).await?)
        }
        Target::Firewall(firewall) => {
            // A gone port's chains wait for its NIC: they are read back once it is there again.
            let held = render::black_hole::gone_chains(ports);
            converge::firewall_drifted(firewall, &areas.converged, &held).await?.unwrap_or_default()
        }
        Target::Shaping(shaping) => in_area(Area::RateLimits, converge::tc::drifted(shaping).await?),
        Target::Resolver(unbound, avahi) => {
            restarted(&mut areas.invocations, render::unbound::UNIT).await;
            restarted(&mut areas.invocations, render::avahi::UNIT).await;
            let mut differences = converge::unbound::drifted(unbound).await?;
            differences.extend(converge::avahi::drifted(avahi).await?);
            in_area(Area::Standing, differences)
        }
        Target::Radius(radius) => {
            restarted(&mut areas.invocations, render::radius::UNIT).await;
            in_area(Area::Radius, converge::radius::drifted(radius).await?)
        }
    })
}
