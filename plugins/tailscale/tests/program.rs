//! The Tailscale plugin as it runs: its program in a folder of its own, called as the core calls it,
//! beside a tailscaled that only stays there, while the test answers on tailscaled's socket. What the real
//! one does with this is tried by hand (`docs/development/plugins.md`, "Tailscale").
#![cfg(unix)]

use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};
use wrenway_plugin::{Client, Configuration, Endpoint, Group, Info, Status, Step};
use wrenway_plugin_file::{Source, settings};

/// Stands in for tailscaled: it notes what it was started with, each part ended by a zero as the kernel
/// keeps it, and stays.
const TAILSCALED: &str = r#"#!/bin/sh
echo $$ > "${0%/*}/pid"
/bin/cat /proc/$$/environ > "${0%/*}/environment"
/bin/cat /proc/$$/cmdline > "${0%/*}/command"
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
    /// The other machines in the owner's network, which it lists when it is asked for them too.
    peers: Value,
    told: Vec<String>,
    /// A preference it refuses to change.
    refuses: &'static str,
    /// A preference it doesn't know, and so passes over without a word.
    passes_over: &'static str,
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
            peers: json!({}),
            told: Vec::new(),
            refuses: "",
            passes_over: "",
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

    /// Sets it to `set`, once.
    async fn set(&self, set: Value) {
        self.client.configure(configuration(set)).await.unwrap();
    }

    /// Waits until it shows `expected`, but for its steps, which it must come to by itself.
    async fn shows(&self, expected: Status) {
        let shown = async || self.client.status().await.map(|status| status.with_steps(vec![]));
        until(&format!("{expected:?}"), async || shown().await == Ok(expected.clone())).await;
    }

    fn tailscaled(&self) -> MutexGuard<'_, Tailscaled> {
        self.tailscaled.lock().unwrap()
    }

    fn pref(&self, name: &str) -> Value {
        self.tailscaled().prefs[name].clone()
    }

    /// The parts of what the tailscaled it started noted in `name`.
    async fn noted(&self, name: &str) -> Vec<String> {
        let mut noted = String::new();
        until(&format!("tailscaled noted its {name}"), async || {
            noted = std::fs::read_to_string(self.path("root").join(name)).unwrap_or_default();
            noted.ends_with('\0')
        })
        .await;
        noted.split_terminator('\0').map(String::from).collect()
    }

    /// Waits until it ends, and says whether it ended well.
    async fn ends(&mut self) -> bool {
        let mut ended = None;
        until("the plugin ends", async || {
            ended = self.child.try_wait().unwrap();
            ended.is_some()
        })
        .await;
        ended.unwrap().success()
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
            "GET status" => {
                let mut status = tailscaled.status.clone();
                status["Peer"] = tailscaled.peers.clone();
                ("200 OK", status.to_string())
            }
            "PATCH prefs" => {
                let change: Value = serde_json::from_slice(&body).unwrap();
                if !change[tailscaled.refuses].is_null() {
                    ("403 Forbidden", "access denied".to_string())
                } else {
                    for (name, value) in change.as_object().unwrap().iter().filter(|(name, _)| !name.ends_with("Set")) {
                        assert!(!change[format!("{name}Set")].is_null(), "tailscaled passes over {name}");
                        if name != tailscaled.passes_over {
                            tailscaled.prefs[name] = value.clone();
                        }
                    }
                    ("200 OK", tailscaled.prefs.to_string())
                }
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
    let own = json!({ "Online": true, "AllowedIPs": approved, "DNSName": "wrenway.example.ts.net." });
    let tailnet = json!({ "Name": "example.com", "MagicDNSEnabled": true });
    json!({ "BackendState": "Running", "AuthURL": "", "HaveNodeKey": true, "Self": own, "CurrentTailnet": tailnet })
}

/// Asks the owner for what is done in Tailscale's admin console.
fn approve(text: &str) -> Status {
    Status::attention(text).with_link("Open Tailscale", "https://login.tailscale.com/admin/machines")
}

#[tokio::test]
async fn the_owner_signs_in_and_chooses_what_to_reach() {
    let plugin = Plugin::start().await;
    // Its client takes no plugin but the one its manifest names, and sends it its settings first.
    plugin.shows(Status::attention("Not signed in").with_link("Sign in", "https://example.com/a/1")).await;
    assert_eq!((plugin.pref("WantRunning"), plugin.pref("ShieldsUp")), (json!(true), json!(false)));
    assert_eq!(plugin.tailscaled().told, ["PATCH prefs", "PATCH prefs", "POST login-interactive"]);

    // Nothing tells it that the owner did: it looks every few seconds.
    plugin.tailscaled().status = signed_in(&["100.64.0.1/32"]);
    let alone = "Connected to example.com. Only the router can be reached, at https://wrenway";
    plugin.shows(Status::well(alone)).await;

    plugin.set(json!({ "groups": ["home"] })).await;
    plugin.shows(approve("Approve 192.0.2.0/24 in Tailscale")).await;
    assert_eq!(plugin.pref("AdvertiseRoutes"), json!(["192.0.2.0/24"]));

    plugin.tailscaled().status = signed_in(&["100.64.0.1/32", "192.0.2.0/24"]);
    plugin.shows(Status::well("Connected to example.com. The router is at https://wrenway")).await;
    let steps = plugin.client.status().await.unwrap().steps;
    let reached = Step::done("Home can be reached from outside, by IP address");
    assert_eq!(steps.last(), Some(&reached.with_link("Try it", "https://192.0.2.1")));
    assert!(steps.iter().all(|step| step.done), "{steps:?}");
}

#[tokio::test]
async fn another_machine_may_serve_the_subnets() {
    let plugin = Plugin::start().await;
    plugin.tailscaled().status = signed_in(&["100.64.0.1/32"]);
    plugin.tailscaled().peers = json!({ "nodekey:1": { "PrimaryRoutes": ["192.0.2.0/24"] } });
    plugin.set(json!({ "groups": ["home"] })).await;
    plugin.shows(Status::well("Connected. Another machine serves the subnets.")).await;
}

#[tokio::test]
async fn a_tailscaled_that_cant_be_set_as_wanted_is_a_problem() {
    let plugin = Plugin::start().await;
    plugin.tailscaled().status = signed_in(&["100.64.0.1/32", "192.0.2.0/24"]);
    plugin.shows(Status::well("Connected to example.com. Only the router can be reached, at https://wrenway")).await;
    let problem = Status::problem("Tailscale can't be set up");

    plugin.tailscaled().refuses = "AdvertiseRoutes";
    plugin.set(json!({ "groups": ["home"] })).await;
    plugin.shows(problem.clone()).await;
    assert_eq!(plugin.pref("WantRunning"), json!(false), "it doesn't go on as it was set before");
    plugin.tailscaled().refuses = "";
    plugin.shows(Status::well("Connected to example.com. The router is at https://wrenway")).await;

    // A later tailscaled may have another name for it.
    plugin.tailscaled().passes_over = "AdvertiseRoutes";
    plugin.set(json!({})).await;
    plugin.shows(problem.clone()).await;
    assert_eq!(plugin.pref("WantRunning"), json!(false));
    plugin.tailscaled().passes_over = "";
    plugin.shows(Status::well("Connected to example.com. Only the router can be reached, at https://wrenway")).await;
    assert_eq!(plugin.pref("WantRunning"), json!(true));

    plugin.tailscaled().status = json!({ "State": "Running" });
    plugin.shows(problem).await;
}

#[tokio::test]
async fn it_ends_a_tailscaled_that_can_neither_be_set_nor_stopped() {
    let mut plugin = Plugin::start().await;
    plugin.shows(Status::attention("Not signed in").with_link("Sign in", "https://example.com/a/1")).await;
    plugin.tailscaled().refuses = "AdvertiseRoutes";
    plugin.tailscaled().passes_over = "WantRunning";
    plugin.set(json!({ "groups": ["home"] })).await;
    assert!(!plugin.ends().await, "tailscaled ends with it, and systemd starts both again");
}

#[tokio::test]
async fn homes_internet_is_withdrawn_when_the_tunnels_stray_from_their_port() {
    let plugin = Plugin::start().await;
    let everywhere = json!(["0.0.0.0/0", "::/0"]);
    let at = |port: u16| {
        let mut status = signed_in(&["100.64.0.1/32", "0.0.0.0/0", "::/0"]);
        status["Self"]["Addrs"] = json!([format!("192.0.2.1:{port}"), format!("192.168.1.1:{port}")]);
        status
    };
    plugin.tailscaled().status = at(41641);
    plugin.set(json!({ "exit_node": true })).await;
    plugin.shows(Status::well("Connected to example.com. The router is at https://wrenway")).await;
    until("it is offered", async || plugin.pref("AdvertiseRoutes") == everywhere).await;

    plugin.tailscaled().status = at(50123);
    let stray = Status::attention("Turn off randomizeClientPort in Tailscale to use home's internet");
    plugin.shows(stray.with_link("Open Tailscale", "https://login.tailscale.com/admin/acls/file")).await;
    until("it is withdrawn", async || plugin.pref("AdvertiseRoutes") == json!([])).await;

    plugin.tailscaled().status = at(41641);
    until("it is offered again", async || plugin.pref("AdvertiseRoutes") == everywhere).await;
}

#[tokio::test]
async fn it_starts_tailscaled_beside_it_and_ends_with_it() {
    let mut plugin = Plugin::start().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!plugin.path("root/pid").exists(), "not as it was last set, before it is told what is wanted");
    plugin.set(json!({})).await;
    let own = plugin.path("tmp/wrenway-tailscale");
    let command = [
        "/bin/sh".to_string(),
        plugin.path("root/tailscaled").display().to_string(),
        "--tun=userspace-networking".into(),
        format!("--statedir={}", plugin.path("state").display()),
        format!("--socket={}", own.join("tailscaled.sock").display()),
        format!("--config={}", own.join("at-first.json").display()),
        "--port=41641".into(),
        "--no-logs-no-support".into(),
        "--encrypt-state=false".into(),
        "--hardware-attestation=false".into(),
    ];
    assert_eq!(plugin.noted("command").await, command);
    let mut environment = plugin.noted("environment").await;
    environment.sort();
    let left_out = "appconnectors,capture,clientupdate,conn25,debugportmapper,doctor,drive,netlog,portlist,\
                    portmapper,posture,relayserver,remoteconfig,ssh,taildrop,wakeonlan";
    let expected = [
        "GOMEMLIMIT=160MiB".to_string(),
        format!("PATH={}", own.join("bin").display()),
        format!("TS_DISABLE_FEATURE={left_out}"),
    ];
    assert_eq!(environment, expected, "and nothing of the plugin's own");

    let pid = std::fs::read_to_string(plugin.path("root/pid")).unwrap();
    assert!(Command::new("kill").arg(pid.trim()).status().unwrap().success());
    std::fs::remove_file(plugin.path("root/pid")).unwrap();
    assert!(!plugin.ends().await, "systemd starts it again after a failure");
}

