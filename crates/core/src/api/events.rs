//! `/api/v1/events`: live updates over a WebSocket.
//!
//! A client subscribes to a topic; the server sends the topic's current state (`snapshot`), then
//! each item as it is after every change (`changed`). Every topic has these same kinds, so the
//! web UI's one live-subscription hook handles them all. Writes never go over the socket: they are
//! HTTP requests, each with one clear answer.
//!
//! **Adding a topic:** a variant in [`Topic`] and in [`ServerMessage`], and its arms in
//! `snapshot` and `relevant` below.

use std::{collections::BTreeSet, sync::Arc};

use axum::{
    extract::{
        State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code},
    },
    http::HeaderMap,
    response::Response,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::session;
use crate::{
    engine::{Changed, Engine},
    resources::{Device, Wan},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(events))
}

/// What can be subscribed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Every device.
    Devices,
    /// Every WAN.
    Wans,
}

/// What a client sends on the socket.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Start receiving a topic: its current state first, then every change.
    Subscribe { topic: Topic },
}

/// What the server sends on the socket, by topic.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(tag = "topic", rename_all = "snake_case")]
pub enum ServerMessage {
    Devices(CollectionEvent<Device>),
    Wans(CollectionEvent<Wan>),
}

/// The kinds of message every topic sends.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CollectionEvent<T> {
    /// Every item as it is now. Sent first after a subscribe, and again whenever the server can't
    /// vouch that the client missed nothing.
    Snapshot { items: Vec<T> },
    /// One item as it is now, after it appeared or changed.
    Changed { item: T },
}

/// Live updates: a WebSocket. Send `ClientMessage`s; receive `ServerMessage`s.
#[utoipa::path(
    get,
    path = "/events",
    tag = "events",
    responses((status = 101, description = "Switching to the WebSocket protocol"))
)]
async fn events(ws: WebSocketUpgrade, State(engine): State<Arc<Engine>>, headers: HeaderMap) -> Response {
    // The guard let the socket open. It keeps the session it opened with, to check it again.
    let token = session::token(&headers).map(str::to_owned);
    ws.on_upgrade(move |socket| serve(socket, engine, token))
}

async fn serve(mut socket: WebSocket, engine: Arc<Engine>, token: Option<String>) {
    // Subscribed before any snapshot is read, so no change falls in between. A change that is
    // already in a snapshot may arrive once more as `changed`, which a client takes as it is.
    let mut changes = engine.subscribe();
    let mut topics = BTreeSet::new();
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
                Ok(change) => relevant(&topics, change).into_iter().map(Some).collect(),
                // This client fell behind and missed changes: send each topic whole again.
                Err(RecvError::Lagged(_)) => topics.iter().map(|t| snapshot(&engine, *t)).collect(),
                Err(RecvError::Closed) => return,
            },
        };
        // Checked again before anything is sent: a socket opened before the admin password existed
        // has no session, and from then on it hears nothing more. The web UI's live hook then opens
        // a new one, which carries the session cookie.
        if outgoing.iter().any(Option::is_some) && !session::admitted(&engine, token.as_deref()).unwrap_or(false) {
            let frame =
                CloseFrame { code: close_code::POLICY, reason: "Sign in with the admin password first.".into() };
            let _ = socket.send(Message::Close(Some(frame))).await;
            return;
        }
        for message in outgoing.into_iter().flatten() {
            let text = serde_json::to_string(&message).expect("a server message serialises");
            if socket.send(Message::text(text)).await.is_err() {
                return;
            }
        }
    }
}

fn snapshot(engine: &Engine, topic: Topic) -> Option<ServerMessage> {
    match topic {
        Topic::Devices => match engine.devices() {
            Ok(items) => Some(ServerMessage::Devices(CollectionEvent::Snapshot { items })),
            Err(e) => {
                tracing::error!("no snapshot of the devices: {e}");
                None
            }
        },
        Topic::Wans => match engine.wans() {
            Ok(items) => Some(ServerMessage::Wans(CollectionEvent::Snapshot { items })),
            Err(e) => {
                tracing::error!("no snapshot of the WANs: {e}");
                None
            }
        },
    }
}

fn relevant(topics: &BTreeSet<Topic>, change: Changed) -> Option<ServerMessage> {
    match change {
        Changed::Device(item) if topics.contains(&Topic::Devices) => {
            Some(ServerMessage::Devices(CollectionEvent::Changed { item }))
        }
        Changed::Device(_) => None,
        Changed::Wan(item) if topics.contains(&Topic::Wans) => {
            Some(ServerMessage::Wans(CollectionEvent::Changed { item }))
        }
        Changed::Wan(_) => None,
    }
}
