//! `/api/v1/events`: live updates over a WebSocket.
//!
//! A client subscribes to a topic; the server sends the topic's current state (`snapshot`), then
//! each item as it is after every change (`changed`). Every topic has these same kinds, so the
//! web UI's one live-subscription hook handles them all. Writes never go over the socket: they are
//! HTTP requests, each with one clear answer.
//!
//! As the socket opens, and every two seconds ([`HEARTBEAT`]) from then on, the server also sends
//! `{"topic": "heartbeat", "now": …}`, with what the core's clock reads (see [`super::deadline`]),
//! whatever it is subscribed to: a link that dies without closing the socket (a cable pulled, the
//! appliance frozen) goes silent, and a client that hears nothing for a few heartbeats knows it has
//! lost the appliance and opens a new socket. It is the one message that is no topic.
//!
//! **Adding a topic:** a variant in [`Topic`] and in [`ServerMessage`], and its arms in
//! `snapshot` and `relevant` below.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use axum::{
    Extension,
    extract::{
        State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code},
    },
    http::{HeaderMap, StatusCode, Uri, header},
    response::Response,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    deadline,
    error::{ApiError, Rejection},
    session,
};
use crate::{
    engine::{Changed, Engine},
    resources::{
        Anomaly, ConfirmWindow, Device, FloorPlans, Group, Infrastructure, Job, Link, OpenDoor, Plugin, PluginOffers,
        PortsReading, ReservedAddress, RevertNotice, Revision, Schedule, Setup, SpeedTest, TrafficReading, Wan, Wifi,
    },
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(events))
}

/// The close code of a socket whose session ended while it was open, as at a takeover of setup: a
/// code of the application's own (4000 to 4999 are free for that), so a client tells it from 1008,
/// a socket that never had a session.
pub const SESSION_ENDED: u16 = 4001;

/// What can be subscribed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Every device.
    Devices,
    /// Every access group.
    Groups,
    /// Every WAN.
    Wans,
    /// The revisions: the newest, newest first, as `GET /api/v1/revisions` lists them, and again with
    /// every new one, which changes which of them the appliance is as at now (`same_as_now`).
    Revisions,
    /// Every schedule.
    Schedules,
    /// The confirm window: a list of one item while it is open, and of none while it is not. When it
    /// closes, confirmed or reverted, the topic sends its `snapshot` again, empty.
    ConfirmWindow,
    /// Setup: a list of one item, which has no id, so the topic sends its `snapshot` again with every
    /// change (the wizard moved, the password saved, setup taken over, the appliance activated).
    /// The device that drove setup hears a takeover here, while the admin password doesn't exist;
    /// once it does, it is signed out instead, and its socket closes.
    Setup,
    /// Every item of infrastructure: the appliance with its ports, every switch and access point
    /// found has found, each as people change it and as the appliance checks it, and every inferred
    /// switch. Each again as what the appliance hears on its ports changes it; every item when an
    /// inferred switch is gone.
    Infrastructure,
    /// Every link the appliance worked out. Links come and go as the appliance hears its ports, so the
    /// topic sends its `snapshot` again with every change.
    Links,
    /// Every anomaly the appliance worked out, accepted or not. Anomalies come and go as the wiring
    /// changes, so the topic sends its `snapshot` again with every change.
    Anomalies,
    /// Every job since the appliance started, such as an install: each as it starts, goes on and
    /// ends.
    Jobs,
    /// The household's Wi-Fi: a list of one item once the appliance has Wi-Fi to configure, and of
    /// none before. The item has no id, so the topic sends its `snapshot` again with every change (its
    /// name or password changed, an access point that serves it came or went).
    Wifi,
    /// The revert notice: a list of one item once a confirm window reverted because nobody confirmed
    /// it in time, and of none once someone dismissed it (`DELETE /api/v1/changesets/reverted`). The
    /// item has no id, so the topic sends its `snapshot` again with every change: a newer revert, or
    /// the notice dismissed.
    RevertNotice,
    /// What each access group and each device sent to and received from the internet since the reading
    /// before: a list of one item, which has no id, so the topic sends its `snapshot` again with every
    /// reading, and of none until there are two to tell between. Every 10 seconds, and every second
    /// while a page watches (`POST /api/v1/traffic/watch`). It goes on from `GET /api/v1/traffic`.
    Traffic,
    /// What the ports of each item of infrastructure carried since the reading before: the
    /// appliance's as often as `traffic`, a switch's or an access point's every few minutes, and every
    /// 3 seconds while a page watches it. It goes on from
    /// `GET /api/v1/infrastructure/{id}/ports/{port}/traffic`.
    PortTraffic,
    /// Every plugin, installed or on offer: each as it is installed, goes on and says something else of
    /// itself, and the whole `snapshot` again when one is gone.
    Plugins,
    /// Whether the router has the list of the plugins on offer: a list of one item, which has no id, so
    /// the topic sends its `snapshot` again with every change (it is being fetched, came, or couldn't be
    /// had). The plugins in it come first, on `plugins`.
    PluginOffers,
    /// The home's floor plans, and where items are placed on the network map: a list of one item, which
    /// has no id, so the topic sends its `snapshot` again with every change.
    FloorPlans,
    /// Every speed test: the whole `snapshot` again with every change, which is a few times a second
    /// while one runs.
    SpeedTests,
    /// The open door: a list of one item while one is open, and of none while none is. The topic sends
    /// its `snapshot` again with every change: one is opened, lets a device in, or closes.
    OpenDoor,
    /// Every address reserved for a device: the whole `snapshot` again with every change.
    ReservedAddresses,
}

