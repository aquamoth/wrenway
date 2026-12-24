//! The Tailscale plugin as it runs: its program in a folder of its own, called as the core calls it,
//! beside a tailscaled that only stays there, while the test answers on tailscaled's socket. What the real
//! one does with this is tried by hand (`docs/development/plugins.md`, "Tailscale").
#![cfg(unix)]

use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};
use wrenway_plugin::{Client, Configuration, Endpoint, Group, Info, Status};
use wrenway_plugin_file::{Source, settings};

/// Stands in for tailscaled: it notes what it was started with, and stays.
const TAILSCALED: &str = r#"#!/bin/sh
echo $$ > "${0%/*}/pid"
echo "$@" "$TS_DISABLE_FEATURE" > "${0%/*}/started"
exec /bin/sleep 600
"#;

/// Held while a program is written, and while one is started: a process started meanwhile would have the
/// file open for writing for a moment, and Linux doesn't run such a program.
static WRITING_OR_STARTING: Mutex<()> = Mutex::new(());

/// The plugin, running, with a tailscaled of the test's.
struct Plugin {
    dir: tempfile::TempDir,
    child: Child,
    client: Client,
    tailscaled: Arc<Mutex<Tailscaled>>,
}

/// What the local API says, and what it was told.
struct Tailscaled {
    prefs: Value,
    status: Value,
    told: Vec<String>,
}

impl Plugin {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        for folder in ["root", "state", "tmp/wrenway-tailscale"] {
            std::fs::create_dir_all(path(folder)).unwrap();
        }
        let tailscaled = Arc::new(Mutex::new(Tailscaled {
            prefs: json!({ "ControlURL": "https://example.com", "WantRunning": false, "AdvertiseRoutes": null }),
            status: json!({ "BackendState": "NeedsLogin", "AuthURL": "", "HaveNodeKey": false, "Self": null }),
            told: Vec::new(),
        }));
        let listener = UnixListener::bind(path("tmp/wrenway-tailscale/tailscaled.sock")).unwrap();
        tokio::spawn(answer(listener, tailscaled.clone()));

