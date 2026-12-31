//! The `wrenway-core` program as a process: where it takes its ports, and how it exits.
//!
//! On the appliance systemd opens ports 443 and 80 and hands them to the core by name
//! (`systemd-socket-activate` does the same here); in development the core binds its own. A fatal
//! error exits non-zero, so the appliance's unit can reboot the box.

use std::{
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, Instant},
};

use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use wrenway_hal::{
    CONTRACT_VERSION,
    mock::{Call, MockHal},
    varlink::Endpoint,
};

const CORE: &str = env!("CARGO_BIN_EXE_wrenway-core");
const INDEX_HTML: &str = "<!doctype html><title>Wrenway</title><div id=\"root\"></div>";

/// A directory for one core: its store, its certificate, its log and a stand-in for the built web
/// UI.
struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("ui")).unwrap();
        std::fs::write(dir.path().join("ui").join("index.html"), INDEX_HTML).unwrap();
        Place { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The core's own arguments: its store and web UI here, a HAL that nobody serves, which it
    /// waits for, and ports that were free.
    fn args(&self) -> Args {
        Args {
            db: self.path().join("store.sqlite"),
            hal: Endpoint::loopback(free_port()),
            https: free_address(),
            http: free_address(),
            ui: self.path().join("ui"),
        }
    }

    fn log(&self) -> PathBuf {
        self.path().join("core.log")
    }

    /// Starts `program` with `args`, its output into the log.
    fn start(&self, program: &str, args: &[String]) -> Running<'_> {
        let log = std::fs::File::create(self.log()).unwrap();
        let child = Command::new(program)
            .args(args)
            .env("RUST_LOG", "info")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap_or_else(|e| panic!("can't start {program}: {e}"));
        Running { place: self, child }
    }
}

/// The core's command line.
struct Args {
    db: PathBuf,
    hal: Endpoint,
    https: SocketAddr,
    http: SocketAddr,
    ui: PathBuf,
}

impl Args {
    fn to_vec(&self) -> Vec<String> {
        let flags = [
            ("--db", self.db.display().to_string()),
            ("--hal", self.hal.to_string()),
            ("--https", self.https.to_string()),
            ("--http", self.http.to_string()),
            ("--ui", self.ui.display().to_string()),
        ];
        flags.into_iter().flat_map(|(flag, value)| [flag.to_string(), value]).collect()
    }
}

/// A started core, stopped when dropped.
struct Running<'a> {
    place: &'a Place,
    child: Child,
}

impl Running<'_> {
    fn log(&self) -> String {
        std::fs::read_to_string(self.place.log()).unwrap_or_default()
    }

    /// Waits for the core to exit by itself.
    fn exited(&mut self) -> ExitStatus {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the core didn't exit; its log:\n{}", self.log());
    }

    /// The doorway's page at `http`, once the core answers there.
    async fn doorway(&self, http: SocketAddr) -> String {
        // reqwest is built with TLS, so it needs a TLS configuration even for plain HTTP.
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(trusting(None))
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let response = self.eventually(|| client.get(format!("http://{http}/")).send()).await;
        assert_eq!(response.status(), 200);
        response.text().await.unwrap()
    }

    /// The web UI's page at `https`, as `router.local`, trusting only the core's certificate.
    async fn web_ui(&self, https: SocketAddr) -> String {
        let pem = std::fs::read_to_string(self.place.path().join("certificate.pem")).unwrap();
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(trusting(Some(&pem)))
            .resolve("router.local", https)
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let response = self.eventually(|| client.get(format!("https://router.local:{}/", https.port())).send()).await;
        assert_eq!(response.status(), 200);
        response.text().await.unwrap()
    }

    /// Sends a request again until something answers it.
    async fn eventually<F: Future<Output = reqwest::Result<reqwest::Response>>>(
        &self,
        send: impl Fn() -> F,
    ) -> reqwest::Response {
        let started = Instant::now();
        loop {
            match send().await {
                Ok(response) => return response,
                Err(e) if started.elapsed() > Duration::from_secs(20) => {
                    panic!("nothing answered: {e}; the core's log:\n{}", self.log())
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A free port of the loopback, for a core to bind: another one each time, and below those the kernel
/// hands out by itself (32768 and up on Linux), so nothing takes it before the core does.
fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let first = 20_000 + (std::process::id() % 12_000) as u16;
    std::iter::repeat_with(|| first + NEXT.fetch_add(1, Ordering::Relaxed))
        .find(|port| TcpListener::bind(("127.0.0.1", *port)).is_ok())
        .unwrap()
}

fn free_address() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], free_port()))
}

