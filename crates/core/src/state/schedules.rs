use std::fmt;

use serde::{Deserialize, Serialize};

use super::{Done, GroupId, checked_name};
use crate::refusal::Refusal;

/// A schedule's id: the appliance's own, a whole number written as a string ("1", "2", …). It
/// never changes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct ScheduleId(pub String);

impl fmt::Display for ScheduleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl ScheduleId {
    /// The id for a new schedule: one more than the highest of `taken`, or "1" for the first.
    pub fn next<'a>(taken: impl IntoIterator<Item = &'a ScheduleId>) -> ScheduleId {
        let highest = taken.into_iter().filter_map(|id| id.0.parse::<u64>().ok()).max().unwrap_or(0);
        ScheduleId((highest + 1).to_string())
    }

    /// Where the schedule goes in a list: by its number, oldest first. The id is text, and text sorts
    /// "10" before "2"; comparing the length first puts every shorter number before the longer ones,
    /// and numbers of one length sort as text does, so "2" comes before "10".
    pub fn order(&self) -> (usize, &str) {
        (self.0.len(), &self.0)
    }
}

/// What people set for a schedule: recurring blocks of time during which its access groups'
/// internet is off. The appliance's management stays reachable, so a schedule never locks anyone
/// out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSpec {
    /// The name people know it by.
    #[schema(example = "Bedtime")]
    pub name: String,
    /// The access groups whose internet it turns off, by id: one or more.
    #[schema(value_type = Vec<String>, example = json!(["home"]))]
    pub groups: Vec<GroupId>,
    /// When it turns their internet off: one or more blocks.
    pub blocks: Vec<BlockSpec>,
    /// Whether it turns anything off. A deactivated schedule stays off until someone activates it
    /// again. A new schedule is active unless it says otherwise.
    #[serde(default = "active")]
    pub active: bool,
}

fn active() -> bool {
    true
}

/// One recurring block of a schedule: on each of `days`, from `start` to `end`, by the clocks at
/// home (the appliance's time zone), so it keeps its hours across a DST change. An `end` at or
/// before its `start` is on the next day: 21:00 to 07:00 runs overnight, and 00:00 to 00:00 is a
/// whole day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BlockSpec {
    /// The days of the week it starts on: one or more.
    pub days: Vec<Day>,
    /// When it starts, as `HH:MM` on a 24-hour clock.
    #[schema(value_type = String, pattern = "^([01][0-9]|2[0-3]):[0-5][0-9]$", example = "21:00")]
    pub start: TimeOfDay,
    /// When it ends, as `HH:MM` on a 24-hour clock.
    #[schema(value_type = String, pattern = "^([01][0-9]|2[0-3]):[0-5][0-9]$", example = "07:00")]
    pub end: TimeOfDay,
}

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    /// The same day as jiff, the time library, names it.
    pub fn weekday(self) -> jiff::civil::Weekday {
        use jiff::civil::Weekday;
        match self {
            Day::Monday => Weekday::Monday,
            Day::Tuesday => Weekday::Tuesday,
            Day::Wednesday => Weekday::Wednesday,
            Day::Thursday => Weekday::Thursday,
            Day::Friday => Weekday::Friday,
            Day::Saturday => Weekday::Saturday,
            Day::Sunday => Weekday::Sunday,
        }
    }
}

/// A time of day on a 24-hour clock, to the minute: `21:00`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TimeOfDay {
    hour: i8,
    minute: i8,
}

impl TimeOfDay {
    /// When the night's work begins, unless the owner chose another time for it: 03:00.
    pub const NIGHT: TimeOfDay = TimeOfDay { hour: 3, minute: 0 };

    /// `hour:minute`, or `None` when that isn't a time of day.
    pub fn new(hour: i8, minute: i8) -> Option<Self> {
        ((0..24).contains(&hour) && (0..60).contains(&minute)).then_some(TimeOfDay { hour, minute })
    }

    /// This time on a civil (wall-clock) date.
    pub fn on(self, date: jiff::civil::Date) -> jiff::civil::DateTime {
        date.at(self.hour, self.minute, 0, 0)
    }
}

impl TryFrom<String> for TimeOfDay {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let parsed = match text.as_bytes() {
            [h1, h2, b':', m1, m2] if [h1, h2, m1, m2].iter().all(|d| d.is_ascii_digit()) => {
                let digits = |a: &u8, b: &u8| ((a - b'0') * 10 + (b - b'0')) as i8;
                TimeOfDay::new(digits(h1, h2), digits(m1, m2))
            }
            _ => None,
        };
        parsed.ok_or_else(|| format!("{text:?} isn't a time of day: write it as HH:MM, from 00:00 to 23:59"))
    }
}

