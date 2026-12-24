//! What the owner wants of tailscaled, as its preferences, and what tailscaled says of itself, as the
//! owner reads it. Decisions alone: the calls are [`crate::keeper`]'s.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use wrenway_plugin::{Configuration, Group, MOST_TEXT, Status, Step};

use crate::daemon::TUNNEL;

/// The router's name in the tailnet, which Tailscale makes `wrenway-1` when there is one already.
const NAME: &str = "wrenway";

/// The routes that make it an exit node: all of the internet.
const INTERNET: [&str; 2] = ["0.0.0.0/0", "::/0"];

/// Tailscale's admin console, at the list of machines. A machine's own page is under it, by its IPv4 address
/// there, as Tailscale's own web client links to it (`client/web` in its source).
const ADMIN_CONSOLE: &str = "https://login.tailscale.com/admin/machines";

/// Its page with the rules of the owner's network.
const ACCESS_RULES: &str = "https://login.tailscale.com/admin/acls/file";

/// The most characters of the subnets to approve that are named one by one: a line has more than them.
const MOST_NAMED: usize = MOST_TEXT - 24;

/// How long to wait for a link before asking again.
const LINK_COMES_WITHIN: Duration = Duration::from_secs(60);

/// How often to ask while there is a link. tailscaled keeps the one it has until it is about to be too old.
const LINK_ASKED_EVERY: Duration = Duration::from_secs(3600);

/// How long before the sign-in ends the owner is told. Once it has ended nobody gets in from outside, not
/// even to sign in again.
const TOLD_BEFORE_THE_END: SignedDuration = SignedDuration::from_hours(14 * 24);

/// How long it may take to reach Tailscale before that is a problem.
const REACHED_WITHIN: Duration = Duration::from_secs(30);

/// What the owner chose.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wanted {
    /// The access groups to reach from outside.
    groups: Vec<Group>,
    /// Whether the owner's devices may use home's internet.
    exit_node: bool,
}

impl Wanted {
    pub fn of(configuration: &Configuration) -> Self {
        Wanted { groups: configuration.groups("groups").to_vec(), exit_node: configuration.switch("exit_node") }
    }

    /// The subnets of the access groups to reach, each once.
    fn subnets(&self) -> BTreeSet<&str> {
        self.groups.iter().flat_map(|group| &group.subnets).map(String::as_str).collect()
    }

    /// Whether a subnet to reach isn't sent here.
    pub fn waits_for_a_subnet(&self, seen: &Seen) -> bool {
        seen.is_connected() && self.subnets().iter().any(|subnet| !seen.is_sent(subnet))
    }

    /// tailscaled's preferences that this plugin decides.
    fn prefs(&self) -> Map<String, Value> {
        let internet = INTERNET.into_iter().filter(|_| self.exit_node);
        let routes: Vec<&str> = self.subnets().into_iter().chain(internet).collect();
        let prefs = json!({
            "WantRunning": true,
            "Hostname": NAME,
            "AdvertiseRoutes": routes,
            // The router itself is reached whatever is chosen, for the owner to manage it from afar.
            "ShieldsUp": false,
            // The box's own names and routes stay its own.
            "CorpDNS": false,
            "RouteAll": false,
            // A new version comes as a new version of the plugin.
            "AutoUpdate": { "Check": false, "Apply": false },
        });
        prefs.as_object().cloned().unwrap_or_default()
    }

    /// The next change towards what is wanted from `now`, tailscaled's preferences; none when they are.
    /// It is started last, so that it never runs with what the owner no longer wants.
    pub fn change(&self, now: &Value) -> Option<Value> {
        let mut change = Map::new();
        for (name, wanted) in self.prefs() {
            let same = match name.as_str() {
                "AdvertiseRoutes" => routes(&now[&name]) == routes(&wanted),
                _ => now[&name] == wanted,
            };
            if !same {
                // Each preference it changes is named by one more of its name and `Set`.
                let set = if wanted.is_object() { json!({ "CheckSet": true, "ApplySet": true }) } else { json!(true) };
                change.insert(format!("{name}Set"), set);
                change.insert(name, wanted);
            }
        }
        if change.keys().any(|name| !name.starts_with("WantRunning")) {
            change.retain(|name, _| !name.starts_with("WantRunning"));
        }
        (!change.is_empty()).then_some(Value::Object(change))
    }
}

/// A list of routes, which is null when empty, in no order.
fn routes(list: &Value) -> BTreeSet<&str> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// What tailscaled says of itself (`ipnstate.Status`): what of it is used here. What it always says must
/// be there, so that a version that says it otherwise is found out.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Seen {
    /// `NeedsLogin`, `NeedsMachineAuth`, `Starting`, `Running` or `Stopped`; `NoState` at first.
    #[serde(rename = "BackendState")]
    state: String,
    /// Where to sign in, once it was asked for; empty before.
    #[serde(rename = "AuthURL")]
    sign_in: String,
    /// Whether it signed in once.
    #[serde(rename = "HaveNodeKey", default)]
    has_signed_in: bool,
    #[serde(rename = "Self")]
    own: Option<Own>,
    /// The owner's network; none before it is signed in.
    #[serde(rename = "CurrentTailnet", default)]
    tailnet: Option<Tailnet>,
    /// What tailscaled finds wrong, in words.
    #[serde(rename = "Health")]
    troubles: Option<Vec<String>>,
    /// The owner's other machines, where they were asked for.
    #[serde(skip)]
    pub others: Others,
}

