//! How the example plugin's program behaves.

use std::{fmt, future::pending, str::FromStr, sync::Mutex};

use wrenway_plugin::{Configuration, Info, Plugin, Status, Step, async_trait};
use wrenway_plugin_family_filter_hagezi::FamilyFilter;

/// How a version of the example plugin behaves: what its file `plugin` says, in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    /// As `plugins/example` does: it greets, and says how many times it has started.
    Works,
    /// It stops as soon as it starts, each time.
    Stops,
    /// It takes calls, and answers none.
    Hangs,
    /// It answers with whatever might harm the page that shows it.
    Hostile,
    /// The family filter as a later version might be: its lists are at other addresses ([`elsewhere`]). The
    /// example works.
    Elsewhere,
}

impl Program {
    const ALL: [(Program, &str); 5] = [
        (Program::Works, "works"),
        (Program::Stops, "stops"),
        (Program::Hangs, "hangs"),
        (Program::Hostile, "hostile"),
        (Program::Elsewhere, "elsewhere"),
    ];
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = Self::ALL.iter().find(|(program, _)| program == self).map(|(_, name)| *name);
        f.write_str(name.expect("every program has a name"))
    }
}

impl FromStr for Program {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let found = Self::ALL.iter().find(|(_, name)| *name == s.trim());
        let names = Self::ALL.map(|(_, name)| name).join(", ");
        found.map(|(program, _)| *program).ok_or_else(|| format!("a plugin's program is one of {names}"))
    }
}

/// Where the list at `address` is for [`Program::Elsewhere`].
pub fn elsewhere(address: &str) -> String {
    address.replacen("https://", "https://lists.example.com/", 1)
}

/// The family filter with its lists [`elsewhere`].
pub(super) struct FilterElsewhere(pub FamilyFilter);

#[async_trait]
impl Plugin for FilterElsewhere {
    fn info(&self) -> Info {
        self.0.info()
    }

    async fn configure(&self, configuration: Configuration) -> Result<(), String> {
        self.0.configure(configuration).await
    }

    async fn status(&self) -> Status {
        let mut status = self.0.status().await;
        let lists = status.filter.iter_mut().flat_map(|filter| &mut filter.lists);
        lists.flat_map(|list| &mut list.urls).for_each(|url| *url = elsewhere(url));
        status
    }
}

/// The example plugin, running.
pub(super) struct Running {
    pub info: Info,
    pub program: Program,
    /// How many times it has started since its data was erased, this one included.
    pub starts: u32,
    pub configuration: Mutex<Configuration>,
}

#[async_trait]
impl Plugin for Running {
    fn info(&self) -> Info {
        self.info.clone()
    }

    async fn configure(&self, configuration: Configuration) -> Result<(), String> {
        if self.program == Program::Hangs {
            pending::<()>().await;
        }
        *self.configuration.lock().expect("the configuration's lock") = configuration;
        Ok(())
    }

    /// What `plugins/example` says, unless it is hostile.
    async fn status(&self) -> Status {
        if self.program == Program::Hostile {
            let text = format!("<img src=x onerror=alert(1)>\u{202e}\u{1b}[31m\n{}", "z".repeat(5000));
            return Status::problem(text).with_link("Click\u{0}", "javascript:alert(1)");
        }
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
        let greeted = if greeted.is_empty() { String::new() } else { format!(", {}", greeted.join(" and ")) };
        let (greeting, ending) = (configuration.text("greeting"), configuration.text("ending"));
        let times = if self.starts == 1 { "once".into() } else { format!("{} times", self.starts) };
        Status::well(format!("{greeting}{greeted}{ending} Started {times}."))
    }
}
