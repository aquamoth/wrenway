//! The REST resources as clients see them: an `id`, the `spec` people set and the `status` the
//! appliance observes and derives. [`crate::derive`] builds them; the API and the live updates
//! send them. One file per resource.

mod devices;

pub use devices::{Device, DeviceStatus};
