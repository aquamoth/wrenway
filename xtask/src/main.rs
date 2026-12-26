//! `cargo xtask`: the project's own task runner, in Rust so that it runs wherever cargo does.
//!
//! `cargo xtask test [--full] [SUITE ...]` runs the test suites: the quick ones (lint, rust, web)
//! when none is named, every one with `--full`, which CI runs on every pull request into
//! `main`, or the ones named. The quick ones run first (`lint` then `rust`, with `web` at
//! the same time); then, only when they all passed, the heavy ones (behaviour, on Linux only, and
//! e2e) at the same time. Each suite's output goes to the terminal (each line under the suite's
//! name while two run at once) and to `test-results/<suite>.log`, and `test-results/summary.json`
//! says which passed. It exits 0 only when every suite passed. The `pi` suite, the Raspberry Pi image
//! under emulation (see `lab/smoke.rs`), and the `openwrt` suite, the behaviour suite with an OpenWrt
//! box, run only when named, after the others, alone.
//!
//! `cargo xtask image [--pi] [--debug | --official]` builds the alpha's image, or the Raspberry Pi's
//! (see `image.rs`), as the version `cargo xtask version` prints (see `version.rs`).
//!
//! `cargo xtask image --ea7500 [--debug]` builds the image for a Linksys EA7500 v2 (see `openwrt.rs`).
//!
//! `cargo xtask plugin [ID ...] [--arch x86-64|arm64] [--official]` builds and packs the plugins, and the
//! plugin index, into `target/plugins/` (see `plugin.rs`).
//!
//! `cargo xtask release keys <folder>` makes the release keys and `release/signers.md`, once, for the
//! maintainer (see `release.rs`).
//!
//! `cargo xtask lab up [--pi] [--shipped]`, `lab desktop [2]`, `lab screen`, `lab down`, `lab cable <port>
//! up|down`, `lab isp <port>`, `lab stick out|in`, `lab switch [1|2] in|out|reset`, `lab client 2
//! in|out`, `lab chain`, `lab reset [--pi] [--shipped]` and `lab deploy` run the hands-on lab (see `lab.rs`).
//!
//! `cargo xtask board deploy <host>` and `board console <host>` work with a Raspberry Pi 5 on the
//! physical lab (see `board.rs`).
//!
//! `cargo xtask security look <folder>` says which published releases miss a security fix, and leaves what to
//! rebuild them with in the folder (see `security.rs`).
//!
//! `cargo xtask boot-test <image.img.zst>` starts an x86-64 image in QEMU, the file as it is published, and
//! passes once a device on its LAN port is offered an address (see `boot_test.rs`).
//!
//! `cargo xtask upgrade-test [--pi] [--format | --fetched] [--reuse]` installs the debug image in QEMU (or
//! flashes the Pi's card) and upgrades it from upgrade files on USB sticks, a broken release among
//! them, back and forth between its two slots, and goes back; with `--format`, it upgrades once
//! (see `upgrade_test.rs`).

#[cfg(unix)]
mod board;
#[cfg(unix)]
mod boot_test;
mod fat;
mod image;
#[cfg(unix)]
mod lab;
mod layout;
mod notices;
mod openwrt;
mod plugin;
mod release;
mod security;
mod upgrade_file;
#[cfg(unix)]
mod upgrade_test;
mod version;

use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, ExitCode, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

