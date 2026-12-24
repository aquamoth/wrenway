//! What the owner wants of tailscaled, as its preferences, and what tailscaled says of itself, as the
//! owner reads it. Decisions alone: the calls are [`crate::keeper`]'s.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use wrenway_plugin::{Configuration, MOST_TEXT, Status};

use crate::daemon::TUNNEL;

/// The router's name in the tailnet, which Tailscale makes `wrenway-1` when there is one already.
const NAME: &str = "wrenway";

/// The routes that make it an exit node: all of the internet.
const INTERNET: [&str; 2] = ["0.0.0.0/0", "::/0"];

/// Tailscale's admin console, at the list of machines.
const ADMIN_CONSOLE: &str = "https://login.tailscale.com/admin/machines";

/// Its page with the rules of the owner's network.
const ACCESS_RULES: &str = "https://login.tailscale.com/admin/acls/file";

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
    /// The subnets of the access groups to reach from outside.
    subnets: BTreeSet<String>,
    /// Whether the owner's devices may use home's internet.
    exit_node: bool,
}

impl Wanted {
    pub fn of(configuration: &Configuration) -> Self {
        let groups = configuration.groups("groups").iter();
        Wanted {
            subnets: groups.flat_map(|group| group.subnets.iter().cloned()).collect(),
            exit_node: configuration.switch("exit_node"),
        }
    }

    /// Whether a subnet to reach isn't sent here.
    pub fn waits_for_a_subnet(&self, seen: &Seen) -> bool {
        seen.is_connected() && self.subnets.iter().any(|subnet| !seen.is_sent(subnet))
    }

    /// tailscaled's preferences that this plugin decides.
    fn prefs(&self) -> Map<String, Value> {
        let internet = INTERNET.iter().filter(|_| self.exit_node).map(|route| route.to_string());
        let routes: Vec<String> = self.subnets.iter().cloned().chain(internet).collect();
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

    /// Where the owner's devices open the router: its name there, or its address where names are off.
    fn address(&self) -> Option<&str> {
        let own = self.own.as_ref()?;
        let name = own.name.split('.').next().filter(|name| !name.is_empty());
        let has_names = self.tailnet.as_ref().is_some_and(|tailnet| tailnet.has_names);
        name.filter(|_| has_names).or_else(|| own.addresses.iter().flatten().next().map(String::as_str))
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

/// Opens Tailscale's admin console, where the owner does what `text` says.
fn in_tailscale(text: &str) -> Status {
    Status::attention(text).with_link("Open Tailscale", ADMIN_CONSOLE)
}

/// How it is, unless it is on its way to Tailscale.
fn settled(seen: &Seen, wanted: &Wanted, clock: Timestamp) -> Option<Status> {
    match seen.state.as_str() {
        "NeedsLogin" if !seen.sign_in.is_empty() => {
            let text = if seen.has_signed_in { "Signed out" } else { "Not signed in" };
            Some(Status::attention(text).with_link("Sign in", seen.sign_in.as_str()))
        }
        "NeedsMachineAuth" => Some(in_tailscale("Approve the router in Tailscale")),
        "Running" if seen.is_connected() => Some(connected(seen, wanted, clock)),
        _ => None,
    }
}

/// How it is once it is signed in and Tailscale is reached: the first thing the owner has to do, if any.
fn connected(seen: &Seen, wanted: &Wanted, clock: Timestamp) -> Status {
    if seen.troubles.iter().flatten().any(|text| text.contains("locked out")) {
        return in_tailscale("Sign the router for the tailnet lock");
    }
    let missing = wanted.subnets.iter().filter(|subnet| !seen.is_sent(subnet));
    let (elsewhere, waiting): (Vec<_>, Vec<_>) = missing.partition(|subnet| seen.is_sent_elsewhere(subnet));
    let port = if wanted.exit_node { seen.keeps_its_port() } else { Some(true) };
    let internet = wanted.exit_node && port == Some(true) && INTERNET.iter().any(|route| !seen.is_sent(route));
    match (!waiting.is_empty(), internet) {
        (true, true) => return in_tailscale("Approve the router's subnets and exit node in Tailscale"),
        (true, false) => return in_tailscale("Approve the router's subnets in Tailscale"),
        (false, true) => return in_tailscale("Approve the router as exit node in Tailscale"),
        (false, false) => {}
    }
    match port {
        Some(true) => {}
        Some(false) => {
            return Status::attention("Turn off randomizeClientPort in Tailscale to use home's internet")
                .with_link("Open Tailscale", ACCESS_RULES);
        }
        None => return Status::well("Connecting"),
    }
    let ends = seen.own.as_ref().and_then(|own| own.ends);
    if let Some(end) = ends.filter(|end| end.duration_since(clock) < TOLD_BEFORE_THE_END) {
        return in_tailscale(&format!("The sign-in ends on {}", end.to_zoned(TimeZone::UTC).strftime("%-d %B")));
    }
    if !elsewhere.is_empty() {
        return Status::well("Connected. Another machine serves the subnets.");
    }
    let named = |name: &str| match seen.address() {
        Some(address) => format!("Connected{name}. The router is at https://{address}"),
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
        assert_eq!(shown(&running(&[own]), &wanted(&[], false)), well("Connected"));
        assert_eq!(shown(&running(&[own]), &home), approve("Approve the router's subnets in Tailscale"));
        assert_eq!(shown(&running(&[own]), &both), approve("Approve the router's subnets and exit node in Tailscale"));
        assert_eq!(
            shown(&running(&[own, "192.0.2.0/24"]), &both),
            approve("Approve the router as exit node in Tailscale")
        );
        assert_eq!(shown(&running(&[own, "192.0.2.0/24", "0.0.0.0/0", "::/0"]), &both), well("Connected"));

        let mut locked = running(&[own, "192.0.2.0/24"]);
        locked.troubles = Some(vec!["this node is locked out by tailnet lock".into()]);
        assert_eq!(shown(&locked, &home), approve("Sign the router for the tailnet lock"));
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
            (&kept, "Approve the router as exit node in Tailscale", &both),
            (&stray, "Turn off randomizeClientPort in Tailscale to use home's internet", &groups_alone),
            (&kept, "Approve the router as exit node in Tailscale", &both),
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
        assert_eq!(text(&seen), "Connected to example. The router is at https://wrenway-1");
        seen.tailnet.as_mut().unwrap().name = "a".repeat(60);
        assert_eq!(text(&seen), "Connected. The router is at https://wrenway-1", "too long for one line");
        seen.tailnet = Some(Tailnet::default());
        assert_eq!(text(&seen), "Connected. The router is at https://100.64.0.1");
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
        assert_eq!(shown(&near, &home), told("Approve the router's subnets in Tailscale"));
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
        assert_eq!(text(&served, &both), "Approve the router's subnets in Tailscale", "one is served by nobody");
        assert_eq!(text(&served, &wanted(&["192.0.2.0/24"], true)), "Approve the router as exit node in Tailscale");
        assert_eq!(
            text(&with_another(&[], json!(["198.51.100.0/24"])), &home),
            "Approve the router's subnets in Tailscale"
        );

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
            assert_eq!(watch.status(&seen, &home, start, today()), Status::well("Connecting"), "{seen:?}");
            let later = watch.status(&seen, &home, start + REACHED_WITHIN, today());
            assert_eq!(later, Status::problem("Can't reach Tailscale"), "{seen:?}");
            let back = watch.status(&running(&["192.0.2.0/24"]), &home, start + REACHED_WITHIN, today());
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