/// What a client sends on the socket.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Start receiving a topic: its current state first, then every change.
    Subscribe { topic: Topic },
}

/// How often the server sends a heartbeat on every socket.
pub const HEARTBEAT: Duration = Duration::from_secs(2);

/// What the server sends on the socket, by topic, and the heartbeat, which is none.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(tag = "topic", rename_all = "snake_case")]
pub enum ServerMessage {
    Devices(CollectionEvent<Device>),
    Groups(CollectionEvent<Group>),
    Wans(CollectionEvent<Wan>),
    Revisions(CollectionEvent<Revision>),
    Schedules(CollectionEvent<Schedule>),
    ConfirmWindow(CollectionEvent<ConfirmWindow>),
    Setup(CollectionEvent<Setup>),
    Infrastructure(CollectionEvent<Infrastructure>),
    Links(CollectionEvent<Link>),
    Anomalies(CollectionEvent<Anomaly>),
    Jobs(CollectionEvent<Job>),
    Wifi(CollectionEvent<Wifi>),
    RevertNotice(CollectionEvent<RevertNotice>),
    Traffic(CollectionEvent<TrafficReading>),
    PortTraffic(CollectionEvent<PortsReading>),
    Plugins(CollectionEvent<Plugin>),
    PluginOffers(CollectionEvent<PluginOffers>),
    FloorPlans(CollectionEvent<FloorPlans>),
    SpeedTests(CollectionEvent<SpeedTest>),
    OpenDoor(CollectionEvent<OpenDoor>),
    ReservedAddresses(CollectionEvent<ReservedAddress>),
    /// The socket is alive: sent as it opens and every two seconds (`HEARTBEAT`) from then on,
    /// subscribed or not. It is no topic: nobody subscribes to it.
    Heartbeat {
        /// What the core's clock reads, in milliseconds: a stopwatch since the core started, not a
        /// time of day. A client that gives requests up after a while keeps the difference to its own
        /// clock, and tells a write's deadline by it (`Wrenway-Deadline`).
        now: u64,
    },
}

/// The kinds of message every topic sends.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CollectionEvent<T> {
    /// Every item as it is now. Sent first after a subscribe, and again whenever the server can't
    /// vouch that the client missed nothing, or after an item is gone.
    Snapshot { items: Vec<T> },
    /// One item as it is now, after it appeared or changed.
    Changed { item: T },
}