/// What it says of this machine.
#[derive(Debug, Clone, Default, Deserialize)]
struct Own {
    /// Whether Tailscale's service is reached.
    #[serde(rename = "Online")]
    online: bool,
    /// Its own addresses, and the routes Tailscale sends here. One that isn't approved isn't among them,
    /// and nor may be one that is approved while another machine serves it.
    #[serde(rename = "AllowedIPs")]
    sent: Option<BTreeSet<String>>,
    /// Where the owner's devices may find it: each of the router's own addresses with the port its tunnels
    /// use, and what the internet sees of it.
    #[serde(rename = "Addrs", default)]
    endpoints: Option<Vec<SocketAddr>>,
    /// Its name in the owner's network, in full: `wrenway.example.ts.net.`
    #[serde(rename = "DNSName", default)]
    name: String,
    /// Its own addresses there, the IPv4 one first.
    #[serde(rename = "TailscaleIPs")]
    addresses: Option<Vec<String>>,
    /// When its sign-in ends; none when it doesn't.
    #[serde(rename = "KeyExpiry")]
    ends: Option<Timestamp>,
}

/// What it says of the owner's network.
#[derive(Debug, Clone, Default, Deserialize)]
struct Tailnet {
    /// Its name, which for one person's own is the account's, such as an email address.
    #[serde(rename = "Name", default)]
    name: String,
    /// Whether the machines there find each other by name.
    #[serde(rename = "MagicDNSEnabled", default)]
    has_names: bool,
}

/// What tailscaled says of the other machines in the owner's network.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Others {
    #[serde(rename = "Peer")]
    machines: Option<BTreeMap<String, Machine>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Machine {
    /// The subnets Tailscale sends there now.
    #[serde(rename = "PrimaryRoutes")]
    serves: Option<BTreeSet<String>>,
}

impl Seen {
    /// Whether it is signed in, and Tailscale is reached.
    fn is_connected(&self) -> bool {
        self.state == "Running" && self.own.as_ref().is_some_and(|own| own.online)
    }

    /// Whether the owner's network has Tailscale's tailnet lock on, and nobody signed this machine for it.
    fn is_locked_out(&self) -> bool {
        self.troubles.iter().flatten().any(|text| text.contains("locked out"))
    }

    /// Whether Tailscale sends `route` here.
    fn is_sent(&self, route: &str) -> bool {
        self.own.iter().flat_map(|own| &own.sent).any(|sent| sent.contains(route))
    }

    /// Whether its tunnels use [`TUNNEL`], the port the firewall goes by; none while that isn't known.
    /// tailscaled takes any where the owner's network has `randomizeClientPort` on. A device at home would
    /// then get the internet through the router whether its group may have it or not. What the internet sees
    /// may be another port all the same, so the addresses at home tell.
    pub fn keeps_its_port(&self) -> Option<bool> {
        let at_home = |address: &&SocketAddr| matches!(address.ip(), IpAddr::V4(ip) if ip.is_private());
        let endpoints = self.own.iter().flat_map(|own| &own.endpoints).flatten();
        let mut kept = endpoints.filter(at_home).map(|address| address.port() == TUNNEL).peekable();
        kept.peek()?;
        Some(kept.all(|kept| kept))
    }

    /// The router's name in the owner's network.
    fn name(&self) -> &str {
        let name = self.own.as_ref().and_then(|own| own.name.split('.').next());
        name.filter(|name| !name.is_empty()).unwrap_or(NAME)
    }

    /// Where the owner's devices open the router: its name there, or its address where names are off.
    fn address(&self) -> Option<&str> {
        let own = self.own.as_ref()?;
        let has_names = !own.name.is_empty() && self.tailnet.as_ref().is_some_and(|tailnet| tailnet.has_names);
        if has_names { Some(self.name()) } else { own.addresses.iter().flatten().next().map(String::as_str) }
    }

    /// The router's own page in Tailscale's admin console, or the list of machines while its address there
    /// isn't known.
    fn page(&self) -> String {
        let addresses = self.own.iter().flat_map(|own| &own.addresses).flatten();
        match addresses.filter_map(|address| address.parse::<Ipv4Addr>().ok()).next() {
            Some(address) => format!("{ADMIN_CONSOLE}/{address}"),
            None => ADMIN_CONSOLE.into(),
        }
    }

    /// Whether Tailscale sends `subnet` to another machine.
    fn is_sent_elsewhere(&self, subnet: &str) -> bool {
        let machines = self.others.machines.iter().flat_map(BTreeMap::values);
        machines.flat_map(|machine| &machine.serves).any(|serves| serves.contains(subnet))
    }
}

