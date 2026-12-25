//! `org.wrenway.simulator.NameFilters`: what the box's resolver answers a device, by the name filters the
//! core handed. The simulator resolves nothing itself.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::NameAnswer;

use crate::world::World;

pub struct NameFiltersInterface(pub Arc<World>);

/// What the resolver answers.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Answered {
    // Whether it says that there is no such name.
    pub refused: bool,
    // The name it answers as instead, such as a search engine's own for safe search.
    pub instead: Option<String>,
}

#[zlink::interface("org.wrenway.simulator.NameFilters")]
impl NameFiltersInterface {
    /// The device `hardware_address` looks `name` up: what it is answered in the access group it is in.
    async fn look_up(&self, hardware_address: String, name: String) -> Result<Answered, NameFiltersError> {
        let Some(answer) = self.0.answered(&hardware_address, &name) else {
            return Err(NameFiltersError::NoSuchDevice { hardware_address });
        };
        println!("{hardware_address} looked {name} up: {answer:?}");
        Ok(match answer {
            NameAnswer::AsEver => Answered { refused: false, instead: None },
            NameAnswer::Refused => Answered { refused: true, instead: None },
            NameAnswer::Instead(by) => Answered { refused: false, instead: Some(by) },
        })
    }
}

#[zlink::proxy("org.wrenway.simulator.NameFilters")]
pub trait NameFiltersProxy {
    async fn look_up(
        &mut self,
        hardware_address: &str,
        name: &str,
    ) -> zlink::Result<Result<Answered, NameFiltersError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.NameFilters")]
pub enum NameFiltersError {
    /// No device with this hardware address has an address yet.
    NoSuchDevice { hardware_address: String },
}
