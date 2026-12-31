//! First boot: the wizard's place, taking setup over, Activate, and what clients read of History and
//! the appliance's first-boot state.

use super::*;
use crate::wan_pick::Wan;

impl Engine {
    // ---- first boot: the wizard's place, the root account and sessions ----

    pub fn setup(&self) -> Result<Setup, Error> {
        let store = self.store();
        Ok(derive::setup(&store.state()?, &store.wizard_place()?, self.lan_ports()))
    }

    /// Moves the wizard. Its place is saved before this returns, so it resumes there after a
    /// restart. Nothing reaches the HAL: the place is the wizard's alone. Once the appliance is
    /// activated the wizard is gone, and it doesn't move.
    pub fn update_setup(&self, patch: &SetupSpecPatch) -> Result<Setup, Error> {
        // The store stays locked from the check to the save, so an Activate can't fall in between.
        let mut store = self.store();
        let state = store.state()?;
        state::check_wizard_open(&state)?;
        let mut place = store.wizard_place()?;
        if let Some(step) = patch.step {
            place = place.moved_to(step, &state, self.lan_ports())?;
            store.save_wizard_place(&place)?;
        }
        let setup = derive::setup(&state, &place, self.lan_ports());
        self.announce(Changed::Setup(setup.clone()));
        Ok(setup)
    }

    /// Takes setup for `caller`, the device the request comes from (`None` when the core can't
    /// tell): the device that opens setup while nobody drives it, or a second device taking it over
    /// from the one that does ([`rules::claim`]). Before the admin password exists anyone may; once
    /// it exists the API lets only a signed-in browser ask, so a takeover needs the password.
    ///
    /// The device that drove setup goes back to Untrusted, loses its internet, and every session
    /// started on it ends, so its browser is signed out and its live sockets close. The new one is
    /// placed in Home and, once the password is saved, has the internet. After a takeover from
    /// another device the wizard starts again at its first step, with everything saved kept and
    /// Forward still reaching as far as it went; taking setup nobody drove keeps its place. Asked by
    /// the device driving setup already, nothing changes. Refused once the appliance is activated.
    pub async fn take_over(&self, caller: Option<&DeviceId>) -> Result<Setup, Error> {
        let mut conn = self.connection.lock().await;
        let (setup, before, state) = {
            let mut store = self.store();
            let before = store.state()?;
            state::check_wizard_open(&before)?;
            let seen = store.seen_devices()?;
            let state = rules::claim(&before, seen.iter().find(|seen| Some(&seen.id) == caller));
            let mut place = store.wizard_place()?;
            if state == before {
                return Ok(derive::setup(&before, &place, self.lan_ports()));
            }
            store.save_state(&state)?;
            if let Some(first) = &before.driving_setup {
                store.end_sessions_on(first)?;
                tracing::info!("device {first} no longer drives setup: its sessions ended, so it is signed out");
                place = place.started_again();
                store.save_wizard_place(&place)?;
            }
            (derive::setup(&state, &place, self.lan_ports()), before, state)
        };
        // Clients hear of both devices, then of setup. The first device's live sockets, their session
        // ended, close on the first of these.
        self.finish(&mut conn, &before, &state, None).await?;
        self.announce(Changed::Setup(setup.clone()));
        Ok(setup)
    }

