use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::State;
use crate::refusal::Refusal;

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

/// What the owner has the home's internet come over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Internet {
    Port(u32),
    /// A phone on USB alone.
    Mobile,
    /// Nothing: the home goes without, on purpose. A phone that shares its internet is used all the same.
    Offline,
}

impl State {
    /// What the internet comes over, as it was set or fixed at Activate; `None` while nothing is.
    pub fn internet(&self) -> Option<Internet> {
        match self.wan_port {
            _ if self.wan_offline => Some(Internet::Offline),
            _ if self.wan_mobile => Some(Internet::Mobile),
            port => port.map(Internet::Port),
        }
    }

    pub fn set_internet(&mut self, internet: Option<Internet>) {
        self.wan_offline = internet == Some(Internet::Offline);
        self.wan_mobile = internet == Some(Internet::Mobile);
        self.wan_port = match internet {
            Some(Internet::Port(port)) => Some(port),
            _ => None,
        };
    }
}

/// A change to the WAN's spec, as a client writes it. A field left out stays as it is.
// Serialized too, since a changeset's preview hands its operations back: a field left out is left
// out there as well, so the operation reads back as it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WanSpecPatch {
    /// Makes this port the WAN by hand, by the number printed on the box: any port the box has,
    /// with a lease or not. From then on the appliance no longer picks the WAN by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = 4)]
    pub port: Option<u32>,
    /// Whether mobile internet over USB is the home's only internet, so that every port belongs to the
    /// home. Not together with a `port` or `offline`, either of which ends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile: Option<bool>,
    /// Whether the home goes without internet on purpose, so that every port belongs to the home and
    /// nothing is reported as down. Not together with a `port` or `mobile`, either of which ends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline: Option<bool>,
    /// How long the internet cable must have worked again before what is still open on mobile internet
    /// is ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_mobile_after: Option<EndMobileAfter>,
}