/// What is remembered from look to look.
#[derive(Debug, Default)]
pub struct Watch {
    /// When a link was last asked for.
    asked: Option<Instant>,
    /// Since when Tailscale isn't reached.
    unreached: Option<Instant>,
    /// Whether its tunnels were seen to use the port the firewall goes by ([`Seen::keeps_its_port`]).
    keeps_its_port: bool,
}

impl Watch {
    /// What to offer of what the owner chose: home's internet only while the firewall can tell who at
    /// home takes it.
    pub fn offered(&self, wanted: &Wanted) -> Wanted {
        Wanted { exit_node: wanted.exit_node && self.keeps_its_port, ..wanted.clone() }
    }

    /// Whether tailscaled is to be asked for a link to sign in with. It knows itself when the one it has is
    /// too old, so it is asked now and then while there is one too.
    pub fn asks_for_a_link(&mut self, seen: &Seen, now: Instant) -> bool {
        if seen.state != "NeedsLogin" {
            self.asked = None;
            return false;
        }
        let every = if seen.sign_in.is_empty() { LINK_COMES_WITHIN } else { LINK_ASKED_EVERY };
        let asks = self.asked.is_none_or(|asked| now.duration_since(asked) >= every);
        if asks {
            self.asked = Some(now);
        }
        asks
    }

    /// How it is, for the owner, who chose `wanted`, at `now`, which the box's clock calls `clock`.
    pub fn status(&mut self, seen: &Seen, wanted: &Wanted, now: Instant, clock: Timestamp) -> Status {
        self.summary(seen, wanted, now, clock).with_steps(steps(seen, wanted))
    }

    /// The same without its steps.
    fn summary(&mut self, seen: &Seen, wanted: &Wanted, now: Instant, clock: Timestamp) -> Status {
        self.keeps_its_port = seen.keeps_its_port() == Some(true);
        if let Some(status) = settled(seen, wanted, clock) {
            self.unreached = None;
            return status;
        }
        let since = *self.unreached.get_or_insert(now);
        if now.duration_since(since) < REACHED_WITHIN {
            Status::well("Connecting")
        } else {
            Status::problem("Can't reach Tailscale")
        }
    }
}

/// What of the wanted isn't there yet, once it is signed in and Tailscale is reached.
struct Missing<'a> {
    /// The subnets that wait for the owner to approve them.
    subnets: Vec<&'a str>,
    /// Those that another machine serves.
    elsewhere: Vec<&'a str>,
    /// Whether home's internet waits for the owner to approve it.
    internet: bool,
    /// Whether the tunnels keep their port, where home's internet is wanted; none while that isn't known.
    port: Option<bool>,
}

impl<'a> Missing<'a> {
    fn of(seen: &Seen, wanted: &'a Wanted) -> Self {
        let missing = wanted.subnets().into_iter().filter(|subnet| !seen.is_sent(subnet));
        let (elsewhere, subnets) = missing.partition(|subnet| seen.is_sent_elsewhere(subnet));
        let port = if wanted.exit_node { seen.keeps_its_port() } else { Some(true) };
        let internet = wanted.exit_node && port == Some(true) && INTERNET.iter().any(|route| !seen.is_sent(route));
        Missing { subnets, elsewhere, internet, port }
    }

    /// What there is to approve, as the owner finds it at Tailscale; none when there is nothing.
    fn to_approve(&self) -> Option<String> {
        let exit_node = self.internet.then_some("the exit node");
        let named = in_words(self.subnets.iter().copied().chain(exit_node))?;
        let short = Some(named).filter(|named| named.len() <= MOST_NAMED);
        short.or_else(|| in_words(["all of its subnets"].into_iter().chain(exit_node)))
    }
}

/// `items` as they are listed in a sentence; none when there are none.
fn in_words<'a>(items: impl Iterator<Item = &'a str>) -> Option<String> {
    let items: Vec<&str> = items.collect();
    let (last, others) = items.split_last()?;
    Some(if others.is_empty() { last.to_string() } else { format!("{} and {last}", others.join(", ")) })
}

/// How the owner approves `what`, on the router's page in Tailscale's admin console.
fn approving(seen: &Seen, what: &str) -> [String; 2] {
    [format!("On the page of {}, press Edit route settings.", seen.name()), format!("Tick {what}, and save.")]
}