struct Suite {
    name: &'static str,
    about: &'static str,
    commands: &'static [&'static [&'static str]],
    /// Whether it runs on this platform. One that doesn't is neither run nor named here.
    here: bool,
    /// Whether the quick run (`cargo xtask test` with no suite named) leaves it out: it takes
    /// minutes, so it runs with `--full`, before a branch is merged, or when named. The heavy ones
    /// run after the quick ones, at the same time.
    heavy: bool,
    /// Whether it runs only when named, by itself, after the other heavy ones: neither the quick run
    /// nor `--full` runs it. The lock in [`heavy_lock`] keeps `pi`, which holds it alone, from running at
    /// the same time as the heavy suites of any checkout, or as itself.
    alone: bool,
}

const PNPM: &str = if cfg!(windows) { "pnpm.cmd" } else { "pnpm" };

/// The inotify instances the e2e tests hold at most while they run, which the behaviour suite leaves
/// them when the two run at once: measured at 20 on 8 workers (`workers` in
/// `web/playwright.config.ts`; see `docs/design/testing.md`).
const E2E_INOTIFY: &str = "20";

const SUITES: &[Suite] = &[
    Suite {
        name: "lint",
        about: "rustfmt and clippy, warnings as errors (the core may not read the OS clock)",
        commands: &[
            &["cargo", "fmt", "--all", "--", "--check"],
            &["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
        ],
        here: true,
        heavy: false,
        alone: false,
    },
    Suite {
        name: "rust",
        about: "every Rust test but the behaviour suite: unit tests with the mock HAL, store tests, API tests",
        commands: &[&["cargo", "test", "--workspace", "--exclude", "wrenway-behaviour"]],
        here: true,
        heavy: false,
        alone: false,
    },
    Suite {
        name: "web",
        about: "the web UI: generated types up to date, type check, lint, unit tests, production build",
        commands: &[
            &[PNPM, "--dir", "web", "install", "--frozen-lockfile", "--prefer-offline"],
            &[PNPM, "--dir", "web", "check:api"],
            &[PNPM, "--dir", "web", "typecheck"],
            &[PNPM, "--dir", "web", "lint"],
            &[PNPM, "--dir", "web", "test"],
            &[PNPM, "--dir", "web", "exec", "vite", "build"],
        ],
        here: true,
        heavy: false,
        alone: false,
    },
    Suite {
        name: "behaviour",
        about: "the Debian HAL in rootless podman containers, played by the core over its socket",
        commands: &[&["cargo", "test", "-p", "wrenway-behaviour"]],
        here: cfg!(target_os = "linux"),
        heavy: true,
        alone: false,
    },
    Suite {
        name: "e2e",
        about: "Playwright at phone width against the real core on the hardware simulator",
        commands: &[&[PNPM, "--dir", "web", "test:e2e"]],
        here: true,
        heavy: true,
        alone: false,
    },
    Suite {
        name: "openwrt",
        about: "the behaviour suite with an OpenWrt box in place of the Debian one",
        commands: &[&["env", "WRENWAY_BEHAVIOUR_BOX=openwrt", "cargo", "test", "-p", "wrenway-behaviour"]],
        here: cfg!(target_os = "linux"),
        heavy: true,
        alone: true,
    },
    Suite {
        name: "pi",
        about: "the Raspberry Pi image under emulation, built and booted as a new box: claim, the wizard, Activate, a client's lease and internet, and a restart, alone",
        commands: &[&["cargo", "xtask", "pi-smoke"]],
        here: cfg!(target_os = "linux"),
        heavy: true,
        alone: true,
    },
];

/// How long a heavy run waits for the lock [`heavy_lock`] before it gives up: longer than the Pi
/// smoke suite's own limits add up to.
const HEAVY_LOCK_WAIT: Duration = Duration::from_secs(30 * 60);

/// The lock that keeps a suite that runs alone (the Pi smoke suite, whose emulated box takes four
/// cores for minutes) from running at the same time as the heavy suites, whose timings it would
/// starve, or as itself. The heavy suites hold it shared, so any number of them run at once, as
/// before; the Pi smoke suite holds it alone. It is the user's, in `$XDG_RUNTIME_DIR`, not under a
/// checkout's `target/`: every checkout runs its suites on the same computer. Whoever finds it held
/// says so and waits up to [`HEAVY_LOCK_WAIT`], then gives up. The lock goes with its process, however
/// that ends.
#[cfg(unix)]
pub fn heavy_lock(alone: bool, who: &str) -> Result<File, String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map_or_else(std::env::temp_dir, Into::into);
    lock(&dir.join("wrenway-heavy-tests.lock"), alone, who, HEAVY_LOCK_WAIT)
}

/// Holds the lock at `path`, shared or `alone`, waiting up to `wait` for it.
#[cfg(unix)]
fn lock(path: &Path, alone: bool, who: &str, wait: Duration) -> Result<File, String> {
    use rustix::fs::{FlockOperation, flock};
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let operation =
        if alone { FlockOperation::NonBlockingLockExclusive } else { FlockOperation::NonBlockingLockShared };
    let started = Instant::now();
    let mut said = false;
    while flock(&file, operation).is_err() {
        if started.elapsed() >= wait {
            return Err(format!("{} held {} for {} minutes", holders(alone), path.display(), wait.as_secs() / 60));
        }
        if !said {
            println!(
                "xtask: {who} waits for {} to end (they hold {}), up to {} minutes",
                holders(alone),
                path.display(),
                wait.as_secs() / 60
            );
            said = true;
        }
        thread::sleep(Duration::from_secs(2));
    }
    Ok(file)
}

/// Who holds the lock that keeps `alone` waiting.
#[cfg(unix)]
fn holders(alone: bool) -> &'static str {
    if alone { "other heavy test runs" } else { "the Pi smoke suite" }
}

