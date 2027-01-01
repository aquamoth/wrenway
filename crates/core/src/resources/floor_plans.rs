use serde::{Deserialize, Serialize};

use crate::state::InfrastructureId;

/// The home's floor plans, drawn behind the network map, and where items are placed on the map (#419).
/// There is one, for the whole home. It is no part of the configuration: it is in no revision and in no
/// configuration file.
///
/// Positions are in the map's own units, x to the right and y down, with the router at 0,0 while it isn't
/// placed. A device's icon is 38 units across.
#[derive(Debug, Clone, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct FloorPlans {
    pub spec: FloorPlansSpec,
    pub status: FloorPlansStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct FloorPlansSpec {
    /// The plans, each drawn over those before it.
    pub plans: Vec<FloorPlan>,
    /// Where items are placed. An item with no place here sits by what it hangs off.
    pub places: Vec<Place>,
}

/// A floor plan: a floor, or another building.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FloorPlan {
    /// Its id, which the client picks: 1 to 64 letters, digits, `-` and `_`.
    #[schema(example = "ground-floor")]
    pub id: String,
    /// Its image: the hash that `POST /floor-plans/images` answered.
    pub image: String,
    /// Where its middle is.
    pub x: f64,
    pub y: f64,
    /// How wide the image is drawn, before it is turned. Its height follows.
    pub width: f64,
    /// How many quarter turns clockwise it is turned, 0 to 3.
    #[schema(maximum = 3)]
    pub turns: u8,
    /// Which floor of the home it is of: 0 is the ground floor, 1 the one above it, -1 the basement, from
    /// -99 to 99 (#519). Several plans can be on one. Plans on different levels lie over each other on the
    /// map, so that a point of it is right above the same point on the level below.
    #[serde(default)]
    #[schema(required = true, minimum = -99, maximum = 99)]
    pub level: i32,
}

/// Where an item is placed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub item: PlacedItem,
    /// The plan it sticks to, by id; null for a spot on the map itself.
    pub plan: Option<String>,
    /// On a plan, how far from its image's left edge, as a part of its width (0 to 1), before the plan is
    /// turned. Otherwise where on the map.
    pub x: f64,
    /// On a plan, how far from its image's top edge, as a part of its height (0 to 1), before the plan is
    /// turned. Otherwise where on the map.
    pub y: f64,
}

/// What is placed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlacedItem {
    Device {
        /// The device's id.
        id: String,
    },
    /// The appliance, a switch, an access point or an inferred switch.
    Infrastructure {
        /// The item's id.
        id: String,
    },
    /// Where the internet comes into the home.
    Internet,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct FloorPlansStatus {
    /// The images the plans name.
    pub images: Vec<FloorPlanImage>,
    /// Where the Wi-Fi was measured, oldest first (#421).
    pub measurements: Vec<Measurement>,
}

/// An image of a floor plan, as the router keeps it: one it encoded itself, at most 2400 pixels a side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct FloorPlanImage {
    /// The SHA-256 of what is kept, in lowercase hex: where it is served, `GET /floor-plans/images/{hash}`.
    pub id: String,
    /// Its size in pixels.
    pub width: u32,
    pub height: u32,
}

/// A change to the floor plans: each list as it is to be, whole. One left out stays as it is.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FloorPlansSpecPatch {
    pub plans: Option<Vec<FloorPlan>>,
    pub places: Option<Vec<Place>>,
}

/// A place on a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    /// The plan, by id.
    pub plan: String,
    /// How far from its image's left edge, as a part of its width (0 to 1), before the plan is turned.
    pub x: f64,
    /// How far from its image's top edge, as a part of its height (0 to 1), before the plan is turned.
    pub y: f64,
}

/// What the Wi-Fi was like at one place on a plan (#421).
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Measurement {
    pub id: String,
    pub spot: Spot,
    /// Null when nobody could tell the time.
    pub measured_at: Option<jiff::Timestamp>,
    /// Each access point's signal on each band that was measured there. One that isn't here wasn't
    /// measured, which doesn't mean it can't be heard.
    pub signals: Vec<MeasuredSignal>,
}

/// An access point's signal on one band.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct MeasuredSignal {
    pub access_point: InfrastructureId,
    /// The band, in GHz.
    pub band: Band,
    #[schema(example = -62)]
    pub signal_dbm: i32,
    pub heard_by: HeardBy,
}

/// A Wi-Fi band, in GHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema)]
pub enum Band {
    #[serde(rename = "2.4")]
    Two,
    #[serde(rename = "5")]
    Five,
    #[serde(rename = "6")]
    Six,
}

impl From<wrenway_adoption::Band> for Band {
    fn from(band: wrenway_adoption::Band) -> Self {
        match band {
            wrenway_adoption::Band::Two => Band::Two,
            wrenway_adoption::Band::Five => Band::Five,
            wrenway_adoption::Band::Six => Band::Six,
        }
    }
}

/// Which end heard the signal. The two differ, as a phone sends weaker than an access point does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeardBy {
    /// The phone heard the access point, and told.
    Phone,
    /// The access point heard the phone, which didn't tell.
    AccessPoint,
}

/// How measuring goes with the phone that asks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Measuring {
    /// Why nothing is measured now; null while it is, or the phone is still looked for.
    pub trouble: Option<MeasuringTrouble>,
    /// The access points that can measure.
    pub access_points: Vec<InfrastructureId>,
    /// Where the phone is on the Wi-Fi: null until it is found.
    pub on: Option<MeasuredSignal>,
    /// The place it stands at.
    pub place: Option<MeasuringPlace>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasuringTrouble {
    /// The router can't tell which device asks.
    UnknownDevice,
    /// No access point can measure, or none answers.
    NoAccessPoint,
    /// The device isn't on the Wi-Fi of an access point that can.
    NotOnWifi,
}

/// The place that is being measured.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct MeasuringPlace {
    pub spot: Spot,
    /// What was measured there so far.
    pub signals: Vec<MeasuredSignal>,
    /// Whether it is done, and kept.
    pub done: bool,
    /// How long it takes at most until it is done, in seconds. It may be done sooner.
    pub seconds_left: u32,
}