/// The steps from signing in to reaching home, each done or to do. While Tailscale isn't reached, what is
/// done says no more than that, for nothing at home can be reached then.
fn steps(seen: &Seen, wanted: &Wanted) -> Vec<Step> {
    let connected = seen.is_connected();
    let missing = Missing::of(seen, wanted);
    let how = missing.to_approve().filter(|_| connected).map(|what| approving(seen, &what));
    let approve = |text: String| Step::to_do(text, how.iter().flatten());

    let sign_in = "Sign in";
    let mut steps = vec![match seen.address().filter(|_| connected) {
        _ if seen.state == "NeedsLogin" || !seen.has_signed_in => {
            Step::to_do(sign_in, ["Use the account your own devices use."])
        }
        Some(address) => Step::done("The router can be reached from outside").with_link("Try it", web(address)),
        None => Step::done(sign_in),
    }];
    if seen.state == "NeedsMachineAuth" {
        steps.push(Step::to_do("Approve the router in Tailscale", [format!("Press Approve, in the menu of {NAME}.")]));
    }
    if connected && seen.is_locked_out() {
        steps.push(Step::to_do("Sign the router for the tailnet lock", ["Sign it from a device that may."]));
    }

    let choose = "Choose what to reach from outside";
    let has_chosen = !wanted.groups.is_empty() || wanted.exit_node;
    steps.push(if has_chosen { Step::done(choose) } else { Step::to_do(choose, ["Tap the access groups, below."]) });
    if !has_chosen {
        steps.push(Step::to_do("Approve it in Tailscale", [""; 0]));
    }
    for group in &wanted.groups {
        let name = &group.name;
        let is_any = |of: &[&str]| group.subnets.iter().any(|subnet| of.contains(&subnet.as_str()));
        steps.push(if is_any(&missing.subnets) {
            approve(format!("Approve {name} in Tailscale"))
        } else if !connected {
            Step::done(format!("Approve {name} in Tailscale"))
        } else if is_any(&missing.elsewhere) {
            Step::done(format!("{name} is reached through another machine"))
        } else {
            let reached = Step::done(format!("{name} can be reached from outside, by IP address"));
            match group.subnets.first().and_then(|subnet| router_in(subnet)) {
                Some(address) => reached.with_link("Try it", web(address)),
                None => reached,
            }
        });
    }
    if wanted.exit_node {
        steps.push(match missing.port {
            Some(false) => Step::to_do(
                "Turn off randomizeClientPort in Tailscale",
                ["Take randomizeClientPort out of the access rules, and save."],
            ),
            Some(true) if !missing.internet && connected => {
                Step::done(format!("Home's internet can be used: choose {} as exit node", seen.name()))
            }
            Some(true) if !missing.internet => Step::done("Approve home's internet in Tailscale"),
            Some(true) => approve("Approve home's internet in Tailscale".into()),
            None => Step::to_do("Approve home's internet in Tailscale", [""; 0]),
        });
    }
    steps
}

/// The page of the router's web UI at `address`.
fn web(address: impl std::fmt::Display) -> String {
    format!("https://{address}")
}

/// The router's own address in `subnet`, its first ([`Group::subnets`]).
fn router_in(subnet: &str) -> Option<Ipv4Addr> {
    let network: Ipv4Addr = subnet.split('/').next()?.parse().ok()?;
    Some(Ipv4Addr::from(u32::from(network).checked_add(1)?))
}

/// How it is, unless it is on its way to Tailscale.
fn settled(seen: &Seen, wanted: &Wanted, clock: Timestamp) -> Option<Status> {
    match seen.state.as_str() {
        "NeedsLogin" if !seen.sign_in.is_empty() => {
            let text = if seen.has_signed_in { "Signed out" } else { "Not signed in" };
            Some(Status::attention(text).with_link("Sign in", seen.sign_in.as_str()))
        }
        "NeedsMachineAuth" => {
            Some(Status::attention("Approve the router in Tailscale").with_link("Open Tailscale", ADMIN_CONSOLE))
        }
        "Running" if seen.is_connected() => Some(connected(seen, wanted, clock)),
        _ => None,
    }
}

/// How it is once it is signed in and Tailscale is reached: the first thing the owner has to do, if any.
fn connected(seen: &Seen, wanted: &Wanted, clock: Timestamp) -> Status {
    // Done on the router's page at Tailscale.
    let at_tailscale = |text: &str| Status::attention(text).with_link("Open Tailscale", seen.page());
    if seen.is_locked_out() {
        return at_tailscale("Sign the router for the tailnet lock");
    }
    let missing = Missing::of(seen, wanted);
    if let Some(what) = missing.to_approve() {
        return at_tailscale(&format!("Approve {what} in Tailscale"));
    }
    match missing.port {
        Some(true) => {}
        Some(false) => {
            return Status::attention("Turn off randomizeClientPort in Tailscale to use home's internet")
                .with_link("Open Tailscale", ACCESS_RULES);
        }
        None => return Status::well("Connecting"),
    }
    let ends = seen.own.as_ref().and_then(|own| own.ends);
    if let Some(end) = ends.filter(|end| end.duration_since(clock) < TOLD_BEFORE_THE_END) {
        return at_tailscale(&format!("The sign-in ends on {}", end.to_zoned(TimeZone::UTC).strftime("%-d %B")));
    }
    if !missing.elsewhere.is_empty() {
        return Status::well("Connected. Another machine serves the subnets.");
    }
    let is_all = wanted.groups.is_empty() && !wanted.exit_node;
    let named = |name: &str| match seen.address().map(web) {
        Some(address) if is_all => format!("Connected{name}. Only the router can be reached, at {address}"),
        Some(address) => format!("Connected{name}. The router is at {address}"),
        None if is_all => format!("Connected{name}. Only the router can be reached."),
        None => format!("Connected{name}"),
    };
    // Whose network it is: everyone in it reaches the router.
    let tailnet = seen.tailnet.as_ref().map(|tailnet| &tailnet.name).filter(|name| !name.is_empty());
    let whole = tailnet.map(|name| named(&format!(" to {name}")));
    Status::well(whole.filter(|text| text.chars().count() <= MOST_TEXT).unwrap_or_else(|| named("")))
}

