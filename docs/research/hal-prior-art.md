# Prior art for a hardware abstraction layer

Research date: 2026-11-08. Ticket: #13.

**Question.** How do existing systems separate "what the network should do" from "how a platform does it"? What can our HAL borrow from them?

**How to read this.** Every claim links to a primary source: official docs, or source code at a named tag or commit. **[tested]** means I ran it myself on 2026-11-08. **[from source]** means I read it in upstream code but did not run it. **[unverified]** means I found no primary source. Analysis and opinion are labelled as such. Terms follow `CONTEXT.md`: platform, HAL, platform adapter, plugin, access group, Untrusted, schedule, override, time online.

## TL;DR

- **Every mature system mixes a declarative desired state with imperative runtime calls.** OpenWrt has UCI files plus ubus methods. NetworkManager has profiles plus devices. Unbound has its config plus `unbound-control`. nftables has a ruleset plus set elements. None of them is purely one or the other.
- **Capability reporting ranges from nothing to per-attribute queries.** systemd-networkd ignores unknown keys with a warning. Netplan and nmstate fail with typed "unsupported" errors. NetworkManager and Home Assistant publish capability flags. SONiC's SAI answers per attribute and per value, and reports resource headroom. Silent ignoring is the dangerous case.
- **Commit-confirm exists, but where the timer lives differs.** rpcd (OpenWrt, 60 s, LuCI uses 90 s) and NetworkManager checkpoints keep the timer in a daemon. nmstate (60 s) builds on NM checkpoints. `netplan try` (120 s) keeps it in a foreground process. VyOS uses a systemd timer and reboots by default. OPNsense removed its firewall savepoint in 26.7. NixOS has none.
- **Verify means "read back and compare".** nmstate compares only the keys you set. `netplan status --diff`, SAI's consistency check and CNI's `CHECK` do the same. Real drift detection is rare. Most systems re-render everything on each apply (VyOS, fw4, OPNsense) or re-apply when something else breaks their state (netavark, PolyWAN).
- **Open backends are out of process; conformance is a shared behaviour suite.** Netplan, NetworkManager device plugins, nmstate and netavark's firewall drivers are all closed. The open extension points run as separate processes: NM VPN plugins over D-Bus, netifd protocol scripts, rpcd exec plugins, CNI and netavark plugins. The conformance models worth copying are Netplan's and NixOS's "one behaviour suite per backend", `csi-sanity` and SAI-PTF. OpenWrt and OPNsense have lint at most.
- **Pitfall 1 (`meta hour`) still holds [tested], and is worse than stated.** VyOS ships a helper that re-arms rules after every daylight-saving change. `meta day` uses the kernel's time zone, which systemd leaves at UTC. Ranges that cross midnight are stored inverted, which breaks text diffs.
- **Pitfall 2 (flowtables) holds, with two escape hatches.** A `counter` flag on the flowtable keeps conntrack counters right. Deleting the conntrack entry ends the fast path.
- **Pitfall 3 (Unbound logs globally) only partly holds.** `log-queries` is global. But a tagged `inform` local zone logged only one group's lookups in my test **[tested]**.
- **New pitfalls:**
  - an `accept` in one nftables table does not override a `drop` in another **[tested]**;
  - a full reload wipes counters and timed set elements **[tested]**;
  - networkd cannot change a VLAN ID in place;
  - a router ignores IPv6 router advertisements while forwarding;
  - isolation inside one access group needs the switch or access point.
- **Three candidate HAL shapes:** a whole desired-state document; fine-grained operations; or a hybrid with declarative structure, runtime verbs that expire by themselves, and an observation stream. Each needs a capability document, a conformance suite and a process-boundary choice. No decision is made here.

## The systems

### OpenWrt: UCI, netifd, ubus, procd, rpcd

Read at OpenWrt v25.12.6, with each component at the commit that release pins.

- **What it is.**
  - UCI is the config store in `/etc/config/*`.
  - ubus is the message bus.
  - procd is PID 1 and the service manager.
  - netifd runs the network.
  - rpcd puts UCI, sessions and ACLs on ubus.
  - fw4 renders the firewall config into one nftables ruleset.
- **Desired state vs calls.**
  - UCI files are the desired state. Init scripts render each daemon's own config from them ([UCI wiki][owrt-uci-wiki]).
  - Services subscribe to config packages with `procd_add_reload_trigger` ([procd.sh][owrt-procd-trigger]).
  - A plain `uci commit` changes nothing until `reload_config` runs ([procd wiki][owrt-procd-wiki]).
  - The imperative side is ubus: netifd exposes `up`, `down`, `renew` and `reload` ([netifd ubus.c][owrt-netifd-ubus]).
- **Capabilities.**
  - A netifd protocol handler is a shell script found by globbing the proto directory. netifd runs it with `dump`, and it prints its config schema and flags such as `no-device` and `available` ([handler.c][owrt-netifd-handler], [netifd-proto.sh][owrt-netifd-proto]).
  - `ubus call network get_proto_handlers` returns them ([proto.c][owrt-netifd-protoc]).
  - `ubus -v list` prints every object's method signatures ([ubus wiki][owrt-ubus-wiki]).
- **Apply, verify, roll back.**
  - rpcd's `uci apply` with `rollback: true` snapshots each changed file, commits, fires `config.change`, and arms a timer ([rpcd uci.c][owrt-rpcd-apply]). The default is 60 seconds ([uci.h][owrt-rpcd-timeout]). Only one checked apply can be pending ([rpcd uci.c][owrt-rpcd-guard]).
  - When the timer fires, rpcd copies the snapshots back and fires `config.change` again ([rpcd uci.c][owrt-rpcd-rollback]). `uci confirm` cancels the timer ([rpcd uci.c][owrt-rpcd-confirm]).
  - LuCI raises the timeout to at least 90 seconds. It keeps a token in a shared session, so a page loaded from the device's new address can still confirm ([LuCI uci.uc][owrt-luci-apply]).
  - The browser's "verify" is simply reaching the device again ([LuCI ui.js][owrt-luci-confirm]).
  - LuCI warns when a change touches the interface the user is connected through ([LuCI ui.js][owrt-luci-warn]).
  - The snapshots live under `/var/run`, so a reboot during the window probably loses the rollback **[unverified]**.
- **Drift.**
  - `reload_config` compares md5 sums of `uci show` output with its previous run ([reload_config][owrt-reload-config]). That compares config with config, not config with the system.
  - procd restarts a service only when its generated spec changed ([instance.c][owrt-procd-instance]).
  - netifd diffs old and new interface config and applies only the difference ([interface.c][owrt-netifd-diff], [netifd wiki][owrt-netifd-wiki]).
  - fw4 flushes and rebuilds its whole table every time ([ruleset.uc][owrt-fw4-ruleset]).
- **Third parties and conformance.**
  - Backends are files dropped in known places: proto scripts, procd init scripts, rpcd `libexec` plugins and ACL files ([network scripting wiki][owrt-netscript-wiki], [rpcd plugin.c][owrt-rpcd-plugin]).
  - There is no conformance suite for them. netifd and rpcd have no test directory at the pinned commits.
  - fw4 has golden-output tests with mocked uci, ubus and file system ([fw4 tests][owrt-fw4-tests]).
  - Package CI says "Passing CI tests are not a hard requirement" ([packages CONTRIBUTING][owrt-pkg-ci]).
- **Schedules and offload in fw4.**
  - `start_time` and `stop_time` become `meta hour`, and `weekdays` becomes `meta day` ([rule.uc][owrt-fw4-rule]).
  - fw4 passes local `"HH:MM:SS"` strings to nft ([fw4.uc][owrt-fw4-time]), so pitfall P1 applies **[from source]**.
  - The `utc_time` option is accepted ([fw4.uc][owrt-fw4-utc]), but the rule template never reads it ([rule.uc][owrt-fw4-rule]).
  - Established flows are accepted before any user rule ([ruleset.uc][owrt-fw4-ct]), so time rules stop only new connections.
  - `flow_offloading` adds a `flow offload` rule ([ruleset.uc][owrt-fw4-ft]).

### Netplan and its renderers

Read at Netplan 1.2.2.

- **What it is.** One YAML desired state, rendered into systemd-networkd or NetworkManager files. The renderer is chosen globally, per device type or per device ([netplan-yaml][np-renderer]).
- **Desired state vs calls.**
  - `generate` only renders, and "*does not* apply" ([netplan-generate][np-generate]).
  - `apply` then reloads or restarts the daemons ([apply.py][np-apply]).
  - NetworkManager writes back into Netplan YAML through Netplan's API ([netplan-everywhere][np-everywhere]).
- **Capabilities.**
  - Per-renderer support is mostly prose, for example "only supported with networkd back end" ([netplan-yaml][np-ipv6mtu]).
  - The generator usually fails with a typed `NETPLAN_ERROR_UNSUPPORTED` ([nm.c][np-nm-unsupported]), but some gaps are only warnings ([nm.c][np-nm-warn]).
  - `netplan info` lists features globally, not per renderer ([netplan-info][np-info]).
  - A `passthrough` escape hatch sends raw keys to NetworkManager ([netplan-yaml][np-passthrough]).
- **Apply, verify, roll back.**
  - `netplan try` "automatically rolls it back if the user does not confirm" within 120 seconds by default ([netplan-try][np-try-doc], [try_command.py][np-try-timeout]).
  - It backs up the YAML, applies, and waits for input. On timeout it restores the files and applies again ([try_command.py][np-try-revert]).
  - It refuses changes it cannot revert, such as custom bridge and bond parameters ([try_command.py][np-try-refuse]).
  - Its docs ask users to check that a revert actually worked ([netplan-try][np-try-warn]).
  - `apply` does not delete virtual devices that are no longer described, because "Netplan operates statelessly" ([netplan-apply][np-apply-stateless]).
- **Drift.** `netplan status --diff` compares the system with the YAML ([netplan-status][np-status]). It reads only networkd and `ip -j` ([netplan-status][np-status-src], [state.py][np-state]).
- **Third parties and conformance.**
  - Renderers are a closed C enum; there is no plugin API ([types.h][np-backends]).
  - Testing has two layers. Golden-file tests run per renderer ([test_ethernets.py][np-golden]).
  - One shared behavioural suite runs once per backend and checks kernel state with `ip` ([integration/ethernets.py][np-common], [base.py][np-base]).

