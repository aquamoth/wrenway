//! The plugin interface on a real socket: a plugin served as its program serves it ([`serve`]) and the
//! core's [`Client`], and the client against peers that are no proper plugin.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
};
use wrenway_plugin::{
    CallError, Client, Configuration, Endpoint, Group, Health, Info, MOST_ANSWER, Plugin, Status, async_trait, serve,
};

/// A plugin that records its calls, and says what it was last configured with.
#[derive(Default)]
struct Recording {
    calls: Mutex<Vec<String>>,
    configured: Mutex<Option<Configuration>>,
}

impl Recording {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn called(&self, call: &str) {
        self.calls.lock().unwrap().push(call.into());
    }
}

#[async_trait]
impl Plugin for Recording {
    fn info(&self) -> Info {
        self.called("info");
        Info { id: "example".into(), version: "1.2.0".into() }
    }

    async fn configure(&self, configuration: Configuration) -> Result<(), String> {
        self.called("configure");
        if configuration.text("greeting") == "refuse" {
            return Err("I don't\nlike it".into());
        }
        *self.configured.lock().unwrap() = Some(configuration);
        Ok(())
    }

    async fn status(&self) -> Status {
        self.called("status");
        let configured = self.configured.lock().unwrap();
        let greeting = configured.as_ref().map_or("not configured", |c| c.text("greeting"));
        Status::attention(greeting).with_link("Sign in", "https://login.example.com/a")
    }
}

/// A plugin served on a thread of its own, as its program is, until it is dropped.
struct Served {
    endpoint: Endpoint,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Served {
    fn start(plugin: Arc<Recording>, endpoint: &Endpoint) -> Self {
        let endpoint = endpoint.clone();
        let (stop, stopped) = oneshot::channel();
        let (listening, listens) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                let listener = endpoint.bind().await.unwrap();
                listening.send(listener.endpoint().clone()).unwrap();
                serve(plugin, listener, async {
                    let _ = stopped.await;
                })
                .await
                .unwrap();
            });
        });
        Served { endpoint: listens.recv().unwrap(), stop: Some(stop), thread: Some(thread) }
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        drop(self.stop.take());
        let _ = self.thread.take().unwrap().join();
    }
}

/// Where a plugin listens in a test: a Unix socket in a fresh directory, or where there are none, a
/// free port on the loopback.
fn somewhere() -> (tempfile::TempDir, Endpoint) {
    let dir = tempfile::tempdir().unwrap();
    let endpoint = if cfg!(unix) { Endpoint::Unix(dir.path().join("plugin.sock")) } else { Endpoint::loopback(0) };
    (dir, endpoint)
}

fn greeting(text: &str) -> Configuration {
    Configuration {
        settings: BTreeMap::from([("greeting".into(), json!(text)), ("loud".into(), json!(true))]),
        groups: BTreeMap::from([(
            "greeted".into(),
            vec![Group { id: "home".into(), name: "Home".into(), subnets: vec!["192.0.2.0/24".into()] }],
        )]),
    }
}

/// A peer that takes connections and does `each` with every one, and the client of it.
async fn peer<F, W>(each: F) -> (tempfile::TempDir, Client)
where
    F: Fn(wrenway_varlink::Stream) -> W + Send + 'static,
    W: Future<Output = ()> + Send + 'static,
{
    let (dir, endpoint) = somewhere();
    let listener = endpoint.bind().await.unwrap();
    let client = Client::new(listener.endpoint().clone(), Configuration::default());
    tokio::spawn(async move {
        while let Ok(stream) = listener.accept_stream().await {
            tokio::spawn(each(stream));
        }
    });
    (dir, client)
}

/// A peer that answers every call with `answer`, whatever it was.
async fn answering(answer: impl Into<Vec<u8>>) -> (tempfile::TempDir, Client) {
    let answer: Arc<Vec<u8>> = Arc::new(answer.into());
    peer(move |mut stream| {
        let answer = answer.clone();
        async move {
            let mut call = [0; 4096];
            // The Configure is answered properly: what the test is about is the call after it.
            let _ = stream.read(&mut call).await;
            let _ = stream.write_all(b"{}\0").await;
            while stream.read(&mut call).await.is_ok_and(|read| read > 0) {
                if stream.write_all(&answer).await.is_err() {
                    break;
                }
            }
        }
    })
    .await
}