        let endpoint = Endpoint::Unix(path("socket"));
        let child = {
            let _alone = WRITING_OR_STARTING.lock().unwrap();
            std::fs::copy(env!("CARGO_BIN_EXE_wrenway-plugin-tailscale"), path("root/plugin")).unwrap();
            std::fs::write(path("root/tailscaled"), TAILSCALED).unwrap();
            std::fs::set_permissions(path("root/tailscaled"), PermissionsExt::from_mode(0o755)).unwrap();
            Command::new(path("root/plugin"))
                .args(["--listen", &endpoint.to_string()])
                .env("STATE_DIRECTORY", path("state"))
                .env("TMPDIR", path("tmp"))
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        let expected = Info { id: source().id.to_string(), version: env!("CARGO_PKG_VERSION").into() };
        let client = Client::new(endpoint.clone(), expected, configuration(json!({})));
        let plugin = Plugin { dir, child, client, tailscaled };
        until("the plugin listens", async || endpoint.connect_stream().await.is_ok()).await;
        plugin
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Sets it to `set`, and waits until it shows `expected`. Being set again makes it look at once.
    async fn shows(&self, set: Value, expected: Status) {
        let is_so = async || {
            self.client.configure(configuration(set.clone())).await.unwrap();
            self.client.status().await == Ok(expected.clone())
        };
        until(&format!("{expected:?}"), is_so).await;
    }

    fn pref(&self, name: &str) -> Value {
        self.tailscaled.lock().unwrap().prefs[name].clone()
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Killed, the plugin couldn't end its tailscaled; on a router systemd does.
        if let Ok(pid) = std::fs::read_to_string(self.path("root/pid")) {
            let _ = Command::new("kill").arg(pid.trim()).stderr(Stdio::null()).status();
        }
    }
}

async fn until(what: &str, mut is_so: impl AsyncFnMut() -> bool) {
    for _ in 0..1000 {
        if is_so().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

/// Answers each call as tailscaled does.
async fn answer(listener: UnixListener, tailscaled: Arc<Mutex<Tailscaled>>) {
    while let Ok((stream, _)) = listener.accept().await {
        // The plugin may go while it is answered.
        let _ = answer_one(stream, &tailscaled).await;
    }
}

async fn answer_one(stream: UnixStream, tailscaled: &Mutex<Tailscaled>) -> std::io::Result<()> {
    let mut stream = BufReader::new(stream);
    let (mut head, mut length) = (String::new(), 0);
    while !head.ends_with("\r\n\r\n") {
        let from = head.len();
        if stream.read_line(&mut head).await? == 0 {
            return Ok(());
        }
        if let Some(said) = head[from..].strip_prefix("Content-Length: ") {
            length = said.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await?;
    let call = head.split(" HTTP/").next().unwrap().replace("/localapi/v0/", "");
    let answer = {
        let mut tailscaled = tailscaled.lock().unwrap();
        match call.as_str() {
            "GET prefs" => ("200 OK", tailscaled.prefs.to_string()),
            "GET status?peers=false" => ("200 OK", tailscaled.status.to_string()),
            "PATCH prefs" => {
                let change: Value = serde_json::from_slice(&body).unwrap();
                for (name, value) in change.as_object().unwrap().iter().filter(|(name, _)| !name.ends_with("Set")) {
                    assert!(!change[format!("{name}Set")].is_null(), "tailscaled passes over {name}");
                    tailscaled.prefs[name] = value.clone();
                }
                ("200 OK", tailscaled.prefs.to_string())
            }
            "POST login-interactive" => {
                tailscaled.status["AuthURL"] = json!("https://example.com/a/1");
                ("204 No Content", String::new())
            }
            other => ("404 Not Found", other.to_string()),
        }
    };
    if !call.starts_with("GET") {
        tailscaled.lock().unwrap().told.push(call);
    }
    stream.write_all(format!("HTTP/1.0 {}\r\n\r\n{}", answer.0, answer.1).as_bytes()).await
}

fn source() -> Source {
    let json = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin.json");
    Source::read(&std::fs::read(json).unwrap()).unwrap()
}

/// What the plugin runs with when the owner set `set`: the settings its `plugin.json` declares, as the
/// core puts them together, in a home with one access group.
fn configuration(set: Value) -> Configuration {
    let set: BTreeMap<_, _> = serde_json::from_value(set).unwrap();
    let settings::Effective { settings, groups } = settings::effective(&source().settings, &set);
    let home = Group { id: "home".into(), name: "Home".into(), subnets: vec!["192.0.2.0/24".into()] };
    let chosen = |ids: Vec<String>| ids.contains(&home.id).then(|| home.clone()).into_iter().collect();
    Configuration { settings, groups: groups.into_iter().map(|(name, ids)| (name, chosen(ids))).collect() }
}

/// The status of a tailscaled that is signed in, with the routes `approved`.
fn signed_in(approved: &[&str]) -> Value {
    let own = json!({ "Online": true, "AllowedIPs": approved });
    json!({ "BackendState": "Running", "AuthURL": "", "HaveNodeKey": true, "Self": own, "Health": null })
}

#[tokio::test]
async fn the_owner_signs_in_and_chooses_what_to_reach() {
    let plugin = Plugin::start().await;
    // Its client takes no plugin but the one its manifest names, and sends it its settings first.
    let sign_in = Status::attention("Not signed in").with_link("Sign in", "https://example.com/a/1");
    plugin.shows(json!({}), sign_in).await;
    assert_eq!((plugin.pref("WantRunning"), plugin.pref("ShieldsUp")), (json!(true), json!(true)));
    assert_eq!(plugin.tailscaled.lock().unwrap().told, ["PATCH prefs", "POST login-interactive"]);

    plugin.tailscaled.lock().unwrap().status = signed_in(&["100.64.0.1/32"]);
    plugin.shows(json!({}), Status::well("Connected. Choose what to reach.")).await;

    let home = json!({ "groups": ["home"] });
    let approve = Status::attention("Approve the router's subnets in Tailscale")
        .with_link("Open Tailscale", "https://login.tailscale.com/admin/machines");
    plugin.shows(home.clone(), approve).await;
    assert_eq!((plugin.pref("AdvertiseRoutes"), plugin.pref("ShieldsUp")), (json!(["192.0.2.0/24"]), json!(false)));

    plugin.tailscaled.lock().unwrap().status = signed_in(&["100.64.0.1/32", "192.0.2.0/24"]);
    plugin.shows(home, Status::well("Connected")).await;
}

#[tokio::test]
async fn it_starts_tailscaled_beside_it_and_ends_with_it() {
    let mut plugin = Plugin::start().await;
    until("tailscaled was started", async || plugin.path("root/started").exists()).await;
    until("it said how", async || std::fs::read(plugin.path("root/started")).is_ok_and(|said| !said.is_empty())).await;
    let started = std::fs::read_to_string(plugin.path("root/started")).unwrap();
    for said in ["--tun=userspace-networking", "--no-logs-no-support", "clientupdate", "ssh"] {
        assert!(started.contains(said), "{said}: {started}");
    }
    assert!(started.contains(&format!("--statedir={} ", plugin.path("state").display())), "{started}");

    let pid = std::fs::read_to_string(plugin.path("root/pid")).unwrap();
    assert!(Command::new("kill").arg(pid.trim()).status().unwrap().success());
    std::fs::remove_file(plugin.path("root/pid")).unwrap();
    let mut ended = None;
    until("the plugin ends", async || {
        ended = plugin.child.try_wait().unwrap();
        ended.is_some()
    })
    .await;
    assert!(!ended.unwrap().success(), "systemd starts it again after a failure");
}
