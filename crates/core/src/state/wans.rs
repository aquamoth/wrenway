use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::State;
use crate::{derive, observations::Ports, refusal::Refusal, wan_pick::Wan};

/// How long the internet cable must have worked again before what is still open on a phone's mobile
/// internet is ended, so that it opens again on the cable (#507). New connections go out through the cable from the
/// first moment it works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EndMobileAfter {
    AtOnce,
    #[default]
    OneMinute,
    FiveMinutes,
    FifteenMinutes,
    /// What is open on the phone stays there until it ends by itself.
    Never,
}

impl EndMobileAfter {
    /// How long; `None` for never.
    pub fn duration(self) -> Option<Duration> {
        let minutes = match self {
            EndMobileAfter::AtOnce => 0,
            EndMobileAfter::OneMinute => 1,
            EndMobileAfter::FiveMinutes => 5,
            EndMobileAfter::FifteenMinutes => 15,
            EndMobileAfter::Never => return None,
        };
        Some(Duration::from_secs(60 * minutes))
    }

    pub(super) fn is_default(&self) -> bool {
        *self == EndMobileAfter::default()
    }

    /// As History tells it.
    fn words(self) -> &'static str {
        match self {
            EndMobileAfter::AtOnce => "at once",
            EndMobileAfter::OneMinute => "after 1 minute",
            EndMobileAfter::FiveMinutes => "after 5 minutes",
            EndMobileAfter::FifteenMinutes => "after 15 minutes",
            EndMobileAfter::Never => "never",
        }
    }
}

/// What the owner has the home's internet come over, in the order it is used: the cable in a port, then
/// a phone on USB. With neither the home goes without internet, on purpose. Without a port, every port
/// belongs to the home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Internet {
    pub port: Option<u32>,
    pub mobile: bool,
}

impl State {
    /// What the internet comes over, as it was set or fixed at Activate; `None` while nothing is.
    pub fn internet(&self) -> Option<Internet> {
        let Self { wan_port: port, wan_mobile: mobile, .. } = *self;
        (port.is_some() || mobile.is_some()).then(|| Internet { port, mobile: mobile.unwrap_or(true) })
    }

    pub fn set_internet(&mut self, Internet { port, mobile }: Internet) {
        self.wan_port = port;
        self.wan_mobile = (port.is_none() || !mobile).then_some(mobile);
    }
}

/// A change to the WAN's spec, as a client writes it. A field left out stays as it is.
// Serialized too, since a changeset's preview hands its operations back: a field left out is left
// out there as well, so the operation reads back as it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WanSpecPatch {
    /// Makes this port the WAN by hand, by the number printed on the box: any port the box has,
    /// with a lease or not. From then on the appliance no longer picks the WAN by itself. `null` has the
    /// home go without an internet port, so that every port belongs to the home. Chosen while there was
    /// neither a port nor `mobile`, a port has a phone stand in for it too, unless `mobile` says otherwise.
    #[serde(default, deserialize_with = "super::icons::clearable", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<u32>, example = 4)]
    pub port: Option<Option<u32>>,
    /// Whether the home uses the mobile internet of a phone on USB: while the internet port has none, or
    /// alone where there is no internet port. With neither, the home goes without internet, and nothing
    /// is reported as down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile: Option<bool>,
    /// How long the internet cable must have worked again before what is still open on mobile internet
    /// is ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_mobile_after: Option<EndMobileAfter>,
}

