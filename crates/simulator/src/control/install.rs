//! `org.wrenway.simulator.Install`: the simulated box's disks, and its install stick, which is pulled
//! to finish an install.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::Disk;

use crate::world::World;

pub struct InstallInterface(pub Arc<World>);

/// A disk put in the box, as the HAL lists it.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Added {
    pub disk: Disk,
}

/// The disk the box restarted from, installed, once the stick was pulled.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Pulled {
    pub installed_on: String,
}

#[zlink::interface("org.wrenway.simulator.Install", types = [Disk])]
impl InstallInterface {
    /// A disk is put in the box: an NVMe disk of `model` and `size`, in bytes or with GB or TB as
    /// printed on disks (`500GB`, `1TB`), in the next slot on the board. The HAL lists it while the
    /// box runs live, after the stick it runs from.
    async fn add_disk(
        &self,
        model: String,
        size: String,
        serial: Option<String>,
        installed: bool,
    ) -> Result<Added, InstallError> {
        let size_bytes = bytes(&size).ok_or(InstallError::InvalidSize { size })?;
        let disk = self.0.add_disk(model, size_bytes, serial, installed);
        println!("a disk is in the box: {}", serde_json::to_string(&disk).unwrap_or_default());
        Ok(Added { disk })
    }

    /// The stick is pulled, once an install made a disk ready: the box restarts from that disk,
    /// installed, no longer live. Refused (`NotInstalled`) while no install has made a disk ready.
    async fn stick_out(&self) -> Result<Pulled, InstallError> {
        let installed_on = self.0.stick_out().ok_or(InstallError::NotInstalled)?;
        println!("the stick is out: the box restarts from {installed_on}");
        Ok(Pulled { installed_on })
    }
}

/// A size in bytes, from bytes, or GB or TB as disks are sold (decimal).
fn bytes(size: &str) -> Option<u64> {
    let size = size.trim();
    let (number, unit) = match size.find(|c: char| c.is_ascii_alphabetic()) {
        Some(at) => (&size[..at], size[at..].trim().to_ascii_uppercase()),
        None => (size, String::new()),
    };
    let number: f64 = number.trim().parse().ok().filter(|n: &f64| *n > 0.0)?;
    let unit = match unit.as_str() {
        "" | "B" => 1.0,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((number * unit) as u64)
}

#[zlink::proxy("org.wrenway.simulator.Install")]
pub trait InstallProxy {
    async fn add_disk(
        &mut self,
        model: &str,
        size: &str,
        serial: Option<&str>,
        installed: bool,
    ) -> zlink::Result<Result<Added, InstallError>>;
    async fn stick_out(&mut self) -> zlink::Result<Result<Pulled, InstallError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Install")]
pub enum InstallError {
    /// A size is bytes, or a number with GB or TB.
    InvalidSize { size: String },
    /// No install has made a disk ready: there is nothing for the stick's pull to finish.
    NotInstalled,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_bytes_or_gb_or_tb_as_printed_on_disks() {
        assert_eq!(bytes("500GB"), Some(500_000_000_000));
        assert_eq!(bytes("1 TB"), Some(1_000_000_000_000));
        assert_eq!(bytes("1.5tb"), Some(1_500_000_000_000));
        assert_eq!(bytes("34359738368"), Some(34_359_738_368));
        assert_eq!(bytes("big"), None);
        assert_eq!(bytes("5 PB"), None);
    }
}