impl From<TimeOfDay> for String {
    fn from(t: TimeOfDay) -> String {
        t.to_string()
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

impl ScheduleSpec {
    /// This spec as it is kept, or why it can't be: its name trimmed, each access group once, and
    /// each block's days once each, Monday first. `groups` are the access groups there are.
    pub fn checked(&self, groups: &[GroupId]) -> Result<ScheduleSpec, Refusal> {
        let name = checked_name(&self.name, "A schedule's")?;
        let mut kept = Vec::<GroupId>::new();
        for group in &self.groups {
            if !groups.contains(group) {
                return Err(Refusal::invalid("no_such_group", format!("There is no access group {group}.")));
            }
            if !kept.contains(group) {
                kept.push(group.clone());
            }
        }
        if kept.is_empty() {
            return Err(Refusal::invalid("no_groups", "A schedule needs at least one access group."));
        }
        if self.blocks.is_empty() {
            return Err(Refusal::invalid("no_blocks", "A schedule needs at least one block."));
        }
        let mut blocks = self.blocks.clone();
        for block in &mut blocks {
            block.days.sort_unstable();
            block.days.dedup();
            if block.days.is_empty() {
                return Err(Refusal::invalid("no_days", "Each block of a schedule needs at least one day."));
            }
        }
        Ok(ScheduleSpec { name, groups: kept, blocks, active: self.active })
    }

    /// What changed from `before` to this spec, as a revision's summary says it: each thing the
    /// change did, saying what the schedule is now (`Set schedule "Bedtime" to cover Home and
    /// Visitors and deactivated it`). `group_name` gives an access group's name by its id.
    pub fn summary_since(&self, before: &ScheduleSpec, group_name: impl Fn(&GroupId) -> String) -> String {
        let item = format!("schedule \"{}\"", before.name);
        let mut done = Vec::new();
        if self.name != before.name {
            done.push(Done::renamed(&item, &self.name));
        }
        if self.groups != before.groups {
            let groups = and_list(self.groups.iter().map(group_name).collect());
            done.push(Done {
                first: format!("Set {item} to cover {groups}"),
                then: format!("set it to cover {groups}"),
            });
        }
        if self.blocks != before.blocks {
            let blocks = self.blocks.iter().map(BlockSpec::words).collect::<Vec<_>>().join("; ");
            done.push(Done { first: format!("Set {item} to {blocks}"), then: format!("set it to {blocks}") });
        }
        if self.active != before.active {
            let (first, then) = if self.active { ("Activated", "activated") } else { ("Deactivated", "deactivated") };
            done.push(Done { first: format!("{first} {item}"), then: format!("{then} it") });
        }
        // The engine saves no change that changes nothing, so this fallback is never a revision's.
        Done::summary(&done).unwrap_or_else(|| format!("Changed {item}"))
    }
}

impl BlockSpec {
    /// The block in words, for a revision's summary: `21:00–07:00 on Monday and Tuesday`, or
    /// `22:00–06:30 every day`.
    fn words(&self) -> String {
        let hours = format!("{}–{}", self.start, self.end);
        if self.days.len() == 7 {
            return format!("{hours} every day");
        }
        format!("{hours} on {}", and_list(self.days.iter().map(|d| format!("{d:?}")).collect()))
    }
}

/// Words joined as a sentence lists them: "Home", "Home and Visitors", "Home, Visitors and
/// Untrusted".
fn and_list(mut words: Vec<String>) -> String {
    let Some(last) = words.pop() else { return String::new() };
    if words.is_empty() { last } else { format!("{} and {last}", words.join(", ")) }
}

/// An override: a change to one block of a schedule that ends by itself and leaves the schedule
/// untouched. It applies to every access group the schedule covers. Overrides are part of the state,
/// so they survive a restart and each one is a revision; the blocks are worked out with them
/// ([`crate::derive::blocks`]), so everything that reads the blocks follows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Override {
    /// The schedule whose block it changes.
    pub schedule: ScheduleId,
    /// The block it changes, by when that block starts as scheduled. A schedule and that start name
    /// one block, and they stay the same whatever an override does to it.
    pub block: jiff::Timestamp,
    /// What it does to the block.
    pub change: BlockChange,
}

/// What an override does to its block. Its times are moments by the HAL's clock, worked out when
/// the override was made, so once its block has passed the override is simply over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BlockChange {
    /// The block doesn't run.
    Skip,
    /// It starts at `start` instead, later than scheduled.
    Delay { start: jiff::Timestamp },
    /// It ends at `at` instead: it was ended early.
    End { at: jiff::Timestamp },
}

impl Override {
    /// Whether it changes the block of schedule `id` that starts at `block` as scheduled.
    pub fn is_on(&self, id: &ScheduleId, block: jiff::Timestamp) -> bool {
        self.schedule == *id && self.block == block
    }
}