impl WanSpecPatch {
    /// `state` once this change is made, on a box whose ports are these (`None` while no HAL has named
    /// them), with what it did as History tells it; or why it can't be made. `None` when it is so
    /// already. What the appliance picked by itself is saved with it, so it no longer moves.
    pub fn apply_to(&self, state: &State, ports: Option<&Ports>) -> Result<Option<(State, String)>, Refusal> {
        let mut after = state.clone();
        let mut did = Vec::new();
        if let Some(Some(port)) = self.port {
            let Some(ports) = ports else {
                return Err(Refusal::invalid(
                    "ports_unknown",
                    "The appliance can't see its ports yet, so the WAN can't be set. Try again in a moment.",
                ));
            };
            if !ports.all.contains(&port) {
                return Err(Refusal::invalid("no_such_port", format!("The box has no port {port}.")));
            }
        }
        if self.port.is_some() || self.mobile.is_some() {
            let there = |port: &u32| ports.is_none_or(|ports| ports.all.contains(port));
            let was = match (state.internet(), derive::wan(state, ports)) {
                (Some(set), _) => Some(Internet { port: set.port.filter(there), ..set }),
                (None, Some(Wan::Port(port))) => Some(Internet { port: Some(port), mobile: true }),
                (None, Some(Wan::Mobile)) => Some(Internet { port: None, mobile: true }),
                (None, None) => None,
            };
            let was = was.filter(|was| was.port.is_some() || was.mobile);
            let port = self.port.unwrap_or(was.and_then(|was| was.port));
            let mobile = self.mobile.unwrap_or(was.map_or(port.is_some(), |was| was.mobile));
            after.set_internet(Internet { port, mobile });
        }
        if let Some(internet) = after.internet()
            && state.internet() != Some(internet)
        {
            let before = state.internet();
            let (port, mobile) = (before.and_then(|b| b.port), before.is_some_and(|b| b.mobile));
            match internet.port {
                Some(to) => {
                    if port != Some(to) {
                        did.push(format!("Set the WAN to port {to}"));
                    }
                    if !internet.mobile && (mobile || before.is_none()) {
                        did.push("Set phones not to stand in for the WAN".into());
                    } else if internet.mobile && port.is_some() && !mobile {
                        did.push("Set phones to stand in for the WAN".into());
                    }
                }
                None if internet.mobile => did.push("Set the WAN to mobile internet".into()),
                None => did.push("Set the home to go without internet".into()),
            }
        }
        if let Some(end) = self.end_mobile_after
            && end != state.end_mobile_after
        {
            after.end_mobile_after = end;
            did.push(format!("Set connections to leave mobile internet {}", end.words()));
        }
        Ok((!did.is_empty()).then(|| (after, did.join(", "))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn the_box() -> Ports {
        Ports { all: vec![1, 2, 3, 4], ..Ports::default() }
    }

    fn port(port: impl Into<Option<u32>>) -> WanSpecPatch {
        WanSpecPatch { port: Some(port.into()), ..WanSpecPatch::default() }
    }

    fn mobile(mobile: bool) -> WanSpecPatch {
        WanSpecPatch { mobile: Some(mobile), ..WanSpecPatch::default() }
    }

    /// Where the internet comes over `port`, and a phone or not.
    fn on(port: impl Into<Option<u32>>, mobile: bool) -> State {
        let mut state = State::default();
        state.set_internet(Internet { port: port.into(), mobile });
        state
    }

    /// The state once `patch` is made to `state`, with what it did.
    fn made(patch: &WanSpecPatch, state: &State) -> Option<(State, String)> {
        patch.apply_to(state, Some(&the_box())).unwrap()
    }

    #[test]
    fn a_port_and_mobile_internet_are_each_chosen_or_not() {
        let set = |state: State, did: &str| Some((state, did.to_string()));
        assert_eq!(made(&port(1), &on(4, true)), set(on(1, true), "Set the WAN to port 1"));
        assert_eq!(made(&port(1), &on(1, true)), None, "it is so already");
        assert_eq!(made(&port(None), &on(1, true)), set(on(None, true), "Set the WAN to mobile internet"));
        assert_eq!(made(&port(1), &on(None, true)), set(on(1, true), "Set the WAN to port 1"));
        assert_eq!(made(&mobile(false), &on(1, true)), set(on(1, false), "Set phones not to stand in for the WAN"));
        assert_eq!(made(&port(2), &on(1, false)), set(on(2, false), "Set the WAN to port 2"));
        assert_eq!(made(&mobile(true), &on(1, false)), set(on(1, true), "Set phones to stand in for the WAN"));
    }

    #[test]
    fn with_neither_the_home_goes_without_internet_until_one_is_chosen() {
        let without = on(None, false);
        let set = |state: State, did: &str| Some((state, did.to_string()));
        let did = "Set the home to go without internet";
        assert_eq!(made(&port(None), &on(1, false)), set(without.clone(), did));
        assert_eq!(made(&mobile(false), &on(None, true)), set(without.clone(), did));
        assert_eq!(made(&port(None), &State::default()), set(without.clone(), did));
        assert_eq!(made(&mobile(false), &without), None);
        assert_eq!(made(&mobile(true), &without), set(on(None, true), "Set the WAN to mobile internet"));
        assert_eq!(made(&port(2), &without), set(on(2, true), "Set the WAN to port 2"), "a phone stands in for it");
        let alone = WanSpecPatch { mobile: Some(false), ..port(2) };
        assert_eq!(made(&alone, &without).unwrap().0, on(2, false));
    }

    #[test]
    fn a_port_the_box_does_not_have_is_no_longer_chosen_beside_mobile_internet() {
        assert_eq!(made(&mobile(true), &on(9, true)).unwrap().0, on(None, true));
    }

    #[test]
    fn when_connections_leave_mobile_internet_is_set_beside_the_port() {
        let patch = WanSpecPatch { end_mobile_after: Some(EndMobileAfter::FiveMinutes), ..WanSpecPatch::default() };
        let (state, did) = patch.apply_to(&on(1, true), None).unwrap().unwrap();
        assert_eq!((state.wan_port, state.end_mobile_after), (Some(1), EndMobileAfter::FiveMinutes));
        assert_eq!(did, "Set connections to leave mobile internet after 5 minutes");
        assert_eq!(patch.apply_to(&state, None).unwrap(), None);
    }

    #[test]
    fn a_port_the_box_does_not_have_is_refused() {
        for number in [0, 5, 9] {
            let refusal = port(number).apply_to(&State::default(), Some(&the_box())).unwrap_err();
            assert_eq!(refusal.code(), "no_such_port", "for port {number}");
            assert_eq!(refusal.message(), format!("The box has no port {number}."));
        }
    }

    #[test]
    fn while_the_ports_are_unknown_no_port_can_be_set() {
        assert_eq!(port(2).apply_to(&State::default(), None).unwrap_err().code(), "ports_unknown");
    }

    #[test]
    fn an_empty_patch_changes_nothing() {
        assert_eq!(WanSpecPatch::default().apply_to(&on(3, true), None), Ok(None));
    }
}
