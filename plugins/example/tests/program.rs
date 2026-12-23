//! The example plugin as it runs: its program, in a folder of its own, called as the core calls it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use serde_json::json;
use wrenway_plugin::{CallError, Client, Configuration, Endpoint, Group, Health, Info, Status};
use wrenway_plugin_file::{Source, settings};

/// Held while a program is written, and while one is started: a process started meanwhile would have the
/// file open for writing for a moment, and Linux doesn't run such a program.
static WRITING_OR_STARTING: Mutex<()> = Mutex::new(());

/// The plugin's folder with its program in it, and beside it its state and its socket.
struct Installed {
    dir: tempfile::TempDir,
}

impl Installed {
    /// With the files `beside` next to the program.
    fn new(beside: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let installed = Installed { dir };
        for folder in ["root", "state"] {
            std::fs::create_dir(installed.path(folder)).unwrap();
        }
        {
            let _alone = WRITING_OR_STARTING.lock().unwrap();
            std::fs::copy(env!("CARGO_BIN_EXE_wrenway-plugin-example"), installed.program()).unwrap();
        }
        for (name, text) in beside {
            std::fs::write(installed.path("root").join(name), text).unwrap();
        }
        installed
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn program(&self) -> PathBuf {
        self.path("root").join(if cfg!(windows) { "plugin.exe" } else { "plugin" })
    }

    /// Its program, started to listen on `endpoint`.
    fn spawn(&self, endpoint: &Endpoint) -> Child {
        let _alone = WRITING_OR_STARTING.lock().unwrap();
        Command::new(self.program())
            .args(["--listen", &endpoint.to_string()])
            .env("STATE_DIRECTORY", self.path("state"))
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Starts it and waits until it listens.
    async fn start(&self) -> Running {
        let endpoint = if cfg!(unix) { Endpoint::Unix(self.path("socket")) } else { Endpoint::loopback(free_port()) };
        let running = Running { child: self.spawn(&endpoint), endpoint };
        for _ in 0..500 {
            if running.endpoint.connect_stream().await.is_ok() {
                return running;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the plugin doesn't listen");
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

struct Running {
    child: Child,
    endpoint: Endpoint,
}

impl Running {
    fn client(&self, configuration: Configuration) -> Client {
        Client::new(self.endpoint.clone(), configuration)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn source() -> Source {
    let json = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin.json");
    Source::read(&std::fs::read(json).unwrap()).unwrap()
}

/// What the plugin runs with when the owner set `set`: the settings its `plugin.json` declares.
fn configuration(set: serde_json::Value) -> Configuration {
    let set: BTreeMap<_, _> = serde_json::from_value(set).unwrap();
    Configuration { settings: settings::effective(&source().settings, &set), groups: BTreeMap::new() }
}

#[tokio::test]
async fn it_says_what_its_manifest_says_it_is() {
    let installed = Installed::new(&[]);
    let running = installed.start().await;
    let info = running.client(configuration(json!({}))).info().await.unwrap();
    assert_eq!(info, Info { id: source().id.to_string(), version: env!("CARGO_PKG_VERSION").into() });
    assert_eq!(source().interface, wrenway_plugin::INTERFACE);
}

#[tokio::test]
async fn it_says_hello_as_it_is_set_to() {
    let installed = Installed::new(&[]);
    let running = installed.start().await;
    let client = running.client(configuration(json!({})));
    assert_eq!(client.status().await, Ok(Status::well("Hello. Started once.")));

    let mut changed = configuration(json!({ "greeting": "Good evening", "ending": "!" }));
    let group = |name: &str| Group { id: name.to_lowercase(), name: name.into(), subnets: vec!["192.0.2.0/24".into()] };
    changed.groups.insert("groups".into(), vec![group("Home"), group("Visitors")]);
    client.configure(changed).await.unwrap();
    assert_eq!(client.status().await, Ok(Status::well("Good evening, Home and Visitors! Started once.")));

    client.configure(configuration(json!({ "sign_in": true }))).await.unwrap();
    let status = client.status().await.unwrap();
    assert_eq!((status.health, status.link.unwrap().host()), (Health::Attention, Some("example.com")));
}

#[tokio::test]
async fn it_keeps_its_count_from_start_to_start_and_from_version_to_version() {
    let installed = Installed::new(&[]);
    drop(installed.start().await);
    std::fs::write(installed.path("root/version"), "1.1.0\n").unwrap();
    let running = installed.start().await;
    let client = running.client(configuration(json!({})));
    assert_eq!(client.info().await.unwrap().version, "1.1.0");
    assert_eq!(client.status().await, Ok(Status::well("Hello. Started 2 times.")));
}

#[tokio::test]
async fn it_misbehaves_when_told_to() {
    let crashing = Installed::new(&[("misbehave", "crash\n")]);
    let status = crashing.spawn(&Endpoint::loopback(0)).wait().unwrap();
    assert!(!status.success());

    let hanging = Installed::new(&[("misbehave", "hang")]);
    let hanging = hanging.start().await;
    let client = hanging.client(configuration(json!({}))).with_time_limit(Duration::from_millis(300));
    assert!(matches!(client.status().await, Err(CallError::Late(_))));

    let flooding = Installed::new(&[("misbehave", "flood")]);
    let flooding = flooding.start().await;
    assert_eq!(flooding.client(configuration(json!({}))).status().await, Err(CallError::TooLong));
}