impl WanSpecPatch {
    /// `state` once this change is made, on a box with these `ports` (`None` while no HAL has named
    /// them), with what it did as History tells it; or why it can't be made. `None` when it is so
    /// already. A port the appliance picked by itself is saved when it is chosen by hand, so it no longer
    /// moves.
    pub fn apply_to(&self, state: &State, ports: Option<&[u32]>) -> Result<Option<(State, String)>, Refusal> {
        let mut after = state.clone();
        let mut did = Vec::new();
        let chosen = [self.port.is_some(), self.mobile == Some(true), self.offline == Some(true)];
        if chosen.into_iter().filter(|chosen| *chosen).count() > 1 {
            return Err(Refusal::invalid("one_internet", "Choose one of a port, mobile internet and no internet."));
        }
        if let Some(port) = self.port {
            let Some(ports) = ports else {
                return Err(Refusal::invalid(
                    "ports_unknown",
                    "The appliance can't see its ports yet, so the WAN can't be set. Try again in a moment.",
                ));
            };
            if !ports.contains(&port) {
                return Err(Refusal::invalid("no_such_port", format!("The box has no port {port}.")));
            }
            after.set_internet(Some(Internet::Port(port)));
        } else if self.mobile == Some(true) {
            after.set_internet(Some(Internet::Mobile));
        } else if self.offline == Some(true) {
            after.set_internet(Some(Internet::Offline));
        } else if (self.mobile == Some(false) && state.wan_mobile) || (self.offline == Some(false) && state.wan_offline)
        {
            after.set_internet(None);
        }
        if after.internet() != state.internet() {
            did.push(match after.internet() {
                Some(Internet::Port(port)) => format!("Set the WAN to port {port}"),
                Some(Internet::Mobile) => "Set the WAN to mobile internet".into(),
                Some(Internet::Offline) => "Set the home to go without internet".into(),
                None => "Set no WAN".into(),
            });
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

    const BOX: &[u32] = &[1, 2, 3, 4];

    fn by_hand(port: u32) -> WanSpecPatch {
        WanSpecPatch { port: Some(port), ..WanSpecPatch::default() }
    }

    fn mobile(mobile: bool) -> WanSpecPatch {
        WanSpecPatch { mobile: Some(mobile), ..WanSpecPatch::default() }
    }

    fn on(port: Option<u32>, mobile: bool) -> State {
        State { wan_port: port, wan_mobile: mobile, ..State::default() }
    }

    /// The port and whether it is mobile once `patch` is made to `state`, with what it did.
    fn made(patch: &WanSpecPatch, state: &State) -> Option<(Option<u32>, bool, String)> {
        let (state, did) = patch.apply_to(state, Some(BOX)).unwrap()?;
        Some((state.wan_port, state.wan_mobile, did))
    }

    #[test]
    fn any_port_of_the_box_can_be_set_by_hand_over_the_pick_or_an_earlier_choice() {
        assert_eq!(made(&by_hand(4), &on(None, false)), Some((Some(4), false, "Set the WAN to port 4".into())));
        assert_eq!(made(&by_hand(1), &on(Some(4), false)), Some((Some(1), false, "Set the WAN to port 1".into())));
        assert_eq!(made(&by_hand(1), &on(Some(1), false)), None, "it is so already");
    }

    #[test]
    fn mobile_internet_takes_the_ports_place_and_a_port_mobile_internets() {
        let set = |port, mobile, did: &str| Some((port, mobile, did.to_string()));
        assert_eq!(made(&mobile(true), &on(Some(4), false)), set(None, true, "Set the WAN to mobile internet"));
        assert_eq!(made(&by_hand(2), &on(None, true)), set(Some(2), false, "Set the WAN to port 2"));
        assert_eq!(made(&mobile(false), &on(None, true)), set(None, false, "Set no WAN"));
        assert_eq!(made(&mobile(false), &on(Some(2), false)), None);
        let both = WanSpecPatch { port: Some(1), ..mobile(true) };
        assert_eq!(both.apply_to(&on(None, false), Some(BOX)).unwrap_err().code(), "one_internet");
    }

    #[test]
    fn a_home_can_go_without_internet_until_a_connection_is_chosen() {
        let offline = |offline| WanSpecPatch { offline: Some(offline), ..WanSpecPatch::default() };
        let (without, did) = offline(true).apply_to(&on(Some(4), false), None).unwrap().unwrap();
        assert_eq!((without.internet(), without.wan_port), (Some(Internet::Offline), None));
        assert_eq!(did, "Set the home to go without internet");
        assert_eq!(offline(true).apply_to(&without, None).unwrap(), None);
        for (patch, after) in
            [(by_hand(2), on(Some(2), false)), (mobile(true), on(None, true)), (offline(false), on(None, false))]
        {
            assert_eq!(patch.apply_to(&without, Some(BOX)).unwrap().unwrap().0, after);
        }
        assert_eq!(mobile(false).apply_to(&without, None).unwrap(), None, "it isn't mobile");
        for both in
            [WanSpecPatch { port: Some(1), ..offline(true) }, WanSpecPatch { mobile: Some(true), ..offline(true) }]
        {
            assert_eq!(both.apply_to(&without, Some(BOX)).unwrap_err().code(), "one_internet");
        }
    }

    #[test]
    fn when_connections_leave_mobile_internet_is_set_beside_the_port() {
        let patch = WanSpecPatch { end_mobile_after: Some(EndMobileAfter::FiveMinutes), ..WanSpecPatch::default() };
        let (state, did) = patch.apply_to(&on(Some(1), false), None).unwrap().unwrap();
        assert_eq!((state.wan_port, state.end_mobile_after), (Some(1), EndMobileAfter::FiveMinutes));
        assert_eq!(did, "Set connections to leave mobile internet after 5 minutes");
        assert_eq!(patch.apply_to(&state, None).unwrap(), None);
    }

    #[test]
    fn a_port_the_box_does_not_have_is_refused() {
        for port in [0, 5, 9] {
            let refusal = by_hand(port).apply_to(&State::default(), Some(BOX)).unwrap_err();
            assert_eq!(refusal.code(), "no_such_port", "for port {port}");
            assert_eq!(refusal.message(), format!("The box has no port {port}."));
        }
    }

    #[test]
    fn while_the_ports_are_unknown_no_port_can_be_set() {
        assert_eq!(by_hand(2).apply_to(&State::default(), None).unwrap_err().code(), "ports_unknown");
    }

    #[test]
    fn an_empty_patch_changes_nothing() {
        assert_eq!(WanSpecPatch::default().apply_to(&on(Some(3), false), None), Ok(None));
    }
}