    /// Activates the appliance: the end of first boot. It needs only the admin password, and runs
    /// once. `by` is who asks; `None` when nobody is signed in, which is refused.
    ///
    /// In one step it fixes the WAN where it is now (the port set by hand or picked, mobile internet, or the only port;
    /// with none, the appliance serves only its owner's ports until someone sets one, #488), keeps
    /// every device found during setup that nobody placed in Home (#203), marks the state activated, and saves that state as revision 1, stamped by the HAL's clock: history
    /// starts here, with a working network. Then the HAL is handed what follows: every device routed
    /// as its access group says. The revision is saved even when the HAL can't take it now; a HAL
    /// that connects later gets it.
    ///
    /// From then on every change people make is a revision too (see [`Engine::make`]).
    pub async fn activate(&self, by: Option<Author>) -> Result<Revision, Error> {
        let mut conn = self.connection.lock().await;
        state::check_activate(&self.store().state()?)?;
        self.check_no_server_on_the_lan()?;
        // While no HAL is connected nobody knows what the ports see either, so the WAN couldn't be
        // fixed.
        let Stamp { made_at, made_by } = stamp_revision(&conn, by, "it can't be activated").await?;
        let (revision, before, state) = {
            let mut store = self.store();
            let before = store.state()?;
            // The devices found during setup stay in Home, where they were found (#203): Home's subnet is
            // the LAN subnet they were served from, so none of them moves. Only one the owner placed
            // in another group does.
            let mut state = derive::kept_where_found(before.clone(), &store.seen_devices()?);
            let ports = self.ports().clone().unwrap_or_default();
            // On a box with one port and a radio of its own, that port is the internet's (#278).
            let only = match ports.all[..] {
                [port] if self.onboard() => Some(port),
                _ => None,
            };
            match derive::wan(&state, Some(&ports)) {
                // A port that was still waiting for its internet is the cable's, which goes first once it has any.
                Some(Wan::Mobile) => {
                    state.wan_port = state.wan_port.or(derive::waiting(&state, &ports));
                    state.wan_mobile = state.wan_mobile.or(Some(true));
                }
                Some(Wan::Port(port)) => state.wan_port = Some(port),
                None => state.wan_port = only,
            }
            state.activated = true;
            // First boot is over: nobody drives setup, and the device that did is routed as its
            // group says, in Home unless someone moved it.
            state.driving_setup = None;
            let made =
                RevisionStatus { made_at, made_by: Some(made_by), summary: "Activated".into(), same_as_now: true };
            // The box's own radio serves the setup Wi-Fi: the household's takes its place, which may cut
            // off the device that activates, so Activate reverts unless it is confirmed.
            let window = if self.onboard() {
                WindowAfter::Activation { deadline: made_at + ACTIVATE_WITHIN }
            } else {
                WindowAfter::Unchanged
            };
            let revision = store.save_revision(&state, &made, window)?;
            if self.onboard() {
                self.announce(Changed::ConfirmWindow(confirm_window_in(&**store, self.now().as_ref())?));
            }
            // Announced once saved, as `commit_change` does with every revision after it.
            self.announce(Changed::Revision(revision.clone()));
            self.announce(Changed::Setup(derive::setup(&state, &store.wizard_place()?, self.lan_ports())));
            (revision, before, state)
        };
        hand_over_saved(&mut conn, self.handing()?).await;
        // Clients hear every device whose address is to follow its group's subnet now (#197), and
        // whatever else Activate changed for them.
        let now = self.now();
        self.announce_all(self.state_changed((&before, now.as_ref()), (&state, now.as_ref()))?);
        Ok(revision)
    }

