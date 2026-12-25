//! `org.wrenway.simulator.NameFilters`: what the box's resolver answers a device, by the name filters the
//! core handed, and the lists of names those are made of, for a core started with `--name-lists-from` on the
//! simulator's folder. The simulator resolves nothing itself.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_fakes::name_lists::NameLists;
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

/// Done.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Said {
    // What is so from now on, in words.
    pub now: String,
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

    /// The lists can be fetched, that of adult sites with `made_up` more names than its own.
    async fn publish_lists(&self, made_up: u32) -> Result<Said, NameFiltersError> {
        self.lists()?.family_filter(made_up as usize).map_err(failed)?;
        said(format!("the lists of names can be fetched, with {made_up} more"))
    }

    /// None of the lists can be fetched, as without the internet.
    async fn lose_lists(&self) -> Result<Said, NameFiltersError> {
        self.lists()?.none().map_err(failed)?;
        said("the lists of names can't be fetched".into())
    }
}

impl NameFiltersInterface {
    fn lists(&self) -> Result<&NameLists, NameFiltersError> {
        self.0.name_lists().ok_or_else(|| NameFiltersError::Failed { why: "it publishes no lists".into() })
    }
}

fn failed(e: std::io::Error) -> NameFiltersError {
    NameFiltersError::Failed { why: e.to_string() }
}

fn said(now: String) -> Result<Said, NameFiltersError> {
    println!("{now}");
    Ok(Said { now })
}

#[zlink::proxy("org.wrenway.simulator.NameFilters")]
pub trait NameFiltersProxy {
    async fn look_up(
        &mut self,
        hardware_address: &str,
        name: &str,
    ) -> zlink::Result<Result<Answered, NameFiltersError>>;
    async fn publish_lists(&mut self, made_up: u32) -> zlink::Result<Result<Said, NameFiltersError>>;
    async fn lose_lists(&mut self) -> zlink::Result<Result<Said, NameFiltersError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.NameFilters")]
pub enum NameFiltersError {
    /// No device with this hardware address has an address yet.
    NoSuchDevice { hardware_address: String },
    /// This computer failed at it.
    Failed { why: String },
}
