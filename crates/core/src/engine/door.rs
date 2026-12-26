//! The open door (#451, ADR 0023): opening it to an access group, letting each new device in, and
//! closing it ([`crate::open_door`]). It is kept in memory only, and tells the time by the HAL's clock
//! as everything does: when it closes joins the alarm.

use std::time::Duration;

use super::*;
use crate::{
    open_door::{Door, OPEN_FOR},
    resources::{OpenDoor, OpenDoorSpec, OpenDoorStatus},
};

/// The door, while one is open, and how many were opened since the core started.
#[derive(Debug, Default)]
pub(super) struct Doors {
    open: Option<Open>,
    opened: u64,
}

/// A door and since when it is open by the core's stopwatch, which tells clients how long is left
/// between two readings of the HAL's clock. Whether it is open goes by the HAL's clock alone.
#[derive(Debug, Clone)]
struct Open {
    door: Door,
    since: tokio::time::Instant,
}

impl Open {
    fn resource(&self) -> OpenDoor {
        let left = Duration::from_secs(OPEN_FOR.as_secs().unsigned_abs()).saturating_sub(self.since.elapsed());
        OpenDoor {
            id: self.door.id.to_string(),
            spec: OpenDoorSpec { group: self.door.group.clone() },
            status: OpenDoorStatus {
                seconds_left: left.as_secs_f64().ceil() as u64,
                opened_by: self.door.opened_by.clone(),
                let_in: self.door.let_in.clone(),
            },
        }
    }
}

impl Engine {
    /// The open door, while one is open.
    pub fn open_door(&self) -> Option<OpenDoor> {
        lock(&self.doors).open.as_ref().map(Open::resource)
    }

    /// The open door as the areas and the rules see it.
    pub(super) fn door(&self) -> Option<Door> {
        lock(&self.doors).open.as_ref().map(|open| open.door.clone())
    }

    /// Opens the door to an access group for [`OPEN_FOR`]: from now on each new device goes straight
    /// into it. One open already closes, to the same group too. The HAL serves newcomers as the
    /// group's before this answers, so a phone that scans the code at once gets its address there.
    ///
    /// Anyone signed in may, as anyone signed in may move a device. Refused before Activate, when
    /// every device found is in Home anyway, to Untrusted and the Black hole, and while no HAL is
    /// connected, since nobody can tell the time then.
    pub async fn open_the_door(&self, spec: &OpenDoorSpec, by: Option<Author>) -> Result<OpenDoor, Error> {
        let mut conn = self.connection.lock().await;
        let opened_by = by.ok_or_else(Refusal::not_signed_in)?;
        let state = self.store().state()?;
        if !state.activated {
            return Err(Refusal::conflict("not_activated", "Finish setting up the router first.").into());
        }
        let group = &spec.group;
        if !state.group_ids().contains(group) {
            return Err(Refusal::invalid("no_such_group", format!("There is no access group {group}.")).into());
        }
        if [GroupId::untrusted(), GroupId::black_hole()].contains(group) {
            let name = changeset::group_name(&state, group);
            return Err(Refusal::invalid("no_door_there", format!("{name} has no code for new devices.")).into());
        }
        let hal = conn.hal.clone().ok_or_else(|| no_hal("no device can be added"))?;
        let opened_at = hal.now().await?.now.0;
        let open = {
            let mut doors = lock(&self.doors);
            doors.opened += 1;
            let door = Door {
                id: doors.opened,
                group: group.clone(),
                opened_by,
                opened_at,
                closes_at: opened_at + OPEN_FOR,
                let_in: Vec::new(),
            };
            tracing::info!("the door is open to access group {group} until {}", door.closes_at);
            doors.open.insert(Open { door, since: tokio::time::Instant::now() }).resource()
        };
        hand_over_saved(&mut conn, self.handing()?).await;
        self.announce(Changed::OpenDoor(Some(open.clone())));
        Ok(open)
    }

    /// Closes door `id`: from now on a new device lands in Untrusted again. Nothing to do when it is
    /// closed already, or when another was opened since, which stays open.
    pub async fn close_the_door(&self, id: &str) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        if self.door().is_none_or(|door| door.id.to_string() != id) {
            return Ok(());
        }
        let closed = self.close_door_if(|_| true);
        hand_over_saved(&mut conn, self.handing()?).await;
        self.announce_all(closed);
        Ok(())
    }

    /// Closes the door if `closes` says so of it, and gives what clients must hear. The caller hands
    /// the HAL what follows.
    pub(super) fn close_door_if(&self, closes: impl FnOnce(&Door) -> bool) -> Vec<Changed> {
        let closed = lock(&self.doors).open.take_if(|open| closes(&open.door));
        match closed {
            Some(Open { door, .. }) => {
                tracing::info!("the door to access group {} is closed; it let {} in", door.group, door.let_in.len());
                vec![Changed::OpenDoor(None)]
            }
            None => vec![],
        }
    }

    /// Lets `seen` in when it is a new device and the door is open: it goes into the door's access
    /// group, as whoever opened the door moving it there, which History says. Called with its lease,
    /// when the appliance knows the name it asked for its address with, since the name it shows as it
    /// is placed is the one it keeps. One that can't be let in is only logged: it is in Untrusted.
    pub(super) async fn let_in(&self, conn: &mut HalConnection, seen: &SeenDevice) {
        let Some(door) = self.door() else { return };
        if let Err(e) = self.try_let_in(conn, &door, seen).await {
            tracing::warn!("device {} wasn't let into access group {}: {e}", seen.id, door.group);
        }
    }

    async fn try_let_in(&self, conn: &mut HalConnection, door: &Door, seen: &SeenDevice) -> Result<(), Error> {
        let current = self.current()?;
        let before = &current.state;
        let is_item =
            current.infrastructure.iter().any(|item| seen.hardware_addresses.contains(&item.hardware_address));
        if is_item || !door.lets_in(before, seen) {
            return Ok(());
        }
        let spec = DeviceSpecPatch { group: Some(door.group.clone()), ..DeviceSpecPatch::default() };
        let operation = Operation::UpdateDevice { id: seen.id.clone(), spec };
        let Some(made) = operation.apply(before, &current.context(self.now().as_ref()))? else { return Ok(()) };
        let name = derive::device_spec(before, seen).name;
        let summary = format!("Let device \"{name}\" into {}", changeset::group_name(before, &door.group));
        let by = Some(door.opened_by.clone());
        let change = Change { before, after: &made.state, summary, by, caller: None, rollback: false };
        // Its place first, so the areas made for it place it rather than leave it a newcomer.
        self.make(conn, change, std::slice::from_ref(&operation), None).await?;
        let open = {
            let mut doors = lock(&self.doors);
            let Some(open) = doors.open.as_mut().filter(|open| open.door.id == door.id) else { return Ok(()) };
            open.door.let_in.push(seen.id.clone());
            open.resource()
        };
        self.announce(Changed::OpenDoor(Some(open)));
        Ok(())
    }
}
