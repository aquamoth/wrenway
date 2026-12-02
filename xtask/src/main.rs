//! `cargo xtask`: the project's own task runner, in Rust so that it runs wherever cargo does.
//!
//! `cargo xtask test [--full] [SUITE ...]` runs the test suites, in the order lint, rust, behaviour
//! (on Linux only), web, e2e: the quick ones (lint, rust, web) when none is named, every one with
//! `--full`, which a branch passes before it is merged into `development`, or the ones named.
//! Each suite's output goes to the terminal
//! and to `test-results/<suite>.log`, and `test-results/summary.json` says which passed. It exits 0
//! only when every suite passed.
//!
//! `cargo xtask image [--debug]` builds the alpha's image (see `image.rs`).
//!
//! `cargo xtask lab up [--debug]`, `lab desktop`, `lab screen`, `lab down`, `lab cable <port>
//! up|down`, `lab isp <port>` and `lab reset [--debug]` run the hands-on lab (see `lab.rs`).

mod image;
#[cfg(unix)]
mod lab;
mod layout;

use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};

struct Suite {
    name: &'static str,
    about: &'static str,
    commands: &'static [&'static [&'static str]],
    /// Whether it runs on this platform. One that doesn't is neither run nor named here.
    here: bool,
    /// Whether the quick run (`cargo xtask test` with no suite named) leaves it out: it takes
    /// minutes, so it runs with `--full`, before a branch is merged, or when named.
    heavy: bool,
}

const PNPM: &str = if cfg!(windows) { "pnpm.cmd" } else { "pnpm" };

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
    },
    Suite {
        name: "rust",
        about: "every Rust test but the behaviour suite: unit tests with the mock HAL, store tests, API tests",
        commands: &[&["cargo", "test", "--workspace", "--exclude", "wrenway-behaviour"]],
        here: true,
        heavy: false,
    },
    Suite {
        name: "behaviour",
        about: "the Debian HAL in rootless podman containers, played by the core over its socket",
        commands: &[&["cargo", "test", "-p", "wrenway-behaviour"]],
        here: cfg!(target_os = "linux"),
        heavy: true,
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
            &[PNPM, "--dir", "web", "build"],
        ],
        here: true,
        heavy: false,
    },
    Suite {
        name: "e2e",
        about: "Playwright at phone width against the real core on the hardware simulator",
        commands: &[&[PNPM, "--dir", "web", "test:e2e"]],
        here: true,
        heavy: true,
    },
];

/// The suites that run on this platform, in their order.
fn here() -> impl Iterator<Item = &'static Suite> {
    SUITES.iter().filter(|s| s.here)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("test") => test(&args[1..]),
        Some("image") => image::run(&args[1..]),
        #[cfg(unix)]
        Some("lab") => lab::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: cargo xtask test [--full] [SUITE ...]\n       cargo xtask image [--debug]\n       cargo xtask lab up [--debug] | desktop | screen | down | cable 1|2 up|down | isp 1|2 | reset [--debug]\n\nsuites, run in this order (the quick ones when none is named, every one with --full):"
            );
            for s in here() {
                let heavy = if s.heavy { " (--full)" } else { "" };
                eprintln!("  {:<9} {}{heavy}", s.name, s.about);
            }
            ExitCode::from(2)
        }
    }
}

fn test(args: &[String]) -> ExitCode {
    let full = args.iter().any(|a| a == "--full");
    let names: Vec<&String> = args.iter().filter(|a| *a != "--full").collect();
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf();
    let results = root.join("test-results");
    std::fs::create_dir_all(&results).expect("test-results/ can be made");

    let chosen: Vec<&Suite> = here()
        .filter(|s| match names.is_empty() {
            true => full || !s.heavy,
            false => names.iter().any(|n| *n == s.name),
        })
        .collect();
    let mut summary = Vec::new();
    let mut all_passed = true;
    for suite in chosen {
        let log_path = results.join(format!("{}.log", suite.name));
        let started = Instant::now();
        let failed_command = run_suite(&root, suite, &log_path);
        let passed = failed_command.is_none();
        all_passed &= passed;
        println!("xtask: {} {}", suite.name, if passed { "passed" } else { "FAILED" });
        summary.push(serde_json::json!({
            "suite": suite.name,
            "passed": passed,
            "failed_command": failed_command,
            "seconds": (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
            "log": format!("test-results/{}.log", suite.name),
        }));
    }
    let summary = serde_json::json!({ "passed": all_passed, "suites": summary });
    let text = serde_json::to_string_pretty(&summary).expect("JSON") + "\n";
    std::fs::write(results.join("summary.json"), &text).expect("test-results/summary.json can be written");
    println!("xtask: results in test-results/ (summary.json, <suite>.log, behaviour/, e2e/)");
    if all_passed { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Runs a suite's commands, every one even after a failure. Gives the first failing command.
fn run_suite(root: &Path, suite: &Suite, log_path: &PathBuf) -> Option<String> {
    let log = Arc::new(Mutex::new(File::create(log_path).expect("the log can be created")));
    let mut first_failure = None;
    for command in suite.commands {
        let line = command.join(" ");
        println!("xtask: {}: {line}", suite.name);
        writeln!(log.lock().unwrap(), "$ {line}").unwrap();
        let ok = tee(root, command, &log);
        if !ok && first_failure.is_none() {
            first_failure = Some(line);
        }
    }
    first_failure
}

/// Runs one command in `root`, copying its output to the terminal and to the log as it comes.
fn tee(root: &Path, command: &[&str], log: &Arc<Mutex<File>>) -> bool {
    let child = Command::new(command[0])
        .args(&command[1..])
        .current_dir(root)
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
    let out = copy(child.stdout.take().unwrap(), log.clone(), false);
    let err = copy(child.stderr.take().unwrap(), log.clone(), true);
    let status = child.wait().expect("the command ran");
    out.join().unwrap();
    err.join().unwrap();
    writeln!(log.lock().unwrap(), "# exit code {}", status.code().map_or("none".into(), |c| c.to_string())).unwrap();
    status.success()
}

/// Copies `from` to the terminal and the log, line by line, until it ends. A line that isn't UTF-8, such
/// as a Windows tool's message in the console's code page, is copied as best it reads: the pipe is read
/// to its end whatever comes, or the command would block on a full pipe.
fn copy(from: impl Read + Send + 'static, log: Arc<Mutex<File>>, to_stderr: bool) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut bytes = Vec::new();
        while from.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&bytes);
            let line = text.trim_end_matches(['\n', '\r']);
            if to_stderr {
                eprintln!("{line}");
            } else {
                println!("{line}");
            }
            let _ = writeln!(log.lock().unwrap(), "{line}");
            bytes.clear();
        }
    })
}
