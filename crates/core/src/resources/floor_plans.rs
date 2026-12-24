use serde::{Deserialize, Serialize};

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