/// Live updates: a WebSocket. Send `ClientMessage`s; receive `ServerMessage`s.
#[utoipa::path(
    get,
    path = "/events",
    tag = "events",
    responses(
        (status = 101, description = "Switching to the WebSocket protocol"),
        (status = 403, description = "The page that opens it is another site's (`another_site`)", body = ApiError)
    )
)]
async fn events(
    ws: WebSocketUpgrade,
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response, Rejection> {
    if !from_our_page(&headers, &uri) {
        return Err(Rejection::new(
            StatusCode::FORBIDDEN,
            "another_site",
            "Live updates are for the router's own pages.",
        ));
    }
    // The guard let the socket open. It keeps the session it opened with, to check it again. Which
    // device it comes from is told once, as it opens: its connection's address stays the same for
    // as long as it is open, and so does the device holding that address.
    let token = session::token(&headers).map(str::to_owned);
    Ok(ws.on_upgrade(move |socket| serve(socket, engine, token, caller)))
}

/// Whether the page that opens a socket is this address's own. A browser lets any page open a socket
/// anywhere, and names the page's site in `Origin`; it sends the session's cookie along when it counts
/// the two as one site, as it does machines of the same tailnet (`SameSite` goes by the domain, not the
/// host). What isn't a browser names no origin, and has no cookie it wasn't given.
fn from_our_page(headers: &HeaderMap, uri: &Uri) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else { return true };
    let origin = origin.to_str().ok().and_then(|origin| origin.split_once("://")).map(|(_, host)| host);
    let host = match headers.get(header::HOST) {
        Some(host) => host.to_str().ok(),
        None => uri.authority().map(|authority| authority.as_str()),
    };
    origin.zip(host).is_some_and(|(origin, host)| origin.eq_ignore_ascii_case(host))
}

async fn serve(mut socket: WebSocket, engine: Arc<Engine>, token: Option<String>, caller: Caller) {
    // Subscribed before any snapshot is read, so no change falls in between. A change that is
    // already in a snapshot may arrive once more as `changed`, which a client takes as it is.
    let mut changes = engine.subscribe();
    let mut topics = BTreeSet::new();
    // The first heartbeat as the socket opens, so the client knows the core's clock at once; a late
    // one delays the next, never bunches.
    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let outgoing = tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<ClientMessage>(&text) {
                    Ok(ClientMessage::Subscribe { topic }) => {
                        topics.insert(topic);
                        vec![snapshot(&engine, topic)]
                    }
                    Err(e) => {
                        let reason = format!("not a message this socket takes: {e}");
                        let frame = CloseFrame { code: close_code::POLICY, reason: reason.into() };
                        let _ = socket.send(Message::Close(Some(frame))).await;
                        return;
                    }
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(_)) => continue,
            },
            change = changes.recv() => match change {
                Ok(change) => relevant(&engine, &topics, change).into_iter().map(Some).collect(),
                // This client fell behind and missed changes: send each topic whole again.
                Err(RecvError::Lagged(_)) => topics.iter().map(|t| snapshot(&engine, *t)).collect(),
                Err(RecvError::Closed) => return,
            },
            // It carries nothing of the household, so a socket without a session gets it too. One whose
            // session ended is told so here, should nothing else be sent to it.
            _ = heartbeat.tick() => {
                if token.is_some() && !session::admitted(&engine, token.as_deref()).unwrap_or(true) {
                    let _ = socket.send(Message::Close(Some(session_ended()))).await;
                    return;
                }
                let text = serde_json::to_string(&ServerMessage::Heartbeat { now: deadline::now() }).expect("a heartbeat serialises");
                if socket.send(Message::text(text)).await.is_err() {
                    return;
                }
                continue;
            }
        };
        // Checked again before anything is sent: a socket opened before the admin password existed
        // has no session, and from then on it hears nothing more (1008). The web UI's live hook then
        // opens a new one, which carries the session cookie if the browser has one now. A socket
        // whose session ended, as at a takeover of setup, is told so apart (`SESSION_ENDED`): its
        // browser is signed out.
        if outgoing.iter().any(Option::is_some) && !session::admitted(&engine, token.as_deref()).unwrap_or(false) {
            let frame = match token {
                Some(_) => session_ended(),
                None => {
                    CloseFrame { code: close_code::POLICY, reason: "Sign in with the admin password first.".into() }
                }
            };
            let _ = socket.send(Message::Close(Some(frame))).await;
            return;
        }
        for message in outgoing.into_iter().flatten() {
            let text = serde_json::to_string(&caller.mark_message(message)).expect("a server message serialises");
            if socket.send(Message::text(text)).await.is_err() {
                return;
            }
        }
    }
}