### NetworkManager as a backend

Read at NetworkManager 1.58.1.

- **Desired state vs calls.** Profiles are the persistent desired state. Activating one copies it to a device as the "applied-connection". Later edits do not reach the device until `Reapply` ([Device.xml][nm-reapply]).
- **Capabilities.** A `Capabilities` property lists what the daemon can manage, for example OVS. A range is reserved for downstream use ([NetworkManager.xml][nm-caps], [nm-dbus-interface.h][nm-caps-h]).
- **Commit-confirm.**
  - `CheckpointCreate` takes a list of devices and a rollback timeout: "a rollback is automatically performed after the given timeout" ([NetworkManager.xml][nm-checkpoint]).
  - `CheckpointDestroy` commits, `CheckpointRollback` reverts, and `CheckpointAdjustRollbackTimeout` moves the deadline.
  - The daemon snapshots each device's applied profile, saved profile and state ([nm-checkpoint.c][nm-checkpoint-c]). The timer runs in the daemon, so a lost client still gets its rollback.
- **Drift.** NM does not revert changes made behind its back. `Reapply` can undo them ([Device.xml][nm-reapply]).
- **Third parties.** Device plugins are "not meant to enable third-party plugins" ([nm-device-factory.h][nm-private]). The stable extension point is the out-of-process VPN plugin over D-Bus ([VPN.Plugin.xml][nm-vpn]).

### systemd-networkd as a backend

Read at systemd v262.

- **Desired state vs calls.**
  - `.network` and `.netdev` files are the desired state, but `reload` converges only partly.
  - A "VLAN ID cannot be changed after the interface was created". Removing a `.netdev` file does not remove the device ([networkctl.xml][sd-reload]).
  - An existing device of another kind is used "as-is" ([systemd.netdev][sd-netdev-asis]).
- **Capabilities.** None. Unknown keys are logged and ignored ([conf-parser.c][sd-unknown-key]).
- **Apply, verify, roll back.**
  - Varlink `io.systemd.Network.Reload` reloads files and reconfigures links ([Varlink IDL][sd-varlink-reload]).
  - `systemd-networkd-wait-online` waits until links are configured ([wait-online][sd-wait-online]).
  - I found no rollback primitive **[unverified]**.
- **Drift.**
  - By default networkd removes routes it did not configure (`ManageForeignRoutes=`) ([networkd.conf][sd-foreign]).
  - Varlink `Describe` returns each link's state and the `.network` file it came from, plus each route's configuration source ([Varlink IDL][sd-varlink-describe]).

### VyOS: the config tree, vyos-1x and commit

Read at vyos-1x commit `908f67c` (head of `rolling`) and the matching documentation.

- **What it is.** XML files define the config tree. Each node names the Python script that owns it and a priority ([firewall.xml.in][vy-owner], [schema][vy-schema-owner]). On commit, VyOS diffs the config and runs the owning script for each changed part ([configdiff.py][vy-configdiff]).
- **Desired state vs calls.**
  - Each script has four steps: `get_config`, `verify`, `generate` (render Jinja2 templates) and `apply` ([firewall.py][vy-fw-main]).
  - `generate` re-renders the whole subtree, for example the full nftables file ([firewall.py][vy-fw-render]).
  - `verify` "**must not** make any changes to the system", which allows a dry run ([development docs][vy-dev-verify], [configdep.py][vy-dryrun]).
  - Ordering between subsystems is declared in JSON dependency files ([vyos-1x.json][vy-deps], [configdep.py][vy-configdep]).
- **Capabilities.** There is no capability API. The XML tree plus validators define what can be configured. `verify` probes the hardware, for example "does not support hardware offload" ([firewall.py][vy-hw-offload]).
- **Apply, verify, roll back.**
  - The firewall is test-loaded with `nft -c` and then loaded with `nft --file` ([firewall.py][vy-nft-check]).
  - The commit daemon reports verify failures and apply failures as different errors ([vyos-configd][vy-configd-errors]).
  - `commit-confirm` starts a one-off systemd timer: `systemd-run --on-active={minutes}m`. When it fires, it runs `revert` (reboot) or `revert_soft` (reload the previous config) ([config_mgmt.py][vy-confirm]). The default action is `reboot` ([system_config-management.xml.in][vy-confirm-default]).
  - Unconfirmed commits are not added to the revision archive ([config_mgmt.py][vy-confirm-archive]).
  - Rollback to revision N "currently requires reboot" ([CLI docs][vy-rollback-doc]). `rollback_soft` loads an old revision for review instead ([config_mgmt.py][vy-rollback-soft]).
- **Drift.** I found no drift detector. Each commit re-renders the whole subtree, so the next commit repairs drift. A smoketest covers exactly that ([test_firewall.py][vy-drift-test]).
- **Schedules and offload.**
  - Firewall rules have a `time` node that renders to nft `hour` and `day` matches ([time.xml.i][vy-time-xml], [firewall.py][vy-time-render]).
  - VyOS ships `vyos-nft-time-refresh`: "nft converts "meta hour" to UTC when a ruleset is loaded, using the UTC offset of that moment". It reloads only the affected rules "so sets and counters are kept", and arms itself for the next offset change ([vyos-nft-time-refresh.py][vy-dst]).
  - Its flowtable docs warn that "subsequent packets bypass the forward hook entirely" ([flowtables docs][vy-flowtable-doc]).
- **Third parties and conformance.**
  - There is no plugin API; features go into vyos-1x. Each script must define all four functions "even if they are a no-op" ([development docs][vy-dev-rules]).
  - The XML is checked against a RelaxNG schema at build time ([development docs][vy-relaxng]). The dependency graph must have no cycles ([configdep.py][vy-acyclic]).
  - Smoketests run CLI commands on a live system and check the rendered config and daemons ([smoketest README][vy-smoketest]).

### OPNsense: configd, models and templates

Read at opnsense/core 26.7.8, plugins 26.7.8, and the docs repository.

- **What it is.**
  - The desired state is `/conf/config.xml`.
  - Typed, versioned XML "models" are mounted into it ([Unbound.xml][opn-model]). Saving validates first ([BaseModel.php][opn-validate]).
  - configd is a daemon that runs named actions, defined in INI files ([processhandler.py][opn-actions]). It renders Jinja2 templates from config.xml to paths listed in `+TARGETS` files ([templates docs][opn-templates-doc], [+TARGETS][opn-targets]).
- **Desired state vs calls.** An API "apply" (`reconfigureAction`) is a fixed sequence: stop, render templates, then start or reload ([ApiMutableServiceControllerBase.php][opn-reconfigure]).
- **Capabilities.** configd can list its own actions ([actions_configd.conf][opn-configd-list]). Plugins register services and event hooks through PHP functions ([dnscryptproxy.inc][opn-plugin-hooks]). There is no capability query beyond that.
- **Apply, verify, roll back.**
  - Every save writes a timestamped backup ([Config.php][opn-backup]).
  - Reverting to a backup restarts nothing: "for a clean state a reboot might be required" ([backups docs][opn-revert-doc]).
  - Up to 26.1.x the firewall API had a savepoint: apply, then "give the api 60 seconds to callback", else roll back and reload the filter ([FilterBaseController.php][opn-savepoint], [rollback_timer.php][opn-rollback-timer]). It covered firewall rules only.
  - It was removed in June 2026 because "no callers should be left" ([commit][opn-savepoint-removed]).
- **Drift.** None found. `hasChanged()` only notices another process writing config.xml ([Config.php][opn-haschanged]).
- **Third parties and conformance.**
  - A plugin mirrors the core layout: models, actions, templates and hook files ([dnscrypt-proxy plugin][opn-plugin-dir]).
  - Conformance is static lint of models, ACLs, PHP and shell ([lint.mk][opn-lint]).
  - Plugins carry a support tier. Tier 4 is for development versions and "any other custom third party repository" ([plugins.mk][opn-tiers], [support docs][opn-tier-doc]).

### NixOS modules

Read at nixpkgs 26.05.

- **What it is.** A typed option system. It merges definitions by priority (`mkDefault`, `mkForce`, `mkIf`, `mkMerge`) and builds one immutable system "generation" ([modules.nix][nix-prio]).
- **Desired state vs calls.**
  - Assertions are "conditions that must hold for the evaluation of the system configuration to succeed" ([assertions.nix][nix-assert]).
  - Modules render daemon configs and check them at build time. Unbound runs `unbound-checkconf` ([unbound.nix][nix-unbound-check]). nftables can "Run `nft check` on the ruleset … during build" ([nftables.nix][nix-nft-check]), and does so in a userspace kernel without root ([nftables.nix][nix-nft-lkl]).
- **Capabilities.** No runtime negotiation. Backend limits are written as assertions. One `firewall.backend` option fronts iptables, nftables and firewalld ([firewall.nix][nix-fw-backend]), with rules such as "filterForward only works with the nftables based firewall" ([firewall.nix][nix-fw-assert]). The newer "modular services" split a portable module from a systemd-specific one ([modular-services.md][nix-modular]).
- **Apply, verify, roll back.**
  - `switch-to-configuration` compares old and new systemd units and restarts or reloads only what changed ([unit-handling][nix-units], [systemd-unit-options.nix][nix-triggers]).
  - `nixos-rebuild test` activates without adding a boot entry, so a reboot reverts it ([nixos-rebuild.8][nix-rebuild-test]). Earlier generations stay in the boot menu ([rollback docs][nix-rollback]).
  - There is no commit-confirm in `nixos-rebuild` **[from source: none found]**.
- **Drift.** Only for unit state. The nftables service re-creates its tables on reload ([nftables.nix][nix-nft-reload]).
- **Third parties and conformance.**
  - Third parties add modules with `imports`, or replace one with `disabledModules` ([replace-modules][nix-replace]).
  - NixOS VM tests boot machines and run a Python test script ([writing tests][nix-tests]).
  - The firewall test runs once per backend ([all-tests.nix][nix-fw-tests]). It checks behaviour ("attacker" cannot reach "walled"), not files ([firewall.nix test][nix-fw-test-body]).

### SONiC SAI

Read at SAI v1.19.2, sonic-sairedis and sonic-swss at early-November 2026 commits.

