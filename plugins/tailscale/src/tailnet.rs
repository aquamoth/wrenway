//! What the owner wants of tailscaled, as its preferences, and what tailscaled says of itself, as the
//! owner reads it. Decisions alone: the calls are [`crate::keeper`]'s.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use wrenway_plugin::{Configuration, Status};

/// The router's name in the tailnet, which Tailscale makes `wrenway-1` when there is one already.
const NAME: &str = "wrenway";

/// The routes that make it an exit node: all of the internet.
const INTERNET: [&str; 2] = ["0.0.0.0/0", "::/0"];

/// Tailscale's admin console, at the list of machines.
const ADMIN_CONSOLE: &str = "https://login.tailscale.com/admin/machines";

/// How long a link to sign in with is shown. Tailscale takes it for 7 days, and tailscaled gives the same
/// one until an hour before.
const LINK_LASTS: Duration = Duration::from_secs((7 * 24 - 1) * 3600 + 60);

/// How long to wait for a link before asking again.
const LINK_COMES_WITHIN: Duration = Duration::from_secs(60);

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

    fn nothing(&self) -> bool {
        self.subnets.is_empty() && !self.exit_node
    }

    /// tailscaled's preferences that this plugin decides.
    fn prefs(&self) -> Map<String, Value> {
        let internet = INTERNET.iter().filter(|_| self.exit_node).map(|route| route.to_string());
        let routes: Vec<String> = self.subnets.iter().cloned().chain(internet).collect();
        let prefs = json!({
            "WantRunning": true,
            "Hostname": NAME,
            "AdvertiseRoutes": routes,
            // Nothing comes in while nothing was chosen: not to the router's own address there either.
            "ShieldsUp": self.nothing(),
            // The box's own names and routes stay its own.
            "CorpDNS": false,
            "RouteAll": false,
            // A new version comes as a new version of the plugin.
            "AutoUpdate": { "Check": false, "Apply": false },
        });
        prefs.as_object().cloned().unwrap_or_default()
    }

    /// The change that makes `now`, tailscaled's preferences, what is wanted; none when they are.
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
        (!change.is_empty()).then_some(Value::Object(change))
    }
}

/// A list of routes, which is null when empty, in no order.
fn routes(list: &Value) -> BTreeSet<&str> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// What tailscaled says of itself (`ipnstate.Status`): what of it is used here.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Seen {
    /// `NeedsLogin`, `NeedsMachineAuth`, `Starting`, `Running` or `Stopped`; `NoState` at first.
    #[serde(rename = "BackendState")]
    state: String,
    /// Where to sign in, once it was asked for; empty before.
    #[serde(rename = "AuthURL")]
    sign_in: String,
    /// Whether it signed in once.
    #[serde(rename = "HaveNodeKey")]
    has_signed_in: bool,
    #[serde(rename = "Self")]
    own: Option<Own>,
    /// What tailscaled finds wrong, in words.
    #[serde(rename = "Health")]
    troubles: Option<Vec<String>>,
}

/// What it says of this machine.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Own {
    /// Whether Tailscale's service is reached.
    #[serde(rename = "Online")]
    online: bool,
    /// Its own addresses, and the routes that were approved.
    #[serde(rename = "AllowedIPs")]
    allowed: Option<BTreeSet<String>>,
}

/// What is remembered from look to look.
#[derive(Debug, Default)]
pub struct Watch {
    /// The link to sign in with, and since when.
    link: Option<(String, Instant)>,
    /// When a link was last asked for.
    asked: Option<Instant>,
    /// Since when Tailscale isn't reached.
    unreached: Option<Instant>,
}

impl Watch {
    /// Whether tailscaled is to be asked for a link to sign in with: there is none, or it is too old.
    pub fn asks_for_a_link(&mut self, seen: &Seen, now: Instant) -> bool {
        if seen.state != "NeedsLogin" {
            *self = Watch { unreached: self.unreached, ..Watch::default() };
            return false;
        }
        if self.link.as_ref().is_none_or(|(link, _)| *link != seen.sign_in) {
            self.link = Some((seen.sign_in.clone(), now));
        }
        let old = self.link.as_ref().is_some_and(|(_, since)| now.duration_since(*since) > LINK_LASTS);
        let lately = self.asked.is_some_and(|asked| now.duration_since(asked) < LINK_COMES_WITHIN);
        let asks = (seen.sign_in.is_empty() || old) && !lately;
        if asks {
            self.asked = Some(now);
        }
        asks
    }