/// What closes a socket whose session ended: its browser is signed out.
fn session_ended() -> CloseFrame {
    CloseFrame { code: SESSION_ENDED, reason: "The session ended: sign in again.".into() }
}

/// A topic's every item as it is now; `None` when the store can't be read, which is logged.
fn snapshot(engine: &Engine, topic: Topic) -> Option<ServerMessage> {
    use CollectionEvent::Snapshot;
    let message = match topic {
        Topic::Devices => engine.devices().map(|items| ServerMessage::Devices(Snapshot { items })),
        Topic::Groups => engine.groups().map(|items| ServerMessage::Groups(Snapshot { items })),
        Topic::Wans => engine.wans().map(|items| ServerMessage::Wans(Snapshot { items })),
        Topic::Revisions => engine.latest_revisions(None).map(|items| ServerMessage::Revisions(Snapshot { items })),
        Topic::Schedules => engine.schedules().map(|items| ServerMessage::Schedules(Snapshot { items })),
        Topic::ConfirmWindow => engine
            .confirm_window()
            .map(|window| ServerMessage::ConfirmWindow(Snapshot { items: window.into_iter().collect() })),
        Topic::Setup => engine.setup().map(|setup| ServerMessage::Setup(Snapshot { items: vec![setup] })),
        Topic::Infrastructure => engine.infrastructure().map(|items| ServerMessage::Infrastructure(Snapshot { items })),
        Topic::Links => engine.links().map(|items| ServerMessage::Links(Snapshot { items })),
        Topic::Anomalies => engine.anomalies().map(|items| ServerMessage::Anomalies(Snapshot { items })),
        Topic::Jobs => Ok(ServerMessage::Jobs(Snapshot { items: engine.jobs() })),
        Topic::Wifi => engine.wifi().map(|wifi| ServerMessage::Wifi(Snapshot { items: wifi.into_iter().collect() })),
        Topic::RevertNotice => {
            Ok(ServerMessage::RevertNotice(Snapshot { items: engine.revert_notice().into_iter().collect() }))
        }
        Topic::Traffic => {
            Ok(ServerMessage::Traffic(Snapshot { items: engine.traffic_reading().into_iter().collect() }))
        }
        Topic::PortTraffic => Ok(ServerMessage::PortTraffic(Snapshot { items: engine.port_readings() })),
        Topic::Plugins => engine.plugins().map(|items| ServerMessage::Plugins(Snapshot { items })),
        Topic::PluginOffers => {
            let items = vec![PluginOffers { offers: engine.plugin_offers() }];
            Ok(ServerMessage::PluginOffers(Snapshot { items }))
        }
        Topic::FloorPlans => Ok(ServerMessage::FloorPlans(Snapshot { items: vec![engine.floor_plans()] })),
        Topic::SpeedTests => engine.speed_tests().map(|items| ServerMessage::SpeedTests(Snapshot { items })),
        Topic::OpenDoor => Ok(ServerMessage::OpenDoor(Snapshot { items: engine.open_door().into_iter().collect() })),
        Topic::ReservedAddresses => {
            engine.reserved_addresses().map(|items| ServerMessage::ReservedAddresses(Snapshot { items }))
        }
    };
    message.map_err(|e| tracing::error!("no snapshot of {topic:?}: {e}")).ok()
}

