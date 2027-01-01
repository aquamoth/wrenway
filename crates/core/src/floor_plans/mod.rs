//! The home's floor plans behind the network map, and where items are placed on it (#419): kept in an
//! SQLite file of their own beside the store, [`FILE`] (ADR 0020), so they are in no revision and in no
//! configuration file.
//!
//! What was uploaded is never kept or served: an image is decoded as an icon is ([`crate::uploads`]),
//! made at most [`SIDE`] pixels a side, and encoded again from its pixels alone.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use image::{DynamicImage, ImageEncoder, ImageFormat, codecs};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    measuring::Measured,
    own_file,
    refusal::Refusal,
    resources::{
        FloorPlan, FloorPlanImage, FloorPlans, FloorPlansSpec, FloorPlansSpecPatch, FloorPlansStatus, Measurement,
        Place, Spot,
    },
    state::InfrastructureId,
    uploads::{self, Refused, hash_of},
};

/// The file's name, beside the store.
pub const FILE: &str = "floor-plans.sqlite";

const MIGRATIONS: &[&str] =
    &[include_str!("migrations/0001_floor_plans.sql"), include_str!("migrations/0002_measurements.sql")];

/// How many migrations the file has had.
pub const SCHEMA_VERSION: usize = MIGRATIONS.len();

/// The most bytes an upload may have: 10 MB.
pub const MOST_BYTES: usize = 10 * 1024 * 1024;

/// The longest side of the image kept, in pixels.
pub const SIDE: u32 = 2400;

/// The most bytes a PNG is kept at: a larger one, such as a photo's, is kept as a JPEG.
const MOST_PNG: usize = 2 * 1024 * 1024;

/// How long an image no plan names is kept after its upload, in seconds: a day, for the owner to be done
/// arranging.
pub const UNNAMED_KEPT_FOR: i64 = 24 * 60 * 60;

/// The most plans and places there may be.
const MOST_PLANS: usize = 50;
const MOST_PLACES: usize = 5000;

/// The most measurements kept: the oldest go first.
const MOST_MEASUREMENTS: usize = 2000;

/// How near a measurement is another one of the same place, which it replaces: in parts of the plan's
/// width and height. Little, so that one on either side of a wall are two.
const SAME_PLACE: f64 = 0.02;

/// How far out something may be on the map, and how wide a plan may be drawn, in the map's units.
const FAR: f64 = 1_000_000.0;
const WIDTHS: std::ops::RangeInclusive<f64> = 10.0..=100_000.0;
/// The levels a plan can be on, the ground floor being 0.
const LEVELS: std::ops::RangeInclusive<i32> = -99..=99;

/// An image as it is kept.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub about: FloorPlanImage,
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
}

/// What is kept of the upload `bytes`: a JPEG stays one, anything else is a PNG while that isn't too
/// large.
pub fn keep(bytes: &[u8]) -> Result<Image, Refused> {
    let (format, picture) = uploads::decoded(bytes, MOST_BYTES)?;
    let picture = match picture.width().max(picture.height()) > SIDE {
        // It averages the pixels as it goes, so it needs no memory but the picture's.
        true => picture.thumbnail(SIDE, SIDE),
        false => picture,
    };
    let (width, height) = (picture.width(), picture.height());
    let png = (format != ImageFormat::Jpeg).then(|| png(&picture)).filter(|png| png.len() <= MOST_PNG);
    let (media_type, bytes) = match png {
        Some(png) => ("image/png", png),
        None => ("image/jpeg", jpeg(picture)),
    };
    Ok(Image { about: FloorPlanImage { id: hash_of(&bytes), width, height }, media_type, bytes })
}

fn png(picture: &DynamicImage) -> Vec<u8> {
    let picture = picture.to_rgba8();
    let mut png = Vec::new();
    codecs::png::PngEncoder::new(&mut png)
        .write_image(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgba8)
        .expect("an image in memory encodes");
    png
}