impl BlockChange {
    /// Which kind of override makes this change.
    pub fn kind(&self) -> OverrideKind {
        match self {
            BlockChange::Skip => OverrideKind::Skip,
            BlockChange::Delay { .. } => OverrideKind::Delay,
            BlockChange::End { .. } => OverrideKind::End,
        }
    }
}

/// What a client asks an override to do to a block. `skip`: a block that hasn't started doesn't
/// run. `delay`: a block that hasn't started starts 30 minutes later, and one that runs stops now
/// and starts again in 30 minutes; each delay adds 30 minutes more. `end`: the block that runs now
/// ends, and the internet is back on at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverrideKind {
    Skip,
    Delay,
    End,
}

/// A change to a schedule's spec, as a client writes it. A field left out stays as it is; a field
/// given replaces the one before it whole.
// Serialized too, since a changeset's preview hands its operations back: a field left out is left
// out there as well, so the operation reads back as it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSpecPatch {
    /// A new name: 1 to 64 characters, without leading or trailing spaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The access groups whose internet it turns off, by id: one or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>, example = json!(["home", "visitors"]))]
    pub groups: Option<Vec<GroupId>>,
    /// When it turns their internet off: one or more blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<BlockSpec>>,
    /// False deactivates it: it turns nothing off until it is activated again with true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

impl ScheduleSpecPatch {
    /// `spec` with this change made, or why it can't be. `groups` are the access groups there are.
    pub fn apply_to(&self, spec: &ScheduleSpec, groups: &[GroupId]) -> Result<ScheduleSpec, Refusal> {
        let mut spec = spec.clone();
        if let Some(name) = &self.name {
            spec.name = name.clone();
        }
        if let Some(chosen) = &self.groups {
            spec.groups = chosen.clone();
        }
        if let Some(blocks) = &self.blocks {
            spec.blocks = blocks.clone();
        }
        if let Some(active) = self.active {
            spec.active = active;
        }
        spec.checked(groups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{refusal::RefusalKind, state::MAX_NAME};

    fn time(text: &str) -> TimeOfDay {
        TimeOfDay::try_from(text.to_string()).unwrap()
    }

    fn weeknights() -> BlockSpec {
        BlockSpec { days: vec![Day::Monday, Day::Tuesday], start: time("21:00"), end: time("07:00") }
    }

    fn bedtime() -> ScheduleSpec {
        ScheduleSpec { name: "Bedtime".into(), groups: vec![GroupId::home()], blocks: vec![weeknights()], active: true }
    }

    fn refused(spec: ScheduleSpec) -> Refusal {
        spec.checked(&GroupId::built_in()).unwrap_err()
    }

    #[test]
    fn a_time_of_day_is_hh_mm_on_a_24_hour_clock() {
        assert_eq!(time("00:00").to_string(), "00:00");
        assert_eq!(time("23:59").to_string(), "23:59");
        for wrong in ["24:00", "12:60", "9:00", "09:00:00", "0900", "ab:cd", ""] {
            assert!(TimeOfDay::try_from(wrong.to_string()).is_err(), "{wrong:?} was taken");
        }
    }

    #[test]
    fn a_schedule_reads_from_json_as_a_client_writes_it_and_is_active_unless_it_says_otherwise() {
        let json = serde_json::json!({
            "name": "Bedtime",
            "groups": ["home"],
            "blocks": [{ "days": ["monday", "tuesday"], "start": "21:00", "end": "07:00" }],
        });

        let spec: ScheduleSpec = serde_json::from_value(json.clone()).unwrap();

        assert_eq!(spec, bedtime());
        let mut written = json;
        written["active"] = true.into();
        assert_eq!(serde_json::to_value(&spec).unwrap(), written);
    }

    #[test]
    fn a_checked_schedule_has_its_name_trimmed_each_group_once_and_its_days_in_order() {
        let mut spec = bedtime();
        spec.name = "  Bedtime ".into();
        spec.groups = vec![GroupId::visitors(), GroupId::home(), GroupId::visitors()];
        spec.blocks[0].days = vec![Day::Sunday, Day::Monday, Day::Sunday];

        let checked = spec.checked(&GroupId::built_in()).unwrap();

        assert_eq!(checked.name, "Bedtime");
        assert_eq!(checked.groups, vec![GroupId::visitors(), GroupId::home()]);
        assert_eq!(checked.blocks[0].days, vec![Day::Monday, Day::Sunday]);
    }

    #[test]
    fn a_schedule_needs_a_name_a_group_that_exists_a_block_and_a_day_in_each_block() {
        let named = |name: &str| ScheduleSpec { name: name.into(), ..bedtime() };
        for name in ["", "  ", &"x".repeat(MAX_NAME + 1)] {
            let refusal = refused(named(name));
            assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "invalid_name"));
            assert_eq!(refusal.message(), "A schedule's name needs 1 to 64 characters.");
        }

        let refusal = refused(ScheduleSpec { groups: vec![], ..bedtime() });
        assert_eq!((refusal.code(), refusal.message()), ("no_groups", "A schedule needs at least one access group."));

        let refusal = refused(ScheduleSpec { groups: vec![GroupId::home(), GroupId("garage".into())], ..bedtime() });
        assert_eq!((refusal.code(), refusal.message()), ("no_such_group", "There is no access group garage."));

        let refusal = refused(ScheduleSpec { blocks: vec![], ..bedtime() });
        assert_eq!((refusal.code(), refusal.message()), ("no_blocks", "A schedule needs at least one block."));

        let no_days = BlockSpec { days: vec![], ..weeknights() };
        let refusal = refused(ScheduleSpec { blocks: vec![weeknights(), no_days], ..bedtime() });
        assert_eq!(
            (refusal.code(), refusal.message()),
            ("no_days", "Each block of a schedule needs at least one day.")
        );
    }

