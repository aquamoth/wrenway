//! The example plugin: it says hello, and how many times it has started, which it keeps in its state
//! directory. It has a setting of each kind (`plugin.json`). Tests install it, and a new plugin is
//! copied from it.
//!
//! Two files beside the program let a test pack another version of it without building another
//! program:
//!
//! - `version`: the version it says it is, in place of the one it was built at;
//! - `misbehave`: how it is broken, `crash` (it stops as it starts), `hang` (it takes calls and answers
//!   none) or `flood` (it answers without end).

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Mutex,
};

use tokio::io::AsyncWriteExt;
use wrenway_plugin::{Configuration, Info, Plugin, Status, Step, async_trait};

const ID: &str = "example";

struct Example {
    version: String,
    /// How many times it has started, this one included.
    starts: u64,
    hangs: bool,
    configuration: Mutex<Configuration>,
}

#[async_trait]
impl Plugin for Example {
    fn info(&self) -> Info {
        Info { id: ID.into(), version: self.version.clone() }
    }

    async fn configure(&self, configuration: Configuration) -> Result<(), String> {
        if self.hangs {
            std::future::pending::<()>().await;
        }
        *self.configuration.lock().expect("the configuration's lock") = configuration;
        Ok(())
    }

    async fn status(&self) -> Status {
        let configuration = self.configuration.lock().expect("the configuration's lock").clone();
        if configuration.switch("sign_in") {
            let greets = match configuration.groups("groups").is_empty() {
                true => Step::to_do("Choose who to greet", ["Tap the access groups under Greets, below."]),
                false => Step::done("Those chosen are greeted").with_link("See it", "https://example.com/greeted"),
            };
            let sign_in = Step::to_do("Sign in at example.com", ["Use any account.", "Press Continue."]);
            return Status::attention("Waiting for you to sign in")
                .with_link("Sign in", "https://example.com/sign-in")
                .with_steps(vec![greets, sign_in]);
        }
        let greeted: Vec<&str> = configuration.groups("groups").iter().map(|g| g.name.as_str()).collect();
        let greeted = match greeted.split_last() {
            None => String::new(),
            Some((one, [])) => format!(", {one}"),
            Some((last, others)) => format!(", {} and {last}", others.join(", ")),
        };
        let (greeting, ending) = (configuration.text("greeting"), configuration.text("ending"));
        let times = if self.starts == 1 { "once".into() } else { format!("{} times", self.starts) };
        Status::well(format!("{greeting}{greeted}{ending} Started {times}."))
    }
}

/// One more than the file `starts` in `state` says, which then says so.
fn count_start(state: &Path) -> std::io::Result<u64> {
    let file = state.join("starts");
    let before = match std::fs::read_to_string(&file) {
        Ok(text) => text.trim().parse().unwrap_or(0),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e),
    };
    // Written beside it and renamed, so that a power cut leaves the one or the other.
    let new = state.join("starts.new");
    std::fs::write(&new, format!("{}\n", before + 1))?;
    std::fs::rename(&new, &file)?;
    Ok(before + 1)
}

/// Answers every connection without end, and without the byte that ends an answer.
async fn flood() -> ExitCode {
    let listener = match wrenway_plugin::listen().await {
        Ok(listener) => listener,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::FAILURE;
        }
    };
    let water = vec![b'x'; 64 * 1024];
    while let Ok(mut stream) = listener.accept_stream().await {
        while stream.write_all(&water).await.is_ok() {}
    }
    ExitCode::FAILURE
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    // The plugin's own folder: its root on the router, and wherever the program is in development.
    let folder = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or("/".into());
    let beside = |name: &str| std::fs::read_to_string(folder.join(name)).ok().map(|text| text.trim().to_owned());
    let misbehave = beside("misbehave");

    let starts = match std::env::var_os("STATE_DIRECTORY") {
        Some(state) => count_start(Path::new(&state)).unwrap_or_else(|e| {
            eprintln!("can't count this start: {e}");
            1
        }),
        // Started by hand: nowhere to keep anything.
        None => 1,
    };
    match misbehave.as_deref() {
        Some("crash") => {
            eprintln!("crashing, as the file misbehave says");
            return ExitCode::FAILURE;
        }
        Some("flood") => return flood().await,
        _ => {}
    }
    wrenway_plugin::run(Example {
        version: beside("version").unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()),
        starts,
        hangs: misbehave.as_deref() == Some("hang"),
        configuration: Mutex::default(),
    })
    .await
}
