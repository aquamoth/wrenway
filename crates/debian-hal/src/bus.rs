//! The system bus: dnsmasq's lease signals, and dnsmasq coming onto the bus each time it starts; and
//! starting a unit through PID 1 without waiting for it ([`start_unit`]), for a power off or a reboot.
//! A thin edge: what a signal or the lease file says is [`crate::leases`]'s business.
//!
//! The HAL reads the lease file once when it starts, then follows dnsmasq for as long as it runs:
//! each lease signal is a lease, granted or told again ([`leases`]), and each time dnsmasq comes onto
//! the bus (started by the HAL, or by systemd after a crash) the lease file is read again, since
//! D-Bus keeps no signal sent before the HAL listened. Its signals are matched by their interface,
//! not by dnsmasq's name, so they keep coming after dnsmasq restarts.

use std::time::Duration;

use futures_util::StreamExt;
use wrenway_hal::{Lease, Time};
use zbus::{Connection, MatchRule, MessageStream, message::Type};

use crate::{
    leases::{self, BUS_NAME, Event, INTERFACE},
    observations::Observations,
    render::dnsmasq::LEASE_FILE,
};

/// How long the HAL waits before it connects to the bus again, when it couldn't or the bus went.
const AGAIN_AFTER: Duration = Duration::from_secs(1);

/// Follows dnsmasq's leases into `observations`, for as long as the HAL runs.
pub async fn follow_leases(observations: &Observations) {
    read_lease_file(observations);
    loop {
        match follow(observations).await {
            Ok(()) => tracing::warn!("the system bus went away; connecting again"),
            Err(e) => tracing::warn!("can't follow dnsmasq's leases on the system bus: {e}"),
        }
        tokio::time::sleep(AGAIN_AFTER).await;
    }
}

/// Follows dnsmasq on one connection to the bus, until the bus goes away.
async fn follow(observations: &Observations) -> zbus::Result<()> {
    let bus = Connection::system().await?;
    let signals = MatchRule::builder().msg_type(Type::Signal).interface(INTERFACE)?.build();
    let comes = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .add_arg(BUS_NAME)?
        .build();
    let mut messages = futures_util::stream::select(
        MessageStream::for_match_rule(signals, &bus, None).await?,
        MessageStream::for_match_rule(comes, &bus, None).await?,
    );
    // Read once following, so that no lease handed out before is missed.
    read_lease_file(observations);
    while let Some(message) = messages.next().await {
        let message = message?;
        let header = message.header();
        let Some(member) = header.member() else { continue };
        if member.as_str() == "NameOwnerChanged" {
            let (_, _, owner): (String, String, String) = message.body().deserialize()?;
            if !owner.is_empty() {
                tracing::info!("dnsmasq is on the bus: reading its lease file");
                read_lease_file(observations);
            }
            continue;
        }
        let Ok((ip_address, hardware_address, hostname)) = message.body().deserialize::<(String, String, String)>()
        else {
            continue;
        };
        match leases::signal(member.as_str(), &ip_address, &hardware_address, &hostname) {
            Some(Event::Added(lease)) => leased(observations, lease, true),
            Some(Event::Updated(lease)) => leased(observations, lease, false),
            Some(Event::Ended(hardware_address)) => observations.lease_ended(&hardware_address),
            None => {}
        }
    }
    Ok(())
}

/// dnsmasq signalled `lease` (`added`, a new one): where it ends in the lease file, which dnsmasq
/// wrote before it signalled, tells a renewal from a lease told again ([`leases::granted`]).
fn leased(observations: &Observations, lease: Lease, added: bool) {
    let ends = match std::fs::read_to_string(LEASE_FILE) {
        Ok(text) => leases::ends_in_file(&text, &lease.hardware_address),
        Err(e) => {
            tracing::warn!("{LEASE_FILE}: {e}");
            None
        }
    };
    observations.leased(lease, added, ends, Time(jiff::Timestamp::now()));
}

/// Reads the lease file into `observations`. One that isn't there holds no lease.
fn read_lease_file(observations: &Observations) {
    let text = match std::fs::read_to_string(LEASE_FILE) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            tracing::warn!("{LEASE_FILE}: {e}");
            return;
        }
    };
    let now = jiff::Timestamp::now().as_second();
    observations.leases_in_file(leases::in_file(&text, now));
}

/// Starts `unit` through PID 1, in `mode`, without waiting for the job: systemd's `StartUnit` on the
/// system bus. It answers once the job is queued.
pub async fn start_unit(unit: &str, mode: &str) -> zbus::Result<()> {
    let bus = Connection::system().await?;
    bus.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "StartUnit",
        &(unit, mode),
    )
    .await?;
    Ok(())
}