/// A TLS client configuration whose only trusted certificate is `pem`, or none at all.
fn trusting(pem: Option<&str>) -> ClientConfig {
    let mut roots = RootCertStore::empty();
    if let Some(pem) = pem {
        roots.add(CertificateDer::from_pem_slice(pem.as_bytes()).unwrap()).unwrap();
    }
    ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// `systemd-socket-activate`'s arguments that listen on each address with its name, then start
/// the core with `core`. It starts the core on the first connection to any of them.
#[cfg(target_os = "linux")]
fn socket_activate(listeners: &[(&str, SocketAddr)], core: &Args) -> Vec<String> {
    let mut args: Vec<String> = listeners.iter().flat_map(|(_, address)| ["-l".into(), address.to_string()]).collect();
    let names: Vec<&str> = listeners.iter().map(|(name, _)| *name).collect();
    args.push(format!("--fdname={}", names.join(":")));
    args.push(CORE.into());
    args.extend(core.to_vec());
    args
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_core_takes_its_ports_from_systemd_by_name() {
    let place = Place::new();
    let (https, http) = (free_address(), free_address());
    // The core's own flags name other ports, which nothing reaches: the ones systemd passes win.
    // The doorway's is passed first, so a core that took them by position would mix them up.
    let args = socket_activate(&[("http", http), ("https", https)], &place.args());

    let core = place.start("systemd-socket-activate", &args);

    let doorway = core.doorway(http).await;
    assert!(doorway.contains(&format!("https://router.home.arpa:{}/", https.port())), "{doorway}");
    assert_eq!(core.web_ui(https).await, INDEX_HTML);
}

#[tokio::test]
async fn without_ports_from_systemd_the_core_binds_its_own() {
    let place = Place::new();
    let args = place.args();

    let core = place.start(CORE, &args.to_vec());

    let doorway = core.doorway(args.http).await;
    assert!(doorway.contains(&format!("https://router.home.arpa:{}/", args.https.port())), "{doorway}");
    assert_eq!(core.web_ui(args.https).await, INDEX_HTML);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_core_that_systemd_passes_no_http_socket_exits_with_1() {
    let place = Place::new();
    let https = free_address();
    let args = socket_activate(&[("https", https)], &place.args());
    let mut core = place.start("systemd-socket-activate", &args);

    // systemd-socket-activate starts the core on the first connection, once it listens.
    let started = Instant::now();
    let _first = loop {
        match tokio::net::TcpStream::connect(https).await {
            Ok(connection) => break connection,
            Err(e) if started.elapsed() > Duration::from_secs(20) => panic!("{e}; the log:\n{}", core.log()),
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    };

    assert_eq!(core.exited().code(), Some(1), "{}", core.log());
    assert!(core.log().contains("systemd passed no socket named http"), "{}", core.log());
}

#[tokio::test]
async fn a_store_that_cant_be_opened_exits_with_1() {
    let place = Place::new();
    std::fs::write(place.path().join("a-file"), "").unwrap();
    let mut args = place.args();
    args.db = place.path().join("a-file").join("store.sqlite");

    let mut core = place.start(CORE, &args.to_vec());

    assert_eq!(core.exited().code(), Some(1), "{}", core.log());
}

#[tokio::test]
async fn a_hal_of_another_contract_version_exits_with_3() {
    let place = Place::new();
    let hal = MockHal::new();
    hal.set_contract_version(CONTRACT_VERSION + 1);
    let served = hal.serve(Endpoint::loopback(0)).unwrap();
    let mut args = place.args();
    args.hal = served.endpoint().clone();

    let mut core = place.start(CORE, &args.to_vec());

    assert_eq!(core.exited().code(), Some(3), "{}", core.log());
    assert!(core.log().contains("refusing the HAL"), "{}", core.log());
}

/// Whether each of these files is still in `place`.
fn still_there(place: &Place, names: &[&str]) -> Vec<bool> {
    names.iter().map(|name| place.path().join(name).exists()).collect()
}

#[tokio::test]
async fn a_factory_reset_erases_the_store_and_the_certificate_powers_the_box_off_and_exits_with_0() {
    let place = Place::new();
    let hal = MockHal::new();
    let served = hal.serve(Endpoint::loopback(0)).unwrap();
    let mut args = place.args();
    args.hal = served.endpoint().clone();
    let mut core = place.start(CORE, &args.to_vec());
    core.doorway(args.http).await;
    let pem = std::fs::read_to_string(place.path().join("certificate.pem")).unwrap();
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(trusting(Some(&pem)))
        .resolve("router.local", args.https)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = |path: &str| format!("https://router.local:{}{path}", args.https.port());
    let saved = client
        .post(url("/api/v1/accounts"))
        .header("Wrenway-Anti-Forgery", "1")
        .json(&serde_json::json!({ "spec": { "password": "otter-maple-canyon-ember-417" } }))
        .send()
        .await
        .unwrap();
    let cookie = saved.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();

    let answer = client
        .post(url("/api/v1/system/factory-reset"))
        .header("Wrenway-Anti-Forgery", "1")
        .header("Cookie", cookie)
        .json(&serde_json::json!({ "password": "otter-maple-canyon-ember-417" }))
        .send()
        .await
        .unwrap();

    assert_eq!(answer.status(), 202);
    assert_eq!(core.exited().code(), Some(0), "{}", core.log());
    let calls = hal.calls();
    assert_eq!(calls[calls.len() - 2..], [Call::FactoryReset, Call::PowerOff], "{calls:?}");
    let core_files = ["store.sqlite", "certificate.pem", "private-key.pem", "factory-reset"];
    assert_eq!(still_there(&place, &core_files), [false; 4], "the core's own files are erased");
    assert_eq!(still_there(&place, &["core.log", "ui"]), [true; 2], "nothing else is");
}

#[tokio::test]
async fn a_core_that_starts_while_a_factory_reset_is_under_way_finishes_it_before_anything_else() {
    let place = Place::new();
    for name in ["factory-reset", "store.sqlite", "private-key.pem"] {
        std::fs::write(place.path().join(name), "left by a power cut").unwrap();
    }
    let hal = MockHal::new();
    let served = hal.serve(Endpoint::loopback(0)).unwrap();
    let mut args = place.args();
    args.hal = served.endpoint().clone();

    let mut core = place.start(CORE, &args.to_vec());

    assert_eq!(core.exited().code(), Some(0), "{}", core.log());
    assert_eq!(hal.calls(), [Call::FactoryReset, Call::PowerOff], "no handshake, no area: only the factory reset");
    let core_files = ["store.sqlite", "certificate.pem", "private-key.pem", "factory-reset"];
    assert_eq!(still_there(&place, &core_files), [false; 4]);
}

/// The configuration file of another router, as a core made it before files held no certificate
/// (#130): a manifest, a fresh store, and that router's own certificate and private key, in a tar
/// encrypted with `password` as age does.
fn older_file_of_another_router(password: &str) -> Vec<u8> {
    use age::secrecy::SecretString;
    use wrenway_core::{
        store::{SCHEMA_VERSION, SqliteStore, Store},
        web::certificate::Certificate,
    };
    let other = tempfile::tempdir().unwrap();
    Certificate::load_or_create(other.path()).unwrap();
    let read = |name: &str| std::fs::read(other.path().join(name)).unwrap();
    let manifest = serde_json::json!({ "format": 1, "wrenway": "0.1.0", "schema": SCHEMA_VERSION });
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let store = SqliteStore::open_in_memory().unwrap().image().unwrap();
    let mut tar = tar::Builder::new(Vec::new());
    for (name, bytes) in [
        ("manifest.json", manifest),
        ("store.sqlite", store),
        ("certificate.pem", read("certificate.pem")),
        ("private-key.pem", read("private-key.pem")),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, name, bytes.as_slice()).unwrap();
    }
    let tar = tar.into_inner().unwrap();
    let mut recipient = age::scrypt::Recipient::new(SecretString::from(password.to_owned()));
    recipient.set_work_factor(18);
    age::encrypt(&recipient, &tar).unwrap()
}

#[tokio::test]
async fn a_restore_exits_with_4_and_the_core_starts_again_on_the_restored_store_with_its_own_certificate() {
    let place = Place::new();
    let hal = MockHal::new();
    let served = hal.serve(Endpoint::loopback(0)).unwrap();
    let mut args = place.args();
    args.hal = served.endpoint().clone();
    let mut core = place.start(CORE, &args.to_vec());
    core.doorway(args.http).await;
    let pem = std::fs::read_to_string(place.path().join("certificate.pem")).unwrap();
    let key = std::fs::read_to_string(place.path().join("private-key.pem")).unwrap();
    // A file with a certificate of its own in it, which the restore ignores.
    let file = older_file_of_another_router("otter-maple-canyon-ember-417");
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(trusting(Some(&pem)))
        .resolve("router.local", args.https)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let form = reqwest::multipart::Form::new()
        .part("file", reqwest::multipart::Part::bytes(file))
        .text("password", "otter-maple-canyon-ember-417");

    let answer = client
        .post(format!("https://router.local:{}/api/v1/system/restore", args.https.port()))
        .header("Wrenway-Anti-Forgery", "1")
        .multipart(form)
        .send()
        .await
        .unwrap();

    assert_eq!(answer.status(), 202);
    assert_eq!(core.exited().code(), Some(4), "{}", core.log());
    assert!(place.path().join("snapshot").join("complete").exists(), "put in place at the next start");
    drop(core);
    let core = place.start(CORE, &args.to_vec());
    core.doorway(args.http).await;
    assert!(!place.path().join("snapshot").exists());
    assert_eq!(std::fs::read_to_string(place.path().join("certificate.pem")).unwrap(), pem, "byte for byte");
    assert_eq!(std::fs::read_to_string(place.path().join("private-key.pem")).unwrap(), key);
    let page = core.eventually(|| client.get(format!("https://router.local:{}/", args.https.port())).send()).await;
    assert_eq!(page.status(), 200, "a client that trusts only the certificate from before the restore reaches it");
}

// ---- development only: the admin password kept readable (ADR 0008) ----

/// A client that trusts only the core's certificate in `place`, reaching it as `router.local`.
fn client_of(place: &Place, https: SocketAddr) -> reqwest::Client {
    let pem = std::fs::read_to_string(place.path().join("certificate.pem")).unwrap();
    reqwest::Client::builder()
        .use_preconfigured_tls(trusting(Some(&pem)))
        .resolve("router.local", https)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

/// Saves the admin password `password` through the API, and gives the new session's cookie.
async fn save_password(client: &reqwest::Client, https: SocketAddr, password: &str) -> String {
    let saved = client
        .post(format!("https://router.local:{}/api/v1/accounts", https.port()))
        .header("Wrenway-Anti-Forgery", "1")
        .json(&serde_json::json!({ "spec": { "password": password } }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 201);
    saved.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string()
}

/// `wrenway-core --db <db> debug-admin-password <more>`: its exit code, standard output and error.
fn debug_admin_password(db: &Path, more: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new(CORE)
        .arg("--db")
        .arg(db)
        .arg("debug-admin-password")
        .args(more)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (output.status.code(), text(output.stdout), text(output.stderr))
}

#[cfg(unix)]
#[tokio::test]
async fn a_core_not_told_to_keeps_no_admin_password_readable_and_answers_nothing() {
    let place = Place::new();
    let args = place.args();
    let core = place.start(CORE, &args.to_vec());
    core.doorway(args.http).await;

    save_password(&client_of(&place, args.https), args.https, "otter-maple-canyon-ember-417").await;

    assert!(!place.path().join("debug").exists(), "nothing beside the store");
    let (code, out, err) = debug_admin_password(&args.db, &[]);
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    assert!(err.contains("keeps no admin password"), "{err}");
    assert!(!core.log().contains("keeps the admin password readable"), "{}", core.log());
}

#[cfg(unix)]
#[tokio::test]
async fn a_core_told_to_keeps_the_admin_password_readable_fetches_it_and_resets_it_on_its_channel() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new();
    let hal = MockHal::new();
    let served = hal.serve(Endpoint::loopback(0)).unwrap();
    let mut args = place.args();
    args.hal = served.endpoint().clone();
    let mut argv = args.to_vec();
    argv.push("--keep-admin-password".into());
    let mut core = place.start(CORE, &argv);
    core.doorway(args.http).await;
    assert!(core.log().contains("for development, this core keeps the admin password readable"), "{}", core.log());
    let (code, _, err) = debug_admin_password(&args.db, &[]);
    assert_eq!(code, Some(1), "nothing is saved yet: {err}");
    let client = client_of(&place, args.https);

    let cookie = save_password(&client, args.https, "otter-maple-canyon-ember-417").await;

    let file = place.path().join("debug").join("admin-password");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "otter-maple-canyon-ember-417");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let dir = std::fs::metadata(place.path().join("debug")).unwrap();
    assert_eq!(dir.permissions().mode() & 0o777, 0o700);
    assert_eq!(debug_admin_password(&args.db, &[]).1, "otter-maple-canyon-ember-417\n");
    // Sealed, the password isn't in what is printed, and only the key it was sealed to opens it.
    let opener = wrenway_core::sealed::Opener::new();
    let (code, out, err) = debug_admin_password(&args.db, &["--sealed-to", opener.public()]);
    assert_eq!(code, Some(0), "{err}");
    assert!(!out.contains("otter"), "{out}");
    assert_eq!(opener.open(out.trim().strip_prefix("sealed:").unwrap()).unwrap(), "otter-maple-canyon-ember-417");
    assert!(!core.log().contains("otter"), "the log never holds the password");

    let (code, out, err) = debug_admin_password(&args.db, &["--reset"]);

    assert_eq!(code, Some(0), "{err}");
    let new = out.trim();
    assert_eq!(new.len(), 16, "{new:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), new);
    assert_eq!(debug_admin_password(&args.db, &[]).1.trim(), new);
    let url = |path: &str| format!("https://router.local:{}{path}", args.https.port());
    let signed_out = client.get(url("/api/v1/accounts")).header("Cookie", &cookie).send().await.unwrap();
    assert_eq!(signed_out.status(), 401, "the session from before the reset ended");
    let sign_in = |password: &str| {
        client
            .post(url("/api/v1/accounts/root/sessions"))
            .header("Wrenway-Anti-Forgery", "1")
            .json(&serde_json::json!({ "password": password }))
            .send()
    };
    assert_eq!(sign_in("otter-maple-canyon-ember-417").await.unwrap().status(), 401);
    let signed_in = sign_in(new).await.unwrap();
    assert_eq!(signed_in.status(), 204);
    assert!(!core.log().contains(new), "the log never holds the password");

    // A factory reset erases the copy with the store.
    let cookie = signed_in.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let answer = client
        .post(url("/api/v1/system/factory-reset"))
        .header("Wrenway-Anti-Forgery", "1")
        .header("Cookie", cookie)
        .json(&serde_json::json!({ "password": new }))
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 202);
    assert_eq!(core.exited().code(), Some(0), "{}", core.log());
    assert!(!file.exists());
}
