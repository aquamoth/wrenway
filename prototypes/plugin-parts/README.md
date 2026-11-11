# Prototype: how plugins, the core, the HAL and the OS fit together

A throwaway, clickable walkthrough for [#33](https://github.com/aquamoth/wrenway/issues/33). Open `index.html` in a browser. It is one static page with no build step and no server.

It draws the layers (web UI and plugin UI, the core with its web server, logic, store and plugin host, the HAL, plugin services, OS components and the OS), then steps through six cases and lights up which part talks to which:

1. Pause the Kids group: a built-in feature, core to HAL only.
2. Install the Tailscale plugin: the HAL's plugin-installer hook writes the OS component to the writable plugin area.
3. Put Tailscale in Home: the HAL writes the firewall rules. A second version, where Tailscale writes its own, shows why that is not allowed.
4. The Tailscale plugin service crashes: it fails alone.
5. Swap the HAL: mock, CLI, agent-driven and per-hardware-model HALs under the same core.
6. Adopt a switch: an adoption plugin talks to the switch, never through the HAL.

## What it settled

- A plugin service is to its OS component what the HAL is to the OS's own packages.
- Only the HAL is privileged in the first version, and it holds no business logic: the core decides, the HAL carries it out as simply as it can.
- Plugin services are unprivileged and never talk to the HAL. Their firewall and network needs reach the HAL only as desired state from the core.
- The HAL installs OS components through a plugin-installer hook, on the core's instruction.
- An OS component that needs network powers (such as tailscaled) runs in its own network namespace. It is root there, but can't touch the box's firewall; the HAL connects the namespace to the box like any other network.
- The HAL starts and stops an OS component's daemons, as declared in the plugin's manifest, on the core's instruction. The plugin service only talks to their APIs.
- Later: a plugin that truly needs privileges gets extra install-time warnings.