#[cfg(test)]
mod tests {
    use wrenway_plugin::{Group, Health};

    use super::*;

    const HOUR: Duration = LINK_ASKED_EVERY;

    fn wanted(subnets: &[&str], exit_node: bool) -> Wanted {
        let group = |subnet: &&str| Group { id: "g".into(), name: "G".into(), subnets: vec![subnet.to_string()] };
        Wanted::of(&Configuration {
            settings: [("exit_node".to_string(), json!(exit_node))].into(),
            groups: [("groups".to_string(), subnets.iter().map(group).collect())].into(),
        })
    }

    fn seen(status: Value) -> Seen {
        serde_json::from_value(status).unwrap()
    }

    /// Signed in and online, with the routes `approved`.
    fn running(approved: &[&str]) -> Seen {
        let own = json!({ "Online": true, "AllowedIPs": approved, "Addrs": ["192.168.1.1:41641"] });
        seen(json!({ "BackendState": "Running", "AuthURL": "", "HaveNodeKey": true, "Self": own, "Health": null }))
    }

    fn waiting_to_sign_in(link: &str) -> Seen {
        seen(json!({ "BackendState": "NeedsLogin", "AuthURL": link, "HaveNodeKey": false, "Self": null }))
    }

    /// What the box's clock says in these tests.
    fn today() -> Timestamp {
        "2026-12-24T18:00:00Z".parse().unwrap()
    }

    /// The steps at once: `✓` before one that is done, and after each what says how, or what its link leads to.
    fn listed(seen: &Seen, wanted: &Wanted) -> Vec<String> {
        let status = Watch::default().status(seen, wanted, Instant::now(), today());
        assert_eq!(status.clone().shown(), status, "the core shows it as it is");
        let step = |step: Step| {
            let mark = if step.done { "✓ " } else { "" };
            let more = step.how.into_iter().chain(step.link.map(|link| link.url));
            let more: Vec<String> = more.map(|more| format!(" | {more}")).collect();
            format!("{mark}{}{}", step.text, more.concat())
        };
        status.steps.into_iter().map(step).collect()
    }

    /// What is shown at once.
    fn shown(seen: &Seen, wanted: &Wanted) -> (Health, String, Option<String>) {
        let status = Watch::default().status(seen, wanted, Instant::now(), today());
        let text = status.text.unwrap();
        assert!(text.chars().count() <= 100, "{text}");
        (status.health, text, status.link.map(|link| link.label))
    }

    #[test]
    fn tailscaled_is_set_to_what_was_chosen_and_always_lets_the_owner_in() {
        for (chosen, routes) in [
            (wanted(&[], false), json!([])),
            (wanted(&["192.0.2.0/24"], false), json!(["192.0.2.0/24"])),
            (wanted(&[], true), json!(["0.0.0.0/0", "::/0"])),
        ] {
            let prefs = json!({
                "WantRunning": true,
                "Hostname": "wrenway",
                "AdvertiseRoutes": routes,
                "ShieldsUp": false,
                "CorpDNS": false,
                "RouteAll": false,
                "AutoUpdate": { "Check": false, "Apply": false },
            });
            assert_eq!(Value::Object(chosen.prefs()), prefs);
        }
    }

    #[test]
    fn only_what_differs_is_changed() {
        let home = wanted(&["198.51.100.0/24", "192.0.2.0/24"], true);
        let mut now = Value::Object(home.prefs());
        now["AdvertiseRoutes"] = json!(["::/0", "198.51.100.0/24", "0.0.0.0/0", "192.0.2.0/24"]);
        now["LoggedOut"] = json!(false);
        assert_eq!(home.change(&now), None, "routes in another order are the same");

        now["CorpDNS"] = json!(true);
        now["AutoUpdate"] = json!({ "Check": true, "Apply": null });
        let change = json!({
            "CorpDNS": false,
            "CorpDNSSet": true,
            "AutoUpdate": { "Check": false, "Apply": false },
            "AutoUpdateSet": { "CheckSet": true, "ApplySet": true },
        });
        assert_eq!(home.change(&now), Some(change.clone()));
        now["WantRunning"] = json!(false);
        assert_eq!(home.change(&now), Some(change), "it isn't started before the rest is as wanted");
        now = Value::Object(home.prefs());
        now["WantRunning"] = json!(false);
        assert_eq!(home.change(&now), Some(json!({ "WantRunning": true, "WantRunningSet": true })));

        // tailscaled says null for no routes.
        let mut now = Value::Object(wanted(&[], false).prefs());
        now["AdvertiseRoutes"] = Value::Null;
        assert_eq!(wanted(&[], false).change(&now), None);
        let change = wanted(&["192.0.2.0/24"], false).change(&now).unwrap();
        assert_eq!(change, json!({ "AdvertiseRoutes": ["192.0.2.0/24"], "AdvertiseRoutesSet": true }));
    }

