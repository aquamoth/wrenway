//! A running core for API tests.

use std::{sync::Arc, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};
use wrenway_core::{api, engine::Engine, hal_link, store::SqliteStore};
use wrenway_hal::{Lease, Observation, Time, Upstream, UpstreamLease, mock::MockHal};

pub struct TestCore {
    pub mock: Arc<MockHal>,
    base: String,
    http: reqwest::Client,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl TestCore {
    /// A core connected to a fresh mock HAL, serving on a free port.
    pub async fn start() -> Self {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        let mock = MockHal::new();
        let link = tokio::spawn({
            let (engine, mock) = (engine.clone(), mock.clone());
            async move {
                let refused = hal_link::run(engine, mock, Duration::from_millis(10)).await;
                panic!("the mock HAL was refused: {refused}");
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = api::router(engine.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        // reqwest is built with TLS for the web tests, and has to be told which cryptography to use.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let core = TestCore { mock, base, http: reqwest::Client::new(), tasks: vec![link, server] };
        eventually("the core to hand the mock HAL its areas", || core.mock.reachability().is_some()).await;
        core
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        let response = self.http.get(format!("{}{path}", self.base)).send().await.unwrap();
        (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
    }

    pub async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        let response = self.http.patch(format!("{}{path}", self.base)).json(&body).send().await.unwrap();
        (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
    }

    /// The HAL reports a lease for `mac`, and the core has handled it once the device is listed.
    pub async fn report_lease(&self, mac: &str, hostname: &str) -> Value {
        self.mock.report(Observation::lease(Lease {
            hardware_address: mac.into(),
            ip_address: "192.0.2.10".into(),
            hostname: Some(hostname.into()),
        }));
        for _ in 0..500 {
            let (_, list) = self.get("/api/v1/devices").await;
            let found = list["items"].as_array().unwrap().iter().find(|d| d["status"]["hardware_addresses"][0] == mac);
            if let Some(device) = found {
                return device.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the core never listed {mac}");
    }

    /// The HAL reports that `port` sees an upstream that gave the appliance a lease, with the
    /// internet coming through it or not. Both date from one moment by the HAL's clock.
    pub fn report_upstream(&self, port: u32, internet: bool) {
        let now = Time("2030-01-01T00:00:00Z".parse().unwrap());
        let lease = UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: now,
            internet,
            reached_internet: internet.then_some(now),
        };
        self.mock.report(Observation::upstream(Upstream { port, lease: Some(lease) }));
    }

    /// `GET path`, again and again until its answer passes `check`, and that answer.
    pub async fn get_until(&self, path: &str, check: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..500 {
            let (_, answer) = self.get(path).await;
            if check(&answer) {
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{path} never answered as expected");
    }

    /// A live-updates socket.
    pub async fn live(&self) -> Live {
        let url = format!("{}/api/v1/events", self.base.replacen("http", "ws", 1));
        let (socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        Live(socket)
    }
}

impl Drop for TestCore {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

pub struct Live(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Live {
    pub async fn subscribe(&mut self, topic: &str) {
        let message = json!({ "type": "subscribe", "topic": topic }).to_string();
        self.0.send(Message::text(message)).await.unwrap();
    }

    /// The next message from the server, within a second.
    pub async fn next(&mut self) -> Value {
        loop {
            let message = tokio::time::timeout(Duration::from_secs(1), self.0.next())
                .await
                .expect("a message within a second")
                .expect("the socket stays open")
                .unwrap();
            if let Message::Text(text) = message {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    /// Nothing more arrives for a while.
    pub async fn is_quiet(&mut self) -> bool {
        tokio::time::timeout(Duration::from_millis(200), self.0.next()).await.is_err()
    }
}

pub async fn eventually(what: &str, f: impl Fn() -> bool) {
    for _ in 0..500 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for {what}");
}
