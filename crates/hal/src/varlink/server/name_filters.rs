use std::sync::Arc;

use crate::{Hal, HalError, NameFilter, NameFilters, NameInstead};

pub(super) struct NameFiltersInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.NameFilters", types = [NameFilters, NameFilter, NameInstead])]
impl NameFiltersInterface {
    /// Converge the name filters to this whole desired state.
    async fn apply(&self, desired: NameFilters) -> Result<(), NameFiltersError> {
        self.0.apply_name_filters(desired).await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.NameFilters")]
pub(super) enum NameFiltersError {
    Failed { message: String },
}

impl From<HalError> for NameFiltersError {
    fn from(e: HalError) -> Self {
        NameFiltersError::Failed { message: e.to_string() }
    }
}
