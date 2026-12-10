//! A device's or an access group's icon (#223): a name the web UI draws, kept in the item's spec.
//! The core checks only the name's form. Which icons there are is the web UI's to know (it bundles
//! the pack), and it draws a fallback for a name it doesn't know.
//!
//! A name is a pack's prefix and an icon of that pack: `tabler:device-laptop`, one of Tabler Icons'
//! outline icons. Uploaded images (#225) will be one more prefix, `upload:` and the image's hash.

use serde::{Deserialize, Deserializer};

use super::Done;
use crate::refusal::Refusal;

/// The longest icon name, prefix included.
pub const MAX_ICON: usize = 64;

/// The icon `text` names, or why it can't be one: `tabler:` and a Tabler icon's name, made of
/// lowercase letters and digits with single dashes between them, at most [`MAX_ICON`] characters in
/// all.
fn checked_icon(text: &str) -> Result<String, Refusal> {
    let word = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let tabler = text.strip_prefix("tabler:").is_some_and(|name| name.split('-').all(word));
    if !tabler || text.len() > MAX_ICON {
        return Err(Refusal::invalid(
            "invalid_icon",
            "An icon is named tabler: and a Tabler icon's name, such as tabler:device-laptop.",
        ));
    }
    Ok(text.to_string())
}

/// A patch's icon as a client writes it: left out it is `None` (the icon stays), `null` is
/// `Some(None)` (the icon goes, and the item shows its default), and a name is `Some(Some(name))`.
pub(super) fn clearable<'de, D: Deserializer<'de>>(written: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(written).map(Some)
}

/// `icon` with a patch's `change` to it made, or why it can't be.
pub(super) fn changed_icon(icon: &Option<String>, change: &Option<Option<String>>) -> Result<Option<String>, Refusal> {
    match change {
        None => Ok(icon.clone()),
        Some(None) => Ok(None),
        Some(Some(text)) => checked_icon(text).map(Some),
    }
}