/// The suites that run on this platform, in their order.
fn here() -> impl Iterator<Item = &'static Suite> {
    SUITES.iter().filter(|s| s.here)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("test") => test(&args[1..]),
        Some("image") => image::run(&args[1..]),
        Some("plugin") => plugin::run(&args[1..]),
        Some("release") => release::run(&args[1..]),
        Some("security") => security::run(&args[1..]),
        Some("version") => version::run(&args[1..]),
        #[cfg(unix)]
        Some("lab") => lab::run(&args[1..]),
        #[cfg(unix)]
        Some("board") => board::run(&args[1..]),
        #[cfg(unix)]
        Some("boot-test") => boot_test::run(&args[1..]),
        #[cfg(unix)]
        Some("upgrade-test") => upgrade_test::run(&args[1..]),
        // Run by the `pi` suite.
        #[cfg(unix)]
        Some("pi-smoke") if args.len() == 1 => lab::smoke(),
        _ => {
            eprintln!(
                "usage: cargo xtask test [--full] [--shard I/N] [--only-api | --without-api] [SUITE ...]\n       cargo xtask image [--pi | --ea7500] [--debug | --official]\n       cargo xtask plugin [ID ...] [--arch x86-64|arm64] [--official [--published FOLDER]]\n       cargo xtask plugin example --as VERSION [--misbehave crash|hang|flood] [--arch x86-64|arm64]\n       cargo xtask lab up [--pi] [--shipped] | desktop [1|2] | screen | down | cable 1|2 up|down | isp 1|2 | stick out|in\n                     | switch [1|2] in|out|reset | client 2 in|out | chain | reset [--pi] [--shipped] | deploy | password [--reset]\n       cargo xtask release keys <folder> | check\n       cargo xtask version [--ring canary|nightly|rc|stable] [--date YYYYMMDD]\n       cargo xtask security look <folder> | settled <folder>\n       cargo xtask board deploy <host> | console <host>\n       cargo xtask boot-test <image.img.zst>\n       cargo xtask upgrade-test [--pi] [--format | --fetched] [--reuse]\n\nsuites (the quick ones when none is named, every one with --full); the quick ones run first, in this\norder, then the heavy ones at once:"
            );
            for s in here() {
                let heavy = match (s.heavy, s.alone) {
                    (_, true) => " (when named)",
                    (true, false) => " (--full)",
                    (false, false) => "",
                };
                eprintln!("  {:<9} {}{heavy}", s.name, s.about);
            }
            ExitCode::from(2)
        }
    }
}

/// A 1-based shard `index` out of `total` shards (for splitting the behaviour suite across runners).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shard {
    index: usize,
    total: usize,
}

impl Shard {
    fn parse(spec: &str) -> Result<Self, String> {
        let Some((i, n)) = spec.split_once('/') else {
            return Err(format!("--shard expects I/N (e.g. 1/3), got {spec:?}"));
        };
        let index: usize = i.parse().map_err(|_| format!("invalid shard index in {spec:?}"))?;
        let total: usize = n.parse().map_err(|_| format!("invalid shard count in {spec:?}"))?;
        if total == 0 || index == 0 || index > total {
            return Err(format!("shard {index}/{total} out of range (expected 1..={total}, N >= 1)"));
        }
        Ok(Self { index, total })
    }

    /// Selects this shard's tests from a list of test names, round-robin over sorted order so each
    /// module's tests are spread evenly across shards.
    fn pick(&self, mut tests: Vec<String>) -> Vec<String> {
        tests.sort();
        tests
            .into_iter()
            .enumerate()
            .filter(|(idx, _)| idx % self.total == self.index - 1)
            .map(|(_, name)| name)
            .collect()
    }
}

fn parse_listed_tests(output: &str) -> Vec<String> {
    output.lines().filter_map(|line| line.strip_suffix(": test")).map(str::to_owned).collect()
}

/// Whether `rust` runs every test, only `wrenway-core`'s `api` integration test, or everything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApiFilter {
    All,
    OnlyApi,
    WithoutApi,
}

