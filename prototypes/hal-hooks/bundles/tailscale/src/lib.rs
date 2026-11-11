//! PROTOTYPE. A Tailscale-style bundle, stub level.
//!
//! - This library is the *core-side plugin*: it declares the hook interface the bundle needs
//!   (`org.wrenway.plugin.tailscale.Tailscale1`), its types and IDL. The core links it.
//! - The `tailscale-hal-plugin` binary is the *HAL-side plugin*: one more Varlink service in the
//!   HAL socket directory, serving that interface against the real `tailscale` package (stubbed).
//!
//! Here the bundle declares its own hooks and both halves share this crate. Whether the core
//! plugin or the HAL plugin should declare them is left open (README, open questions).

use serde::{Deserialize, Serialize};

pub const TAILSCALE1: &str = "org.wrenway.plugin.tailscale.Tailscale1";
pub const IDL: &str = "\
# PROTOTYPE. The Tailscale bundle's own hook: declarative, like the HAL's areas.
interface org.wrenway.plugin.tailscale.Tailscale1

type TailscaleState (enabled: bool, advertise_groups: []string, exit_node: bool)

method Apply(desired: TailscaleState) -> (summary: string)

method Status() -> (backend: string, address: ?string)

error Failed (message: string)
";

/// The bundle's area: part of every revision, converged like the HAL's areas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TailscaleState {
    pub enabled: bool,
    /// Access groups whose subnets are advertised to the tailnet.
    pub advertise_groups: Vec<String>,
    pub exit_node: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TailscaleStatus {
    pub backend: String,
    pub address: Option<String>,
}

/// What a core-side plugin tells the core about itself.
pub struct CorePlugin {
    pub name: &'static str,
    /// Interfaces some HAL plugin must serve before this plugin can be switched on.
    pub needs: &'static [&'static str],
}

pub const CORE_PLUGIN: CorePlugin = CorePlugin { name: "tailscale", needs: &[TAILSCALE1] };

/// The HAL plugin's socket, in the HAL socket directory, named after its interface.
pub fn socket_name() -> String {
    format!("{TAILSCALE1}.sock")
}
