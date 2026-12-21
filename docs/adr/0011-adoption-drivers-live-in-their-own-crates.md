# Adoption drivers live in their own crates behind a model-agnostic core interface

Adoption started in `crates/core/src/adoption/` with a central `profiles.rs` table ([ADR 0005](0005-adoption-confirms-itself-and-the-router-keeps-the-credentials.md)). Three drivers later (`gs108t`, `gs1900`, `openwrt`), model-specific branches had leaked into the core engine (`Driver::Gs108t`, `profiles::OPENWRT_AP`, `GS1900-10HP` in `lldp.rs`, and `openwrt::wifi::Household`). Every adoption driver is meant to become a standalone `Adoption1` plugin over Varlink later ([`docs/design/plugins.md`](../design/plugins.md)), and adding stock-firmware access points (such as SSH-CLI models with neither SNMP nor RADIUS) would otherwise leak further model rules into the core ([#242](https://github.com/aquamoth/wrenway/issues/242)).

## Decision

**Split the adoption boundary into `wrenway-adoption` and move each driver into `crates/drivers/<name>`.**

- **`crates/adoption` (`wrenway-adoption`)** defines the narrow, serialisable interface that knows no model: the `Driver`, `Session` and `Watch` traits; declarative `DriverManifest`, `ModelSpec`, `StepSpec`, `WifiCapabilities`, and `FactoryProbe` types; the `Catalog` and `Registry`; generic `Credentials`, `DriverRead`, `DriverCheckFailure`, `AdoptionPlan`, `StepOutcome`, `HouseholdWifi`, and `WifiApplied` payloads; shared `ItemReading` and `Counters` types; and transport helpers (`http`, `form`, `random`, and the shared `snmp` helper called by SNMP-speaking drivers).
- **`crates/drivers/gs108t`, `crates/drivers/gs1900`, `crates/drivers/openwrt`** each implement `Driver` and depend only on `wrenway-adoption` (and transport crates like `wrenway-snmp`), never on `wrenway-core`.
- **`crates/core` (`wrenway-core`)** holds only what every adoption shares: job orchestration over each driver's declared steps, confirmation on the Infrastructure VLAN (or on the LAN, for a model managed there, #291), kept passwords, identity-key pins (TLS certificates or SSH host keys) and recovery, nearest-first ordering, building `HouseholdWifi` from `State`, and the radio reconciliation loop. Its library has zero compile-time dependency on any driver crate (`cargo check -p wrenway-core --lib --no-default-features`), and the `wrenway-core` binary registers the compiled-in drivers in `main.rs` behind the default `compiled-in-drivers` feature.

**One rule for every driver, with no SNMP, switch-step or factory-address assumptions in the core or HAL ([#245](https://github.com/aquamoth/wrenway/issues/245)).**

- **Driver-owned reads, checks, credentials and steps**: every driver owns its `read` (wiring, survey, auth), `check`, factory credentials, and ordered `ModelSpec::steps` (each `StepSpec` declares an `id`, plain-words `label`, `mutates`, and `Configure` vs `Commit` phase). The core never assumes SNMP, switch ports, VLANs, a trunk port role, or an empty factory password. SNMP drivers call the shared `wrenway_adoption::snmp` helper instead of relying on core special cases; escape-hatch manifest flags (`provisional_offer`, `reads_own_channel`, `preserves_recognised_model`, `LanProbe`) are eliminated.
- **Untested models and firmware**: each `ModelSpec` matches a model string (`Exact` or `Prefix`, case-insensitive, first match wins) and declares `confirmed_firmware` (empty for an untested sibling model), so `ModelSpec::support(firmware, deferred)` distinguishes `Confirmed`, `UntestedFirmware` and `UntestedModel` (matching `CONTEXT.md`). Untested models and firmware are offered after a warning and require an explicit `confirm_untested: true` go-ahead; drivers still stop before their first write at anything they don't recognise.
- **Factory probes**: drivers declare `factory_probes: Vec<FactoryProbe>` and `probes_lan: bool`. The HAL holds no model address list; it probes any RFC 1918 private host address outside the subnets it serves (`CONTRACT_VERSION` 37).
- **Capabilities**: access point models declare `WifiCapabilities` (`group_vlans`, `fast_handover`, `restores_hand_edits`, `reads_clients`), where each feature is `Supported`, `DependsOnDevice` or `Unsupported`, assuming neither RADIUS, SNMP nor UCI. The core exposes `WifiCapabilities` on `RadioStatus` so the UI follows capabilities without hard-coding any firmware. `HouseholdWifi` carries `radius: Option<RadiusServer>` and serialisable `MovedStation { hardware_address, ban_ms }` so drivers without RADIUS or in-process `Instant`s use the same contract.

## Considered options

- **Keep drivers as modules in `wrenway-core` and clean up `profiles.rs`:** easier short term, but leaves no compiler-enforced boundary against reaching into core state or leaking model branches back into `engine/`.
- **Build the runtime Varlink plugin host (`Adoption1`) now:** premature before a fourth, non-SNMP/non-UCI driver has validated the boundary, and out of scope while plugins are not yet shipped.
- **A separate `wrenway-drivers` registration crate:** adds an extra indirection crate when `wrenway-core`'s binary (`main.rs`, gated by `compiled-in-drivers`) is the only production composition point today.

## Consequences

- `wrenway-core` compiles as a library with `--no-default-features` without pulling in any driver crate, proving the dependency direction stays one-way.
- Adding a new model driver is one new crate under `crates/drivers/`, registered in `crates/core/src/main.rs` (and test helpers), with no edits to `crates/core/src/engine/` or `derive/`.
- Every type crossing the `Driver` / `Session` boundary is plain, serialisable data (no `State`, no `tokio::time::Instant`, no core resource enums), so moving a driver crate into a Varlink `Adoption1` process later requires only a transport wrapper, not a driver redesign.
- Pure derivation (`derive::*`, `adoption::annotate`, `changeset`) takes `&Catalog` rather than reading a global `PROFILES` table; unit tests pass either `Catalog::empty()` or synthetic manifests without mocking async drivers.