/// What a change did to `item`'s icon, as a revision's summary says it, if it changed.
pub(super) fn icon_done(item: &str, before: &Option<String>, after: &Option<String>) -> Option<Done> {
    match (before == after, after) {
        (true, _) => None,
        (false, Some(_)) => {
            Some(Done { first: format!("Changed the icon of {item}"), then: "changed its icon".into() })
        }
        (false, None) => {
            Some(Done { first: format!("Gave {item} its default icon"), then: "gave it its default icon".into() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{DeviceSpec, DeviceSpecPatch, GroupId, GroupSpecPatch};

    fn set(icon: &str) -> Option<Option<String>> {
        Some(Some(icon.into()))
    }

    #[test]
    fn a_tabler_icons_name_is_taken_as_it_is() {
        for name in ["tabler:device-laptop", "tabler:home", "tabler:device-gamepad-2", "tabler:3d-cube-sphere"] {
            assert_eq!(changed_icon(&None, &set(name)), Ok(Some(name.into())), "{name}");
        }
        let longest = format!("tabler:{}", "x".repeat(MAX_ICON - "tabler:".len()));
        assert_eq!(changed_icon(&None, &set(&longest)), Ok(Some(longest.clone())));
    }

    #[test]
    fn a_name_of_another_form_is_refused() {
        let too_long = format!("tabler:{}", "x".repeat(MAX_ICON));
        for name in [
            "",
            "device-laptop",
            "tabler:",
            "tabler:Device-Laptop",
            "tabler:device laptop",
            "tabler:device--laptop",
            "tabler:-laptop",
            "tabler:laptop-",
            "tabler:device_laptop",
            "material:laptop",
            "upload:0a1b",
            " tabler:home",
            &too_long,
        ] {
            let refusal = changed_icon(&None, &set(name)).unwrap_err();
            assert_eq!(refusal.code(), "invalid_icon", "{name:?}");
        }
        assert_eq!(
            changed_icon(&None, &set("laptop")).unwrap_err().message(),
            "An icon is named tabler: and a Tabler icon's name, such as tabler:device-laptop."
        );
    }

    #[test]
    fn left_out_an_icon_stays_and_null_takes_it_away() {
        let icon = Some("tabler:home".to_string());
        assert_eq!(changed_icon(&icon, &None), Ok(icon.clone()));
        assert_eq!(changed_icon(&icon, &Some(None)), Ok(None));
    }

    #[test]
    fn a_patch_tells_an_icon_left_out_from_null_and_reads_back_as_it_was_written() {
        let read = |text: &str| serde_json::from_str::<DeviceSpecPatch>(text).unwrap();

        assert_eq!(read("{}").icon, None);
        assert_eq!(read(r#"{"icon":null}"#).icon, Some(None));
        assert_eq!(read(r#"{"icon":"tabler:home"}"#).icon, set("tabler:home"));
        for text in ["{}", r#"{"icon":null}"#, r#"{"icon":"tabler:home"}"#] {
            assert_eq!(serde_json::to_string(&read(text)).unwrap(), text);
        }
        assert_eq!(serde_json::from_str::<GroupSpecPatch>(r#"{"icon":null}"#).unwrap().icon, Some(None));
    }

    #[test]
    fn a_spec_without_an_icon_is_saved_without_one_and_one_saved_before_icons_reads_without_one() {
        let spec: DeviceSpec = serde_json::from_str(r#"{"name":"tablet","group":"home","paused":false}"#).unwrap();

        assert_eq!(spec.icon, None);
        assert_eq!(serde_json::to_string(&spec).unwrap(), r#"{"name":"tablet","group":"home","paused":false}"#);
    }

    #[test]
    fn a_saved_state_keeps_each_devices_and_groups_icon() {
        let mut state = crate::state::State::default();
        let visitors = GroupId::visitors().default_spec().unwrap();
        state
            .groups
            .insert(GroupId::visitors(), crate::state::GroupSpec { icon: Some("tabler:luggage".into()), ..visitors });
        let tablet = DeviceSpec {
            name: "tablet".into(),
            group: GroupId::home(),
            paused: false,
            icon: Some("tabler:device-tablet".into()),
        };
        state.devices.insert(crate::state::DeviceId("1".into()), tablet);

        let saved = serde_json::to_string(&state).unwrap();

        assert_eq!(serde_json::from_str::<crate::state::State>(&saved).unwrap(), state);
    }

    #[test]
    fn a_devices_and_a_groups_icon_is_set_and_taken_away_by_a_patch() {
        let tablet = DeviceSpec { name: "tablet".into(), group: GroupId::home(), paused: false, icon: None };
        let laptop = DeviceSpecPatch { icon: set("tabler:device-laptop"), ..Default::default() };

        let with = laptop.apply_to(&tablet, &GroupId::built_in()).unwrap();
        assert_eq!(with, DeviceSpec { icon: Some("tabler:device-laptop".into()), ..tablet.clone() });
        let without = DeviceSpecPatch { icon: Some(None), ..Default::default() };
        assert_eq!(without.apply_to(&with, &GroupId::built_in()), Ok(tablet.clone()));
        let wrong = DeviceSpecPatch { icon: set("laptop"), ..Default::default() };
        assert_eq!(wrong.apply_to(&tablet, &GroupId::built_in()).unwrap_err().code(), "invalid_icon");

        let visitors = GroupId::visitors().default_spec().unwrap();
        let suitcase = GroupSpecPatch { icon: set("tabler:luggage"), ..Default::default() };
        let changed = suitcase.apply_to(&GroupId::visitors(), &visitors).unwrap();
        assert_eq!(changed.icon.as_deref(), Some("tabler:luggage"), "a fixed group's icon changes too");
        let back = GroupSpecPatch { icon: Some(None), ..Default::default() };
        assert_eq!(back.apply_to(&GroupId::visitors(), &changed), Ok(visitors));
    }

    #[test]
    fn a_revision_says_an_icon_was_changed_or_taken_away_and_what_else_changed_with_it() {
        let tablet = DeviceSpec { name: "tablet".into(), group: GroupId::home(), paused: false, icon: None };
        let laptop = DeviceSpec { icon: Some("tabler:device-laptop".into()), ..tablet.clone() };
        let renamed = DeviceSpec { name: "Laptop".into(), ..laptop.clone() };

        assert_eq!(laptop.summary_since(&tablet, "Home"), "Changed the icon of device \"tablet\"");
        assert_eq!(tablet.summary_since(&laptop, "Home"), "Gave device \"tablet\" its default icon");
        assert_eq!(
            renamed.summary_since(&tablet, "Home"),
            "Renamed device \"tablet\" to \"Laptop\" and changed its icon"
        );

        let home = GroupId::home().default_spec().unwrap();
        let house = crate::state::GroupSpec { icon: Some("tabler:home-2".into()), ..home.clone() };
        assert_eq!(house.summary_since(&home), "Changed the icon of access group \"Home\"");
        assert_eq!(home.summary_since(&house), "Gave access group \"Home\" its default icon");
    }
}
