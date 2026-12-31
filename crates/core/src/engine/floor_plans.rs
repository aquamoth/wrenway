//! The home's floor plans behind the network map (#419): kept in a file of their own
//! ([`crate::floor_plans`]), changed by the root account alone, and no revision.

use std::path::Path;

use super::*;
use crate::{
    floor_plans::{self, Kept},
    resources::{FloorPlanImage, FloorPlans, FloorPlansSpecPatch},
    uploads::Refused,
};

impl Engine {
    /// Keeps the floor plans in the file at `path` from now on.
    pub fn keeps_floor_plans_in(&self, path: &Path) {
        *lock(&self.floor_plans) = Kept::at(path);
    }

    /// The floor plans, and where items are placed. None while their file can't be read, which is
    /// logged: the map is drawn without them.
    pub fn floor_plans(&self) -> FloorPlans {
        lock(&self.floor_plans).read().unwrap_or_else(|e| {
            tracing::warn!("the floor plans can't be read now: {e}");
            FloorPlans::default()
        })
    }

    /// Changes them. What was measured of the access points that `moved` in the home goes.
    pub fn update_floor_plans(
        &self,
        patch: FloorPlansSpecPatch,
        moved: &[InfrastructureId],
        by: Option<Author>,
    ) -> Result<FloorPlans, Error> {
        the_root(by, "arrange the network map")?;
        // Told under the lock, so clients hear the changes in the order they were made.
        let mut kept = lock(&self.floor_plans);
        let (now, new) = kept.save(patch, moved)?;
        if new {
            self.announce(Changed::FloorPlans(now.clone()));
        }
        Ok(now)
    }

    /// Keeps the image `bytes` for a floor plan, decoded and encoded again one at a time, on a thread of
    /// its own. It is drawn once a plan names it.
    pub async fn upload_floor_plan(&self, bytes: Vec<u8>, by: Option<Author>) -> Result<FloorPlanImage, Error> {
        the_root(by, "arrange the network map")?;
        let image = {
            let _turn = self.decoding.acquire().await.expect("the semaphore is never closed");
            tokio::task::spawn_blocking(move || floor_plans::keep(&bytes)).await.expect("decoding never panics")
        };
        let image = image.map_err(|refused| match refused {
            Refused::TooLarge => floor_plan_too_large(),
            refused => icons::refusal_of(refused),
        })?;
        let conn = self.connection.lock().await;
        let now = self.read_clock(&conn).await.map(|reading| reading.now.timestamp().as_second());
        lock(&self.floor_plans).keep(&image, now)?;
        Ok(image.about)
    }

    /// An image's media type and its bytes, while it is kept.
    pub fn floor_plan_image(&self, hash: &str) -> Result<Option<(String, Vec<u8>)>, Error> {
        Ok(lock(&self.floor_plans).image(hash)?)
    }
}

impl From<floor_plans::Error> for Error {
    fn from(e: floor_plans::Error) -> Self {
        match e {
            floor_plans::Error::Refused(refusal) => Error::Refused(refusal),
            e => Error::FloorPlans(e.to_string()),
        }
    }
}

/// An upload larger than [`floor_plans::MOST_BYTES`]. The API answers it with 413, as the body limit does.
pub fn floor_plan_too_large() -> Refusal {
    Refusal::invalid("too_large", "This image is larger than 10 MB: choose a smaller one.")
}
