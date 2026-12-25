//! An adopted switch follows the plan (#259, ADR 0012): whenever the plan for it changes, the router
//! sets its ports and VLANs to it through its driver ([`crate::adoption::Driver::configure_ports`]),
//! and a port set otherwise by hand is put back, read back at each reading or at its check. A loop
//! of its own, as the household Wi-Fi's ([`Engine::keep_wifi`]): nothing joins or waits on the
//! confirm window, and a reverted change changes the plan back, which the switch follows too.
//!
//! **It never cuts the path**: the switches nearest the router first, one at a time; on each, its
//! driver adds before it removes, and refuses a change that takes its management off its way to the
//! router ([`crate::adoption::PortsPlan::keeps_its_way`]).
//!
//! One that doesn't answer is left until it does: it shows its ports under way, and nothing waits on
//! it. One that answers and fails, or whose model can't take the change, keeps why
//! ([`Adoptions::switches`]), and each of its ports that differs is an anomaly again, saying what to
//! do by hand ([`crate::plan::Facts::following`]).
use std::time::Duration;

use super::*;
use crate::adoption::{Credentials, Driver, Failure, PortsPlan, Reach, http::Connector};

/// How long setting one switch's ports may take: a backstop, since each driver bounds its own
/// requests, and an OpenWrt waits until it answers again before it keeps a change.
const PORTS_WITHIN: Duration = Duration::from_secs(300);

/// How often every adopted switch is looked at again, besides whenever the plan may have changed.
const FOLLOW_EVERY: Duration = Duration::from_secs(60);

/// One adopted switch the loop may set: how to reach it, and the plan for it now.
struct Follow {
    id: InfrastructureId,
    /// How many links lie between it and the router: the nearest go first.
    depth: usize,
    reach: Reach,
    creds: Credentials,
    plan: PortsPlan,
    driver: Arc<dyn Driver>,
    /// Whether anything says it differs from the plan: it was never set to it, the plan changed, a
    /// port reads back otherwise, or it is back online.
    due: bool,
}

impl Engine {
    /// Sets each adopted switch to the plan whenever it may have changed, and every minute.
    pub async fn keep_switches(self: Arc<Self>) {
        loop {
            if let Err(e) = self.follow_plan(None).await {
                tracing::warn!("couldn't set adopted switches to the plan: {e}");
            }
            tokio::select! {
                () = self.ports_changed.notified() => {},
                () = tokio::time::sleep(FOLLOW_EVERY) => {},
            }
        }
    }

    /// Tells the loop the plan for the adopted switches may have changed.
    pub(super) fn ports_changed(&self) {
        self.ports_changed.notify_one();
    }

    /// Sets every adopted switch that differs from the plan to it, nearest the router first; or
    /// `only` that one, as its check does.
    pub(super) async fn follow_plan(&self, only: Option<&InfrastructureId>) -> Result<(), Error> {
        let _one_round = self.following.lock().await;
        let mut work = self.to_follow(only)?;
        work.retain(|f| f.due && only.is_none_or(|id| f.id == *id));
        work.sort_by_key(|f| f.depth);
        for f in work {
            let applied = tokio::time::timeout(PORTS_WITHIN, f.driver.configure_ports(&f.reach, &f.creds, &f.plan))
                .await
                .unwrap_or_else(|_| Err(Failure::new("it took too long")));
            let changed = matches!(applied, Ok(Some(a)) if a.changed);
            {
                let _conn = self.connection.lock().await;
                let before = self.shown()?;
                // It refused the password kept for it (#296): it is set no more until it is adopted again.
                if let Err(e) = &applied
                    && e.was_refused()
                {
                    tracing::warn!("switch {}: {e}", f.id);
                    {
                        let mut live = self.adoptions();
                        live.switches.remove(&f.id);
                        live.follow_again.remove(&f.id);
                    }
                    self.shut_out(&f.id, &f.creds.hardware_address, ShutOut::Refused);
                    self.announce_all(before.changes(self.shown()?));
                    continue;
                }
                {
                    let mut live = self.adoptions();
                    match applied {
                        Ok(Some(applied)) => {
                            if applied.changed {
                                tracing::info!("switch {} has its ports as the plan says", f.id);
                            }
                            live.follow_again.remove(&f.id);
                            live.switches.insert(f.id.clone(), (f.plan, Ok(())));
                        }
                        // Left until it answers: its ports show under way meanwhile.
                        Ok(None) => {
                            tracing::info!("switch {} didn't answer or is busy: its ports are set once it can be", f.id)
                        }
                        Err(e) => {
                            tracing::warn!("switch {}'s ports couldn't be set to the plan: {e}", f.id);
                            live.follow_again.remove(&f.id);
                            live.switches.insert(f.id.clone(), (f.plan, Err(capitalised_sentence(&e.to_string()))));
                        }
                    }
                }
                self.announce_all(before.changes(self.shown()?));
            }
            // Read back at once, so that nothing waits on a reading from before.
            if changed && let Err(e) = self.read_item(&f.id).await {
                tracing::warn!("switch {} couldn't be read once its ports were set: {e}", f.id);
            }
        }
        Ok(())
    }

