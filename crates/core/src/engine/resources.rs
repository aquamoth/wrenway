//! The household's resources one at a time: devices, access groups, the WAN, schedules and their
//! overrides, switches and access points, and the Wi-Fi. Each single write is a changeset of one
//! ([`Engine::write`]).

use super::*;

impl Engine {
    pub fn devices(&self) -> Result<Vec<Device>, Error> {
        Ok(self.shown()?.devices)
    }

    /// The device a request from `address` comes from: the one whose latest lease has that address,
    /// as the HAL reported it. `None` when no device's has, such as the appliance's own `127.0.0.1`.
    /// This is the only way the core tells which device a client uses: by the source address of its
    /// connection, never by anything the client says.
    pub fn device_at(&self, address: IpAddr) -> Result<Option<DeviceId>, Error> {
        // An IPv4 client of a listener on IPv6 shows as `::ffff:192.0.2.10`; leases are IPv4.
        let store = self.store();
        let seen = store.seen_device_at(&address.to_canonical().to_string())?;
        // A forgotten device is nobody; one merged into another is that machine (#287).
        let state = store.state()?;
        Ok(seen
            .filter(|seen| !derive::forgot_device(&state, seen))
            .map(|seen| derive::machine(&state, &seen.id).clone()))
    }

    /// The device the appliance first knew `address` by, before any merge (#287): the one
    /// [`Engine::device_at`] tells, or a device merged into it. The rules judge a change by it, since
    /// it tells which of a machine's hardware addresses a request comes from.
    pub fn device_by_address(&self, address: IpAddr) -> Result<Option<DeviceId>, Error> {
        let store = self.store();
        let seen = store.seen_device_at(&address.to_canonical().to_string())?;
        let state = store.state()?;
        Ok(seen.filter(|seen| !derive::forgot_device(&state, seen)).map(|seen| seen.id))
    }

    pub fn device(&self, id: &DeviceId) -> Result<Device, Error> {
        let state = self.store().state()?;
        self.device_in(&state, id)
    }

    /// The WANs: one, on the port set by hand, or else the one the WAN pick chose from what the
    /// ports see upstream.
    pub fn wans(&self) -> Result<Vec<Wan>, Error> {
        let state = self.store().state()?;
        Ok(derive::wans(&state, self.ports().as_ref()))
    }

    pub fn wan(&self, id: &WanId) -> Result<Wan, Error> {
        Ok(find_wan(self.wans()?, id)?)
    }