/// `picture` as a JPEG, on white where it is see-through.
fn jpeg(picture: DynamicImage) -> Vec<u8> {
    let picture = match picture.color().has_alpha() {
        false => picture.into_rgb8(),
        true => {
            let picture = picture.into_rgba8();
            image::RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
                let [r, g, b, a] = picture.get_pixel(x, y).0.map(u32::from);
                image::Rgb([r, g, b].map(|c| ((c * a + 255 * (255 - a)) / 255) as u8))
            })
        }
    };
    let mut jpeg = Vec::new();
    codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
        .write_image(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgb8)
        .expect("an image in memory encodes");
    jpeg
}

/// `spec` with `patch` made, or why it can't be. That each image is kept is [`Kept::save`]'s to tell.
fn patched(spec: FloorPlansSpec, patch: FloorPlansSpecPatch) -> Result<FloorPlansSpec, Refusal> {
    let spec = FloorPlansSpec { plans: patch.plans.unwrap_or(spec.plans), places: patch.places.unwrap_or(spec.places) };
    let invalid = |why: String| Err(Refusal::invalid("invalid_floor_plans", why));
    if spec.plans.len() > MOST_PLANS || spec.places.len() > MOST_PLACES {
        return invalid(format!("There can be at most {MOST_PLANS} floor plans and {MOST_PLACES} places."));
    }
    let mut ids = BTreeSet::new();
    for FloorPlan { id, x, y, width, turns, level, .. } in &spec.plans {
        let named = (1..=64).contains(&id.len())
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && ids.insert(id.as_str());
        if !named {
            return invalid(format!("Each floor plan needs an id of its own, unlike {id:?}."));
        }
        // A number that is none is in no range.
        if !(on_the_map(*x) && on_the_map(*y) && WIDTHS.contains(width) && *turns <= 3) {
            return invalid(format!("Floor plan {id} can't be drawn there."));
        }
        if !LEVELS.contains(level) {
            return invalid(format!("Floor plan {id} can't be on level {level}."));
        }
    }
    let mut items = BTreeSet::new();
    for Place { item, plan, x, y } in &spec.places {
        if !items.insert(item) {
            return invalid("An item can be in one place only.".into());
        }
        let there = match plan {
            Some(plan) if !ids.contains(plan.as_str()) => {
                return invalid(format!("An item is placed on floor plan {plan:?}, which there isn't."));
            }
            Some(_) => (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y),
            None => on_the_map(*x) && on_the_map(*y),
        };
        if !there {
            return invalid("An item can't be placed there.".into());
        }
    }
    Ok(spec)
}

fn on_the_map(at: f64) -> bool {
    (-FAR..=FAR).contains(&at)
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("the floor plans' file: {0}")]
    File(String),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::File(e.to_string())
    }
}

/// The floor plans as they are kept.
#[derive(Default)]
pub struct Kept {
    /// Where the file is; `None` for one in memory, as a test's.
    path: Option<PathBuf>,
    db: Option<Connection>,
}

impl Kept {
    /// Kept in the file at `path`. It is opened when it is first needed, and made with the first upload.
    pub fn at(path: &Path) -> Kept {
        Kept { path: Some(path.to_path_buf()), db: None }
    }

    /// The database; `None` while there is no file, unless it is to be `made`. One that is damaged, or
    /// that a newer core wrote, is set aside, and a new one made. One that can't be opened for another
    /// reason is an error, and tried again the next time.
    fn db(&mut self, made: bool) -> Result<Option<&mut Connection>, Error> {
        if self.db.is_none() {
            let db = match &self.path {
                Some(path) if !made && !path.exists() => return Ok(None),
                Some(path) => opened(path)?,
                None => own_file::migrated(Connection::open_in_memory()?, MIGRATIONS)?,
            };
            self.db = Some(db);
        }
        Ok(self.db.as_mut())
    }

    /// The plans, their images' sizes, and the places.
    pub fn read(&mut self) -> Result<FloorPlans, Error> {
        match self.db(false)? {
            Some(db) => read(db),
            None => Ok(FloorPlans::default()),
        }
    }