#[tokio::test]
async fn a_plugin_is_configured_first_and_then_says_what_it_is_and_how() {
    let plugin = Arc::new(Recording::default());
    let (_dir, endpoint) = somewhere();
    let served = Served::start(plugin.clone(), &endpoint);
    let client = Client::new(served.endpoint.clone(), greeting("Hello"));

    assert_eq!(client.info().await, Ok(Info { id: "example".into(), version: "1.2.0".into() }));
    let status = client.status().await.unwrap();
    assert_eq!((status.health, status.text.as_deref()), (Health::Attention, Some("Hello")));
    assert_eq!(status.link.unwrap().host(), Some("login.example.com"));

    client.configure(greeting("Good evening")).await.unwrap();
    assert_eq!(client.status().await.unwrap().text.as_deref(), Some("Good evening"));
    assert_eq!(plugin.calls(), ["configure", "info", "status", "configure", "status"], "on one connection");

    let configured = plugin.configured.lock().unwrap().clone().unwrap();
    assert_eq!(configured, greeting("Good evening"));
    assert!(configured.switch("loud"));
    assert_eq!(configured.groups("greeted")[0].subnets, ["192.0.2.0/24"]);
    assert_eq!((configured.text("unknown"), configured.switch("unknown")), ("", false));
}

#[tokio::test]
async fn a_plugin_started_again_behind_its_socket_is_configured_before_anything_else() {
    let (_dir, endpoint) = somewhere();
    let first = Served::start(Arc::new(Recording::default()), &endpoint);
    let endpoint = first.endpoint.clone();
    let client = Client::new(endpoint.clone(), greeting("Hello"));
    client.status().await.unwrap();

    drop(first);
    assert!(matches!(client.status().await, Err(CallError::Unreachable(_))));
    let plugin = Arc::new(Recording::default());
    let _second = Served::start(plugin.clone(), &endpoint);

    assert_eq!(client.status().await.unwrap().text.as_deref(), Some("Hello"));
    assert_eq!(plugin.calls(), ["configure", "status"]);
}

#[tokio::test]
async fn a_plugin_that_restarted_between_two_calls_is_not_noticed_by_the_second() {
    let (_dir, endpoint) = somewhere();
    let first = Served::start(Arc::new(Recording::default()), &endpoint);
    let endpoint = first.endpoint.clone();
    let client = Client::new(endpoint.clone(), greeting("Hello"));
    client.status().await.unwrap();

    drop(first);
    let _second = Served::start(Arc::new(Recording::default()), &endpoint);

    assert_eq!(client.status().await.unwrap().text.as_deref(), Some("Hello"), "on a new connection, configured");
}

#[tokio::test]
async fn settings_a_plugin_refuses_come_back_as_a_failure_and_are_sent_again_before_the_next_call() {
    let plugin = Arc::new(Recording::default());
    let (_dir, endpoint) = somewhere();
    let served = Served::start(plugin.clone(), &endpoint);
    let client = Client::new(served.endpoint.clone(), greeting("refuse"));

    let refused = CallError::Failed("org.wrenway.Plugin1.Failed: I don't like it".into());
    assert_eq!(client.status().await, Err(refused.clone()));
    assert_eq!(client.status().await, Err(refused));
    assert_eq!(plugin.calls(), ["configure", "configure"], "never asked how it is, for it has no settings");

    client.configure(greeting("Hello")).await.unwrap();
    assert_eq!(client.status().await.unwrap().text.as_deref(), Some("Hello"));
}

#[tokio::test]
async fn settings_changed_while_nothing_answers_reach_the_plugin_once_it_does() {
    let (_dir, endpoint) = somewhere();
    let client = Client::new(endpoint.clone(), greeting("Hello"));
    assert!(matches!(client.configure(greeting("Good evening")).await, Err(CallError::Unreachable(_))));

    if cfg!(unix) {
        let _served = Served::start(Arc::new(Recording::default()), &endpoint);
        assert_eq!(client.status().await.unwrap().text.as_deref(), Some("Good evening"));
    }
}

#[tokio::test(start_paused = true)]
async fn a_plugin_that_hangs_fails_the_call_after_its_ten_seconds() {
    let (_dir, client) = peer(|stream| async move {
        // Taken, and never answered.
        std::future::pending::<()>().await;
        drop(stream);
    })
    .await;

    for _ in 0..2 {
        let started = tokio::time::Instant::now();
        assert_eq!(client.status().await, Err(CallError::Late(Duration::from_secs(10))));
        assert_eq!(started.elapsed().as_secs(), 10);
    }
}

#[tokio::test]
async fn an_answer_that_comes_too_late_is_never_taken_for_the_next_calls() {
    let (_dir, client) = peer(|mut stream| async move {
        let mut call = [0; 4096];
        for answer in [&b"{}\0"[..], b"{\"parameters\":{\"health\":\"problem\"}}\0"] {
            if stream.read(&mut call).await.is_ok_and(|read| read > 0) {
                // The status comes after the client has given up on it.
                tokio::time::sleep(Duration::from_millis(if answer.len() > 3 { 200 } else { 0 })).await;
                let _ = stream.write_all(answer).await;
            }
        }
        std::future::pending::<()>().await;
    })
    .await;
    let client = client.with_time_limit(Duration::from_millis(100));

    assert!(matches!(client.status().await, Err(CallError::Late(_))));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(matches!(client.info().await, Err(CallError::Late(_))), "asked on a new connection");
}