/// What a client subscribed to `topics` hears of a change: the item as it is now (every item, after
/// one is gone, or after a new revision), or nothing when it isn't subscribed to the item's topic.
fn relevant(engine: &Engine, topics: &BTreeSet<Topic>, change: Changed) -> Option<ServerMessage> {
    use CollectionEvent::Changed as Item;
    let (topic, message) = match change {
        // A new revision changes which of the others the appliance is as at now (`same_as_now`), so
        // the newest are sent again, as read now: read only for a client that follows them.
        Changed::Revision(_) => {
            return topics.contains(&Topic::Revisions).then(|| snapshot(engine, Topic::Revisions)).flatten();
        }
        Changed::Device(item) => (Topic::Devices, ServerMessage::Devices(Item { item })),
        Changed::Devices(items) => (Topic::Devices, ServerMessage::Devices(CollectionEvent::Snapshot { items })),
        Changed::Group(item) => (Topic::Groups, ServerMessage::Groups(Item { item })),
        Changed::Groups(items) => (Topic::Groups, ServerMessage::Groups(CollectionEvent::Snapshot { items })),
        Changed::Wan(item) => (Topic::Wans, ServerMessage::Wans(Item { item })),
        Changed::Schedule(item) => (Topic::Schedules, ServerMessage::Schedules(Item { item })),
        Changed::Schedules(items) => (Topic::Schedules, ServerMessage::Schedules(CollectionEvent::Snapshot { items })),
        Changed::ConfirmWindow(Some(item)) => (Topic::ConfirmWindow, ServerMessage::ConfirmWindow(Item { item })),
        // Closed, confirmed or reverted: the topic has no item left.
        Changed::ConfirmWindow(None) => {
            (Topic::ConfirmWindow, ServerMessage::ConfirmWindow(CollectionEvent::Snapshot { items: vec![] }))
        }
        Changed::Setup(item) => (Topic::Setup, ServerMessage::Setup(CollectionEvent::Snapshot { items: vec![item] })),
        Changed::Infrastructure(item) => (Topic::Infrastructure, ServerMessage::Infrastructure(Item { item })),
        Changed::Infrastructures(items) => {
            (Topic::Infrastructure, ServerMessage::Infrastructure(CollectionEvent::Snapshot { items }))
        }
        Changed::Links(items) => (Topic::Links, ServerMessage::Links(CollectionEvent::Snapshot { items })),
        Changed::Anomalies(items) => (Topic::Anomalies, ServerMessage::Anomalies(CollectionEvent::Snapshot { items })),
        Changed::Job(item) => (Topic::Jobs, ServerMessage::Jobs(Item { item })),
        // It has no id, so it is sent whole: one item, or none once a rollback took it away.
        Changed::Wifi(wifi) => {
            (Topic::Wifi, ServerMessage::Wifi(CollectionEvent::Snapshot { items: wifi.into_iter().collect() }))
        }
        // It has no id either: one item, or none once it is dismissed.
        Changed::RevertNotice(notice) => (
            Topic::RevertNotice,
            ServerMessage::RevertNotice(CollectionEvent::Snapshot { items: notice.into_iter().collect() }),
        ),
        // It has no id: the latest reading, whole.
        Changed::Traffic(item) => {
            (Topic::Traffic, ServerMessage::Traffic(CollectionEvent::Snapshot { items: vec![item] }))
        }
        Changed::PortTraffic(item) => (Topic::PortTraffic, ServerMessage::PortTraffic(Item { item })),
        Changed::Plugin(item) => (Topic::Plugins, ServerMessage::Plugins(Item { item })),
        Changed::Plugins(items) => (Topic::Plugins, ServerMessage::Plugins(CollectionEvent::Snapshot { items })),
        // It has no id either.
        Changed::PluginOffers(offers) => {
            let items = vec![PluginOffers { offers }];
            (Topic::PluginOffers, ServerMessage::PluginOffers(CollectionEvent::Snapshot { items }))
        }
        Changed::FloorPlans(item) => {
            (Topic::FloorPlans, ServerMessage::FloorPlans(CollectionEvent::Snapshot { items: vec![item] }))
        }
        Changed::SpeedTests(items) => {
            (Topic::SpeedTests, ServerMessage::SpeedTests(CollectionEvent::Snapshot { items }))
        }
        Changed::ReservedAddresses(items) => {
            (Topic::ReservedAddresses, ServerMessage::ReservedAddresses(CollectionEvent::Snapshot { items }))
        }
        // One door at a time: another takes its place whole.
        Changed::OpenDoor(door) => {
            (Topic::OpenDoor, ServerMessage::OpenDoor(CollectionEvent::Snapshot { items: door.into_iter().collect() }))
        }
    };
    topics.contains(&topic).then_some(message)
}