    /// How it is, for the owner, who chose `wanted`.
    pub fn status(&mut self, seen: &Seen, wanted: &Wanted, now: Instant) -> Status {
        if let Some(status) = settled(seen, wanted) {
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

/// How it is, unless it is on its way to Tailscale.
fn settled(seen: &Seen, wanted: &Wanted) -> Option<Status> {
    let is_online = seen.own.as_ref().is_some_and(|own| own.online);
    let approve = |text: &str| Status::attention(text).with_link("Open Tailscale", ADMIN_CONSOLE);
    match seen.state.as_str() {
        "NeedsLogin" if !seen.sign_in.is_empty() => {
            let text = if seen.has_signed_in { "Signed out" } else { "Not signed in" };
            Some(Status::attention(text).with_link("Sign in", seen.sign_in.as_str()))
        }
        "NeedsMachineAuth" => Some(approve("Approve the router in Tailscale")),
        "Running" if is_online => Some(if seen.troubles.iter().flatten().any(|text| text.contains("locked out")) {
            approve("Sign the router for the tailnet lock")
        } else {
            let approved = seen.own.as_ref().and_then(|own| own.allowed.as_ref());
            let waits = |route: &str| !approved.is_some_and(|approved| approved.contains(route));
            let subnets = wanted.subnets.iter().any(|subnet| waits(subnet));
            let internet = wanted.exit_node && INTERNET.iter().any(|route| waits(route));
            match (subnets, internet) {
                (true, true) => approve("Approve the router's subnets and exit node in Tailscale"),
                (true, false) => approve("Approve the router's subnets in Tailscale"),
                (false, true) => approve("Approve the router as exit node in Tailscale"),
                (false, false) if wanted.nothing() => Status::well("Connected. Choose what to reach."),
                (false, false) => Status::well("Connected"),
            }
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use wrenway_plugin::{Group, Health};

    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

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
        let own = json!({ "Online": true, "AllowedIPs": approved });
        seen(json!({ "BackendState": "Running", "HaveNodeKey": true, "Self": own, "Health": null }))
    }

    fn waiting_to_sign_in(link: &str) -> Seen {
        seen(json!({ "BackendState": "NeedsLogin", "AuthURL": link, "HaveNodeKey": false, "Self": null }))
    }

    /// What is shown at once.
    fn shown(seen: &Seen, wanted: &Wanted) -> (Health, String, Option<String>) {
        let status = Watch::default().status(seen, wanted, Instant::now());
        let text = status.text.unwrap();
        assert!(text.chars().count() <= 100, "{text}");
        (status.health, text, status.link.map(|link| link.label))
    }

    #[test]
    fn nothing_comes_in_until_something_is_chosen() {
        let prefs = wanted(&[], false).prefs();
        assert_eq!((&prefs["AdvertiseRoutes"], &prefs["ShieldsUp"]), (&json!([]), &json!(true)));
        let prefs = wanted(&["192.0.2.0/24"], false).prefs();
        assert_eq!((&prefs["AdvertiseRoutes"], &prefs["ShieldsUp"]), (&json!(["192.0.2.0/24"]), &json!(false)));
        let prefs = wanted(&[], true).prefs();
        assert_eq!((&prefs["AdvertiseRoutes"], &prefs["ShieldsUp"]), (&json!(["0.0.0.0/0", "::/0"]), &json!(false)));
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
        assert_eq!(home.change(&now), Some(change));

        // tailscaled says null for no routes.
        let mut now = Value::Object(wanted(&[], false).prefs());
        now["AdvertiseRoutes"] = Value::Null;
        assert_eq!(wanted(&[], false).change(&now), None);
        let change = wanted(&["192.0.2.0/24"], false).change(&now).unwrap();
        assert_eq!((&change["AdvertiseRoutesSet"], &change["ShieldsUpSet"]), (&json!(true), &json!(true)));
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
        let machine = seen(json!({ "BackendState": "NeedsMachineAuth" }));
        assert_eq!(shown(&machine, &home), approve("Approve the router in Tailscale"));

        let own = "100.64.0.1/32";
        assert_eq!(shown(&running(&[own]), &wanted(&[], false)), well("Connected. Choose what to reach."));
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
    fn not_reaching_tailscale_is_a_problem_after_a_while() {
        let (mut watch, start) = (Watch::default(), Instant::now());
        let home = wanted(&["192.0.2.0/24"], false);
        let mut offline = running(&["192.0.2.0/24"]);
        offline.own.as_mut().unwrap().online = false;
        // Nor is there a link to sign in with, then.
        for seen in [offline, waiting_to_sign_in(""), seen(json!({ "BackendState": "Starting" })), Seen::default()] {
            assert_eq!(watch.status(&seen, &home, start), Status::well("Connecting"), "{seen:?}");
            let later = watch.status(&seen, &home, start + REACHED_WITHIN);
            assert_eq!(later, Status::problem("Can't reach Tailscale"), "{seen:?}");
            let back = watch.status(&running(&["192.0.2.0/24"]), &home, start + REACHED_WITHIN);
            assert_eq!(back, Status::well("Connected"));
        }
    }

    #[test]
    fn a_link_is_asked_for_when_there_is_none_or_it_is_old() {
        let (mut watch, start) = (Watch::default(), Instant::now());
        assert!(!watch.asks_for_a_link(&running(&[]), start));
        assert!(watch.asks_for_a_link(&waiting_to_sign_in(""), start));
        assert!(!watch.asks_for_a_link(&waiting_to_sign_in(""), start + Duration::from_secs(3)), "it is on its way");
        assert!(watch.asks_for_a_link(&waiting_to_sign_in(""), start + LINK_COMES_WITHIN), "it never came");

        let first = waiting_to_sign_in("https://example.com/a/1");
        assert!(!watch.asks_for_a_link(&first, start + HOUR));
        assert!(!watch.asks_for_a_link(&first, start + 6 * 24 * HOUR));
        assert!(watch.asks_for_a_link(&first, start + 8 * 24 * HOUR), "Tailscale takes it no longer");
        let second = waiting_to_sign_in("https://example.com/a/2");
        assert!(!watch.asks_for_a_link(&second, start + 9 * 24 * HOUR));
        assert!(!watch.asks_for_a_link(&second, start + 10 * 24 * HOUR));
    }
}