    #[test]
    fn it_says_what_to_do_until_everything_chosen_is_approved() {
        let attention = |text: &str, link: &str| (Health::Attention, text.to_string(), Some(link.to_string()));
        let approve = |text: &str| attention(text, "Open Tailscale");
        let well = |text: &str| (Health::Well, text.to_string(), None);
        let home = wanted(&["192.0.2.0/24"], false);
        let both = wanted(&["192.0.2.0/24"], true);

        let mut sign_in = waiting_to_sign_in("https://example.com/a/1");
        assert_eq!(shown(&sign_in, &home), attention("Not signed in", "Sign in"));
        sign_in.has_signed_in = true;
        assert_eq!(shown(&sign_in, &home), attention("Signed out", "Sign in"));
        let machine = seen(json!({ "BackendState": "NeedsMachineAuth", "AuthURL": "" }));
        assert_eq!(shown(&machine, &home), approve("Approve the router in Tailscale"));

        let own = "100.64.0.1/32";
        assert_eq!(shown(&running(&[own]), &wanted(&[], false)), well("Connected. Only the router can be reached."));
        assert_eq!(shown(&running(&[own]), &home), approve("Approve 192.0.2.0/24 in Tailscale"));
        assert_eq!(shown(&running(&[own]), &both), approve("Approve 192.0.2.0/24 and the exit node in Tailscale"));
        assert_eq!(shown(&running(&[own, "192.0.2.0/24"]), &both), approve("Approve the exit node in Tailscale"));
        assert_eq!(shown(&running(&[own, "192.0.2.0/24", "0.0.0.0/0", "::/0"]), &both), well("Connected"));

        let mut locked = running(&[own, "192.0.2.0/24"]);
        locked.troubles = Some(vec!["this node is locked out by tailnet lock".into()]);
        assert_eq!(shown(&locked, &home), approve("Sign the router for the tailnet lock"));
    }

    #[test]
    fn the_owner_is_led_from_signing_in_to_reaching_home() {
        let wants = |groups: &[(&str, &str)], exit_node| Wanted {
            groups: groups
                .iter()
                .map(|(name, subnet)| Group {
                    id: name.to_lowercase(),
                    name: name.to_string(),
                    subnets: vec![subnet.to_string()],
                })
                .collect(),
            exit_node,
        };
        let connected = |approved: &[&str]| {
            let mut seen = running(approved);
            let own = seen.own.as_mut().unwrap();
            (own.name, own.addresses) = ("wrenway.example.ts.net.".into(), Some(vec!["100.64.0.1".into()]));
            seen.tailnet = Some(Tailnet { name: "example".into(), has_names: true });
            seen
        };
        let (nothing, home) = (wants(&[], false), wants(&[("Home", "192.0.2.0/24")], false));
        let sign_in = "Sign in | Use the account your own devices use.";
        let choose = "Choose what to reach from outside | Tap the access groups, below.";
        let chosen = "✓ Choose what to reach from outside";
        let router = "✓ The router can be reached from outside | https://wrenway";
        let home_reached = "✓ Home can be reached from outside, by IP address | https://192.0.2.1";
        let press = "On the page of wrenway, press Edit route settings.";

        let new = waiting_to_sign_in("https://example.com/a/1");
        assert_eq!(listed(&new, &nothing), [sign_in, choose, "Approve it in Tailscale"]);
        assert_eq!(listed(&connected(&[]), &nothing), [router, choose, "Approve it in Tailscale"]);
        let approve = format!("Approve Home in Tailscale | {press} | Tick 192.0.2.0/24, and save.");
        assert_eq!(listed(&connected(&[]), &home), [router, chosen, &approve]);
        assert_eq!(listed(&connected(&["192.0.2.0/24"]), &home), [router, chosen, home_reached]);

        // What is chosen later is approved again, and is all ticked at once.
        let all = wants(&[("Home", "192.0.2.0/24"), ("Kids", "198.51.100.0/24")], true);
        let how = format!("{press} | Tick 198.51.100.0/24 and the exit node, and save.");
        assert_eq!(
            listed(&connected(&["192.0.2.0/24"]), &all),
            [
                router,
                chosen,
                home_reached,
                &format!("Approve Kids in Tailscale | {how}"),
                &format!("Approve home's internet in Tailscale | {how}"),
            ]
        );
        let approved = connected(&["192.0.2.0/24", "198.51.100.0/24", "0.0.0.0/0", "::/0"]);
        assert_eq!(listed(&approved, &all)[4], "✓ Home's internet can be used: choose wrenway as exit node");
        let page = Watch::default().status(&connected(&[]), &home, Instant::now(), today()).link.unwrap().url;
        assert_eq!(page, "https://login.tailscale.com/admin/machines/100.64.0.1");

        // While Tailscale isn't reached, nothing is said to be.
        let mut offline = connected(&["192.0.2.0/24"]);
        offline.own.as_mut().unwrap().online = false;
        assert_eq!(listed(&offline, &home), ["✓ Sign in", chosen, "✓ Approve Home in Tailscale"]);
        offline.own.as_mut().unwrap().sent = None;
        assert_eq!(listed(&offline, &home), ["✓ Sign in", chosen, "Approve Home in Tailscale"]);
    }