    /// Keeps `image`, uploaded at `now` (seconds since 1970, where anyone can tell), and drops those
    /// uploaded more than a day ago that no plan names.
    pub fn keep(&mut self, image: &Image, now: Option<i64>) -> Result<(), Error> {
        let db = self.db(true)?.expect("made");
        let named = images_of(&read(db)?.spec);
        let Image { about: FloorPlanImage { id, width, height }, media_type, bytes } = image;
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO images (hash, bytes, media_type, width, height, uploaded_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (hash) DO UPDATE SET uploaded_at = excluded.uploaded_at",
            params![id, bytes, media_type, width, height, now],
        )?;
        if let Some(now) = now {
            let old: Vec<String> = tx
                .prepare("SELECT hash FROM images WHERE uploaded_at IS NULL OR uploaded_at < ?1")?
                .query_map([now - UNNAMED_KEPT_FOR], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for hash in old.iter().filter(|hash| *hash != id && !named.contains(*hash)) {
                tx.execute("DELETE FROM images WHERE hash = ?1", [hash])?;
            }
        }
        Ok(tx.commit()?)
    }

    /// An image's bytes and what they are.
    pub fn image(&mut self, hash: &str) -> Result<Option<(String, Vec<u8>)>, Error> {
        let Some(db) = self.db(false)? else { return Ok(None) };
        let image = "SELECT media_type, bytes FROM images WHERE hash = ?1";
        Ok(db.query_row(image, [hash], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    /// Makes `patch`, on the disk before it answers, and drops the images whose plans it took away.
    /// What was measured of an access point that `moved` in the home is of where it was, and goes too.
    /// What there is after it, and whether that is anything new.
    pub fn save(
        &mut self,
        patch: FloorPlansSpecPatch,
        moved: &[InfrastructureId],
    ) -> Result<(FloorPlans, bool), Error> {
        let before = self.read()?;
        let spec = patched(before.spec.clone(), patch)?;
        if spec == before.spec && moved.is_empty() {
            return Ok((before, false));
        }
        let db = self.db(true)?.expect("made");
        let tx = db.transaction()?;
        let named = images_of(&spec);
        for hash in &named {
            if !tx.prepare_cached("SELECT 1 FROM images WHERE hash = ?1")?.exists([hash])? {
                let why = "The router doesn't have the image of a floor plan: add the plan again.";
                return Err(Refusal::invalid("no_such_image", why).into());
            }
        }
        for hash in images_of(&before.spec).difference(&named) {
            tx.execute("DELETE FROM images WHERE hash = ?1", [hash])?;
        }
        // What was measured goes with its plan.
        let ids: Vec<&str> = spec.plans.iter().map(|plan| plan.id.as_str()).collect();
        let ids = serde_json::to_string(&ids).expect("the ids serialise");
        tx.execute("DELETE FROM measurements WHERE plan NOT IN (SELECT value FROM json_each(?1))", [ids])?;
        for Measurement { id, mut signals, .. } in before.status.measurements {
            let all = signals.len();
            signals.retain(|signal| !moved.contains(&signal.access_point));
            if signals.is_empty() {
                tx.execute("DELETE FROM measurements WHERE CAST(id AS TEXT) = ?1", [id])?;
            } else if signals.len() < all {
                let signals = serde_json::to_string(&signals).expect("the signals serialise");
                tx.execute("UPDATE measurements SET signals = ?2 WHERE CAST(id AS TEXT) = ?1", [id, signals])?;
            }
        }
        let json = serde_json::to_string(&spec).expect("the floor plans serialise");
        tx.execute("INSERT OR REPLACE INTO arrangement (id, spec) VALUES (1, ?1)", [json])?;
        tx.commit()?;
        Ok((read(db)?, true))
    }

    /// Whether `spot` is a place on a plan there is.
    pub fn can_measure(&mut self, spot: &Spot) -> Result<(), Error> {
        if !self.read()?.spec.plans.iter().any(|plan| plan.id == spot.plan) {
            return Err(Refusal::invalid("no_such_floor_plan", "This floor plan isn't there any more.").into());
        }
        if !((0.0..=1.0).contains(&spot.x) && (0.0..=1.0).contains(&spot.y)) {
            return Err(Refusal::invalid("invalid_floor_plans", "That isn't on the floor plan.").into());
        }
        Ok(())
    }

    /// Keeps what was `measured` at `now` (seconds since 1970, where anyone can tell), in place of what
    /// was measured there before. What there is after it.
    pub fn measured(&mut self, measured: &Measured, now: Option<i64>) -> Result<FloorPlans, Error> {
        self.can_measure(&measured.spot)?;
        let db = self.db(true)?.expect("made");
        let Spot { plan, x, y } = &measured.spot;
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM measurements WHERE plan = ?1 AND abs(x - ?2) < ?4 AND abs(y - ?3) < ?4",
            params![plan, x, y, SAME_PLACE],
        )?;
        let signals = serde_json::to_string(&measured.signals).expect("the signals serialise");
        tx.execute(
            "INSERT INTO measurements (plan, x, y, measured_at, signals) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![plan, x, y, now, signals],
        )?;
        tx.execute(
            "DELETE FROM measurements WHERE id NOT IN (SELECT id FROM measurements ORDER BY id DESC LIMIT ?1)",
            [MOST_MEASUREMENTS as i64],
        )?;
        tx.commit()?;
        read(db)
    }

    /// Removes the measurement `id`, or every one. What there is after it; `None` when there was none.
    pub fn forget_measured(&mut self, id: Option<&str>) -> Result<Option<FloorPlans>, Error> {
        let Some(db) = self.db(false)? else { return Ok(None) };
        let gone = match id {
            Some(id) => db.execute("DELETE FROM measurements WHERE CAST(id AS TEXT) = ?1", [id])?,
            None => db.execute("DELETE FROM measurements", [])?,
        };
        Ok(if gone > 0 { Some(read(db)?) } else { None })
    }
}

/// The images the plans name.
fn images_of(spec: &FloorPlansSpec) -> BTreeSet<String> {
    spec.plans.iter().map(|plan| plan.image.clone()).collect()
}

fn read(db: &Connection) -> Result<FloorPlans, Error> {
    let spec: Option<String> = db.query_row("SELECT spec FROM arrangement", [], |r| r.get(0)).optional()?;
    let spec: FloorPlansSpec = match spec {
        Some(spec) => serde_json::from_str(&spec).map_err(|e| Error::File(e.to_string()))?,
        None => return Ok(FloorPlans::default()),
    };
    let mut size = db.prepare_cached("SELECT width, height FROM images WHERE hash = ?1")?;
    let mut images = Vec::new();
    for id in images_of(&spec) {
        let found = size.query_row([&id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        images.extend(found.map(|(width, height)| FloorPlanImage { id, width, height }));
    }
    let measurements = db
        .prepare_cached("SELECT id, plan, x, y, measured_at, signals FROM measurements ORDER BY id")?
        .query_map([], |r| {
            Ok(Measurement {
                id: r.get::<_, i64>(0)?.to_string(),
                spot: Spot { plan: r.get(1)?, x: r.get(2)?, y: r.get(3)? },
                measured_at: r.get::<_, Option<i64>>(4)?.and_then(|at| jiff::Timestamp::from_second(at).ok()),
                signals: serde_json::from_str(&r.get::<_, String>(5)?)
                    .map_err(|e| rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, e.into()))?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(FloorPlans { spec, status: FloorPlansStatus { images, measurements } })
}

fn opened(path: &Path) -> Result<Connection, Error> {
    let open = || -> rusqlite::Result<Connection> {
        let db = Connection::open(path)?;
        db.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        db.pragma_update(None, "synchronous", "FULL")?;
        own_file::migrated(db, MIGRATIONS)
    };
    match open() {
        Err(e) if own_file::damaged(&e) || own_file::newer(&e) => {
            own_file::set_aside(path, "the floor plans", &e).map_err(Error::File)?;
            Ok(open()?)
        }
        opened => Ok(opened?),
    }
}

/// The names of every file the floor plans keep beside the store, which a factory reset erases.
pub fn files() -> impl Iterator<Item = String> {
    own_file::names(FILE)
}

#[cfg(test)]
mod tests;
