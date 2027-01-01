# Blueprint

What the system is made of, what each part does, and the order in which the work continues. It closes [Map: a blueprint for a simpler home router management system](https://github.com/aquamoth/wrenway/issues/1) and was assembled by [Grilling: assemble the blueprint and rank the follow-up maps](https://github.com/aquamoth/wrenway/issues/35).

This page is an index. Each part gets its job, its boundaries and links to the documents that hold its decided contracts. Nothing here repeats those documents. Everything still open is listed once, under the follow-up map that takes it. Vocabulary is in [`CONTEXT.md`](../CONTEXT.md).

Two documents cut across the parts rather than belonging to one:

- [`design/first-boot.md`](design/first-boot.md): the owner's first-boot journey, from the captive portal to Activate.
- [`design/interaction.md`](design/interaction.md): how every page behaves (action bars, bottom sheets, fields, colour, motion).

The household's daily jobs are settled in [Grilling: the household's daily jobs](https://github.com/aquamoth/wrenway/issues/2) and [Prototype: the daily phone UI](https://github.com/aquamoth/wrenway/issues/3). The prototype on branch `prototype/daily-phone-ui` is the starting point for the daily view.

## The parts

### Core

- **Job:** decides everything. It holds the store, the revisions and the confirm window, computes all derived state (is a group paused, limited or free, and when is its next block), and enforces the lockout rules and first-boot policy. It hosts the REST API, the web server, the MCP server and the plugin host. Feature hooks such as schedules have their base implementation here.
- **Boundaries:** unprivileged. It talks to the hardware only through the HAL's socket, never reads time from the OS, and runs no plugin code. Switches and access points are reached by the core and adoption code, not the HAL. Intent lives in the core; live state lives in the HAL.
- **Contracts:** [`design/rest-api.md`](design/rest-api.md), [`design/hal.md`](design/hal.md), [`design/plugins.md`](design/plugins.md), [ADR 0002](adr/0002-only-the-hal-is-privileged.md).
- **Open:** map 1.

### REST API

- **Job:** every operation is available here. The web UI, the MCP server, the CLI and later native apps are all clients of it.
- **Boundaries:** one API for every client, with no session API for the web UI. Resources have a `spec` that clients write and a `status` that only the appliance writes. Writes go over HTTP; reads go over HTTP or by WebSocket subscription; long actions are jobs. Everything sits under `/api/v1`.
- **Contracts:** [`design/rest-api.md`](design/rest-api.md). The Rust code is the source of an OpenAPI document, which is the contract with every client.
- **Open:** maps 1, 2 and 4.

### Web UI

- **Job:** the polished, human-shaped client: first boot, the daily view and, later, the owner's configuration. One web app for all three.
- **Boundaries:** depends only on the REST API and its live updates. It never shows technical detail; that stays reachable through the REST API and the MCP server. It is responsive and designed phone first.
- **Contracts:** [`design/first-boot.md`](design/first-boot.md), [`design/interaction.md`](design/interaction.md), and the stack below.
- **Open:** maps 1 and 4.

#### The web UI stack

Settled in [Grilling: the web UI stack and where TypeScript runs](https://github.com/aquamoth/wrenway/issues/4):

- **In production no TypeScript runs on the appliance.** The web UI is built into static files when the image is built, and the Rust service serves them from the read-only image. There is no Node or other JS runtime on the box, no server-side rendering and no backend-for-frontend. An A/B update replaces the UI together with the API it was built for.
- **In development** the Vite dev server serves the UI with hot reload and forwards API calls to a running Rust service, on the developer's computer or in the hands-on lab.
- **React, Vite, Tailwind and pnpm.** The prototypes grow into production code. Preact stays possible if bundle size ever matters.
- **Generated client.** TypeScript types and the API client are generated from the OpenAPI document. Native apps generate theirs from the same document.
- **Served over HTTPS** at `router.home.arpa` and `router.local` with a self-signed certificate (see Identity). Chrome blocks service workers on it, so the web UI is not an installable app.

### MCP server

- **Job:** presents the REST API to agents.
- **Boundaries:** a part of the core and a client of the REST API, with every operation the API has and nothing more. The appliance is its own OAuth authorization server, so an agent links with no API key.
- **Contracts:** [`design/ai-link.md`](design/ai-link.md) for how agents link; [`design/rest-api.md`](design/rest-api.md) for what they call.
- **Open:** map 2, which is deferred: it may not be built at all.

### HAL

- **Job:** carries out what the core decides on the box's own hardware, through the packages its platform already has. One HAL per platform, and in practice per hardware model.
- **Boundaries:** the only privileged process. No business logic, and no state between boots but the plugins on its disk. One Varlink socket with one contract version. Each primitive hook takes the whole state of one area. Plugins never talk to it.
- **Contracts:** [`design/hal.md`](design/hal.md), [ADR 0002](adr/0002-only-the-hal-is-privileged.md); its behaviour suite in [`design/testing.md`](design/testing.md).
- **Open:** maps 3 and 6.

### Plugin hooks

- **Job:** let a plugin add one feature that brings third-party software, reaches outside the box, or only some households want.
- **Boundaries:** features start in the core and become plugins only when that pays off. The plugin host is built ([#368](https://github.com/aquamoth/wrenway/issues/368)); the VPNs are its first plugins, and adoption plugins come later. It offers only the hooks some real plugin needs.
- **Contracts:** [`design/plugins.md`](design/plugins.md), the HAL's part of plugins in [`design/hal.md`](design/hal.md).
- **Open:** map 5.

### Appliance image

- **Job:** what ships on a box: the OS, the HAL, the core and the built web UI, updated as a whole.
- **Boundaries:** for the first platform, Debian 13 built with mkosi on read-only A/B partitions with dm-verity and boot counting (the Raspberry Pi 5: its firmware's `tryboot`). A new image boots on trial and falls back unless it proves healthy and routes ([`docs/design/upgrades.md`](design/upgrades.md)), and a boot counts as good only once the core has converged. The image boots closed, with nothing routed until the core hands the HAL the last confirmed revision.
- **Contracts:** [ADR 0001](adr/0001-debian-ab-images-for-the-first-platform.md), the Boot section of [`design/hal.md`](design/hal.md), Fallback and Factory reset in [`CONTEXT.md`](../CONTEXT.md).
- **Open:** maps 3, 4 and 6.

### Identity

- **Job:** who may manage the appliance, and how a device stays signed in.
- **Boundaries:** accounts, not people. For now there is the root account (the owner), and the manager role from the daily jobs. Every change in a revision records who made it.
- **Decided** in [Grilling: how an appliance gets its name and certificate](https://github.com/aquamoth/wrenway/issues/19):
  - The appliance is reached at `router.local` over mDNS, and its own DNS also answers `router.home.arpa`. `router.home.arpa` is the name shown first, since every system asks DNS for it; `router.local` fails where `.local` needs mDNS the device lacks, as in a sandboxed browser or on Android ([#202](https://github.com/aquamoth/wrenway/issues/202)).
  - It is served over HTTPS from first boot with a plain self-signed certificate, never plain HTTP. The certificate covers both names but no LAN address, so a new LAN subnet keeps it ([Grilling: what the contract gains for the alpha](https://github.com/aquamoth/wrenway/issues/70)). It is valid for many years, is kept in the backup and is replaced by a factory reset.
  - Sign-in is a password, suggested at first boot, followed by a long-lived session cookie per device, so nobody types it again. There are no passkeys for now.
- **Contracts:** the first-boot rules in [`design/first-boot.md`](design/first-boot.md), the `accounts` and `agents` resources and authentication in [`design/rest-api.md`](design/rest-api.md).
- **Open:** maps 2 and 4.

### AI link

- **Job:** lets the owner's own Claude Code or Codex, on their own computer, manage the appliance through the MCP server. It is an optional accelerator; the web UI is the product.
- **Boundaries:** one copied command, no admin rights and no API key. Trust is pinned per CLI, never in the OS store. Approval is one tap on the router's consent page. The router addresses itself by name, never by IP. The offer appears only on a computer with internet.
- **Contracts:** [`design/ai-link.md`](design/ai-link.md). The starting point is `prototypes/ai-link-stub` on branch `prototype/ai-link`.
- **Open:** map 2, which is deferred: it may not be built at all.

### Testing

- **Job:** lets agents and developers test every part on their own computer, with no hardware.
- **Boundaries:** fake everything a test isn't about, in five layers: unit tests with the mock HAL, core development with the agent-driven HAL, the web UI against a mock core or the hardware simulator, the HAL behaviour suite in containers of the platform's OS, and smoke tests of each unchanged image (not before map 4). The whole image is tried by hand in the hands-on lab. The hardware simulator and the test tooling grow only as tests need them. No CI.
- **Contracts:** [`design/testing.md`](design/testing.md).
- **Open:** maps 1, 3, 4, 5 and 6.

## The follow-up maps

In order. Each is charted with `/wayfinder` when work on it starts, and starts from this page and the documents it links. None reopens a decision that spans parts. Map 3 needs nothing from maps 1 and 2 and may run alongside them. Map 2 is deferred, so map 4 comes next.

Two milestones (the owner, 2026-12-02): the **alpha** is when the owner uses Wrenway in their own home, with every 1.0 feature in place. Running on real hardware at the end of map 3 was a milestone, not the alpha. The **beta** is when Wrenway runs unattended in other households, updates itself and the repository is public. The owner says when each is reached.

### 1. The first build

The core, the REST API, the web server with live updates and the web UI, running against the hardware simulator. It covers first boot and the daily view, growing out of the prototypes on `prototype/first-boot-journey` and `prototype/daily-phone-ui`. Unit tests use the mock HAL. The simulator gains each case as its test is written.

Cuts for this build:

- **Only the root account.** The manager role needs other accounts and waits for identity (map 4), so the daily view has the owner as its only user.
- **No AI offer.** The MCP server and the AI link wait for map 2, and the admin password page doesn't offer "Set up with an AI agent" until they work.
- **Nothing adoptable.** With no adoption plugin yet (map 5), first boot behaves as it does offline: every switch and access point is set up by hand and trusted, or skipped.
- **English only, DHCPv4 only.** The phone layout comes first.
- **No firmware check.** Until signed release metadata exists (map 4), the check page's firmware row shows only the installed version, in a neutral colour, with no update status and no button, the same with internet and without ([#42](https://github.com/aquamoth/wrenway/issues/42)).

Open on this map:

- the store's implementation, and how the core's crates are laid out;
- where the switch and access point readings come from when the hardware simulator stands in;
- the laptop layout of first boot, which must not change the agreed phone view;
- keeping the web UI's mock core true to the real REST API;
- checking on real devices whether Safari (iOS, macOS) and Chrome on Android keep the certificate click-through and the session cookie;
- our router behind another of ours, a misconfiguration with no clever handling until it is needed: two unconfigured routers that may both serve DHCP, every router answering as `router.local`, and mDNS name clashes ([Grilling: our router behind another of our routers](https://github.com/aquamoth/wrenway/issues/34)).

### 2. The MCP server and the agent working the setup

**Deferred** (the owner, 2026-12-02): AI support is out of focus. This map waits until after a beta release, which isn't on the roadmap yet, and it may not be built at all: the web UI is the product. What is known so far stays here for when it returns. It would need the first build running on real hardware, on the Debian HAL of map 3, which exists now.

- How the MCP server presents the API to agents: tool grain, and how preview, confirm and the revision list become tools.
- The AI link built from [`design/ai-link.md`](design/ai-link.md), and the offer back on the admin password page.
- The agent works the setup with the owner. The scope so far is in [Task: the agent works the setup with the owner](https://github.com/aquamoth/wrenway/issues/27): the link script starts the CLI, setup tools over MCP, the agent asks on the setup page, live updates and display tools.
- An AI link with an API key held by the appliance, next to the subscription flow.
- An agent running on the router, once Anthropic and OpenAI answer the terms questions in [Research: an AI agent running on the router](https://github.com/aquamoth/wrenway/issues/26).

### 3. The Debian HAL on the first platform

The real HAL for a two-NIC x86 box on Debian 13, with the behaviour suite in Debian 13 containers and a hands-on lab where the unchanged image is tried by hand with real internet. Scripted VM tests wait for map 4 ([Grilling: the smallest VM lab v1 for the alpha](https://github.com/aquamoth/wrenway/issues/72)). It starts from [`design/hal.md`](design/hal.md), [`design/testing.md`](design/testing.md) (including the measurements handed to the Debian HAL) and the stub on `prototype/hal-hooks`.

Charted on [Map: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/65), which ends in [PRD: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/80): contract v9, the HAL's packages, the image, the behaviour suite, the HAL and the core as processes, drift readback and the hands-on lab. **Done:** the first build ran on its box from a USB stick (PRD closed; follow-ups #64 and #106 to #111). What the map left out:

- a plugin in a network namespace of its own, which comes with the first plugin that needs network powers (ADR 0017);
- a hardware watchdog with a health check into the core, which returns with a later HAL;
- checking the Varlink interface description against the Rust types, which isn't needed: zlink derives it from them.

### 4. Requirements

The decisions the first build doesn't need. Too much for one map, so it is split into maps of their own, each charted with `/wayfinder` when its work starts (the owner, 2026-12-02). Things share a map only when there is a reason, given below. **VLAN support is next**; the order after it is open.

- **VLAN support:** charted on [Map: a subnet per access group, and VLANs behind known switches](https://github.com/aquamoth/wrenway/issues/134), which ends in [PRD: a subnet per access group, and VLANs behind known switches](https://github.com/aquamoth/wrenway/issues/141): a group subnet per access group, group VLANs behind reported or adopted switches with RADIUS on the box, links the appliance works out, anomalies in place of a minimum separation, and the network view as a wiring scheme. It comes before switch adoption (map 5).
- **Access group configuration:** creating and editing access groups and what each may connect to (built: [#454](https://github.com/aquamoth/wrenway/issues/454)), with the settings on the same pages: UPnP and NAT-PMP/PCP per access group; IoT devices with less access than Visitors without making it harder for kids' friends; whether Visitors may reach any home device; better names for the built-in groups; prioritizing a device. A non-AI path covers all of the owner's configuration, offline included.
- **Identity beyond the root account:**
  - household members' accounts and enrolling their phones;
  - roles beyond owner and manager;
  - user groups that hold roles, may be limited to some schedules, with a person in several groups;
  - agent grants (scopes, expiry, a list of linked agents with revoke and unlink);
  - passkeys as a later MFA step, which need a name the device trusts;
  - a short-lived QR code on a signed-in device that signs in another device;
  - session length and the list of signed-in devices per account.
- **Updates and releases**, one path from a release to a healthy box:
  - upgrades as signed files written into the other slot by the running box, tried once by the platform's own boot ([`docs/design/upgrades.md`](design/upgrades.md), [ADR 0014](adr/0014-upgrades-are-signed-files-tried-once-by-the-platforms-own-boot.md)). The [USB upgrade](development/image.md#usb-upgrades-on-x86-64) already stages the new image from the live welcome page and tests acceptance and fallback in QEMU;
  - the slots' sizes, which must be settled before boxes get A/B updates, since they are fixed on a box's disk from then on;
  - release metadata, probably a signed manifest per release (version, severity, image hashes), which also brings back the firmware row's update status ([#42](https://github.com/aquamoth/wrenway/issues/42));
  - release channels and signed update media;
  - patch duty: which advisories we watch, how fast a rebuilt image ships, which packages we rebuild ourselves;
  - the exact health timings.

  Automatic security patches and scheduled feature upgrades are required in some form.
- **Secure Boot:** signing the kernel image and systemd-boot with mkosi, then our own keys enrolled in the firmware or Debian's shim, and who holds the keys; a debug shell as a separate, signed boot entry ([Grilling: the alpha's image and how it gets onto the box](https://github.com/aquamoth/wrenway/issues/73)).
- **Backups:** automatic backups, of the file with everything ([#400](https://github.com/aquamoth/wrenway/issues/400)), next to the manual download and restore the install stick brought ([Map: the install stick: try live, install, and keep the configuration](https://github.com/aquamoth/wrenway/issues/116)); statistics copied off the device regularly; restore onto a clean install, for disaster recovery and for moving to new hardware.
- **Configuration as code:** exporting and importing the appliance's settings as a file people read and edit (the encrypted configuration file is something else).
- **Wi-Fi:** renaming the household's Wi-Fi after first boot, when every device must rejoin, and **per-device Wi-Fi keys**, delivered as a one-time QR code that changes every few seconds, only if it never feels complicated or unstable ([Research: one Wi-Fi code while each device keeps its own access group](https://github.com/aquamoth/wrenway/issues/22)). Together because both change what devices join with, and both wait for adopted access points (map 5).
- **WAN:** troubleshooting beyond "no cable" and "no internet", and PPPoE, including listening for an upstream PPPoE server at first boot.
- **IPv6**, on the WAN and beyond: a map of its own, since it reaches into the LAN, the firewall and DNS.
- **Watching devices:** what any device talks to, honeypots and tripwires; which parts are HAL features and which are plugins, and where the data goes. The pro hooks under Room to grow in [`design/hal.md`](design/hal.md) come with it.
- **Security model:** the threat model, the supply chain of Rust and npm dependencies, and root access only behind an explicit developer mode.
- **The source-available project:** the license (PolyForm Noncommercial 1.0.0 for now, `LICENSE.md`), the final name, how others contribute HALs and plugins, and when to go public.
- **Alerts:** which events reach the owner, and over which channel. Low priority.

Too small for a map, each decided when it is needed:

- a "school days" calendar that schedules can refer to;
- language and formats per person, with a system default (low priority);
- unit test coverage goals.

### 5. Adoption of the first-release hardware

Prototype, research and experiment until the first release's switches and access points can be adopted. It starts from [`design/plugins.md`](design/plugins.md), [Grilling: what the appliance offers on each level of network hardware](https://github.com/aquamoth/wrenway/issues/21) and the research on [switch and access point status](https://github.com/aquamoth/wrenway/issues/20) and [switch ports that follow the device](https://github.com/aquamoth/wrenway/issues/23).

Open on this map:

- adoption plugins, under Left for later in [`design/plugins.md`](design/plugins.md);
- bouncing the device ports of every adopted switch when the LAN subnet changes, for example after a restore, and when a device moves to another VLAN, since devices behind a switch never see the box's own ports drop (the owner, [PRD: the install stick](https://github.com/aquamoth/wrenway/issues/117));
- lab topologies with adopted switches and access points;
- which models get plugins or published guides afterwards.

### 6. Further platforms

- Raspberry Pi 5: the second platform, a tested one for advanced testing rather than the main target ([#261](https://github.com/aquamoth/wrenway/issues/261), [ADR 0013](adr/0013-the-raspberry-pi-5-is-the-second-platform.md)). Debian 13's userland and the same Debian HAL, on Raspberry Pi's own 4K-page kernel (Debian's can't run it), booted by the board's own firmware from the card; the hands-on lab boots it under emulation.
- One-port boxes, which probably start offline with a first basic configuration.
- On-board Wi-Fi, with lab topologies using `mac80211_hwsim` and `vwifi`.
- FreeBSD as a possible base for a wired-only platform ([Research: what router systems run on, and FreeBSD as a base](https://github.com/aquamoth/wrenway/issues/24)).
- Home routers' own hardware: eventually, any box OpenWrt runs on, with a firmware image (the owner's call, overriding the earlier "out of scope"). The first is the Linksys EA7500 v2 ([#373](https://github.com/aquamoth/wrenway/issues/373), [ADR 0019](adr/0019-a-home-routers-own-hardware-runs-openwrt-underneath.md)): OpenWrt underneath and the same HAL. Its image builds and runs in emulators; the box itself hasn't run it yet.

## Out of scope

Ruled out on the map, and not taken by any follow-up map: native Android and iOS apps (later, and the REST API must not rule them out), the owner's own domain with a public certificate, a project-run naming service, sign-in with external OpenID providers, OPNsense-class targets, our own routing, firewall, DHCP, DNS or VPN daemons, a view for children, schedules that turn off only part of the internet, and a floor plan with a Wi-Fi coverage map.