    #[test]
    fn a_step_is_there_for_all_that_the_owner_is_asked_for() {
        let home = wanted(&["192.0.2.0/24"], false);
        let mut seen = seen(json!({ "BackendState": "NeedsMachineAuth", "AuthURL": "", "HaveNodeKey": true }));
        let machine = "Approve the router in Tailscale | Press Approve, in the menu of wrenway.";
        assert_eq!(listed(&seen, &home)[1], machine);
        seen = running(&["192.0.2.0/24"]);
        seen.troubles = Some(vec!["this node is locked out by tailnet lock".into()]);
        assert_eq!(listed(&seen, &home)[1], "Sign the router for the tailnet lock | Sign it from a device that may.");
        seen = running(&["192.0.2.0/24"]);
        seen.own.as_mut().unwrap().endpoints = Some(vec!["192.168.1.1:50123".parse().unwrap()]);
        let port =
            "Turn off randomizeClientPort in Tailscale | Take randomizeClientPort out of the access rules, and save.";
        assert_eq!(listed(&seen, &wanted(&["192.0.2.0/24"], true))[3], port);

        // So many that a line doesn't hold them.
        let many: Vec<String> = (0..9).map(|n| format!("192.168.{}.0/24", 100 + n)).collect();
        let many = wanted(&many.iter().map(String::as_str).collect::<Vec<_>>(), true);
        assert_eq!(shown(&running(&[]), &many).1, "Approve all of its subnets and the exit node in Tailscale");
        assert!(listed(&running(&[]), &many)[2].ends_with(" | Tick all of its subnets and the exit node, and save."));
    }

    #[test]
    fn homes_internet_is_offered_only_while_the_tunnels_use_the_port_the_firewall_goes_by() {
        let own = "100.64.0.1/32";
        let at = |endpoints: &[&str]| {
            let own = json!({ "Online": true, "AllowedIPs": [own, "192.0.2.0/24"], "Addrs": endpoints });
            seen(json!({ "BackendState": "Running", "AuthURL": "", "Self": own }))
        };
        // The internet sees what a router in front makes of it.
        let kept = at(&["192.168.1.1:41641", "203.0.113.5:1025", "[2001:db8::1]:41641"]);
        let stray = at(&["203.0.113.5:41641", "192.168.1.1:50123", "10.0.0.1:41641"]);
        let unknown = at(&["203.0.113.5:41641"]);
        let (mut watch, both) = (Watch::default(), wanted(&["192.0.2.0/24"], true));
        let groups_alone = wanted(&["192.0.2.0/24"], false);
        assert_eq!(watch.offered(&both), groups_alone, "not before it is known");
        for (seen, says, offered) in [
            (&unknown, "Connecting", &groups_alone),
            (&kept, "Approve the exit node in Tailscale", &both),
            (&stray, "Turn off randomizeClientPort in Tailscale to use home's internet", &groups_alone),
            (&kept, "Approve the exit node in Tailscale", &both),
        ] {
            assert_eq!(watch.status(seen, &both, Instant::now(), today()).text.unwrap(), says);
            assert_eq!(watch.offered(&both), *offered, "{says}");
        }
        assert_eq!(watch.status(&unknown, &groups_alone, Instant::now(), today()).text.unwrap(), "Connected");
    }

    #[test]
    fn it_says_where_the_router_is_once_connected() {
        let mut seen = seen(json!({
            "BackendState": "Running",
            "AuthURL": "",
            "Self": {
                "Online": true,
                "AllowedIPs": ["100.64.0.1/32"],
                "DNSName": "wrenway-1.example.ts.net.",
                "TailscaleIPs": ["100.64.0.1", "2001:db8::1"],
            },
            "CurrentTailnet": { "Name": "example", "MagicDNSSuffix": "example.ts.net", "MagicDNSEnabled": true },
        }));
        let text = |seen: &Seen| shown(seen, &wanted(&[], false)).1;
        assert_eq!(text(&seen), "Connected to example. Only the router can be reached, at https://wrenway-1");
        assert_eq!(shown(&seen, &wanted(&["192.0.2.0/24"], false)).1, "Approve 192.0.2.0/24 in Tailscale");
        seen.tailnet.as_mut().unwrap().name = "a".repeat(60);
        let short = "Connected. Only the router can be reached, at https://wrenway-1";
        assert_eq!(text(&seen), short, "too long for one line");
        seen.tailnet = Some(Tailnet::default());
        assert_eq!(text(&seen), "Connected. Only the router can be reached, at https://100.64.0.1");
        seen.own.as_mut().unwrap().sent = Some(["192.0.2.0/24".to_string()].into());
        assert_eq!(shown(&seen, &wanted(&["192.0.2.0/24"], false)).1, "Connected. The router is at https://100.64.0.1");
    }