#[tokio::test]
async fn it_leaves_no_tailscaled_when_it_is_stopped() {
    let mut plugin = Plugin::start().await;
    plugin.set(json!({})).await;
    plugin.noted("command").await;
    let pid = std::fs::read_to_string(plugin.path("root/pid")).unwrap();
    assert!(Command::new("kill").arg(plugin.child.id().to_string()).status().unwrap().success());
    assert!(plugin.ends().await);
    let is_gone =
        async || !Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().unwrap().success();
    until("its tailscaled is gone", is_gone).await;
    std::fs::remove_file(plugin.path("root/pid")).unwrap();
}

#[tokio::test]
async fn it_pings_for_tailscaled() {
    let plugin = Plugin::start().await;
    plugin.set(json!({})).await;
    plugin.noted("command").await;
    // As tailscaled runs it, which finds it on its path.
    let ping = |address: &str| {
        let ping = plugin.path("tmp/wrenway-tailscale/bin/ping");
        Command::new(ping).args(["-c", "1", "-W", "3", address]).output().unwrap()
    };
    // The kernel lets nobody ping everybody without asking for it.
    assert!(!ping("255.255.255.255").status.success());
    assert!(!ping("nowhere").status.success());
    let answered = ping("127.0.0.1");
    if String::from_utf8_lossy(&answered.stderr).contains("Permission denied") {
        eprintln!("skipped: this group may not open a ping socket (net.ipv4.ping_group_range)");
        return;
    }
    assert!(answered.status.success(), "{answered:?}");
}