- **What it is.** A C API that gives "a vendor-independent way of controlling forwarding elements" ([SAI README][sai-readme]). Each switch vendor ships a `libsai`. In SONiC, orchagent writes SAI objects to a Redis database, and `syncd` applies them to the chip ([sairedis README][sairedis-readme]).
- **Desired state vs calls.**
  - Each object type is a table of create, remove, set and get calls, plus bulk versions ([saivlan.h][sai-vlan-api]).
  - Attributes carry machine-readable flags such as `MANDATORY_ON_CREATE` and `CREATE_ONLY` ([saivlan.h][sai-flags]). The flags become generated validation metadata ([meta README][sai-meta]).
  - The database is declarative only when a view is rebuilt: on `INIT_VIEW`, operations go to a temporary view ([Syncd.cpp][syncd-temp-view]).
- **Capabilities.**
  - `sai_query_attribute_capability` says whether create, set and get are implemented for one attribute. `sai_query_attribute_enum_values_capability` lists the implemented values ([saiobject.h][sai-cap]).
  - `sai_object_type_get_availability` reports how many objects are left ([sai.h][sai-avail]).
  - orchagent skips unsupported ACL fields. If the query itself is unimplemented, it assumes the field is supported ([aclorch.cpp][swss-acl-cap]). Results are published to a capability table for higher layers ([switch_capabilities.cpp][swss-cap-db]).
- **Apply, verify, roll back.**
  - `applyView` has a non-destructive first stage. In the second stage, "if any asic operation will fail, then syncd will crash" ([Syncd.cpp][syncd-apply-view]). There is no rollback ([Syncd.cpp][syncd-no-rollback]).
  - An optional consistency check reads each attribute back from the vendor library and compares it with the database ([ComparisonLogic.cpp][syncd-consistency]).
- **Drift.** `compareViews()` diffs the current and temporary views ([ComparisonLogic.cpp][syncd-compare]). An `INSPECT_ASIC` mode logs differences between database and chip but does not repair them ([Syncd.cpp][syncd-inspect]).
- **Third parties and conformance.** Vendors implement the headers. SAI-PTF runs test cases over RPC against a SAI server on the device ([SAI-PTFv2 overview][sai-ptf]). SAI-Challenger offers "testbed agnostic test cases" ([SAI-Challenger][sai-challenger]).

### Home Assistant integrations

Read at home-assistant/core 2026.11.0 and the developer docs.

- **What it is.** Integrations implement per-domain entity platforms (light, climate and so on). Core owns the state machine, the services and the UI.
- **Desired state vs calls.** Control is imperative: a service call runs an entity method. The nearest thing to desired state is scenes, which replay a target state by calling services ([state.py][ha-reproduce]). Nothing reads back or verifies.
- **Capabilities.**
  - Each entity sets `supported_features`, a bit set that each domain defines ([entity docs][ha-features-doc], [climate const.py][ha-climate-flags]).
  - Services are registered with the features they need ([climate services.py][ha-service-gate]). Calling one on an entity without the flag raises `ServiceNotSupported` ([service.py][ha-not-supported]).
  - The manifest's `iot_class` includes `assumed_state` for devices whose state cannot be read ([manifest docs][ha-iot-class], [entity.py][ha-assumed]).
- **Apply, verify, roll back.** Config flows must test the connection before saving ([test-before-configure][ha-test-before]). There is no desired-vs-actual reconciliation and no rollback.
- **Drift.** None as such. State is polled or pushed ([entity docs][ha-poll]). Entities must go unavailable rather than show the last known state ([entity-unavailable][ha-unavailable]).
- **Third parties and conformance.**
  - Custom integrations load with a warning that they have "not been tested by Home Assistant" ([loader.py][ha-custom]). The project does not review or support them ([quality scale][ha-iqs-thirdparty]).
  - The Integration Quality Scale has bronze, silver, gold and platinum tiers ([quality scale][ha-iqs]).
  - `hassfest` checks that the claimed tier's rules are met ([quality_scale.py][ha-hassfest]). Third parties can run it as a GitHub Action ([hassfest action][ha-hassfest-action]).

### Rust projects

- **nmstate** (Rust, NetworkManager backend; read at v2.2.62).
  - **Desired state.** Partial desired state is merged with current state. Unknown fields are rejected ([net_state.rs][nms-deny]).
  - **Capabilities.** Errors are typed, such as `NotSupportedError` and `VerificationError` ([error.rs][nms-error]). Where it cannot know, it probes: it retries checkpoint creation without a flag because "There is no way to know whether it is supported" ([dbus.rs][nms-probe]).
  - **Apply and verify.** It creates an NM checkpoint (60 s by default) and applies. It then re-reads state and verifies up to five times, a second apart, extending the checkpoint each time ([net_state.rs][nms-consts], [net_state.rs][nms-flow]). On success it destroys the checkpoint unless `--no-commit` is given; on error it rolls back ([net_state.rs][nms-commit]). Verification compares only the keys the desired state set ([iface.rs][nms-verify]).
  - **Kernel-only mode** has no rollback ("TODO: Need checkpoint for kernel only mode") ([net_state.rs][nms-kernel]).
  - **Drift.** `nmstatectl show` reads current state ([ncl.rs][nms-cli]), and `gen_diff` returns only changed properties ([net_state.rs][nms-gendiff]).
  - **Backends** are compiled in; there is no plugin API ([Cargo.toml][nms-cargo]).