    #[test]
    fn the_end_of_the_sign_in_is_told_two_weeks_before_unless_something_waits() {
        let home = wanted(&["192.0.2.0/24"], false);
        let ending = |approved: &[&str], end: &str| {
            let own = json!({ "Online": true, "AllowedIPs": approved, "KeyExpiry": end });
            seen(json!({ "BackendState": "Running", "AuthURL": "", "Self": own }))
        };
        let far = ending(&["192.0.2.0/24"], "2027-01-07T18:00:00Z");
        assert_eq!(shown(&far, &home), (Health::Well, "Connected".into(), None));

        let told = |text: &str| (Health::Attention, text.to_string(), Some("Open Tailscale".to_string()));
        let near = ending(&["192.0.2.0/24"], "2027-01-07T17:59:59Z");
        assert_eq!(shown(&near, &home), told("The sign-in ends on 7 January"));
        let near = ending(&[], "2027-01-03T08:00:00Z");
        assert_eq!(shown(&near, &wanted(&[], false)), told("The sign-in ends on 3 January"));
        assert_eq!(shown(&near, &home), told("Approve 192.0.2.0/24 in Tailscale"));
    }

    #[test]
    fn a_subnet_another_machine_serves_waits_for_nothing() {
        let with_another = |sent: &[&str], serves: Value| {
            let mut seen = running(sent);
            let peers =
                json!({ "Peer": { "nodekey:1": { "HostName": "nas" }, "nodekey:2": { "PrimaryRoutes": serves } } });
            seen.others = serde_json::from_value(peers).unwrap();
            seen
        };
        let text = |seen: &Seen, wanted: &Wanted| shown(seen, wanted).1;
        let (home, both) = (wanted(&["192.0.2.0/24"], false), wanted(&["192.0.2.0/24", "198.51.100.0/24"], false));

        let served = with_another(&[], json!(["192.0.2.0/24"]));
        assert!(home.waits_for_a_subnet(&served), "which is when the others are asked for");
        assert_eq!(
            shown(&served, &home),
            (Health::Well, "Connected. Another machine serves the subnets.".into(), None)
        );
        assert_eq!(text(&served, &both), "Approve 198.51.100.0/24 in Tailscale", "one is served by nobody");
        assert_eq!(text(&served, &wanted(&["192.0.2.0/24"], true)), "Approve the exit node in Tailscale");
        assert_eq!(text(&with_another(&[], json!(["198.51.100.0/24"])), &home), "Approve 192.0.2.0/24 in Tailscale");

        let here = with_another(&["192.0.2.0/24"], json!(null));
        assert!(!home.waits_for_a_subnet(&here));
        assert_eq!(text(&here, &home), "Connected");
        assert!(!home.waits_for_a_subnet(&waiting_to_sign_in("")));
    }

    #[test]
    fn a_status_that_says_it_otherwise_is_found_out() {
        for status in [
            json!({}),
            json!({ "State": "Running", "AuthURL": "" }),
            json!({ "BackendState": "NeedsLogin", "SignInURL": "https://example.com/a/1" }),
            json!({ "BackendState": "Running", "AuthURL": "", "Self": { "Connected": true } }),
        ] {
            assert!(serde_json::from_value::<Seen>(status.clone()).is_err(), "{status}");
        }
    }

    #[test]
    fn not_reaching_tailscale_is_a_problem_after_a_while() {
        let (mut watch, start) = (Watch::default(), Instant::now());
        let home = wanted(&["192.0.2.0/24"], false);
        let mut offline = running(&["192.0.2.0/24"]);
        offline.own.as_mut().unwrap().online = false;
        // Nor is there a link to sign in with, then.
        let starting = seen(json!({ "BackendState": "Starting", "AuthURL": "" }));
        for seen in [offline, waiting_to_sign_in(""), starting] {
            assert_eq!(watch.summary(&seen, &home, start, today()), Status::well("Connecting"), "{seen:?}");
            let later = watch.summary(&seen, &home, start + REACHED_WITHIN, today());
            assert_eq!(later, Status::problem("Can't reach Tailscale"), "{seen:?}");
            let back = watch.summary(&running(&["192.0.2.0/24"]), &home, start + REACHED_WITHIN, today());
            assert_eq!(back, Status::well("Connected"));
        }
    }

    #[test]
    fn a_link_is_asked_for_until_it_comes_and_now_and_then_after_that() {
        let (mut watch, start) = (Watch::default(), Instant::now());
        assert!(!watch.asks_for_a_link(&running(&[]), start));
        assert!(watch.asks_for_a_link(&waiting_to_sign_in(""), start));
        assert!(!watch.asks_for_a_link(&waiting_to_sign_in(""), start + Duration::from_secs(3)), "it is on its way");
        assert!(watch.asks_for_a_link(&waiting_to_sign_in(""), start + LINK_COMES_WITHIN), "it never came");

        let first = waiting_to_sign_in("https://example.com/a/1");
        assert!(!watch.asks_for_a_link(&first, start + HOUR), "it came");
        assert!(watch.asks_for_a_link(&first, start + 2 * HOUR), "tailscaled knows whether it is too old");
        assert!(!watch.asks_for_a_link(&first, start + 2 * HOUR + LINK_COMES_WITHIN));
    }
}