fn test(args: &[String]) -> ExitCode {
    let mut full = false;
    let mut shard = None;
    let mut api_filter = ApiFilter::All;
    let mut names: Vec<&String> = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--full" {
            full = true;
        } else if arg == "--only-api" {
            if api_filter == ApiFilter::WithoutApi {
                eprintln!("xtask: --only-api and --without-api cannot be combined");
                return ExitCode::from(2);
            }
            api_filter = ApiFilter::OnlyApi;
        } else if arg == "--without-api" {
            if api_filter == ApiFilter::OnlyApi {
                eprintln!("xtask: --only-api and --without-api cannot be combined");
                return ExitCode::from(2);
            }
            api_filter = ApiFilter::WithoutApi;
        } else if arg == "--shard" {
            let Some(spec) = iter.next() else {
                eprintln!("xtask: --shard needs a value I/N");
                return ExitCode::from(2);
            };
            match Shard::parse(spec) {
                Ok(s) => shard = Some(s),
                Err(e) => {
                    eprintln!("xtask: {e}");
                    return ExitCode::from(2);
                }
            }
        } else if let Some(spec) = arg.strip_prefix("--shard=") {
            match Shard::parse(spec) {
                Ok(s) => shard = Some(s),
                Err(e) => {
                    eprintln!("xtask: {e}");
                    return ExitCode::from(2);
                }
            }
        } else {
            names.push(arg);
        }
    }
    if full && !names.is_empty() {
        eprintln!("xtask: --full runs every suite; name suites, or give --full, not both");
        return ExitCode::from(2);
    }
    let unknown: Vec<&&String> = names.iter().filter(|n| !here().any(|s| s.name == n.as_str())).collect();
    if !unknown.is_empty() {
        let suites: Vec<&str> = here().map(|s| s.name).collect();
        eprintln!("xtask: no such suite: {unknown:?}; the suites are {}", suites.join(", "));
        return ExitCode::from(2);
    }
    let suite_names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    if api_filter != ApiFilter::All && suite_names != ["rust"] {
        eprintln!("xtask: --only-api and --without-api are only supported with the rust suite alone");
        return ExitCode::from(2);
    }
    if shard.is_some() && suite_names != ["behaviour"] && !(suite_names == ["rust"] && api_filter == ApiFilter::OnlyApi)
    {
        eprintln!("xtask: --shard is only supported with behaviour, or with rust --only-api");
        return ExitCode::from(2);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf();
    let results = root.join("test-results");
    std::fs::create_dir_all(&results).expect("test-results/ can be made");

    let (quick, heavy): (Vec<&Suite>, Vec<&Suite>) = here().filter(|s| runs(s, &names, full)).partition(|s| !s.heavy);
    let mut outcomes = run_quick(&root, &quick, api_filter, shard);
    let web_built = outcomes.iter().any(|o| o.suite == "web" && o.passed);
    if outcomes.iter().all(|o| o.passed) {
        // Those that run alone after the others, once they are done. The Pi smoke suite takes the lock
        // itself, alone.
        let (alone, together): (Vec<&Suite>, Vec<&Suite>) = heavy.iter().partition(|s| s.alone);
        outcomes.extend(run_heavy(&root, &together, web_built, shard));
        for suite in alone {
            match suite.name {
                "pi" => outcomes.push(run_suite(&root, suite, &[], false)),
                _ => outcomes.extend(run_heavy(&root, &[suite], web_built, None)),
            }
        }
    } else {
        for suite in heavy {
            println!("xtask: {} not run: a quick suite failed", suite.name);
            // Not last time's log, which would tell another run's story.
            let _ = std::fs::remove_file(results.join(format!("{}.log", suite.name)));
            outcomes.push(Outcome { suite: suite.name, passed: false, failed_command: None, seconds: None });
        }
    }
    let all_passed = outcomes.iter().all(|o| o.passed);
    let suites: Vec<_> = outcomes
        .iter()
        .map(|o| match o.seconds {
            Some(seconds) => serde_json::json!({
                "suite": o.suite,
                "passed": o.passed,
                "failed_command": o.failed_command,
                "seconds": seconds,
                "log": format!("test-results/{}.log", o.suite),
            }),
            None => serde_json::json!({ "suite": o.suite, "passed": false, "skipped": true }),
        })
        .collect();
    let summary = serde_json::json!({ "passed": all_passed, "suites": suites });
    let text = serde_json::to_string_pretty(&summary).expect("JSON") + "\n";
    std::fs::write(results.join("summary.json"), &text).expect("test-results/summary.json can be written");
    println!("xtask: results in test-results/ (summary.json, <suite>.log, behaviour/, e2e/)");
    if all_passed { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Whether a run with these suites named, or `--full`, runs `suite`: with none named, the quick ones,
/// or with `--full` the heavy ones too, but never one that runs alone.
fn runs(suite: &Suite, names: &[&String], full: bool) -> bool {
    match names.is_empty() {
        true => !suite.alone && (full || !suite.heavy),
        false => names.iter().any(|n| *n == suite.name),
    }
}

/// Runs the quick suites: the Rust ones (`lint`, `rust`) in order so they don't contend on Cargo's
/// build lock, and `web` at the same time since it touches only `web/`. Outcomes come back in the
/// suites' own order.
fn run_quick(root: &Path, quick: &[&Suite], api_filter: ApiFilter, shard: Option<Shard>) -> Vec<Outcome> {
    if quick.len() == 1 && quick[0].name == "rust" && api_filter != ApiFilter::All {
        return vec![match api_filter {
            ApiFilter::All => unreachable!(),
            ApiFilter::OnlyApi => run_api_tests(root, quick[0], shard),
            ApiFilter::WithoutApi => run_rust_without_api(root, quick[0]),
        }];
    }
    let (web, cargo): (Vec<&Suite>, Vec<&Suite>) = quick.iter().copied().partition(|s| s.name == "web");
    if web.is_empty() || cargo.is_empty() {
        return quick.iter().map(|suite| run_suite(root, suite, &[], false)).collect();
    }
    let (cargo_outcomes, web_outcomes) = thread::scope(|scope| {
        let web_run = scope.spawn(|| web.iter().map(|suite| run_suite(root, suite, &[], true)).collect::<Vec<_>>());
        let cargo_outcomes: Vec<_> = cargo.iter().map(|suite| run_suite(root, suite, &[], true)).collect();
        (cargo_outcomes, web_run.join().expect("the web suite's thread ran"))
    });
    let mut all = cargo_outcomes;
    all.extend(web_outcomes);
    quick.iter().map(|s| all.remove(all.iter().position(|o| o.suite == s.name).expect("outcome"))).collect()
}

/// Runs the heavy suites at once, each with its own log, their lines on the terminal under their
/// names. The e2e tests' browsers take inotify instances from the user's limit, which the behaviour
/// suite shares out among its containers: with both, the behaviour suite leaves them
/// `E2E_INOTIFY` while the marker `e2e.running` is there, which goes once the e2e tests are done;
/// and the e2e tests start once it has counted the instances in use (it makes `behaviour.counted`),
/// so it doesn't count theirs as well as leave them. When `web_built`, `web/dist` was just built
/// by the `web` suite so `e2e` skips rebuilding it.
fn run_heavy(root: &Path, heavy: &[&Suite], web_built: bool, shard: Option<Shard>) -> Vec<Outcome> {
    if heavy.is_empty() {
        return Vec::new();
    }
    #[cfg(unix)]
    let _lock = match heavy_lock(false, &heavy.iter().map(|s| s.name).collect::<Vec<_>>().join(" and ")) {
        Ok(lock) => lock,
        Err(e) => {
            println!("xtask: {e}");
            return heavy
                .iter()
                .map(|s| {
                    println!("xtask: {} not run: {e}", s.name);
                    let _ = std::fs::remove_file(root.join("test-results").join(format!("{}.log", s.name)));
                    Outcome { suite: s.name, passed: false, failed_command: None, seconds: None }
                })
                .collect();
        }
    };
    let results = root.join("test-results");
    let running = results.join("e2e.running");
    let counted = results.join("behaviour.counted");
    let _ = std::fs::remove_file(&counted);
    let together = heavy.len() > 1;
    let both = heavy.iter().any(|s| s.name == "e2e") && heavy.iter().any(|s| s.name == "behaviour");
    if both {
        File::create(&running).expect("test-results/e2e.running can be made");
    }
    let (running_path, counted_path) = (running.to_string_lossy(), counted.to_string_lossy());
    let behaviour_env = [
        ("WRENWAY_BEHAVIOUR_INOTIFY_RESERVE", E2E_INOTIFY),
        ("WRENWAY_BEHAVIOUR_RESERVE_WHILE", &running_path),
        ("WRENWAY_BEHAVIOUR_COUNTED", &counted_path),
    ];
    let e2e_env: &[(&str, &str)] = if web_built { &[("WRENWAY_E2E_UI_BUILT", "1")] } else { &[] };
    let behaviour_done = AtomicBool::new(false);
    let outcomes = thread::scope(|scope| {
        let runs: Vec<_> = heavy
            .iter()
            .map(|suite| {
                let (running, counted, behaviour_done, behaviour_env) =
                    (&running, &counted, &behaviour_done, &behaviour_env);
                scope.spawn(move || match (suite.name, both) {
                    ("behaviour", true) => {
                        let outcome = run_suite(root, suite, behaviour_env, together);
                        behaviour_done.store(true, Ordering::Relaxed);
                        outcome
                    }
                    ("e2e", true) => {
                        // Until the behaviour suite has counted, or ended without.
                        while !counted.exists() && !behaviour_done.load(Ordering::Relaxed) {
                            thread::sleep(Duration::from_millis(50));
                        }
                        let outcome = run_suite(root, suite, e2e_env, together);
                        let _ = std::fs::remove_file(running);
                        outcome
                    }
                    ("behaviour", false) => match shard {
                        Some(shard) => run_behaviour_shard(root, suite, &[], together, shard),
                        None => run_suite(root, suite, &[], together),
                    },
                    ("e2e", false) => run_suite(root, suite, e2e_env, together),
                    _ => run_suite(root, suite, &[], together),
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().expect("a suite's thread ran")).collect()
    });
    let _ = std::fs::remove_file(&running);
    let _ = std::fs::remove_file(&counted);
    outcomes
}

/// How a suite went.
struct Outcome {
    suite: &'static str,
    passed: bool,
    /// The first command that failed.
    failed_command: Option<String>,
    /// How long it took, to a tenth; none when it wasn't run.
    seconds: Option<f64>,
}

/// Runs a suite's commands, every one even after a failure, with `env` added to theirs. With
/// `named`, its lines on the terminal start with its name, as when other suites run at once.
fn run_suite(root: &Path, suite: &Suite, env: &[(&str, &str)], named: bool) -> Outcome {
    let started = Instant::now();
    let log_path = root.join("test-results").join(format!("{}.log", suite.name));
    let log = Arc::new(Mutex::new(File::create(&log_path).expect("the log can be created")));
    let prefix = if named { format!("{} | ", suite.name) } else { String::new() };
    let mut failed_command = None;
    for command in suite.commands {
        let line = command.join(" ");
        println!("xtask: {}: {line}", suite.name);
        writeln!(log.lock().unwrap(), "$ {line}").unwrap();
        let ok = tee(root, command, env, &log, &prefix);
        if !ok && failed_command.is_none() {
            failed_command = Some(line);
        }
    }
    let passed = failed_command.is_none();
    let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    println!("xtask: {} {} ({seconds} s)", suite.name, if passed { "passed" } else { "FAILED" });
    Outcome { suite: suite.name, passed, failed_command, seconds: Some(seconds) }
}

/// Discovers every integration test target under `crates/core/tests/` except `api`.
fn core_non_api_tests(root: &Path) -> Result<Vec<String>, String> {
    let dir = root.join("crates/core/tests");
    let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut targets = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        let name = if path.is_file() {
            path.extension()
                .is_some_and(|ext| ext == "rs")
                .then(|| path.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
                .flatten()
        } else if path.is_dir() && path.join("main.rs").is_file() {
            entry.file_name().to_str().map(str::to_owned)
        } else {
            None
        };
        if let Some(name) = name
            && name != "api"
        {
            targets.push(name);
        }
    }
    targets.sort();
    Ok(targets)
}

/// Runs every Rust test except `wrenway-behaviour` and `wrenway-core`'s `api` integration test, so
/// CI can run the API suite in parallel on its own runners.
fn run_rust_without_api(root: &Path, suite: &Suite) -> Outcome {
    let started = Instant::now();
    let log_path = root.join("test-results").join(format!("{}.log", suite.name));
    let log = Arc::new(Mutex::new(File::create(&log_path).expect("the log can be created")));
    let mut failed_command = None;

    let run_cmd = |cmd: &[&str], failed: &mut Option<String>| {
        let line = cmd.join(" ");
        println!("xtask: {}: {line}", suite.name);
        writeln!(log.lock().unwrap(), "$ {line}").unwrap();
        if !tee(root, cmd, &[], &log, "") && failed.is_none() {
            *failed = Some(line);
        }
    };

    run_cmd(
        &["cargo", "test", "--workspace", "--exclude", "wrenway-behaviour", "--exclude", "wrenway-core"],
        &mut failed_command,
    );
    match core_non_api_tests(root) {
        Ok(targets) => {
            let mut core_cmd: Vec<String> =
                vec!["cargo", "test", "-p", "wrenway-core", "--lib", "--bins"].into_iter().map(str::to_owned).collect();
            for target in targets {
                core_cmd.push("--test".to_owned());
                core_cmd.push(target);
            }
            let refs: Vec<&str> = core_cmd.iter().map(String::as_str).collect();
            run_cmd(&refs, &mut failed_command);
        }
        Err(e) => {
            let msg = format!("xtask: rust: discovering crates/core/tests failed: {e}");
            eprintln!("{msg}");
            writeln!(log.lock().unwrap(), "{msg}").unwrap();
            if failed_command.is_none() {
                failed_command = Some(msg);
            }
        }
    }
    run_cmd(&["cargo", "test", "-p", "wrenway-core", "--doc"], &mut failed_command);

    let passed = failed_command.is_none();
    let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    println!("xtask: {} {} ({seconds} s)", suite.name, if passed { "passed" } else { "FAILED" });
    Outcome { suite: suite.name, passed, failed_command, seconds: Some(seconds) }
}

/// Runs `wrenway-core`'s `api` integration test, optionally sharded across runners.
fn run_api_tests(root: &Path, suite: &Suite, shard: Option<Shard>) -> Outcome {
    let started = Instant::now();
    let log_path = root.join("test-results").join(format!("{}.log", suite.name));
    let log = Arc::new(Mutex::new(File::create(&log_path).expect("the log can be created")));
    let mut failed_command = None;

    match shard {
        Some(shard) => {
            run_sharded_test(root, suite, "wrenway-core", "api", &[], &log, "", shard, &mut failed_command);
        }
        None => {
            let cmd = &["cargo", "test", "-p", "wrenway-core", "--test", "api"];
            let line = cmd.join(" ");
            println!("xtask: {}: {line}", suite.name);
            writeln!(log.lock().unwrap(), "$ {line}").unwrap();
            if !tee(root, cmd, &[], &log, "") {
                failed_command = Some(line);
            }
        }
    }

    let passed = failed_command.is_none();
    let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    println!("xtask: {} {} ({seconds} s)", suite.name, if passed { "passed" } else { "FAILED" });
    Outcome { suite: suite.name, passed, failed_command, seconds: Some(seconds) }
}

/// Runs one shard of the behaviour suite: unit tests on shard 1, and every `index`-th test of
/// `tests/behaviour/main.rs` (round-robin over sorted test names).
fn run_behaviour_shard(root: &Path, suite: &Suite, env: &[(&str, &str)], named: bool, shard: Shard) -> Outcome {
    let started = Instant::now();
    let log_path = root.join("test-results").join(format!("{}.log", suite.name));
    let log = Arc::new(Mutex::new(File::create(&log_path).expect("the log can be created")));
    let prefix = if named { format!("{} | ", suite.name) } else { String::new() };
    let mut failed_command = None;

    if shard.index == 1 {
        let cmd = &["cargo", "test", "-p", "wrenway-behaviour", "--lib", "--bins"];
        let line = cmd.join(" ");
        println!("xtask: {}: {line}", suite.name);
        writeln!(log.lock().unwrap(), "$ {line}").unwrap();
        if !tee(root, cmd, env, &log, &prefix) {
            failed_command = Some(line);
        }
    }

    run_sharded_test(root, suite, "wrenway-behaviour", "behaviour", env, &log, &prefix, shard, &mut failed_command);

    let passed = failed_command.is_none();
    let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    println!("xtask: {} {} ({seconds} s)", suite.name, if passed { "passed" } else { "FAILED" });
    Outcome { suite: suite.name, passed, failed_command, seconds: Some(seconds) }
}

/// Lists every test in integration test `target` of `package` and runs `shard`'s round-robin slice.
#[allow(clippy::too_many_arguments)]
fn run_sharded_test(
    root: &Path,
    suite: &Suite,
    package: &str,
    target: &str,
    env: &[(&str, &str)],
    log: &Arc<Mutex<File>>,
    prefix: &str,
    shard: Shard,
    failed_command: &mut Option<String>,
) {
    let list_args = ["test", "-p", package, "--test", target, "--", "--list", "--format", "terse"];
    let mut list_cmd = cargo_command("cargo");
    let listed = list_cmd
        .args(list_args)
        .current_dir(root)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output();
    match listed {
        Ok(out) if out.status.success() => {
            let all = parse_listed_tests(&String::from_utf8_lossy(&out.stdout));
            if all.is_empty() {
                let msg = format!("xtask: {}: --list returned no tests for {package}::{target}", suite.name);
                eprintln!("{msg}");
                writeln!(log.lock().unwrap(), "{msg}").unwrap();
                if failed_command.is_none() {
                    *failed_command = Some(format!("cargo {}", list_args.join(" ")));
                }
            } else {
                let picked = shard.pick(all);
                println!("xtask: {}: shard {}/{} ({} tests)", suite.name, shard.index, shard.total, picked.len());
                if !picked.is_empty() {
                    let mut cmd: Vec<&str> = vec!["cargo", "test", "-p", package, "--test", target, "--", "--exact"];
                    cmd.extend(picked.iter().map(String::as_str));
                    let summary =
                        format!("cargo test -p {package} --test {target} -- --exact <{} tests>", picked.len());
                    println!("xtask: {}: {summary}", suite.name);
                    writeln!(log.lock().unwrap(), "$ {summary}").unwrap();
                    if !tee(root, &cmd, env, log, prefix) && failed_command.is_none() {
                        *failed_command = Some(summary);
                    }
                }
            }
        }
        Ok(out) => {
            let msg = format!("xtask: {}: listing tests failed ({})", suite.name, out.status);
            eprintln!("{msg}");
            writeln!(log.lock().unwrap(), "{msg}").unwrap();
            if failed_command.is_none() {
                *failed_command = Some(format!("cargo {}", list_args.join(" ")));
            }
        }
        Err(e) => {
            let msg = format!("xtask: can't run cargo: {e}");
            eprintln!("{msg}");
            writeln!(log.lock().unwrap(), "{msg}").unwrap();
            if failed_command.is_none() {
                *failed_command = Some(format!("cargo {}", list_args.join(" ")));
            }
        }
    }
}

/// Clears Cargo's per-package variables (`CARGO_MANIFEST_*`, `CARGO_PKG_*`, etc.) that `cargo run
/// --package xtask` sets for `xtask` itself; otherwise child `cargo` commands inherit them and
/// invalidate build-script fingerprints (such as `ring`'s) on every run.
fn cargo_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    for (key, _) in std::env::vars_os() {
        let key_str = key.to_string_lossy();
        if key_str.starts_with("CARGO_MANIFEST_")
            || key_str.starts_with("CARGO_PKG_")
            || matches!(
                key_str.as_ref(),
                "CARGO_BIN_NAME" | "CARGO_CRATE_NAME" | "CARGO_PRIMARY_PACKAGE" | "CARGO_TARGET_TMPDIR"
            )
        {
            cmd.env_remove(&key);
        }
    }
    cmd
}

/// Runs one command in `root`, with `env` added to its environment, copying its output to the terminal
/// (each line after `prefix`) and to the log as it comes.
fn tee(root: &Path, command: &[&str], env: &[(&str, &str)], log: &Arc<Mutex<File>>, prefix: &str) -> bool {
    let mut cmd = cargo_command(command[0]);
    let child = cmd
        .args(&command[1..])
        .current_dir(root)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            let message = format!("xtask: can't run {}: {e}", command[0]);
            eprintln!("{message}");
            writeln!(log.lock().unwrap(), "{message}").unwrap();
            return false;
        }
    };
    let out = copy(child.stdout.take().unwrap(), log.clone(), prefix.to_string(), false);
    let err = copy(child.stderr.take().unwrap(), log.clone(), prefix.to_string(), true);
    let status = child.wait().expect("the command ran");
    out.join().unwrap();
    err.join().unwrap();
    writeln!(log.lock().unwrap(), "# exit code {}", status.code().map_or("none".into(), |c| c.to_string())).unwrap();
    status.success()
}

/// Copies `from` to the terminal and the log, line by line, until it ends. A line that isn't UTF-8, such
/// as a Windows tool's message in the console's code page, is copied as best it reads: the pipe is read
/// to its end whatever comes, or the command would block on a full pipe.
fn copy(
    from: impl Read + Send + 'static,
    log: Arc<Mutex<File>>,
    prefix: String,
    to_stderr: bool,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut bytes = Vec::new();
        while from.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&bytes);
            let line = text.trim_end_matches(['\n', '\r']);
            if to_stderr {
                eprintln!("{prefix}{line}");
            } else {
                println!("{prefix}{line}");
            }
            let _ = writeln!(log.lock().unwrap(), "{line}");
            bytes.clear();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_by(names: &[&str], full: bool) -> Vec<&'static str> {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let names: Vec<&String> = names.iter().collect();
        SUITES.iter().filter(|s| runs(s, &names, full)).map(|s| s.name).collect()
    }

    #[test]
    fn the_pi_and_openwrt_suites_run_only_when_named() {
        assert_eq!(run_by(&[], false), ["lint", "rust", "web"]);
        assert_eq!(run_by(&[], true), ["lint", "rust", "web", "behaviour", "e2e"]);
        assert_eq!(run_by(&["pi"], false), ["pi"]);
        assert_eq!(run_by(&["openwrt"], false), ["openwrt"]);
        assert_eq!(run_by(&["lint", "pi"], false), ["lint", "pi"]);
    }

    #[cfg(unix)]
    #[test]
    fn heavy_runs_share_the_lock_and_the_one_that_runs_alone_has_it_to_itself() {
        let dir = std::env::temp_dir().join(format!("xtask-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("heavy.lock");
        let now = Duration::ZERO;

        let behaviour = lock(&path, false, "behaviour", now).unwrap();
        let e2e = lock(&path, false, "e2e", now).unwrap();
        assert!(lock(&path, true, "pi", now).unwrap_err().starts_with("other heavy test runs held"));
        drop((behaviour, e2e));
        let pi = lock(&path, true, "pi", now).unwrap();
        assert!(lock(&path, false, "behaviour", now).unwrap_err().starts_with("the Pi smoke suite held"));
        assert!(lock(&path, true, "pi", now).is_err());
        drop(pi);
        assert!(lock(&path, false, "behaviour", now).is_ok());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn shards_parse_and_partition_tests_completely_without_overlap() {
        assert_eq!(Shard::parse("1/3"), Ok(Shard { index: 1, total: 3 }));
        assert_eq!(Shard::parse("3/3"), Ok(Shard { index: 3, total: 3 }));
        assert!(Shard::parse("0/3").is_err());
        assert!(Shard::parse("4/3").is_err());
        assert!(Shard::parse("1/0").is_err());
        assert!(Shard::parse("abc").is_err());

        let listed =
            parse_listed_tests("b::two: test\na::one: test\nc::three: test\nd::four: test\nsummary: 4 tests\n");
        assert_eq!(listed, ["b::two", "a::one", "c::three", "d::four"]);

        let mut combined = Vec::new();
        for i in 1..=3 {
            let shard = Shard { index: i, total: 3 };
            combined.extend(shard.pick(listed.clone()));
        }
        combined.sort();
        let mut expected = listed;
        expected.sort();
        assert_eq!(combined, expected);
    }

    #[test]
    fn core_non_api_tests_discovers_every_integration_target_except_api() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let targets = core_non_api_tests(root).unwrap();
        assert!(targets.contains(&"hal_socket".to_owned()), "{targets:?}");
        assert!(targets.contains(&"process".to_owned()), "{targets:?}");
        assert!(targets.contains(&"web".to_owned()), "{targets:?}");
        assert!(!targets.contains(&"api".to_owned()), "{targets:?}");
    }
}
