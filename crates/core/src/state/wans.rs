use serde::{Deserialize, Serialize};

use crate::refusal::Refusal;

/// A change to the WAN's spec, as a client writes it. A field left out stays as it is.
// Serialized too, since a changeset's preview hands its operations back: a field left out is left
// out there as well, so the operation reads back as it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WanSpecPatch {
    /// Makes this port the WAN by hand, by the number printed on the box: any port the box has,
    /// with a lease or not. From then on the appliance no longer picks the WAN by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = 4)]
    pub port: Option<u32>,
}

impl WanSpecPatch {
    /// The WAN port set by hand once this change is made, from the one set by hand now (`None` while
    /// the appliance picks it) and the box's ports (`None` while no HAL has named them), or why the
    /// change can't be made.
    pub fn apply_to(&self, by_hand: Option<u32>, ports: Option<&[u32]>) -> Result<Option<u32>, Refusal> {
        let Some(port) = self.port else {
            return Ok(by_hand);
        };
        let Some(ports) = ports else {
            return Err(Refusal::invalid(
                "ports_unknown",
                "The appliance can't see its ports yet, so the WAN can't be set. Try again in a moment.",
            ));
        };
        if !ports.contains(&port) {
            return Err(Refusal::invalid("no_such_port", format!("The box has no port {port}.")));
        }
        Ok(Some(port))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: &[u32] = &[1, 2, 3, 4];

    fn by_hand(port: u32) -> WanSpecPatch {
        WanSpecPatch { port: Some(port) }
    }

    #[test]
    fn any_port_of_the_box_can_be_set_by_hand_over_the_pick_or_an_earlier_choice() {
        assert_eq!(by_hand(4).apply_to(None, Some(BOX)), Ok(Some(4)));
        assert_eq!(by_hand(1).apply_to(Some(4), Some(BOX)), Ok(Some(1)));
    }

    #[test]
    fn a_port_the_box_does_not_have_is_refused() {
        for port in [0, 5, 9] {
            let refusal = by_hand(port).apply_to(None, Some(BOX)).unwrap_err();
            assert_eq!(refusal.code(), "no_such_port", "for port {port}");
            assert_eq!(refusal.message(), format!("The box has no port {port}."));
        }
    }

    #[test]
    fn while_the_ports_are_unknown_no_port_can_be_set() {
        assert_eq!(by_hand(2).apply_to(None, None).unwrap_err().code(), "ports_unknown");
    }

    #[test]
    fn a_patch_without_a_port_leaves_the_choice_as_it_is() {
        assert_eq!(WanSpecPatch::default().apply_to(Some(3), None), Ok(Some(3)));
        assert_eq!(WanSpecPatch::default().apply_to(None, Some(BOX)), Ok(None));
    }
}