#[tokio::test]
async fn a_plugin_that_floods_is_cut_off_at_64_kib() {
    let (_dir, client) = peer(|mut stream| async move {
        let flood = vec![b'x'; 1024 * 1024];
        while stream.write_all(&flood).await.is_ok() {}
    })
    .await;

    let started = Instant::now();
    assert_eq!(client.status().await, Err(CallError::TooLong));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn an_answer_of_64_kib_is_read_and_one_byte_more_is_not() {
    let answer = |length: usize| {
        let around = "{\"parameters\":{\"health\":\"well\",\"text\":\"\"}}";
        let text = "a".repeat(length - around.len());
        format!("{{\"parameters\":{{\"health\":\"well\",\"text\":\"{text}\"}}}}\0")
    };
    let (_dir, client) = answering(answer(MOST_ANSWER)).await;
    assert_eq!(client.status().await.unwrap().text.unwrap().chars().count(), 100);
    let (_dir, client) = answering(answer(MOST_ANSWER + 1)).await;
    assert_eq!(client.status().await, Err(CallError::TooLong));
}

#[tokio::test]
async fn nonsense_is_an_error_and_nothing_worse() {
    let deep = [b"{\"parameters\":".to_vec(), vec![b'['; 60_000], vec![0]].concat();
    for (what, answer) in [
        ("nothing", b"\0".to_vec()),
        ("no JSON", b"\xff\xfe hello\0".to_vec()),
        ("no object", b"[1,2,3]\0".to_vec()),
        ("a health nobody knows", b"{\"parameters\":{\"health\":\"\\u202egreat\"}}\0".to_vec()),
        ("another call's answer", b"{\"parameters\":{\"id\":\"example\",\"version\":\"1.2.0\"}}\0".to_vec()),
        ("parameters of another kind", b"{\"parameters\":[]}\0".to_vec()),
        ("arrays without end", deep),
        ("two answers", b"{\"parameters\":{\"health\":\"well\"}}\0{\"parameters\":{\"health\":\"well\"}}\0".to_vec()),
    ] {
        let (_dir, client) = answering(answer).await;
        let error = client.status().await.unwrap_err();
        assert!(matches!(&error, CallError::Garbage(_)), "{what}: {error:?}");
        assert!(!error.to_string().contains(|c: char| c.is_control() || c == '\u{202e}'), "{what}: {error}");
    }
}

#[tokio::test]
async fn an_error_a_plugin_makes_up_is_one_clean_line() {
    for (answer, says) in [
        (&b"{\"error\":\"org.example.\\u202eOdd\",\"parameters\":[\"x\"]}\0"[..], "org.example.Odd"),
        (b"{\"error\":\"a.B\",\"parameters\":{\"message\":\"no\\u0007\\nway\"}}\0", "a.B: no way"),
    ] {
        let (_dir, client) = answering(answer).await;
        assert_eq!(client.status().await, Err(CallError::Failed(says.into())));
    }
}

#[tokio::test]
async fn a_plugin_that_closes_the_connection_is_out_of_reach() {
    let (_dir, client) = peer(|stream| async move { drop(stream) }).await;
    assert!(matches!(client.status().await, Err(CallError::Unreachable(_))));
    let (_dir, nowhere) = somewhere();
    let nobody = Client::new(nowhere, Configuration::default());
    assert!(matches!(nobody.status().await, Err(CallError::Unreachable(_))));
}

#[tokio::test]
async fn what_a_plugin_says_is_cleaned_before_the_core_has_it() {
    let answer = json!({ "parameters": {
        "health": "well", "text": "all\u{202e} fine\nand more", "link": { "label": "Go", "url": "http://example.com" },
        "of_a_later_interface": 1,
    }});
    let (_dir, client) = answering(format!("{answer}\0")).await;
    assert_eq!(client.status().await, Ok(Status::well("all fine and more")));
}

/// zlink generates the interface's description from the Rust types, and a comment in the wrong place
/// makes one that `varlinkctl` can't read; so the check is `varlinkctl`, where systemd is installed.
#[cfg(unix)]
#[test]
fn varlinkctl_reads_the_interface_and_calls_it() {
    let varlinkctl = "/usr/bin/varlinkctl";
    if !std::path::Path::new(varlinkctl).exists() {
        eprintln!("skipped: no varlinkctl here");
        return;
    }
    let (_dir, endpoint) = somewhere();
    let served = Served::start(Arc::new(Recording::default()), &endpoint);
    let told = |arguments: &[&str]| {
        let output = std::process::Command::new(varlinkctl)
            .args([&[arguments[0], &served.endpoint.to_string()], &arguments[1..]].concat())
            .output()
            .unwrap();
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };

    let interface = told(&["introspect", "org.wrenway.Plugin1"]);
    assert!(interface.contains("settings: [string]object"), "{interface}");
    let configuration = json!({ "configuration": greeting("Hello") }).to_string();
    told(&["call", "org.wrenway.Plugin1.Configure", &configuration]);
    let status = told(&["call", "org.wrenway.Plugin1.Status", "{}"]);
    assert!(status.contains("login.example.com"), "{status}");
}
