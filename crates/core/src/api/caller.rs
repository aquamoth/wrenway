//! Which device a request comes from: [`resolve`] tells, in front of every API route, and puts it
//! on the request as a [`Caller`].
//!
//! The appliance tells by the **source address** of the connection alone, as the HAL's leases match
//! it to a device ([`Engine::device_at`]). Nothing a client sends can name its device: no header
//! (not `Forwarded`, `X-Forwarded-For` or the like), no cookie, no parameter. On the appliance the
//! address is the one the device got from the appliance's own DHCP server; the core has no proxy in
//! front of it to trust.
//!
//! On a developer's computer every browser calls from `127.0.0.1`, which is no device's address, so
//! the core tells no device. The hardware simulator leases its devices addresses on the computer's
//! loopback instead (`127.0.2.100` and up), and `wrenway-sim browse` opens a port that carries a
//! browser's connections on to the core from its device's address, so the core tells devices apart
//! the same way, with nothing of the simulator's in the core.

use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{ConnectInfo, Request, State},
    middleware::Next,
    response::Response,
};

use super::{error::Rejection, events::ServerMessage};
use crate::{
    engine::Engine,
    resources::{Device, Difference, Preview, Setup},
    state::DeviceId,
};

/// Where a request comes from, as [`resolve`] tells: a handler takes it as `Extension(caller):
/// Extension<Caller>`. Every API route has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// The device the request comes from; `None` when the appliance can't tell, as for a request
    /// from an address no device's latest lease has.
    pub device: Option<DeviceId>,
    /// The device the appliance first knew the request's address by (#287): `device`, or a device the
    /// owner merged into it. The rules judge a change by this one, since it tells which of a
    /// machine's hardware addresses the request comes from.
    pub by_address: Option<DeviceId>,
}

/// Tells which device each request comes from and puts it on the request, as a [`Caller`]. A
/// connection whose address the server didn't hand on (`ConnectInfo`) comes from no device.
pub(super) async fn resolve(
    State(engine): State<Arc<Engine>>,
    mut request: Request,
    next: Next,
) -> Result<Response, Rejection> {
    let address = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(a)| a.ip());
    let (device, by_address) = match address {
        Some(address) => (engine.device_at(address)?, engine.device_by_address(address)?),
        None => (None, None),
    };
    request.extensions_mut().insert(Caller { device, by_address });
    Ok(next.run(request).await)
}

/// Every place a device or setup goes out to a client marks it for that client, with these: whether
/// it is the caller's (`status.this_device`), or driven by the caller's device
/// (`status.driven_by_this_device`), depends on who asks, so the engine leaves it unmarked.
impl Caller {
    /// The device, marked: whether it is this caller's.
    pub(super) fn mark(&self, device: Device) -> Device {
        device.seen_by(self.device.as_ref())
    }

    /// A live message with each device in it marked.
    pub(super) fn mark_message(&self, message: ServerMessage) -> ServerMessage {
        use super::events::CollectionEvent::{Changed, Snapshot};
        match message {
            ServerMessage::Devices(Snapshot { items }) => {
                ServerMessage::Devices(Snapshot { items: items.into_iter().map(|d| self.mark(d)).collect() })
            }
            ServerMessage::Devices(Changed { item }) => ServerMessage::Devices(Changed { item: self.mark(item) }),
            ServerMessage::Setup(Snapshot { items }) => {
                ServerMessage::Setup(Snapshot { items: items.into_iter().map(|s| self.mark_setup(s)).collect() })
            }
            other => other,
        }
    }

    /// Setup, marked: whether this caller's device drives it.
    pub(super) fn mark_setup(&self, setup: Setup) -> Setup {
        setup.seen_by(self.device.as_ref())
    }

    /// A preview with each device in its diff marked, before and after.
    pub(super) fn mark_preview(&self, mut preview: Preview) -> Preview {
        preview.status.diff.retain_mut(|difference| {
            if let Difference::Devices { before, after, .. } = difference {
                *before = before.take().map(|device| self.mark(device));
                *after = after.take().map(|device| self.mark(device));
                return before != after;
            }
            true
        });
        preview
    }
}
