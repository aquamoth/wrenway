//! Plugins without a box (`docs/design/plugins.md`):
//!
//! - [`Published`]: a folder with the example plugin's files and the index, signed by a key of its own,
//!   as the project publishes its plugins. A core is pointed at it with `--plugins-from`.
//! - [`Host`]: the HAL's side of the plugins area. It checks and unpacks real plugin files, and serves the
//!   real plugin interface for each that runs, on a socket of its own.
//!
//! A plugin's program here is a line of text, [`Program`], that says how it behaves, so that nothing of
//! another process is needed, on Windows either.

mod host;
mod program;
mod published;

pub use host::{FREE, Host};
pub use program::{Program, elsewhere};
pub use published::{Listing, Published, VERSIONS};