    /// Activate's handover from the setup Wi-Fi (#300): a request signed in with the session token
    /// `token`, from device `caller` (`by_address`: as the appliance first knew its address), while
    /// Activate's confirm window is open. A phone may join the household Wi-Fi under another hardware
    /// address than the one it drove setup under on the setup Wi-Fi: there it is a new device, in
    /// Untrusted, which reaches the management while the window is open ([`derive::activating`]).
    /// When the session was started on the device that drove setup and `caller` is another device,
    /// in Untrusted, the session proves both are one machine: they are merged, as the owner merges two
    /// devices (#287), so the phone is in the group the device that drove setup is in, Home unless
    /// someone moved it, and its page confirms Activate. It is a revision by `by`, which joins the
    /// window.
    ///
    /// Answers the machine `caller` is part of now, or `None` when nothing was merged: no such
    /// window, the session started elsewhere, or `caller` is that device already or in another group.
    /// A merge the lockout rules refuse (that group has no management access) is logged and left.
    pub async fn join_setup_device(
        &self,
        token: &str,
        caller: &DeviceId,
        by_address: Option<&DeviceId>,
        by: Author,
    ) -> Result<Option<DeviceId>, Error> {
        // Asked of every signed-in request: nothing more is read, nor waited for, outside the window.
        if self.drove_setup(token, caller)?.is_none() {
            return Ok(None);
        }
        let mut conn = self.connection.lock().await;
        // Again under the lock: another request from it may have merged it meanwhile.
        let Some(drove) = self.drove_setup(token, caller)? else { return Ok(None) };
        let now = self.now();
        let current = self.current()?;
        let before = &current.state;
        let context = current.context(now.as_ref());
        let merge = Operation::MergeDevices { id: drove.clone(), with: caller.clone() };
        let Some(Made { state: merged, summary }) = merge.apply(before, &context)? else { return Ok(None) };
        // The one the appliance knew first keeps its group: the machine goes where the device that
        // drove setup was, should that be the other.
        let group = derive::device_spec(
            before,
            &derive::known_device(before, &current.seen, &drove).ok_or_else(|| no_device(&drove))?,
        )
        .group;
        let machine = derive::machine(&merged, &drove).clone();
        let patch = DeviceSpecPatch { group: Some(group), ..Default::default() };
        let state = match (Operation::UpdateDevice { id: machine.clone(), spec: patch }).apply(&merged, &context)? {
            Some(Made { state, .. }) => state,
            None => merged,
        };
        let summary = format!("{summary}, signed in where it drove setup");
        let change = Change { before, after: &state, summary, by: Some(by), caller: by_address, rollback: false };
        match self.make(&mut conn, change, &[], None).await {
            Err(Error::Refused(refusal)) => {
                tracing::warn!("{caller} signed in where {drove} drove setup, but couldn't join it: {refusal}");
                Ok(None)
            }
            made => {
                made?;
                tracing::info!("{caller} signed in where {drove} drove setup: they are one machine now, {machine}");
                Ok(Some(machine))
            }
        }
    }

    /// The device that drove setup, when [`Engine::join_setup_device`] is to join `caller` to it:
    /// Activate's confirm window is open, the session with `token` was started on that device, and
    /// `caller`, another device, is in Untrusted.
    fn drove_setup(&self, token: &str, caller: &DeviceId) -> Result<Option<DeviceId>, Error> {
        let store = self.store();
        let Some(drove) = store.setup_snapshot()?.and_then(|setup| setup.driving_setup) else { return Ok(None) };
        let Some(started_on) = store.session_device(&credentials::token_hash(token))? else { return Ok(None) };
        let state = store.state()?;
        let (drove, caller) = (derive::machine(&state, &drove), derive::machine(&state, caller));
        if derive::machine(&state, &started_on) != drove || caller == drove {
            return Ok(None);
        }
        let seen = store.seen_devices()?;
        let untrusted = derive::known_device(&state, &seen, caller)
            .is_some_and(|seen| derive::device_spec(&state, &seen).group == GroupId::untrusted());
        Ok(untrusted.then(|| drove.clone()))
    }

    /// Every revision, oldest first. Empty until Activate.
    pub fn revisions(&self) -> Result<Vec<Revision>, Error> {
        Ok(self.store().revisions()?)
    }

    /// The latest revisions, newest first: the activity log as clients list it. A page of
    /// [`REVISIONS_PER_PAGE`] at most, from the newest, or with `before`, from the one before that.
    /// Each has when, who and what changed; the whole state it holds stays in the store.
    pub fn latest_revisions(&self, before: Option<RevisionId>) -> Result<Vec<Revision>, Error> {
        Ok(self.store().latest_revisions(before, REVISIONS_PER_PAGE)?)
    }

    /// Whether the admin password is saved. From then on every request needs a session.
    pub fn password_saved(&self) -> Result<bool, Error> {
        Ok(self.store().state()?.password_saved())
    }

    /// Whether the appliance is activated: first boot is over.
    pub fn activated(&self) -> Result<bool, Error> {
        Ok(self.store().state()?.activated)
    }

