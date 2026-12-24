//! Uploaded icons (#225): an image of one's own, kept apart from the state by its hash, while the
//! current state or any revision names it.

use super::*;
use crate::uploads::{self, Refused};

/// How long an image nobody names yet is kept after its upload: the client names it in a change
/// right after, and one it never names goes with a later upload, or at the core's next start.
pub const UNNAMED_KEPT_FOR: jiff::SignedDuration = jiff::SignedDuration::from_hours(1);

impl Engine {
    /// Keeps the image `bytes` as an icon: decoded and encoded again as a square PNG of the core's
    /// own ([`uploads::keep`]), one at a time, on a thread of its own. Answers its hash, and whether
    /// it is new (the same image may be uploaded again). It changes nothing anyone set, so it is no
    /// revision: a change that names it is.
    ///
    /// Every image nobody named for an hour, by the HAL's clock, is removed with it.
    pub async fn upload_icon(&self, bytes: Vec<u8>) -> Result<(String, bool), Error> {
        let kept = {
            let _turn = self.decoding.acquire().await.expect("the semaphore is never closed");
            tokio::task::spawn_blocking(move || uploads::keep(&bytes)).await.expect("decoding never panics")
        };
        let kept = kept.map_err(|refused| Error::Refused(refusal_of(refused)))?;
        // Under the connection lock, as every change is checked and saved: an image a change is about
        // to name is never removed meanwhile.
        let conn = self.connection.lock().await;
        let now = self.read_clock(&conn).await.map(|reading| reading.now.timestamp());
        let mut store = self.store();
        let new = store.keep_icon(&kept.hash, &kept.png, now)?;
        if new {
            tracing::info!("an icon was uploaded: {} ({} bytes)", kept.hash, kept.png.len());
        }
        if let Some(now) = now {
            log_removed(&store.remove_unnamed_icons(Some(now - UNNAMED_KEPT_FOR))?);
        }
        Ok((kept.hash, new))
    }

    /// The PNG of the uploaded icon `hash`, while it is kept.
    pub fn icon(&self, hash: &str) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.store().icon(hash)?)
    }

    /// Keeps the uploaded icons a restored configuration's `state` names, from the file's `store`, so
    /// the restore shows them. Only an image the core keeps is taken ([`uploads::is_kept_as`]); one
    /// the file lacks is left out, and the item shows its default.
    pub(super) fn keep_restored_icons(
        &self,
        file: &SqliteStore,
        state: &state::State,
        now: Option<jiff::Timestamp>,
    ) -> Result<(), Error> {
        let mut store = self.store();
        for hash in state::icons::uploads_named(state) {
            match file.icon(hash)? {
                Some(png) if uploads::is_kept_as(&png, hash) => {
                    store.keep_icon(hash, &png, now)?;
                }
                _ => tracing::warn!("the restored configuration names an icon it doesn't hold: {hash}"),
            }
        }
        Ok(())
    }
}

/// Removes every uploaded icon nobody names from `store`, as the core starts: nothing can be about to
/// name one then.
pub(super) fn remove_unnamed_icons(store: &mut dyn Store) {
    match store.remove_unnamed_icons(None) {
        Ok(removed) => log_removed(&removed),
        Err(e) => tracing::warn!("the icons nobody names weren't removed: {e}"),
    }
}

fn log_removed(removed: &[String]) {
    for hash in removed {
        tracing::info!("an icon nobody names was removed: {hash}");
    }
}

/// Why an upload isn't kept, for people.
pub(super) fn refusal_of(refused: Refused) -> Refusal {
    match refused {
        Refused::TooLarge => too_large(),
        Refused::NotAnImage => Refusal::invalid("not_an_image", "Choose a PNG, JPEG or WebP image."),
        Refused::Unreadable => Refusal::invalid("unreadable_image", "This image is damaged: choose another."),
        Refused::TooManyPixels => {
            Refusal::invalid("too_many_pixels", "This image has too many pixels: choose one of at most 16 megapixels.")
        }
    }
}

/// An upload larger than [`uploads::MOST_BYTES`]. The API answers it with 413, as the body limit does.
pub fn too_large() -> Refusal {
    Refusal::invalid("too_large", "This image is larger than 1 MB: choose a smaller one.")
}