    /// Changes what people set for a WAN: the owner makes a port the WAN by hand. From then on the
    /// WAN stays on that port whatever the ports see, and the HAL is handed the new WAN at once. The
    /// change is saved before this returns, so it survives a restart. `caller` is the device the
    /// request comes from: before Activate, the lockout rules keep it from making its own port the WAN
    /// ([`rules::check`]).
    pub async fn update_wan(
        &self,
        id: &WanId,
        patch: &WanSpecPatch,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Wan, Error> {
        let operation = Operation::UpdateWan { id: id.clone(), spec: patch.clone() };
        self.write(operation, by, caller, |engine, _, state| {
            Ok(find_wan(derive::wans(state, engine.ports().as_ref()), id)?)
        })
        .await
    }

    /// Changes what people set for a device. The change is saved before this returns. `caller` is the
    /// device the request comes from, when the core can tell: the lockout rules keep it from pausing
    /// or moving itself ([`rules::check`]).
    pub async fn update_device(
        &self,
        id: &DeviceId,
        patch: &DeviceSpecPatch,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Device, Error> {
        let operation = Operation::UpdateDevice { id: id.clone(), spec: patch.clone() };
        self.write(operation, by, caller, |engine, _, state| engine.device_in(state, id)).await
    }

    /// Forgets a device (#163): everything set for it goes (its name, its access group, a pause), and
    /// it is listed nowhere and handed to the HAL nowhere, so the HAL treats it as any device it doesn't
    /// know, in Untrusted. It is a revision like any change, and a rollback to before it brings the
    /// device back as it was. Heard again, it is a new device: at once, when the HAL sees it on the
    /// network now. `caller` is the device the request comes from: the lockout rules keep it from
    /// forgetting itself ([`rules::check`]).
    pub async fn forget_device(
        &self,
        id: &DeviceId,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<(), Error> {
        self.write(Operation::ForgetDevice { id: id.clone() }, by, caller, |_, _, _| Ok(())).await
    }

    /// Makes devices `id` and `with` one machine (#287): the one the appliance knew first keeps what
    /// was set for it, and takes the other's hardware addresses, which are placed as its own from
    /// now on; what was set for the other goes. It is a revision like any change, and a rollback to
    /// before it has both back as they were. Answers the machine. `caller` is the device the request
    /// comes from: the lockout rules keep it from merging itself into a group that cuts it off.
    pub async fn merge_devices(
        &self,
        id: &DeviceId,
        with: &DeviceId,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Device, Error> {
        let operation = Operation::MergeDevices { id: id.clone(), with: with.clone() };
        self.write(operation, by, caller, |engine, _, state| engine.device_in(state, derive::machine(state, id))).await
    }

    /// Splits `hardware_address` off device `id` (#287): the device merged into it that has it is a
    /// device of its own again, with nothing set for it, in Untrusted from Activate on. It is a
    /// revision like any change. Answers the device split off. `caller` is the device the request
    /// comes from, as the appliance first knew its address: the lockout rules keep it from splitting
    /// off the address it uses when that would cut it off.
    pub async fn split_device(
        &self,
        id: &DeviceId,
        hardware_address: &str,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Device, Error> {
        let operation = Operation::SplitDevice { id: id.clone(), hardware_address: hardware_address.to_string() };
        self.write(operation, by, caller, |engine, _, state| {
            let holds =
                |seen: &SeenDevice| seen.hardware_addresses.iter().any(|a| a.eq_ignore_ascii_case(hardware_address));
            let seen = engine.store().seen_devices()?;
            let part = seen.iter().filter(|s| !derive::forgot_device(state, s)).find(|s| holds(s));
            engine.device_in(state, &part.map_or_else(|| id.clone(), |p| p.id.clone()))
        })
        .await
    }

    /// Device `id` as it is in `state`.
    pub(super) fn device_in(&self, state: &state::State, id: &DeviceId) -> Result<Device, Error> {
        let (seen, devices, infrastructure) = {
            let store = self.store();
            let devices = store.seen_devices()?;
            // Forgotten, or merged into another (#287), it is nobody; a machine has its parts' addresses.
            let seen = derive::known_device(state, &devices, id);
            (seen.ok_or_else(|| no_device(id))?, devices, store.seen_infrastructure()?)
        };
        let wiring = self.wiring_in(state, &devices, &infrastructure);
        let now = self.now();
        let handed = self.handed_over().clone();
        Ok(derive::device(state, &seen, &self.online(), &wiring, &handed, now.as_ref()))
    }

    /// Every access group, in the order they are offered.
    pub fn groups(&self) -> Result<Vec<Group>, Error> {
        Ok(derive::groups(&self.store().state()?, self.now().as_ref()))
    }

    pub fn group(&self, id: &GroupId) -> Result<Group, Error> {
        Ok(derive::group(&self.store().state()?, id, self.now().as_ref()).ok_or_else(|| no_group(id))?)
    }

    /// Changes what people set for an access group, such as its name. The change is saved before
    /// this returns. `caller` is the device the request comes from, when the core can tell: the
    /// lockout rules keep it from pausing the group it is in ([`rules::check`]).
    pub async fn update_group(
        &self,
        id: &GroupId,
        patch: &GroupSpecPatch,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Group, Error> {
        let operation = Operation::UpdateGroup { id: id.clone(), spec: patch.clone() };
        self.write(operation, by, caller, |engine, _, state| {
            Ok(derive::group(state, id, engine.now().as_ref()).ok_or_else(|| no_group(id))?)
        })
        .await
    }

    /// Creates an access group of the owner's own from `patch`, which needs a name, under an id of
    /// the appliance's own, never used before, with a group subnet and VLAN picked for it unless the
    /// patch gives them. It is saved before this returns, and the HAL is handed it at once.
    pub async fn create_group(&self, patch: &GroupSpecPatch, by: Option<Author>) -> Result<Group, Error> {
        let operation = Operation::CreateGroup { spec: patch.clone() };
        self.write(operation, by, None, |engine, before, state| {
            // The one group the state has now that it didn't have before.
            let id = state.group_ids().into_iter().find(|id| !before.groups.contains_key(id) && id.is_own());
            let id =
                id.ok_or_else(|| Error::from(Refusal::invalid("not_created", "The access group wasn't created.")))?;
            Ok(derive::group(state, &id, engine.now().as_ref()).ok_or_else(|| no_group(&id))?)
        })
        .await
    }

    /// Deletes an access group an owner created, or says why it can't be: a built-in group can't be
    /// deleted. Its devices move to `devices_to` in the same change, and its schedules lose it, one
    /// that covered no other group going with it. `caller` is the device the request comes from, when
    /// the core can tell: the lockout rules keep it from being moved where it would be cut off
    /// ([`rules::check`]).
    pub async fn delete_group(
        &self,
        id: &GroupId,
        devices_to: &GroupId,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<(), Error> {
        let operation = Operation::DeleteGroup { id: id.clone(), devices_to: devices_to.clone() };
        self.write(operation, by, caller, |_, _, _| Ok(())).await
    }

    // ---- reserved addresses ----

    /// Every address reserved for a device, lowest address first.
    pub fn reserved_addresses(&self) -> Result<Vec<ReservedAddress>, Error> {
        let store = self.store();
        Ok(derive::reserved_addresses(&store.state()?, &store.seen_devices()?))
    }

    /// The address reserved for `hardware_address`, however it is written.
    pub fn reserved_address(&self, hardware_address: &str) -> Result<ReservedAddress, Error> {
        let id =
            state::checked_hardware_address(hardware_address).map_err(|_| no_reserved_address(hardware_address))?;
        let reserved = self.reserved_addresses()?.into_iter().find(|reserved| reserved.id == id);
        Ok(reserved.ok_or_else(|| no_reserved_address(hardware_address))?)
    }

    /// Reserves an address for the device with `hardware_address`, or changes the one reserved for it
    /// (#496): the DHCP server gives it to that device and to nobody else from now on, and one that holds
    /// another takes it when it next renews. The appliance needn't have seen the device yet.
    pub async fn reserve_address(
        &self,
        hardware_address: &str,
        spec: &ReservedAddressSpecPatch,
        by: Option<Author>,
    ) -> Result<ReservedAddress, Error> {
        let operation = Operation::ReserveAddress { id: hardware_address.to_string(), spec: spec.clone() };
        self.write(operation, by, None, |engine, _, _| engine.reserved_address(hardware_address)).await
    }

    /// Reserves no address for `hardware_address` any longer. Its device stays in its access group.
    pub async fn release_address(&self, hardware_address: &str, by: Option<Author>) -> Result<(), Error> {
        let operation = Operation::ReleaseAddress { id: hardware_address.to_string() };
        self.write(operation, by, None, |_, _, _| Ok(())).await
    }

    // ---- schedules ----

    /// Every schedule, oldest first, with its running and next block by the HAL's clock.
    pub fn schedules(&self) -> Result<Vec<Schedule>, Error> {
        Ok(derive::schedules(&self.store().state()?, self.now().as_ref()))
    }

    pub fn schedule(&self, id: &ScheduleId) -> Result<Schedule, Error> {
        Ok(derive::schedule(&self.store().state()?, id, self.now().as_ref()).ok_or_else(|| no_schedule(id))?)
    }

    /// Creates a schedule with this spec, under an id of the appliance's own. It is saved before this
    /// returns, and its blocks take effect at once: when one runs now, its groups' internet goes off.
    pub async fn create_schedule(&self, spec: &ScheduleSpec, by: Option<Author>) -> Result<Schedule, Error> {
        let operation = Operation::CreateSchedule { spec: spec.clone() };
        self.write(operation, by, None, |engine, before, state| {
            engine.schedule_in(state, &ScheduleId::next(before.schedules.keys()))
        })
        .await
    }

    /// Schedule `id` as it is in `state`, by the last reading of the HAL's clock.
    pub(super) fn schedule_in(&self, state: &state::State, id: &ScheduleId) -> Result<Schedule, Error> {
        Ok(derive::schedule(state, id, self.now().as_ref()).ok_or_else(|| no_schedule(id))?)
    }

    /// Changes what people set for a schedule: its name, its groups, its blocks, or whether it is
    /// active. A deactivated schedule turns nothing off until it is activated again.
    pub async fn update_schedule(
        &self,
        id: &ScheduleId,
        patch: &ScheduleSpecPatch,
        by: Option<Author>,
    ) -> Result<Schedule, Error> {
        let operation = Operation::UpdateSchedule { id: id.clone(), spec: patch.clone() };
        self.write(operation, by, None, |engine, _, state| engine.schedule_in(state, id)).await
    }

    /// Deletes a schedule: whatever it turned off comes back on at once.
    pub async fn delete_schedule(&self, id: &ScheduleId, by: Option<Author>) -> Result<(), Error> {
        self.write(Operation::DeleteSchedule { id: id.clone() }, by, None, |_, _, _| Ok(())).await
    }

    /// Makes an override on one block of a schedule, named by when it starts as scheduled: skips it,
    /// delays it by 30 minutes, or ends it. It is a revision like any change, and takes effect at
    /// once, as a change to the schedule would. Whether the block runs is decided by the HAL's clock
    /// read now (the last reading, should it not answer).
    pub async fn override_block(
        &self,
        id: &ScheduleId,
        kind: OverrideKind,
        block: jiff::Timestamp,
        by: Option<Author>,
    ) -> Result<Schedule, Error> {
        let operation = Operation::OverrideBlock { id: id.clone(), kind, block };
        self.write(operation, by, None, |engine, _, state| engine.schedule_in(state, id)).await
    }

    /// Every item of infrastructure: the appliance, every switch and access point found,
    /// in the order first found, and every inferred switch.
    pub fn infrastructure(&self) -> Result<Vec<Infrastructure>, Error> {
        Ok(self.shown()?.infrastructure)
    }

    pub fn infrastructure_item(&self, id: &InfrastructureId) -> Result<Infrastructure, Error> {
        let item = self.infrastructure()?.into_iter().find(|item| item.id == *id);
        Ok(item.ok_or_else(|| no_infrastructure(id))?)
    }

    /// The admin password the appliance gave a switch it adopted (#205), kept in its settings so the
    /// owner can still sign in to the switch's own settings page. Handed out alone, when asked, and
    /// never in the switch's status, so it is on no page until the owner asks to see or copy it.
    pub fn admin_password(&self, id: &InfrastructureId) -> Result<String, Error> {
        let item = self.infrastructure_item(id)?;
        let state = self.store().state()?;
        // One whose adoption changed it and didn't finish: the password it may have (#309).
        if item.status.adoption.as_ref().is_some_and(|a| a.recovery_password_available)
            && let Some(kept) =
                item.status.hardware_address.as_deref().and_then(|a| state.retries.get(&a.to_ascii_lowercase()))
        {
            return Ok(kept.admin_password.clone());
        }
        let kept = item
            .status
            .hardware_address
            .as_deref()
            .and_then(|address| state.adopted.get(&address.to_ascii_lowercase()))
            .filter(|_| {
                use crate::resources::AdoptionState::{Adopted, Unadopted};
                item.status.adoption.as_ref().is_some_and(|a| matches!(a.state, Adopted | Unadopted))
            });
        Ok(kept.map(|adopted| adopted.admin_password.clone()).ok_or_else(|| {
            Refusal::not_found(
                "not_adopted",
                format!("{} wasn't adopted: the router keeps no password for it.", item.spec.name),
            )
        })?)
    }

    /// Every link the appliance worked out, in the order of the box's ports.
    pub fn links(&self) -> Result<Vec<Link>, Error> {
        Ok(self.shown()?.links)
    }

    pub fn link(&self, id: &str) -> Result<Link, Error> {
        let link = self.links()?.into_iter().find(|link| link.id == id);
        Ok(link.ok_or_else(|| crate::changeset::no_link(id))?)
    }

    /// Every anomaly the appliance worked out, accepted or not: kind by kind, in the order of the items
    /// and ports they are on.
    pub fn anomalies(&self) -> Result<Vec<Anomaly>, Error> {
        Ok(self.shown()?.anomalies)
    }

    pub fn anomaly(&self, id: &str) -> Result<Anomaly, Error> {
        let anomaly = self.anomalies()?.into_iter().find(|anomaly| anomaly.id == id);
        Ok(anomaly.ok_or_else(|| crate::changeset::no_anomaly(id))?)
    }

    /// Accepts an anomaly as the household's proper configuration, which closes it, or takes that
    /// back. It is saved the one way every change is, a revision from Activate on, and clients hear
    /// the anomalies as they are now.
    pub async fn update_anomaly(
        &self,
        id: &str,
        patch: &AnomalySpecPatch,
        by: Option<Author>,
    ) -> Result<Anomaly, Error> {
        let operation = Operation::UpdateAnomaly { id: id.into(), spec: patch.clone() };
        // It places no device, so it hands the rules no caller.
        self.write(operation, by, None, |engine, _, state| {
            let anomaly = engine.shown_in(state)?.anomalies.into_iter().find(|anomaly| anomaly.id == id);
            Ok(anomaly.ok_or_else(|| crate::changeset::no_anomaly(id))?)
        })
        .await
    }

    /// Changes what people set for a switch or an access point: its name, its access group (the Black
    /// hole, or out of it), and whether it is trusted, which needs no check first: the check
    /// ([`Engine::check`]) comes after, once it is trusted. The change is saved before this
    /// returns, the HAL is handed what follows (from Activate on, a switch in the Black hole is
    /// black-holed), and clients hear the item as it is now, and the Wi-Fi when its access points
    /// changed: the first access point trusted brings it in, with the wizard's Wi-Fi step, which
    /// they hear in `setup`.
    pub async fn update_infrastructure(
        &self,
        id: &InfrastructureId,
        patch: &InfrastructureSpecPatch,
        by: Option<Author>,
    ) -> Result<Infrastructure, Error> {
        let operation = Operation::UpdateInfrastructure { id: id.clone(), spec: patch.clone() };
        // It places no device, so it hands the rules no caller.
        self.write(operation, by, None, |engine, _, state| {
            let item = engine.shown_in(state)?.infrastructure.into_iter().find(|item| item.id == *id);
            Ok(item.ok_or_else(|| no_infrastructure(id))?)
        })
        .await
    }

    // ---- the household's Wi-Fi ----

    /// The household's Wi-Fi, or `None` while the appliance has none to configure.
    pub fn wifi(&self) -> Result<Option<Wifi>, Error> {
        let store = self.store();
        Ok(self.wifi_in(&store.state()?, &store.seen_infrastructure()?))
    }

    /// Changes the household's Wi-Fi: its name, its password, or both. Refused while there is none
    /// (404 `no_wifi`). It is saved the one way every change is ([`Engine::make`]), a revision from
    /// Activate on. The HAL serves local radios and the adoption driver updates managed APs.
    /// The owner updates any manually configured access points.
    pub async fn update_wifi(&self, patch: &WifiSpecPatch, by: Option<Author>) -> Result<Wifi, Error> {
        self.write(Operation::UpdateWifi { spec: patch.clone() }, by, None, |engine, _, state| {
            engine.wifi_in(state, &engine.store().seen_infrastructure()?).ok_or_else(|| no_wifi().into())
        })
        .await
    }

    /// Whether a device or another switch or access point holds `seen`'s address now, by another
    /// hardware address.
    fn held_by_another(&self, seen: &SeenInfrastructure) -> Result<bool, Error> {
        let Some(ip_address) = seen.ip_address.as_deref() else { return Ok(false) };
        let store = self.store();
        let other = |address: &str| !address.eq_ignore_ascii_case(&seen.hardware_address);
        let device = store.seen_device_at(ip_address)?.is_some_and(|d| d.hardware_addresses.iter().all(|a| other(a)));
        let item = store
            .seen_infrastructure()?
            .iter()
            .any(|i| i.ip_address.as_deref() == Some(ip_address) && other(&i.hardware_address));
        Ok(device || item)
    }

    /// Checks a switch or an access point set up by hand: the appliance reads it over SNMP at its
    /// address (where it last answered, or its latest lease since), as it was asked what it is,
    /// waiting as briefly for each answer. It passes when it answers with the hardware address it
    /// was found by in its interface table, or, for one whose table leaves that out (#189), when
    /// nothing else holds its address, so that it is that item and not something else that took its
    /// address; and only then, when every step the router can read back is done (#199): its wiring
    /// is read afresh at the same time, and it fails while a port of it has VLAN settings other than
    /// its steps say (`vlan_settings`), or its management answers on the LAN untagged rather than on
    /// the Infrastructure VLAN (`management_vlan`), as [`crate::plan::verdict`] tells. Refused for one
    /// nobody trusted (422 `not_trusted`): trust comes first, then the hand setup, then the check
    /// that confirms it. How it went is kept in memory (see [`Checks`]), and clients hear the item
    /// with it, and the log a warning with why when it failed. It needs no HAL and changes no state,
    /// so it is a short request rather than a job: one address, read in a second or two at most.
    pub async fn check(&self, id: &InfrastructureId) -> Result<Infrastructure, Error> {
        if let Some(refusal) = changeset::not_set_up_by_hand(id) {
            return Err(refusal.into());
        }
        let (state, seen) = {
            let store = self.store();
            let state = store.state()?;
            let seen = store.seen_infrastructure_item(id)?.filter(|seen| !derive::forgot_infrastructure(&state, seen));
            let seen = seen.ok_or_else(|| no_infrastructure(id))?;
            let spec = derive::infrastructure_spec(&state, &seen);
            if !spec.trusted {
                return Err(changeset::not_trusted(&spec).into());
            }
            (state, seen)
        };
        // One being upgraded (#416) is checked once it is back.
        if self.adoptions().running.as_ref().is_some_and(|running| running.item == *id) {
            return self.infrastructure_item(id);
        }
        // An adopted switch whose ports the router sets is read, and set to the plan first where it
        // differs (#259): a port set otherwise by hand is put back.
        if derive::follows(&state, &seen, self.catalog()) {
            if let Err(e) = self.read_item(id).await {
                tracing::warn!("{} {id} couldn't be read for its check: {e}", seen.kind.as_str());
            }
            self.follow_plan(Some(id)).await?;
        }
        // One whose model has a registered driver is checked through its driver.
        if let Some((manifest, _, driver)) = self.driver_for(seen.model.as_deref()) {
            let checked = self.driver_check(&state, &seen, manifest, driver.as_ref());
            let (checked, read) = tokio::join!(checked, self.read_item(id));
            if let Err(e) = read {
                tracing::warn!("{} {id} couldn't be read for its check: {e}", seen.kind.as_str());
            }
            let _conn = self.connection.lock().await;
            let outcome = match checked? {
                Ok(()) => self.plan_verdict(id)?,
                failed => failed,
            };
            return self.checked(id, &seen, outcome);
        }
        let own = state.snmp_community;
        if own.is_none() {
            tracing::warn!(
                "the router has no SNMP community yet, so {} {id} is checked with public alone",
                seen.kind.as_str()
            );
        }
        let check = async {
            match (&self.snmp, seen.address()) {
                (Some(snmp), Some(address)) => snmp.check(address, &seen.hardware_address, own.as_deref()).await,
                _ => snmp::Checked::default(),
            }
        };
        // Its wiring is read afresh at the same time, so that a port just set up counts at once (#199).
        let (checked, read) = tokio::join!(check, self.read_item(id));
        if let Err(e) = read {
            tracing::warn!("{} {id} couldn't be read for its check: {e}", seen.kind.as_str());
        }
        // Its interface table may leave out the management address it answers from (#189): then it
        // is that item while nothing else holds its address.
        let held_by_another = checked.own == Some(false) && self.held_by_another(&seen)?;
        // Kept and told under the connection lock (not held for the reads themselves, which may take
        // a second), so that clients never hear the item as it was before a change made meanwhile.
        let _conn = self.connection.lock().await;
        // What SNMP answers first, then every step the router can read back: its ports, then its
        // management (#199), as the plan has them now.
        let outcome = match snmp::verdict(&checked, seen.ip_address.as_deref(), held_by_another) {
            Ok(()) => self.plan_verdict(id)?,
            failed => failed,
        };
        self.checked(id, &seen, outcome)
    }

    /// How the check of `id` goes on what the plan tells of it, as it is now: every step the router
    /// can read back (#199).
    fn plan_verdict(&self, id: &InfrastructureId) -> Result<Result<(), crate::resources::CheckFailure>, Error> {
        let (state, devices, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?, store.seen_infrastructure()?)
        };
        let wiring = self.wiring_in(&state, &devices, &infrastructure);
        let failed = self.adoptions().failed_switches();
        Ok(crate::plan::verdict(&derive::plan(&state, &infrastructure, &wiring, self.catalog(), &failed, None), id))
    }

    /// Keeps how the check of `seen` went, logs it, and tells clients: the item as it is now. Under
    /// the connection lock.
    fn checked(
        &self,
        id: &InfrastructureId,
        seen: &SeenInfrastructure,
        outcome: Result<(), crate::resources::CheckFailure>,
    ) -> Result<Infrastructure, Error> {
        match &outcome {
            Ok(()) => tracing::info!("{} {id} at {} passed its check", seen.kind.as_str(), at(seen)),
            Err(failed) => {
                tracing::warn!("{} {id} at {} failed its check: {}", seen.kind.as_str(), at(seen), failed.why)
            }
        }
        // Changed and read again in two steps, which is safe under the connection lock: nothing else
        // changes the checks meanwhile.
        let before = self.shown()?;
        self.checks().insert(id.clone(), outcome);
        let now = self.shown()?;
        let item = now.infrastructure.iter().find(|item| item.id == *id).cloned();
        let item = item.ok_or_else(|| no_infrastructure(id))?;
        // The item itself, even as it was; and every other one its check changes: the next switch
        // of a chain is offered once the one nearer the router passed its check.
        let mut changed = before.changes(now);
        changed.retain(|change| !matches!(change, Changed::Infrastructure(other) if other.id == *id));
        changed.insert(0, Changed::Infrastructure(item.clone()));
        self.announce_all(changed);
        // A reported one is read again at once: what it tells of its wiring may have changed too.
        self.read_soon();
        Ok(item)
    }

    /// Checks `seen` through its registered `driver`, using the credentials and identity-key pin
    /// kept for it. When the driver requires a pin and none is kept for an adopted device, no
    /// password is sent.
    async fn driver_check(
        &self,
        state: &state::State,
        seen: &SeenInfrastructure,
        manifest: &crate::adoption::DriverManifest,
        driver: &dyn crate::adoption::Driver,
    ) -> Result<Result<(), crate::resources::CheckFailure>, Error> {
        use crate::{
            adoption::{Credentials, DriverCheckReason, Reach, http::Connector},
            resources::{CheckFailure, CheckReason},
        };
        let fail = |reason, why: &str| Ok(Err(CheckFailure::new(reason, why.to_string())));
        let mac = seen.hardware_address.to_ascii_lowercase();
        // Not with the password it refused (#296), nor to another identity key (#314): it fails as it
        // did then, without being reached, until it is adopted again, as even its own reading for the
        // check may have just told it.
        let shut_out = self.adoptions().shut_out.get(&mac).copied();
        match shut_out.filter(|_| state.adopted.contains_key(&mac)) {
            Some(crate::adoption::ShutOut::Refused) => {
                return fail(
                    CheckReason::Password,
                    "It refuses the password the router gave it: factory reset it, and adopt it again.",
                );
            }
            Some(crate::adoption::ShutOut::OtherKey) => {
                return fail(
                    CheckReason::Pin,
                    "It shows a different identity key than the device that was adopted: replaced or reset?",
                );
            }
            None => {}
        }
        let kept = crate::adoption::kept(state, &self.adoptions(), &seen.id, &mac);
        if let Some(kept) = kept
            && manifest.requires_pin
            && kept.pin.is_none()
        {
            return fail(CheckReason::Pin, "No identity key is kept for it: factory reset it, and adopt it again.");
        }
        let Some(address) = seen.address() else { return fail(CheckReason::NoAnswer, "It has no address.") };
        let held_by_another = self.held_by_another(seen)?;
        let reach = Reach { at: address, connector: Connector::direct(), pin: kept.and_then(|k| k.pin.clone()) };
        let creds = Credentials {
            trusted: true,
            at_factory: false,
            hardware_address: mac.clone(),
            snmp_community: state.snmp_community.clone(),
            admin_password: kept.map(|k| k.admin_password.clone()),
            held_by_another,
        };
        match driver.check(&reach, &creds).await {
            Ok(()) => Ok(Ok(())),
            Err(failed) => {
                // Refused (#296), or another identity key than the one pinned (#314): as one never
                // adopted from now on.
                let shut_out = match failed.reason {
                    DriverCheckReason::Password if kept.is_some() => Some(ShutOut::Refused),
                    DriverCheckReason::Pin if kept.is_some_and(|k| k.pin.is_some()) => Some(ShutOut::OtherKey),
                    _ => None,
                };
                if let Some(why) = shut_out {
                    self.shut_out(&seen.id, &mac, why);
                }
                let reason = match failed.reason {
                    DriverCheckReason::NoAnswer => CheckReason::NoAnswer,
                    DriverCheckReason::SomethingElse => CheckReason::SomethingElse,
                    DriverCheckReason::Public => CheckReason::Public,
                    DriverCheckReason::Writes => CheckReason::Writes,
                    DriverCheckReason::Pin => CheckReason::Pin,
                    DriverCheckReason::Password => CheckReason::Password,
                };
                Ok(Err(CheckFailure::new(reason, failed.why)))
            }
        }
    }
}

/// Where `seen` was last found, for the log.
fn at(seen: &SeenInfrastructure) -> &str {
    seen.ip_address.as_deref().unwrap_or("no address")
}