    /// Keeps that the adoption of switch `id` just set it to the plan as it is now: nothing is sent
    /// to it again until the plan changes, a port reads back otherwise, or it is back online.
    pub(super) fn adopted_to_plan(&self, id: &InfrastructureId) -> Result<(), Error> {
        let (state, devices, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?, store.seen_infrastructure()?)
        };
        let Some(seen) = infrastructure.iter().find(|seen| seen.id == *id) else { return Ok(()) };
        if !derive::follows(&state, seen, self.catalog()) {
            return Ok(());
        }
        let wiring = self.wiring_in(&state, &devices, &infrastructure);
        let failed = self.adoptions().failed_switches();
        let plan = derive::plan(&state, &infrastructure, &wiring, self.catalog(), &failed, None);
        if let Some(target) = crate::adoption::ports_plan(&state, &plan, &wiring, id) {
            let mut live = self.adoptions();
            live.switches.insert(id.clone(), (target, Ok(())));
            live.follow_again.remove(id);
        }
        Ok(())
    }

    /// Every adopted switch whose model's driver sets its ports, online, whose plan is known, but the
    /// one being adopted or upgraded.
    fn to_follow(&self, check: Option<&InfrastructureId>) -> Result<Vec<Follow>, Error> {
        let Some(registry) = self.drivers.get() else { return Ok(Vec::new()) };
        let (state, devices, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?, store.seen_infrastructure()?)
        };
        let wiring = self.wiring_in(&state, &devices, &infrastructure);
        let live = self.adoptions().clone();
        let catalog = self.catalog();
        let plan = derive::plan(&state, &infrastructure, &wiring, catalog, &live.failed_switches(), None);
        let online = self.online().clone();
        let known = derive::known_infrastructure(&state, &infrastructure);
        let running = live.running.as_ref().map(|running| &running.item);
        Ok(known
            .iter()
            .filter(|seen| derive::follows(&state, seen, catalog) && online.contains(&seen.hardware_address))
            .filter(|seen| !seen.over_wifi && running != Some(&seen.id))
            .filter_map(|seen| {
                let (manifest, driver) = registry.ports_driver(seen.model.as_deref())?;
                let mac = seen.hardware_address.to_ascii_lowercase();
                // Not one that refused the password kept for it (#296).
                let adopted = crate::adoption::kept(&state, &live, &seen.id, &mac)?;
                if manifest.requires_pin && adopted.pin.is_none() {
                    return None;
                }
                let target = crate::adoption::ports_plan(&state, &plan, &wiring, &seen.id)?;
                let out_of_step = plan.items.get(&seen.id).is_some_and(|p| !p.out_of_step.is_empty());
                use wrenway_adoption::reading::Guard;
                let drift = match wiring.guards.get(&seen.id) {
                    Some(Guard::Trusted(port)) => *port != target.uplink,
                    Some(Guard::Drift) => true,
                    _ => false,
                };
                // A port's PoE read back otherwise than the owner has it, as set by hand on the switch (#237).
                let poe_drift = derive::sets_poe(&state, seen, catalog)
                    && wiring.items.get(&seen.id).is_some_and(|ports| {
                        ports.iter().any(|p| p.poe.is_some_and(|poe| poe.on == target.poe_off.contains(&p.port)))
                    });
                let due = (drift && check == Some(&seen.id))
                    || live.follow_again.contains(&seen.id)
                    || live.switches.get(&seen.id).is_none_or(|(set, outcome)| {
                        *set != target || (outcome.is_ok() && (out_of_step || drift || poe_drift))
                    });
                Some(Follow {
                    id: seen.id.clone(),
                    depth: depth(&wiring, &seen.id),
                    reach: Reach { at: seen.address()?, connector: Connector::direct(), pin: adopted.pin.clone() },
                    creds: Credentials {
                        trusted: true,
                        at_factory: false,
                        hardware_address: mac,
                        snmp_community: state.snmp_community.clone(),
                        admin_password: Some(adopted.admin_password.clone()),
                        held_by_another: false,
                    },
                    plan: target,
                    driver,
                    due,
                })
            })
            .collect())
    }
}

/// How many links lie between `id` and the router, by `wiring`.
pub(super) fn depth(wiring: &Wiring, id: &InfrastructureId) -> usize {
    let mut at = id;
    let mut hops = 0;
    while let Some(link) = wiring.links.iter().find(|l| l.ends[1].item == *at) {
        hops += 1;
        at = &link.ends[0].item;
        if hops > wiring.links.len() {
            break;
        }
    }
    hops
}

/// A driver's failure as a sentence: capitalised, with a full stop.
fn capitalised_sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
    if first.ends_with('.') { first } else { format!("{first}.") }
}