    #[test]
    fn a_patch_replaces_the_fields_it_gives_and_is_checked_like_a_new_schedule() {
        let patch = ScheduleSpecPatch {
            name: Some("Night ".into()),
            groups: Some(vec![GroupId::untrusted()]),
            active: Some(false),
            ..Default::default()
        };

        let changed = patch.apply_to(&bedtime(), &GroupId::built_in()).unwrap();

        assert_eq!(
            changed,
            ScheduleSpec {
                name: "Night".into(),
                groups: vec![GroupId::untrusted()],
                blocks: vec![weeknights()],
                active: false
            }
        );
        let emptied = ScheduleSpecPatch { groups: Some(vec![]), ..Default::default() };
        assert_eq!(emptied.apply_to(&bedtime(), &GroupId::built_in()).unwrap_err().code(), "no_groups");
        assert_eq!(ScheduleSpecPatch::default().apply_to(&bedtime(), &GroupId::built_in()), Ok(bedtime()));
    }

    /// An access group's name, as the engine gives it to a summary.
    fn name(id: &GroupId) -> String {
        id.default_spec().map_or_else(|| id.to_string(), |spec| spec.name)
    }

    #[test]
    fn a_change_says_each_thing_it_did_and_what_the_schedule_is_now() {
        let before = bedtime();
        let with = |patch: ScheduleSpecPatch| patch.apply_to(&before, &GroupId::built_in()).unwrap();

        let off = with(ScheduleSpecPatch { active: Some(false), ..Default::default() });
        assert_eq!(off.summary_since(&before, name), "Deactivated schedule \"Bedtime\"");
        assert_eq!(before.summary_since(&off, name), "Activated schedule \"Bedtime\"");
        let renamed = with(ScheduleSpecPatch { name: Some("Night".into()), active: Some(false), ..Default::default() });
        assert_eq!(
            renamed.summary_since(&before, name),
            "Renamed schedule \"Bedtime\" to \"Night\" and deactivated it"
        );
        let groups = Some(vec![GroupId::visitors(), GroupId::untrusted(), GroupId::home()]);
        let moved = with(ScheduleSpecPatch { groups, ..Default::default() });
        assert_eq!(
            moved.summary_since(&before, name),
            "Set schedule \"Bedtime\" to cover Visitors, Untrusted and Home"
        );
        use Day::*;
        let all = vec![Sunday, Monday, Tuesday, Wednesday, Thursday, Friday, Saturday];
        let every_day = BlockSpec { days: all, start: time("22:00"), end: time("06:30") };
        let blocks = Some(vec![weeknights(), every_day]);
        let hours = with(ScheduleSpecPatch { blocks, groups: Some(vec![GroupId::visitors()]), ..Default::default() });
        assert_eq!(
            hours.summary_since(&before, name),
            "Set schedule \"Bedtime\" to cover Visitors and set it to 21:00–07:00 on Monday and Tuesday; \
             22:00–06:30 every day"
        );
    }

    #[test]
    fn a_new_schedule_gets_the_next_number() {
        assert_eq!(ScheduleId::next([]), ScheduleId("1".into()));
        let taken = [ScheduleId("2".into()), ScheduleId("10".into()), ScheduleId("9".into())];
        assert_eq!(ScheduleId::next(&taken), ScheduleId("11".into()));
        let mut ordered = taken.to_vec();
        ordered.sort_by(|a, b| a.order().cmp(&b.order()));
        assert_eq!(ordered, [ScheduleId("2".into()), ScheduleId("9".into()), ScheduleId("10".into())]);
    }
}