    /// The appliance's own address on the LAN, once it has picked a LAN subnet.
    pub fn lan_address(&self) -> Result<Option<std::net::Ipv4Addr>, Error> {
        Ok(self.store().state()?.lan.map(|lan| lan.address()))
    }

    /// The appliance's addresses in another DHCP server's range, on the LAN side (#318): a browser
    /// on that server's network reaches the appliance there.
    pub fn held_addresses(&self) -> Vec<std::net::Ipv4Addr> {
        let ports = self.ports();
        let held = ports.as_ref().map(|p| p.held.as_slice()).unwrap_or_default();
        held.iter().filter_map(|h| h.address.parse().ok()).collect()
    }

    /// How long until the appliance drops the old address a request came to (#320),
    /// by a fresh reading of the HAL's clock: one of `arrived_at`, held in another DHCP server's range
    /// once that server is silenced ([`derive::old_address`]). `None` for any other request, and while
    /// nobody can tell the time.
    pub async fn old_address_stops_in(
        &self,
        arrived_at: &[std::net::IpAddr],
    ) -> Result<Option<jiff::SignedDuration>, Error> {
        let until = {
            let state = self.store().state()?;
            let ports = self.ports();
            let Some(held) = ports.as_ref().and_then(|ports| derive::old_address(&state, ports, arrived_at)) else {
                return Ok(None);
            };
            held.until.0
        };
        let Some(hal) = self.connection.lock().await.hal.clone() else { return Ok(None) };
        let now = match hal.now().await {
            Ok(reading) => reading.now.0,
            Err(e) => {
                tracing::warn!("the HAL's clock couldn't be read, so how long the old address lasts isn't told: {e}");
                return Ok(None);
            }
        };
        Ok(Some(until.duration_since(now)).filter(|left| left.is_positive()))
    }

    /// Refuses Activate while another DHCP server hands out addresses on a VLAN the appliance uses
    /// (#319), or on the LAN (#318), naming it: the switch or access point, or the device, its offers
    /// come from, or else its port. One on a VLAN comes first: the box is likely plugged into someone
    /// else's network.
    fn check_no_server_on_the_lan(&self) -> Result<(), Error> {
        let (on_vlans, on_the_lan) = {
            let state = self.store().state()?;
            let ports = self.ports();
            let on_the_lan = derive::servers_on_the_lan(&state, ports.as_ref());
            (derive::servers_on_vlans(&state, ports.as_ref()), on_the_lan)
        };
        let named = |hardware_address: Option<&str>| -> Result<Option<String>, Error> {
            let Some(address) = hardware_address else { return Ok(None) };
            let shown = self.shown()?;
            let is = |a: &String| a.eq_ignore_ascii_case(address);
            let item = shown.infrastructure.iter().find(|i| i.status.hardware_address.as_ref().is_some_and(is));
            let device = || shown.devices.iter().find(|d| d.status.hardware_addresses.iter().any(is));
            let name = item.map(|i| i.spec.name.clone()).or_else(|| device().map(|d| d.spec.name.clone()));
            Ok(name.filter(|name| !name.is_empty()))
        };
        if let Some(server) = on_vlans.first() {
            let (port, vlan) = (server.port, server.vlan);
            let named =
                named(Some(&server.hardware_address))?.unwrap_or_else(|| format!("A router behind port {port}"));
            return Err(Refusal::invalid(
                "dhcp_server_on_a_vlan",
                format!("{named} hands out addresses on VLAN {vlan}. Turn its DHCP off, or unplug port {port}, before Activate."),
            )
            .into());
        }
        let Some((port, server)) = on_the_lan.first() else { return Ok(()) };
        let named = named(server.as_deref())?.unwrap_or_else(|| format!("The router on port {port}"));
        Err(Refusal::invalid(
            "dhcp_server_on_the_lan",
            format!("{named} hands out addresses on the LAN. Turn its DHCP off, or adopt it, before Activate."),
        )
        .into())
    }
}