- **netavark** (Podman's network stack; v2.1.0).
  - A `FirewallDriver` trait has setup and teardown for networks and port forwards ([firewall/mod.rs][netavark-trait]). Drivers are a closed enum chosen by flag, environment variable or build option ([firewall/mod.rs][netavark-select]).
  - It stores applied configs so it can re-add rules after firewalld reloads ([state.rs][netavark-state], [firewalld_reload.rs][netavark-reload]).
  - Third parties can add network drivers as separate binaries that speak JSON with an `api_version` ([plugin-API.md][netavark-plugin]).
  - Tests are one bats file per firewall driver ([250-bridge-nftables.bats][netavark-bats]). The files differ in size, so they are not one shared suite.
- **FerriteWRT** (Rust on OpenWrt; v0.3.0-rc.1, very young).
  - A `SystemBackend` trait is "the boundary between the HTTP layer and the rest of the system", with a real and an in-memory implementation ([backend.rs][ferrite-backend]).
  - nft apply is one netlink transaction, and it confirms with the kernel rather than trusting its own marker ([apply.rs][ferrite-apply]).
  - New boards are added "describing it, not writing code" ([README][ferrite-boards]).
- **PolyWAN** (multi-WAN daemon; v2.0.0).
  - Its reconciler "diffs the desired artifacts against the observed ones" ([reconcile.rs][polywan-reconcile]).
  - Its spec requires restoring artifacts a third party removed within one second. After repeated removals it backs off and reports `ownership_conflict` ([SPEC.md][polywan-spec]).
  - It also refuses to start when networkd's `ManageForeignRoutes` would delete its routes ([SPEC.md][polywan-spec]).
- **Landscape** (Rust and eBPF router with a web UI; v0.28.0).
  - It needs Linux 6.12 or later, and "non-Linux kernels … are not supported" ([README][landscape-readme]).
  - Its internal dataplane traits have no-op test versions, and the only real implementation is eBPF ([dataplane.rs][landscape-dataplane]). There is no third-party backend mechanism.
- **wireguard-rs** (DefGuard; v0.12.5). One `WireguardInterfaceApi` trait has Linux, FreeBSD, Windows and userspace implementations ([wireguard_interface.rs][wgrs-api]). It is relevant for a VPN plugin that must also run on OPNsense-class targets.
- **Mullvad's firewall module** applies one declarative policy, "Makes sure it is being kept in place", and can reset to the earlier state ([talpid firewall][talpid-fw]).
- **nftables-rs** (v0.6.3) is a typed Rust model of the nftables JSON API. It generates a JSON Schema ([README][nftrs-readme]), and can read the live ruleset back ([helper.rs][nftrs-helper]). netavark uses it.

### Adjacent plugin contracts: CSI and CNI

- **CSI** (v1.13.0).
  - Capabilities are RPCs: `GetPluginCapabilities`, `ControllerGetCapabilities` and `NodeGetCapabilities` ([spec][csi-caps]).
  - An RPC is mandatory only when the matching capability is reported, and must be idempotent ([spec][csi-conditional]). On `UNIMPLEMENTED` the caller "MUST NOT retry" ([spec][csi-unimpl]).
  - `csi-sanity` is the conformance suite, usable as a library or a command ([csi-sanity README][csi-sanity]).
- **CNI** (v1.3.1).
  - Plugins are executables with verbs `ADD`, `DEL`, `CHECK`, `STATUS`, `VERSION` and `GC`.
  - `CHECK` is drift detection: it compares against the stored result and errors if resources such as "Firewall rules" are missing ([SPEC][cni-check]).
  - `GC` gets "the expected set of attachments" and removes the rest ([SPEC][cni-gc]). The runtime must store each result persistently ([SPEC][cni-store]).

## Patterns

### 1. Declarative desired state versus imperative calls

| System | Declarative part | Imperative part | How desired state reaches the system |
|---|---|---|---|
| OpenWrt | UCI files | ubus methods | init scripts render daemon configs; netifd diffs |
| Netplan | YAML | none for users | render files, then reload or restart daemons |
| NetworkManager | profiles | activate, Reapply | profile copied to device on activation |
| systemd-networkd | `.network`, `.netdev` | `networkctl`, Varlink | reload; partial convergence |
| VyOS | config tree | op-mode commands | per-subsystem full re-render on commit |
| OPNsense | config.xml models | configd actions | render templates, restart or reload |
| NixOS | modules | `nixos-rebuild` | build a generation; restart changed units |
| SAI / SONiC | Redis views | SAI create/set/get | object calls; diff only on view rebuild |
| Home Assistant | scenes only | service calls | call services; no read-back |
| nmstate | YAML or JSON state | none for users | NM D-Bus calls, then verify |

- Everyone renders whole files or whole subtrees for the slow parts. Atomic loads (`nft -f`) make that safe ([VyOS firewall.py][vy-nft-check], [fw4][owrt-fw4-ruleset], [FerriteWRT][ferrite-apply]).
- Fast, short-lived changes go through a separate imperative path: ubus calls, set elements, `unbound-control`, NM `Reapply`.

### 2. How capabilities are reported

| Model | Examples | What the caller learns, and when |
|---|---|---|
| Nothing; unknown keys ignored | networkd ([conf-parser.c][sd-unknown-key]); some Netplan paths ([nm.c][np-nm-warn]) | nothing; the feature silently does not happen |
| Typed rejection at validate or apply | Netplan ([nm.c][np-nm-unsupported]), nmstate ([error.rs][nms-error]), VyOS `verify` ([firewall.py][vy-hw-offload]), NixOS assertions ([firewall.nix][nix-fw-assert]) | only by trying |
| Self-description document | netifd `dump` ([netifd-proto.sh][owrt-netifd-proto]), `ubus -v list` ([ubus wiki][owrt-ubus-wiki]), configd action list ([actions_configd.conf][opn-configd-list]), `netplan info` ([netplan-info][np-info]) | up front, mostly static |
| Runtime capability set that gates the API | NM `Capabilities` ([NetworkManager.xml][nm-caps]), HA `supported_features` ([service.py][ha-not-supported]), CSI capability RPCs ([spec][csi-caps]) | up front; unsupported calls refused |
| Per-attribute query with values and headroom | SAI ([saiobject.h][sai-cap], [sai.h][sai-avail]) | up front, fine-grained |
| Probe by trial | nmstate checkpoint flags ([dbus.rs][nms-probe]) | at run time, as a fallback |

- SONiC assumes "supported" when the query itself is unimplemented ([aclorch.cpp][swss-acl-cap]). For a security feature such as Untrusted isolation, that default would be wrong (analysis).

### 3. Apply, verify and roll back

| System | Timer lives in | Default | What a timeout reverts |
|---|---|---|---|
| OpenWrt rpcd | rpcd daemon | 60 s ([uci.h][owrt-rpcd-timeout]); LuCI at least 90 s ([uci.uc][owrt-luci-apply]) | UCI files, then reload via `config.change` |
| NetworkManager | NM daemon | set by caller ([NetworkManager.xml][nm-checkpoint]) | applied and saved profiles per device |
| nmstate | NM checkpoint | 60 s, extended while verifying ([net_state.rs][nms-consts]) | as NM |
| Netplan `try` | the `netplan try` process | 120 s ([try_command.py][np-try-timeout]) | YAML files, then re-apply; may fail ([netplan-try][np-try-warn]) |
| VyOS | a systemd timer | 10 min, reboot ([config_mgmt.py][vy-confirm], [defaults][vy-confirm-default]) | reboot into the saved config, or reload the previous one |
| OPNsense ≤ 26.1 | a configd script | 60 s ([rollback_timer.php][opn-rollback-timer]) | firewall rules only; removed in 26.7 ([commit][opn-savepoint-removed]) |
| NixOS | none | — | `test` is undone by the next reboot ([nixos-rebuild.8][nix-rebuild-test]) |

- **Verify** is "read actual state back and compare with desired". nmstate compares only the keys you set ([iface.rs][nms-verify]). SAI reads each attribute back ([ComparisonLogic.cpp][syncd-consistency]). LuCI's verify is simply "the browser can reach the device again" ([ui.js][owrt-luci-confirm]).
- **Validate before touching the system.** VyOS separates `verify` from `apply` and reports them as different errors ([vyos-configd][vy-configd-errors]). SAI has a non-destructive first stage ([Syncd.cpp][syncd-apply-view]). `nft -c` checks a ruleset without loading it. It even runs without root in a user and network namespace (`unshare -rn nft -c -f ruleset.nft`) **[tested]**; NixOS does the same check at build time ([nftables.nix][nix-nft-lkl]).
- **Deletion needs the previous state.** Netplan cannot remove devices it no longer describes ([netplan-apply][np-apply-stateless]). CNI stores each result so `DEL` and `CHECK` can use it ([SPEC][cni-store]).

### 4. Drift detection

- **Re-render everything on each apply**: VyOS ([smoketest][vy-drift-test]), fw4 ([ruleset.uc][owrt-fw4-ruleset]), OPNsense. Drift lasts until the next apply.
- **Compare on demand**: `netplan status --diff` ([netplan-status][np-status]), `nmstatectl show` with `gen_diff` ([net_state.rs][nms-gendiff]), CNI `CHECK` ([SPEC][cni-check]), SONiC `INSPECT_ASIC` ([Syncd.cpp][syncd-inspect]).
- **Repair on events**: netavark re-adds rules after a firewalld reload ([firewalld_reload.rs][netavark-reload]). PolyWAN restores its artifacts within a second and backs off when another owner keeps removing them ([SPEC.md][polywan-spec]).
- **Ownership markers** make drift decidable. networkd records the config source of each route and removes foreign ones ([Varlink IDL][sd-varlink-describe], [networkd.conf][sd-foreign]).
- **Pitfall for text diffs:** `nft list` does not print back what was loaded for cross-midnight `meta hour` ranges (P1) **[tested]**. Diffs must compare parsed structure, not text (analysis).

### 5. How third parties add a backend, and prove it conforms

| Mechanism | Examples |
|---|---|
| Compiled-in, closed | Netplan renderers ([types.h][np-backends]), NM device plugins ([nm-device-factory.h][nm-private]), nmstate ([Cargo.toml][nms-cargo]), netavark firewall drivers ([firewall/mod.rs][netavark-select]) |
| Files dropped in known places | netifd proto scripts, rpcd exec plugins ([plugin.c][owrt-rpcd-plugin]), OPNsense plugins ([dnscrypt-proxy][opn-plugin-dir]), NixOS modules ([replace-modules][nix-replace]) |
| Separate process, versioned protocol | NM VPN plugins over D-Bus ([VPN.Plugin.xml][nm-vpn]), netavark network plugins ([plugin-API.md][netavark-plugin]), CNI ([SPEC][cni-check]), CSI gRPC ([spec][csi-caps]) |
| C ABI implemented by vendors | SAI ([SAI README][sai-readme]) |

| Conformance model | Examples |
|---|---|
| One behaviour suite, run once per backend | Netplan integration tests ([ethernets.py][np-common]), NixOS firewall test ([all-tests.nix][nix-fw-tests]) |
| Published suite any implementation can run | `csi-sanity` ([README][csi-sanity]), SAI-PTF and SAI-Challenger ([PTF][sai-ptf], [Challenger][sai-challenger]) |
| Golden files with mocked inputs | fw4 ([tests][owrt-fw4-tests]), Netplan generator tests ([test_ethernets.py][np-golden]) |
| Static lint and tiers | OPNsense ([lint.mk][opn-lint], [tiers][opn-tier-doc]), Home Assistant `hassfest` and quality scale ([quality_scale.py][ha-hassfest]) |
| None | OpenWrt packages ([CONTRIBUTING][owrt-pkg-ci]) |

## Linux pitfalls an adapter must handle

The first three come from an earlier private project. Tests marked **[tested]** ran on 2026-11-08 in an unprivileged user and network namespace (`unshare -rn`) with nft 1.0.9 on a 7.0 kernel, or in a throwaway container with Unbound 1.25.2. Source was read at Linux v7.3, nftables v1.1.7, systemd v262.2 and Unbound 1.26.2.

### P1. `meta hour` is fixed in UTC when rules load: still holds

- The kernel compares `meta hour` with seconds since midnight UTC. It calls `time64_to_tm(secs, 0, &tm)` with a zero offset ([nft_meta.c][k-meta-hour]).
- `nft` subtracts the *current* UTC offset when it parses `"HH:MM"`, and adds the current offset back when it prints ([nftables meta.c][nft-meta-parse]).
- The man page calls it "local time" and does not mention daylight saving ([primary-expression.txt][nft-doc-hour]).
- **[tested]** I loaded `meta hour "21:00"-"23:00"` at UTC+1. It lists as `"22:00"-"00:00"` at UTC+2, and as `"20:00"-"22:00"` in UTC. Reloading the same file at UTC+2 stores `"19:00"-"21:00"` UTC. So after a daylight-saving change the rule is an hour off until it is reloaded.
- VyOS confirms this and ships a fix. Its helper reloads only the affected rules after each offset change, "so sets and counters are kept" ([vyos-nft-time-refresh.py][vy-dst]).
- **New: ranges that cross midnight in UTC are stored inverted.** `"23:00"-"01:00"` loaded at UTC+1 is stored as `meta hour != "00:00"-"22:00"` ([evaluate.c][nft-eval-swap]) **[tested]**. `nft list` then never matches the file we rendered, so a text diff reports false drift.
- **New: `meta day` uses a different clock.**
  - The kernel computes the weekday with `sys_tz`, the kernel's own time zone ([nft_meta.c][k-meta-day]).
  - systemd sets `sys_tz` only when the RTC runs in local time; otherwise "Do no set the kernel's timezone" ([systemd main.c][sd-timewarp]).
  - On a normal install the weekday therefore flips at UTC midnight, not local midnight. A "weeknights" rule near midnight can be wrong even without a daylight-saving change **[from source]**.

### P2. Flowtable fast-path flows skip the forward chain: holds, with two nuances

- A packet that hits the flowtable is sent with `neigh_xmit()`, so packets "bypass the classic IP forwarding path". They are not seen "from any of the Netfilter hooks coming after ingress" ([nf_flowtable.rst][k-ft-bypass]).
- A counter in the forward chain "does not get updated" for offloaded packets ([nf_flowtable.rst][k-ft-counter-rule]).
- The fast path is opt-in: packets use the classic path "unless the user explicitly instruct flows to use this new alternative forwarding path" ([nf_flowtable.rst][k-ft-optin]). OpenWrt and VyOS both offer it as an option ([fw4][owrt-fw4-ft], [VyOS][vy-flowtable]).
- **Nuance 1: conntrack counters can still work.** A `counter` statement in the flowtable definition keeps conntrack's packet and byte counters in sync, since kernel 5.7 ([nf_flowtable.rst][k-ft-counters]). Accounting from conntrack survives. Per-rule counters in the forward chain do not.
- **Nuance 2: deleting the conntrack entry ends the fast path.** `flow_offload_lookup()` returns no match once the conntrack entry is dying. The garbage collector then tears the flow down ([nf_flow_table_core.c lookup][k-ft-lookup], [gc][k-ft-gc]). So `conntrack -D` plus a drop rule should still cut an offloaded flow **[from source, untested]**.
- The flowtable is a cache that can go stale when the egress device or next-hop MAC changes, with hardware offload or mixed bridging ([nf_flowtable.rst][k-ft-stale]).

### P3. Unbound: per-group blocklists hold, and per-group logging is possible

- **Per-group blocklists hold.** An `rpz:` zone with `tags:` applies only to clients with a matching tag ([unbound.conf][ub-rpz-tags]). Tags come from `access-control-tag` per netblock ([unbound.conf][ub-act]) or `interface-tag` per listening interface ([unbound.conf][ub-ifacetag]).
- **`log-queries` is global.** It "Prints one line per query" for every client and makes the server "(significantly) slower" ([unbound.conf][ub-logq]). `rpz-log` logs only applied RPZ actions ([unbound.conf][ub-rpzlog]). dnstap's client-query logging is also server-wide ([unbound.conf][ub-dnstap]).
- **Refinement: per-group logging works through a tagged `inform` zone.** A local zone of type `inform` answers normally and prints the client address and query name ([unbound.conf][ub-inform]). Tagged local zones apply only to clients with a matching tag ([unbound.conf][ub-lzt]). `access-control-tag-action` changes a zone's action per netblock and tag ([unbound.conf][ub-actaction]).
  - **[tested]** The config had `local-zone: "." transparent`, `local-zone-tag: "." "untrusted"` and `access-control-tag-action: <untrusted netblock> untrusted inform`. Only the Untrusted client's lookups were logged. In the same run, a client with a second tag got NXDOMAIN for its own blocklisted name; untagged clients did not.
  - Limits seen in the test:
    - names under a more specific local zone, such as local host names, were not logged;
    - the log line says `transparent`, not `inform`;
    - the lines go to the one global log, so the adapter must parse and split them.
  - Cost under load was not measured.
- **New: reloads flush the cache.** `unbound-control reload` "flushes the cache and reads the config file fresh"; `reload_keep_cache` and `fast_reload` exist ([unbound-control][ubc-reload]).
- **New: runtime changes are not saved.** Commands such as `local_zone` and `set_option` change only the running server; values set this way "are not written to the config file" ([unbound-control][ubc-setopt]). That is a built-in source of drift.

### P4. An `accept` in one table does not override a `drop` in another

- `accept` only ends the current base chain: "the packet can still be dropped in another base chain". A `drop` is final: "It is not possible to override" it ([nft statements][nft-verdicts]).
- **[tested]** An ICMP `accept` in a table at priority -10 did not stop an ICMP `drop` in a second table at priority 0 on the same hook.
- `flush ruleset` "will remove all tables and whatever they contain" ([nft.txt][nft-flush-ruleset]). A renderer that flushes the ruleset also wipes tables that a VPN plugin or another tool created.
- So the adapter should own named tables only, and replace them with `destroy table` plus a fresh definition ([nft.txt][nft-table-cmds]). The HAL must also say how plugins add rules, and how verdicts from different owners combine (analysis).

### P5. A full reload throws away runtime state

- **[tested]** Reloading a file that does `destroy table` and recreates it resets named counters to zero, and drops set elements that had timeouts.
- **[tested]** `flush table` keeps the table's named counters and set elements; it flushes "all chains and rules of the specified table" ([nft.txt][nft-table-cmds]).
- This touches two features directly. A "pause now" may be kept as a set element with a timeout, and time online may be read from named counters. The adapter must avoid full reloads, or re-create that state after one. VyOS's DST helper avoids full reloads for exactly this reason ([vyos-nft-time-refresh.py][vy-dst]).

### P6. Deleting a conntrack entry alone does not cut a TCP flow

- `nf_conntrack_tcp_loose` is on by default. Setting it to zero disables "picking up already established connections" ([nf_conntrack-sysctl.rst][k-ct-loose]). So after `conntrack -D`, the next mid-stream packet creates a fresh entry. A drop rule must be in place first **[from docs, untested]**.
- fw4 accepts established flows before any user rule ([ruleset.uc][owrt-fw4-ct]). A schedule check must come before that accept, or existing flows are never cut.
- Per-flow byte counters need `nf_conntrack_acct`, which is off by default ([nf_conntrack-sysctl.rst][k-ct-acct]).

### P7. A forwarding box ignores IPv6 router advertisements by default

- `accept_ra` is functionally "disabled if local forwarding is enabled". Value 2 accepts them "even if forwarding is enabled" ([ip-sysctl.rst][k-accept-ra]).
- A WAN that gets IPv6 by SLAAC needs this, or a network manager that handles router advertisements itself. This matters for WAN detection.

### P8. Isolation inside one access group needs the switch or access point

- Two devices on the same VLAN talk through the switch or access point, and never reach the router's firewall **[unverified: basic Ethernet bridging; no single primary source quoted]**.
- On a Linux bridge, the per-port `isolated` flag lets a port talk "with non-isolated ports only" ([bridge(8)][ip2-bridge-isolated]).
- In hostapd, `ap_isolate` stops "bridging of frames between associated stations", and "By default, this bridging is allowed" ([hostapd.conf][hostapd-isolate]).
- External switches need their own port isolation, which varies by vendor **[unverified]**.
- So "Untrusted devices are isolated from each other" and "Visitors are isolated from each other" are capabilities a platform may lack. The HAL has to be able to say so.

### P9. Throttling Untrusted devices is policing, not shaping, in nftables

- `limit rate` is a token-bucket match; with `over` it matches traffic above the rate ([nft statements][nft-limit]). Dropping that traffic polices it; nothing is queued.
- A per-device limit needs a dynamic set that keeps one limiter per address ([nft statements][nft-dynset]).
- Real shaping needs `tc` on the egress side, and an `ifb` device for upload **[unverified, untested]**.

### P10. networkd cannot change some things in place

- A "VLAN ID cannot be changed after the interface was created". Removing a `.netdev` file does not remove the device ([networkctl.xml][sd-reload]).
- Renumbering an access group's VLAN therefore means deleting and recreating the device. The adapter needs the previous state to know what to delete, the same gap Netplan has ([netplan-apply][np-apply-stateless]).
- networkd also removes routes it did not configure by default ([networkd.conf][sd-foreign]). Any plugin that adds its own routes, such as a VPN, collides with that. PolyWAN refuses to start for this reason ([SPEC.md][polywan-spec]).

## What this suggests for our HAL

This section is analysis. It lists options and trade-offs and makes no decision.

### What the domain asks of an adapter

| Domain feature | What the adapter must do | Capability the platform may lack | Pitfalls |
|---|---|---|---|
| Access groups, one VLAN or network each | create, renumber and remove networks | VLANs at all; how many | P10 |
| Reachability matrix between groups | forward rules between group networks | — | P4 |
| Isolation inside a group (Untrusted, Visitors) | isolate devices on one segment | L2 isolation on switch or AP | P8 |
| Schedules, and overrides that cut connections | block a group's internet now; cut existing flows | cutting existing flows; time matching | P1, P2, P5, P6 |
| Untrusted throttled | per-device rate limit | shaping vs policing | P9 |
| Per-group DNS filtering | per-group blocklists | per-client policy in the resolver | P3 |
| Untrusted DNS logged | per-group query log | per-client logging | P3 |
| Time online | per-group byte counters over time | counters that survive offload and reloads | P2, P5, P6 |
| WAN detection | report link, address and internet state as events | — | P7 |
| VPN plugins | add interfaces, routes and rules beside ours | coexistence rules | P4, P10 |

### Candidate contract shapes

**Shape A: one desired-state document.** The core sends the whole HAL-level state: groups, matrix, DNS policy, accounting points and effective schedule state. The adapter offers `validate(state)`, `apply(state, deadline)`, `confirm()`, `rollback()` and `observe()`.

- Precedents: VyOS ([firewall.py][vy-fw-main]), Netplan, nmstate, OpenWrt UCI, OPNsense config.xml, FerriteWRT's `save_config` ([backend.rs][ferrite-backend]), Mullvad's `apply_policy` ([talpid firewall][talpid-fw]).
- For:
  - apply is idempotent;
  - rollback means re-applying the previous document;
  - a full re-render repairs drift;
  - golden-file tests are easy;
  - it maps directly onto UCI or config.xml on later platforms.
- Against:
  - every "pause now" or "extra time" becomes a whole apply;
  - unless the adapter diffs carefully, that loses counters and set elements (P5), flushes the DNS cache (P3) or recreates VLANs (P10);
  - deletions need the previous document (P10).

**Shape B: fine-grained operations.** The adapter offers calls such as `create_group`, `allow(a, b)`, `pause_group(g, until)` and `read_counters(g)`.

- Precedents: SAI ([saivlan.h][sai-vlan-api]), Home Assistant services, netavark's `FirewallDriver` ([firewall/mod.rs][netavark-trait]), wireguard-rs ([wireguard_interface.rs][wgrs-api]), CNI verbs.
- For: small changes are cheap, and the calls map naturally onto REST verbs.
- Against:
  - ordering and partial failure fall on the core;
  - rollback means running inverse calls, which is best effort (CNI's `DEL` is "best-effort", [SPEC][cni-check]);
  - drift needs a separate mechanism;
  - commit-confirm across many calls is hard;
  - OpenWrt and OPNsense adapters would translate the calls back into whole-config writes anyway.

**Shape C: hybrid.** Three paths:

- declarative, transactional state for structure (groups, VLANs, matrix, DNS policy, accounting);
- runtime verbs for short-lived effects (pause, extra time, skip), each carrying an expiry so the platform ends it by itself, for example an nft set element with a timeout;
- an observation stream for counters and events (WAN up or down, new device, drift).

- Precedents: UCI plus ubus ([procd wiki][owrt-procd-wiki], [netifd ubus.c][owrt-netifd-ubus]); NM profiles plus devices ([Device.xml][nm-reapply]); Unbound config plus `unbound-control` ([unbound-control][ubc-reload]).
- For:
  - each path suits its job;
  - an override still ends on time if the core crashes;
  - structural changes get commit-confirm, while one-tap overrides do not need it.
- Against:
  - two paths must agree, and the contract must say which one wins after a reload (P5);
  - runtime changes are not in the config files (P3), so `observe()` must report them.

### Cross-cutting choices

1. **Capability reporting.**
   - Options:
     - a static manifest (netifd `dump`);
     - a runtime capability set that gates the REST API (HA, NM, CSI);
     - per-attribute queries with allowed values and headroom (SAI);
     - typed rejection only (Netplan, nmstate).
   - Trade-off: richer reporting lets the web UI and MCP server hide what a platform cannot do, but it costs adapter authors more work.
   - Whichever is chosen, silent ignoring (networkd) should be ruled out. Unknown support for isolation should count as "not supported" rather than SONiC's "assume supported" ([aclorch.cpp][swss-acl-cap]).
2. **Where the commit-confirm timer lives.**
   - Adapter-native: rpcd ([uci.c][owrt-rpcd-apply]) and NM checkpoints ([NetworkManager.xml][nm-checkpoint]). The timer survives a core crash, but not every platform has one.
   - Core-owned: VyOS's systemd timer ([config_mgmt.py][vy-confirm]). One implementation, built on the adapter's `apply(previous)`, but it depends on the core staying healthy.
   - Open sub-questions: should the snapshot survive a reboot (rpcd's probably does not)? And what counts as "confirmed"? LuCI uses "the client reached the device again" ([ui.js][owrt-luci-confirm]).
3. **Verify and observe.**
   - Option one: `observe()` returns actual state in the HAL's own schema, and the core diffs it, comparing only the keys it set (nmstate, [iface.rs][nms-verify]).
   - Option two: the adapter answers `check()` itself (CNI `CHECK`).
   - Either way, ownership markers are needed to tell our objects from a plugin's ([Varlink IDL][sd-varlink-describe], [PolyWAN][polywan-spec]).
4. **Who evaluates schedules.**
   - Core evaluates with a real time-zone library and sends effective state:
     - adapters stay simple and avoid P1;
     - every platform behaves the same;
     - but a boundary passes unenforced if the core is down.
   - Adapter receives schedules and uses platform features (fw4 time rules, VyOS `time`, OPNsense schedules):
     - schedules survive a core crash;
     - but every adapter must handle P1 and the `meta day` clock;
     - and behaviour differs per platform.
   - A mix is possible: the core evaluates, and the adapter holds a fail-safe default per group.
5. **Process boundary for third-party adapters.**
   - In-process Rust trait (FerriteWRT, wireguard-rs): type-safe and simple. But Rust has no stable ABI, so adapters must be compiled in, and they run with the core's privileges.
   - Separate process with a versioned protocol (NM VPN plugins over D-Bus, netavark and CNI exec plus JSON, CSI gRPC, systemd Varlink): any language, privilege separation as the map's security model wants, and independent release. The cost is a protocol to version and keep compatible.
6. **Conformance.**
   - A published suite that any adapter runs, with skips driven by its capability document. Models: `csi-sanity`, SAI-PTF, Netplan's per-backend runs, NixOS's backend-parameterised firewall test.
   - It would check behaviour from client namespaces, for example "Untrusted cannot reach Home" or "a pause cuts a live TCP session".
   - Golden-file tests per adapter can sit beside it (fw4, Netplan generator). `nft -c` in an unprivileged namespace makes syntax checks cheap in CI **[tested]**.
   - netavark's per-driver test files drifted apart in size, which is the failure to avoid ([250-bridge-nftables.bats][netavark-bats]).
7. **Coexistence with plugins.** VPN plugins add interfaces, routes and firewall rules. P4 and P10 mean the HAL must define table and route ownership, hook priorities, and how a plugin asks for an exception. Otherwise a plugin's `accept` silently loses to our `drop`, or networkd deletes its routes.

## Open questions

- Which contract shape, A, B or C, fits best? Does Shape C's split between structure and runtime verbs hold for every domain feature?
- Does the commit-confirm timer live in the core or in the adapter? Must it survive a reboot?
- Does the HAL carry schedules, or only the effective "paused / not paused" state?
- How are capabilities expressed and versioned? Is an unknown capability treated as absent?
- Are third-party adapters in-process crates or separate processes? How does that fit the planned split between the network-facing and the privileged service?
- Does the HAL reach beyond the router, to switches and access points, for isolation inside a group (P8)? This ties to the map's later work on discovering switches and access points.
- Where is time online measured: named counters per group, conntrack accounting, or flowtable counters (P2, P5, P6)?
- What does per-group DNS logging through an `inform` zone cost under real load (P3)? This needs a VM-lab test.
- Should adapters repair drift continuously (PolyWAN) or only on the next apply (VyOS)?
- How does a VPN plugin's firewall and routing state compose with the adapter's (P4, P10)?

## Sources

OpenWrt (v25.12.6 and pinned component commits):

[owrt-uci-wiki]: https://openwrt.org/docs/guide-user/base-system/uci?rev=1781542470
[owrt-procd-wiki]: https://openwrt.org/docs/guide-developer/procd-init-scripts?rev=1744214466
[owrt-procd-trigger]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/system/procd/files/procd.sh#L455-L465
[owrt-netifd-ubus]: https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/ubus.c#L1099-L1117
[owrt-netifd-handler]: https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/handler.c#L150-L246
[owrt-netifd-proto]: https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/scripts/netifd-proto.sh#L436-L482
[owrt-netifd-protoc]: https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto.c#L587-L614
[owrt-ubus-wiki]: https://openwrt.org/docs/techref/ubus?rev=1734385933
[owrt-rpcd-apply]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L1583-L1674
[owrt-rpcd-timeout]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/include/rpcd/uci.h#L38
[owrt-rpcd-guard]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L1602-L1603
[owrt-rpcd-rollback]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L1520-L1580
[owrt-rpcd-confirm]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L1677-L1741
[owrt-rpcd-plugin]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/plugin.c#L418-L470
[owrt-luci-apply]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/ucode/controller/admin/uci.uc#L47-L118
[owrt-luci-confirm]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/htdocs/luci-static/resources/ui.js#L5381-L5440
[owrt-luci-warn]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/htdocs/luci-static/resources/ui.js#L5301-L5319
[owrt-reload-config]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/system/procd/files/reload_config#L1-L17
[owrt-procd-instance]: https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/instance.c#L1573-L1592
[owrt-netifd-diff]: https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L1287-L1435
[owrt-netifd-wiki]: https://openwrt.org/docs/techref/netifd?rev=1696565871
[owrt-netscript-wiki]: https://openwrt.org/docs/guide-developer/network-scripting?rev=1787005102
[owrt-fw4-ruleset]: https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/firewall4/templates/ruleset.uc#L8-L9
[owrt-fw4-tests]: https://github.com/openwrt/firewall4/tree/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/tests
[owrt-fw4-rule]: https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/firewall4/templates/rule.uc#L44-L59
[owrt-fw4-time]: https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L1770-L1772
[owrt-fw4-utc]: https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L2326
[owrt-fw4-ct]: https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/firewall4/templates/ruleset.uc#L134-L143
[owrt-fw4-ft]: https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/firewall4/templates/ruleset.uc#L16-L28
[owrt-pkg-ci]: https://github.com/openwrt/packages/blob/093d551675b1119a06ef224d419905e8d6b2af1a/CONTRIBUTING.md?plain=1#L202-L216

Netplan 1.2.2:

[np-renderer]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-yaml.md?plain=1#L304-L309
[np-generate]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-generate.md?plain=1#L20-L23
[np-apply]: https://github.com/canonical/netplan/blob/1.2.2/netplan_cli/cli/commands/apply.py#L276-L284
[np-everywhere]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-everywhere.md?plain=1#L11-L12
[np-ipv6mtu]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-yaml.md?plain=1#L338
[np-nm-unsupported]: https://github.com/canonical/netplan/blob/1.2.2/src/nm.c#L838-L841
[np-nm-warn]: https://github.com/canonical/netplan/blob/1.2.2/src/nm.c#L619-L620
[np-info]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-info.md
[np-passthrough]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-yaml.md?plain=1#L74
[np-try-doc]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-try.md?plain=1#L20-L22
[np-try-timeout]: https://github.com/canonical/netplan/blob/1.2.2/netplan_cli/cli/commands/try_command.py#L34-L36
[np-try-revert]: https://github.com/canonical/netplan/blob/1.2.2/netplan_cli/cli/commands/try_command.py#L85-L147
[np-try-refuse]: https://github.com/canonical/netplan/blob/1.2.2/netplan_cli/cli/commands/try_command.py#L178-L194
[np-try-warn]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-try.md?plain=1#L53-L55
[np-apply-stateless]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-apply.md?plain=1#L50-L53
[np-status]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-status.md?plain=1#L37-L43
[np-status-src]: https://github.com/canonical/netplan/blob/1.2.2/doc/netplan-status.md?plain=1#L24
[np-state]: https://github.com/canonical/netplan/blob/1.2.2/netplan_cli/cli/state.py#L532-L552
[np-backends]: https://github.com/canonical/netplan/blob/1.2.2/include/types.h#L85-L92
[np-golden]: https://github.com/canonical/netplan/blob/1.2.2/tests/generator/test_ethernets.py#L26
[np-common]: https://github.com/canonical/netplan/blob/1.2.2/tests/integration/ethernets.py#L361-L364
[np-base]: https://github.com/canonical/netplan/blob/1.2.2/tests/integration/base.py#L44

NetworkManager 1.58.1:

[nm-reapply]: https://github.com/NetworkManager/NetworkManager/blob/1.58.1/introspection/org.freedesktop.NetworkManager.Device.xml#L325-L353
[nm-caps]: https://github.com/NetworkManager/NetworkManager/blob/1.58.1/introspection/org.freedesktop.NetworkManager.xml#L476-L483
[nm-caps-h]: https://github.com/NetworkManager/NetworkManager/blob/1.58.1/src/libnm-core-public/nm-dbus-interface.h#L119-L139
[nm-checkpoint]: https://github.com/NetworkManager/NetworkManager/blob/1.58.1/introspection/org.freedesktop.NetworkManager.xml#L247-L306
[nm-checkpoint-c]: https://github.com/NetworkManager/NetworkManager/blob/1.58.1/src/core/nm-checkpoint.c#L26-L46
[nm-private]: https://github.com/NetworkManager/NetworkManager/blob/1.58.1/src/core/devices/nm-device-factory.h#L12-L16
[nm-vpn]: https://github.com/NetworkManager/NetworkManager/blob/1.58.1/introspection/org.freedesktop.NetworkManager.VPN.Plugin.xml#L3-L9

systemd v262 and v262.2:

[sd-reload]: https://github.com/systemd/systemd/blob/v262/man/networkctl.xml#L530-L549
[sd-netdev-asis]: https://github.com/systemd/systemd/blob/v262/man/systemd.netdev.xml#L36-L46
[sd-unknown-key]: https://github.com/systemd/systemd/blob/v262/src/shared/conf-parser.c#L159-L162
[sd-varlink-reload]: https://github.com/systemd/systemd/blob/v262/src/shared/varlink-io.systemd.Network.c#L548-L552
[sd-varlink-describe]: https://github.com/systemd/systemd/blob/v262/src/shared/varlink-io.systemd.Network.c#L554-L563
[sd-wait-online]: https://github.com/systemd/systemd/blob/v262/man/systemd-networkd-wait-online.service.xml#L35-L46
[sd-foreign]: https://github.com/systemd/systemd/blob/v262/man/networkd.conf.xml#L86-L93
[sd-timewarp]: https://github.com/systemd/systemd/blob/v262.2/src/core/main.c#L1901-L1935

VyOS (vyos-1x `908f67c4`, vyos-documentation `5a7ea56e`):

[vy-owner]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/interface-definitions/firewall.xml.in#L3-L5
[vy-schema-owner]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/schema/interface_definition.rnc#L145
[vy-configdiff]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/configdiff.py#L101-L126
[vy-fw-render]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/src/conf_mode/firewall.py#L718-L720
[vy-fw-main]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/src/conf_mode/firewall.py#L809-L817
[vy-hw-offload]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/src/conf_mode/firewall.py#L521-L529
[vy-nft-check]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/src/conf_mode/firewall.py#L769-L777
[vy-deps]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/data/config-mode-dependencies/vyos-1x.json#L6-L9
[vy-configdep]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/configdep.py#L76-L89
[vy-dryrun]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/configdep.py#L106-L113
[vy-acyclic]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/configdep.py#L206-L226
[vy-configd-errors]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/src/services/vyos-configd#L69-L74
[vy-confirm]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/config_mgmt.py#L236-L244
[vy-confirm-default]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/interface-definitions/system_config-management.xml.in#L166
[vy-confirm-archive]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/config_mgmt.py#L319-L320
[vy-rollback-soft]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/config_mgmt.py#L379-L395
[vy-drift-test]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/smoketest/scripts/cli/test_firewall.py#L2504-L2506
[vy-time-xml]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/interface-definitions/include/firewall/time.xml.i#L1-L69
[vy-time-render]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/python/vyos/firewall.py#L710-L733
[vy-dst]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/src/helpers/vyos-nft-time-refresh.py#L17-L21
[vy-flowtable]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/interface-definitions/firewall.xml.in#L10-L41
[vy-smoketest]: https://github.com/vyos/vyos-1x/blob/908f67c4f5ed46a55aeee9744a913efecd06e358/smoketest/README.md?plain=1#L7-L9
[vy-dev-verify]: https://github.com/vyos/vyos-documentation/blob/5a7ea56e9bebcbc7186a1c9bafbaa5773b8e463c/docs/contributing/development.md?plain=1#L262-L266
[vy-dev-rules]: https://github.com/vyos/vyos-documentation/blob/5a7ea56e9bebcbc7186a1c9bafbaa5773b8e463c/docs/contributing/development.md?plain=1#L309-L311
[vy-relaxng]: https://github.com/vyos/vyos-documentation/blob/5a7ea56e9bebcbc7186a1c9bafbaa5773b8e463c/docs/contributing/development.md?plain=1#L336-L338
[vy-rollback-doc]: https://github.com/vyos/vyos-documentation/blob/5a7ea56e9bebcbc7186a1c9bafbaa5773b8e463c/docs/cli.md?plain=1#L883
[vy-flowtable-doc]: https://github.com/vyos/vyos-documentation/blob/5a7ea56e9bebcbc7186a1c9bafbaa5773b8e463c/docs/configuration/firewall/flowtables.md?plain=1#L223-L224

OPNsense (core and plugins 26.7.8; savepoint at 26.1.9; docs `306bade0`):

[opn-model]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/mvc/app/models/OPNsense/Unbound/Unbound.xml#L1-L14
[opn-validate]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/mvc/app/models/OPNsense/Base/BaseModel.php#L797-L822
[opn-actions]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/service/modules/processhandler.py#L252-L253
[opn-targets]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/service/templates/OPNsense/Unbound/core/+TARGETS#L1
[opn-reconfigure]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/mvc/app/controllers/OPNsense/Base/ApiMutableServiceControllerBase.php#L186-L231
[opn-configd-list]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/service/conf/actions.d/actions_configd.conf#L1-L17
[opn-backup]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/mvc/app/library/OPNsense/Core/Config.php#L568-L597
[opn-haschanged]: https://github.com/opnsense/core/blob/26.7.8/src/opnsense/mvc/app/library/OPNsense/Core/Config.php#L703-L709
[opn-lint]: https://github.com/opnsense/core/blob/26.7.8/Mk/lint.mk#L163
[opn-savepoint]: https://github.com/opnsense/core/blob/26.1.9/src/opnsense/mvc/app/controllers/OPNsense/Firewall/Api/FilterBaseController.php#L304-L363
[opn-rollback-timer]: https://github.com/opnsense/core/blob/26.1.9/src/opnsense/scripts/filter/rollback_timer.php#L37-L49
[opn-savepoint-removed]: https://github.com/opnsense/core/commit/17b84612eb21373d1dc464b1dc75560d477953f5
[opn-plugin-hooks]: https://github.com/opnsense/plugins/blob/26.7.8/dns/dnscrypt-proxy/src/etc/inc/plugins.inc.d/dnscryptproxy.inc#L36-L78
[opn-plugin-dir]: https://github.com/opnsense/plugins/tree/26.7.8/dns/dnscrypt-proxy
[opn-tiers]: https://github.com/opnsense/plugins/blob/26.7.8/Mk/plugins.mk#L48
[opn-templates-doc]: https://github.com/opnsense/docs/blob/306bade0a9e3d9beec51f90b9e755903f63698f7/source/development/backend/templates.rst?plain=1#L9-L11
[opn-revert-doc]: https://github.com/opnsense/docs/blob/306bade0a9e3d9beec51f90b9e755903f63698f7/source/manual/backups.rst?plain=1#L82
[opn-tier-doc]: https://github.com/opnsense/docs/blob/306bade0a9e3d9beec51f90b9e755903f63698f7/source/support.rst?plain=1#L67

NixOS (nixpkgs 26.05):

[nix-prio]: https://github.com/NixOS/nixpkgs/blob/26.05/lib/modules.nix#L1563-L1592
[nix-assert]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/modules/misc/assertions.nix#L16-L20
[nix-unbound-check]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/modules/services/networking/unbound.nix#L40-L67
[nix-nft-check]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/modules/services/networking/nftables.nix#L76-L86
[nix-nft-lkl]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/modules/services/networking/nftables.nix#L355-L366
[nix-nft-reload]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/modules/services/networking/nftables.nix#L297-L310
[nix-fw-backend]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/modules/services/networking/firewall.nix#L83-L106
[nix-fw-assert]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/modules/services/networking/firewall.nix#L322-L326
[nix-modular]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/doc/manual/development/modular-services.md?plain=1#L26-L27
[nix-units]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/doc/manual/development/unit-handling.section.md?plain=1#L16-L22
[nix-triggers]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/lib/systemd-unit-options.nix#L315-L333
[nix-rebuild-test]: https://github.com/NixOS/nixpkgs/blob/26.05/pkgs/by-name/ni/nixos-rebuild-ng/nixos-rebuild.8.scd#L68-L73
[nix-rollback]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/doc/manual/administration/rollback.section.md?plain=1#L7-L29
[nix-replace]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/doc/manual/development/replace-modules.section.md?plain=1#L3-L7
[nix-tests]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/doc/manual/development/writing-nixos-tests.section.md?plain=1#L46-L49
[nix-fw-tests]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/tests/all-tests.nix#L583-L594
[nix-fw-test-body]: https://github.com/NixOS/nixpkgs/blob/26.05/nixos/tests/firewall.nix#L104-L125

SONiC SAI (SAI v1.19.2; sonic-sairedis `80371966`; sonic-swss `c0dea03e`; SAI-Challenger `323f7659`):

[sai-readme]: https://github.com/opencomputeproject/SAI/blob/v1.19.2/README.md?plain=1#L8-L10
[sai-vlan-api]: https://github.com/opencomputeproject/SAI/blob/v1.19.2/inc/saivlan.h#L717-L733
[sai-flags]: https://github.com/opencomputeproject/SAI/blob/v1.19.2/inc/saivlan.h#L111-L118
[sai-meta]: https://github.com/opencomputeproject/SAI/blob/v1.19.2/meta/README.md?plain=1#L6-L7
[sai-cap]: https://github.com/opencomputeproject/SAI/blob/v1.19.2/inc/saiobject.h#L279-L299
[sai-avail]: https://github.com/opencomputeproject/SAI/blob/v1.19.2/inc/sai.h#L317-L333
[sai-ptf]: https://github.com/opencomputeproject/SAI/blob/v1.19.2/ptf/docs/SAI-PTFv2Overview.md?plain=1#L31-L39
[sai-challenger]: https://github.com/opencomputeproject/SAI-Challenger/blob/323f7659a72aacdf6d8d229029683fbd735f6cf6/README.md?plain=1#L1-L5
[sairedis-readme]: https://github.com/sonic-net/sonic-sairedis/blob/803719651e590d66783c204614c44f5af4042833/README.md?plain=1#L21-L22
[syncd-temp-view]: https://github.com/sonic-net/sonic-sairedis/blob/803719651e590d66783c204614c44f5af4042833/syncd/Syncd.cpp#L5577-L5592
[syncd-apply-view]: https://github.com/sonic-net/sonic-sairedis/blob/803719651e590d66783c204614c44f5af4042833/syncd/Syncd.cpp#L5776-L5786
[syncd-no-rollback]: https://github.com/sonic-net/sonic-sairedis/blob/803719651e590d66783c204614c44f5af4042833/syncd/Syncd.cpp#L5892
[syncd-inspect]: https://github.com/sonic-net/sonic-sairedis/blob/803719651e590d66783c204614c44f5af4042833/syncd/Syncd.cpp#L5344-L5351
[syncd-consistency]: https://github.com/sonic-net/sonic-sairedis/blob/803719651e590d66783c204614c44f5af4042833/syncd/ComparisonLogic.cpp#L2510-L2600
[syncd-compare]: https://github.com/sonic-net/sonic-sairedis/blob/803719651e590d66783c204614c44f5af4042833/syncd/ComparisonLogic.cpp#L81-L145
[swss-acl-cap]: https://github.com/sonic-net/sonic-swss/blob/c0dea03e36502f4dfce42c6315970369c91a7de9/orchagent/aclorch.cpp#L769-L800
[swss-cap-db]: https://github.com/sonic-net/sonic-swss/blob/c0dea03e36502f4dfce42c6315970369c91a7de9/orchagent/switch/switch_capabilities.cpp#L319-L333

Home Assistant (core 2026.11.0; developer docs `50b51889`; actions `86d45647`):

[ha-reproduce]: https://github.com/home-assistant/core/blob/2026.11.0/homeassistant/helpers/state.py#L27-L34
[ha-climate-flags]: https://github.com/home-assistant/core/blob/2026.11.0/homeassistant/components/climate/const.py#L200-L211
[ha-service-gate]: https://github.com/home-assistant/core/blob/2026.11.0/homeassistant/components/climate/services.py#L219-L224
[ha-not-supported]: https://github.com/home-assistant/core/blob/2026.11.0/homeassistant/helpers/service.py#L775-L787
[ha-assumed]: https://github.com/home-assistant/core/blob/2026.11.0/homeassistant/helpers/entity.py#L918-L920
[ha-custom]: https://github.com/home-assistant/core/blob/2026.11.0/homeassistant/loader.py#L206-L211
[ha-hassfest]: https://github.com/home-assistant/core/blob/2026.11.0/script/hassfest/quality_scale.py#L2157-L2174
[ha-features-doc]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/core/entity.md?plain=1#L84
[ha-poll]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/core/entity.md?plain=1#L50-L56
[ha-iot-class]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/creating_integration_manifest.md?plain=1#L433-L438
[ha-test-before]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/core/integration-quality-scale/rules/test-before-configure.md?plain=1#L14-L22
[ha-unavailable]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/core/integration-quality-scale/rules/entity-unavailable.md?plain=1#L9-L14
[ha-iqs]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/core/integration-quality-scale/index.md?plain=1#L10
[ha-iqs-thirdparty]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/core/integration-quality-scale/index.md?plain=1#L157-L162
[ha-hassfest-action]: https://github.com/home-assistant/actions/blob/86d4564712fa02543c808e3a693dd04f9d3f8361/hassfest/action.yml#L1-L11

Rust projects:

[nms-deny]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/net_state.rs#L77-L80
[nms-error]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/error.rs#L9-L34
[nms-probe]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/nm/nm_dbus/dbus.rs#L221-L244
[nms-consts]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/query_apply/net_state.rs#L22-L30
[nms-flow]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/query_apply/net_state.rs#L209-L380
[nms-commit]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/query_apply/net_state.rs#L493-L522
[nms-kernel]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/query_apply/net_state.rs#L200-L206
[nms-gendiff]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/query_apply/net_state.rs#L437-L438
[nms-verify]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/query_apply/iface.rs#L35-L88
[nms-cli]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/cli/ncl.rs#L107-L235
[nms-cargo]: https://github.com/nmstate/nmstate/blob/v2.2.62/rust/src/lib/Cargo.toml#L57-L61
[netavark-trait]: https://github.com/containers/netavark/blob/v2.1.0/src/firewall/mod.rs#L19-L40
[netavark-select]: https://github.com/containers/netavark/blob/v2.1.0/src/firewall/mod.rs#L42-L129
[netavark-state]: https://github.com/containers/netavark/blob/v2.1.0/src/firewall/state.rs#L125-L128
[netavark-reload]: https://github.com/containers/netavark/blob/v2.1.0/src/commands/firewalld_reload.rs#L38-L46
[netavark-plugin]: https://github.com/containers/netavark/blob/v2.1.0/plugin-API.md?plain=1#L1-L8
[netavark-bats]: https://github.com/containers/netavark/blob/v2.1.0/test/250-bridge-nftables.bats#L8-L14
[ferrite-backend]: https://github.com/rbenzing/FerriteWRT/blob/v0.3.0-rc.1/crates/owr-api/src/backend.rs#L1-L4
[ferrite-apply]: https://github.com/rbenzing/FerriteWRT/blob/v0.3.0-rc.1/crates/owr-fw/src/apply.rs#L1-L4
[ferrite-boards]: https://github.com/rbenzing/FerriteWRT/blob/v0.3.0-rc.1/README.md?plain=1#L80-L83
[polywan-reconcile]: https://github.com/drsound/polywan/blob/v2.0.0/crates/polywan/src/reconcile.rs#L1-L3
[polywan-spec]: https://github.com/drsound/polywan/blob/v2.0.0/SPEC.md?plain=1#L238-L241
[landscape-readme]: https://github.com/ThisSeanZhang/landscape/blob/v0.28.0/README.md?plain=1#L80
[landscape-dataplane]: https://github.com/ThisSeanZhang/landscape/blob/v0.28.0/landscape-common/src/wan_service/firewall/dataplane.rs#L7-L18
[wgrs-api]: https://github.com/DefGuard/wireguard-rs/blob/v0.12.5/src/wireguard_interface.rs#L8-L53
[talpid-fw]: https://github.com/mullvad/mullvadvpn-app/blob/95bc5f5cdeca6f7624b4a76499a5cc86f9480f80/talpid-core/src/firewall/mod.rs#L367-L377
[nftrs-readme]: https://github.com/namib-project/nftables-rs/blob/v0.6.3/README.md?plain=1#L34
[nftrs-helper]: https://github.com/namib-project/nftables-rs/blob/v0.6.3/src/helper.rs#L48

CSI v1.13.0, csi-test v5.6.0, CNI v1.3.1:

[csi-caps]: https://github.com/container-storage-interface/spec/blob/v1.13.0/spec.md?plain=1#L337
[csi-conditional]: https://github.com/container-storage-interface/spec/blob/v1.13.0/spec.md?plain=1#L804-L807
[csi-unimpl]: https://github.com/container-storage-interface/spec/blob/v1.13.0/spec.md?plain=1#L529
[csi-sanity]: https://github.com/kubernetes-csi/csi-test/blob/v5.6.0/pkg/sanity/README.md?plain=1#L3-L7
[cni-check]: https://github.com/containernetworking/cni/blob/v1.3.1/SPEC.md?plain=1#L265-L309
[cni-gc]: https://github.com/containernetworking/cni/blob/v1.3.1/SPEC.md?plain=1#L373-L385
[cni-store]: https://github.com/containernetworking/cni/blob/v1.3.1/SPEC.md?plain=1#L444

Linux kernel v7.3:

[k-meta-hour]: https://github.com/torvalds/linux/blob/v7.3/net/netfilter/nft_meta.c#L52-L61
[k-meta-day]: https://github.com/torvalds/linux/blob/v7.3/net/netfilter/nft_meta.c#L39-L50
[k-ft-bypass]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/nf_flowtable.rst?plain=1#L19-L24
[k-ft-optin]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/nf_flowtable.rst?plain=1#L31-L35
[k-ft-counter-rule]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/nf_flowtable.rst?plain=1#L105-L109
[k-ft-counters]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/nf_flowtable.rst?plain=1#L165-L181
[k-ft-stale]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/nf_flowtable.rst?plain=1#L212-L222
[k-ft-lookup]: https://github.com/torvalds/linux/blob/v7.3/net/netfilter/nf_flow_table_core.c#L418-L429
[k-ft-gc]: https://github.com/torvalds/linux/blob/v7.3/net/netfilter/nf_flow_table_core.c#L575-L590
[k-ct-loose]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/nf_conntrack-sysctl.rst?plain=1#L115-L120
[k-ct-acct]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/nf_conntrack-sysctl.rst?plain=1#L10-L15
[k-accept-ra]: https://github.com/torvalds/linux/blob/v7.3/Documentation/networking/ip-sysctl.rst?plain=1#L2700-L2720

nftables v1.1.7:

[nft-meta-parse]: https://git.netfilter.org/nftables/tree/src/meta.c?h=v1.1.7#n486
[nft-eval-swap]: https://git.netfilter.org/nftables/tree/src/evaluate.c?h=v1.1.7#n2819
[nft-doc-hour]: https://git.netfilter.org/nftables/tree/doc/primary-expression.txt?h=v1.1.7#n179
[nft-verdicts]: https://git.netfilter.org/nftables/tree/doc/statements.txt?h=v1.1.7#n19
[nft-limit]: https://git.netfilter.org/nftables/tree/doc/statements.txt?h=v1.1.7#n399
[nft-dynset]: https://git.netfilter.org/nftables/tree/doc/statements.txt?h=v1.1.7#n864
[nft-flush-ruleset]: https://git.netfilter.org/nftables/tree/doc/nft.txt?h=v1.1.7#n311
[nft-table-cmds]: https://git.netfilter.org/nftables/tree/doc/nft.txt?h=v1.1.7#n380

Unbound 1.26.2:

[ub-act]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L1459-L1472
[ub-actaction]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L1475-L1481
[ub-ifacetag]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L1515-L1524
[ub-logq]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L1666-L1673
[ub-inform]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L2711-L2722
[ub-lzt]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L2983-L2992
[ub-dnstap]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L5052-L5056
[ub-rpzlog]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L5247-L5254
[ub-rpz-tags]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound.conf.rst?plain=1#L5275-L5286
[ubc-reload]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound-control.rst?plain=1#L96-L112
[ubc-setopt]: https://github.com/NLnetLabs/unbound/blob/release-1.26.2/doc/unbound-control.rst?plain=1#L495-L503

iproute2 v7.3.0 and hostapd 2.12:

[ip2-bridge-isolated]: https://git.kernel.org/pub/scm/network/iproute2/iproute2.git/tree/man/man8/bridge.8?h=v7.3.0#n679
[hostapd-isolate]: https://w1.fi/cgit/hostap/tree/hostapd/hostapd.conf?h=hostap_2_12#n576
