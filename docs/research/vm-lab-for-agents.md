# Research: a VM lab where agents test the appliance

Research date: 2026-11-08. Ticket: #14. It feeds the design grilling in #17.

Markers: **[tested]** means checked on a local Linux host with KVM. **[unverified]** means no primary source was found. Other claims cite a source. Claims marked "inferred" follow from cited facts but were not checked directly.

## Question

How can agents build, boot and test the appliance end to end in virtual machines, both on a developer's machine and in CI? The ticket asks about topologies, driving first boot, tooling, and keeping tests hardware-neutral.

## TL;DR

- **Boot the real appliance image in plain QEMU/KVM.** Drive QEMU from our own small lab tool. Don't put libvirt, Vagrant or containerlab at the core. QEMU's command-line and QMP interfaces cover every need: several NICs, cable pulls (`set_link`) and a chosen RTC start time ([qemu-opts], [qemu-qmp-net]).
- **Run each lab instance inside one unprivileged user and network namespace.** Bridges are the appliance's ports, taps are VM NICs, and clients and the ISP are network namespaces. This needs no root, no libvirt and no host network changes. Many instances can run side by side. **[tested]** with a VLAN-filtering bridge, trunk and access ports, nested client namespaces, and QEMU with KVM attached to a tap. Stock Ubuntu 24.04 blocks this by default, so CI turns the restriction off with `sudo` or runs the lab as root ([ubuntu-2404]).
- **Clients and the ISP are network namespaces by default, not VMs.** They are cheap, start in milliseconds and see the network as a real client does. Use a client VM only when a test needs another kernel, such as a Wi-Fi station in a separate machine.
- **VLAN trunks need no libvirt support.** We own the bridge, so `vlan_filtering` plus `bridge vlan` gives trunk and access ports ([kernel-bridge]). Clients tag inside their namespace, one namespace per **access group**. An earlier private project used the same pattern.
- **The ISP is a namespace.** It runs DHCP and a "fake internet" (DNS, HTTP, NTP stubs), so tests are hermetic and offline by default. A real upstream can be added rootless with pasta ([passt]). Pull cables with QMP `set_link`. Simulate outages on the ISP side.
- **Passkeys:** use Chromium's virtual authenticator through the DevTools Protocol `WebAuthn` domain from Playwright ([cdp-webauthn], [pw-cdp]). It runs the browser's own WebAuthn code, and Chrome refuses WebAuthn on pages with certificate errors ([chrome-tls]). So the test browser must trust the appliance's certificate rather than ignore errors. Playwright 1.61+ also has a `credentials` virtual authenticator, but it replaces `navigator.credentials` in the page ([pw-credentials]). Use it for UI tests, not for proving the ceremony. Firefox works through geckodriver 0.37+ WebDriver ([gecko-changes]).
- **MCP:** test the server at protocol level in CI with an MCP client (SDK or Inspector CLI, [mcp-inspector]). Run real Claude Code (`claude -p --mcp-config`) and Codex (`codex exec --json`) as opt-in smoke tests that need credentials, never on fork pull requests ([cc-headless], [codex-exec]).
- **Wi-Fi:** load `mac80211_hwsim` in the appliance VM. Radios only hear each other inside one kernel ([kernel-hwsim]). Start with the test station in a namespace inside the appliance VM. Use vwifi to reach a client VM later ([vwifi]).
- **CI on GitHub-hosted Linux runners works.** KVM is enabled with a documented udev rule ([gh-kvm-2024]). The private repo gets 2 vCPU, 8 GB RAM and 14 GB disk; once public it gets 4 vCPU and 16 GB, for free ([gh-runners], [gh-billing]). Jobs stop at 6 hours ([gh-limits]).
- **Hardware-neutral:** scenarios talk to a *testbed* (ports, ISP, clients, power, console), not to QEMU. A VM backend and a hardware backend implement it, as labgrid does for QEMU and real boards ([labgrid]). Hardware runs stay off GitHub-hosted runners. GitHub says self-hosted runners should almost never serve public repos ([gh-secure-use]).

## 1. Topologies

### 1.1 Recommended standard topology

```
 one lab instance = one unprivileged user + network namespace
 ------------------------------------------------------------------
   isp netns ----veth---- [bridge port1] ----tap---- appliance VM nic1
   (DHCP, fake internet,                                (real image,
    optional pasta upstream)                             real kernel)
   client netns A --veth-- [bridge port2] ----tap---- appliance VM nic2
   client netns B --veth--/      (vlan_filtering: trunk or access)
     (one netns per access group, own MAC, own VLAN tag, browser runs here)
   control: QMP socket, serial console log, pcap on each bridge
```

- Each appliance port is one bridge. The ISP plugs into any bridge. That is how "a port with internet becomes the WAN" is tested: the scenario picks the port.
- Nothing is bridged to the host's real network. The instance disappears when its namespace ends.
- All addresses in tests use documentation ranges such as `192.0.2.0/24` and `198.51.100.0/24`.

### 1.2 Several NICs per appliance

- QEMU takes any number of `-nic` or `-netdev` plus `-device` pairs. Tap backends attach a NIC to a host bridge ([qemu-opts]).
- Fix each NIC's PCI address and MAC in the lab tool so port order is stable between runs. Port naming inside the guest is the HAL's and base OS's concern (#16, #11).
- NIC models: virtio-net is fastest. QEMU also emulates Intel `e1000`, `e1000e` and `igb` (82576) **[tested]** (`-device help`). QEMU says its igb "lacks many functionalities available with the actual hardware" ([qemu-igb]). No model matches the `igc` (I225/I226) parts common on NUC-class boxes **[tested]**. Driver quirks therefore stay a hardware-only concern.
- **Cable pull:** QMP `set_link` sets a NIC's link down or up. QEMU warns that not every NIC model reports link changes to the guest ([qemu-qmp-net]). libvirt exposes the same as `virsh domif-setlink` ([virsh]). Test that the chosen model reports carrier loss before relying on it **[unverified]** for igb.

### 1.3 A simulated ISP, with and without internet

Model the ISP as a network namespace on one port bridge. Scenarios:

| Scenario | How |
|---|---|
| No ISP on any port (first boot, offline) | Don't attach the ISP namespace. |
| ISP with internet | ISP namespace runs a DHCP server and a fake internet: DNS that answers, HTTP that answers connectivity checks, an NTP server. |
| ISP link up, no internet | ISP keeps DHCP but drops forwarded traffic. An earlier private project treated this as the most common real outage **[unverified]**. |
| Modem off | Set the ISP's veth down, or QMP `set_link` the appliance NIC down. |
| Real internet (optional) | Give the ISP namespace a real upstream with pasta, which needs "no capabilities or privileges" ([passt]). Keep this out of default CI runs. |

Notes:

- QEMU's own user-mode network (`-netdev user`) can also play a simple ISP. With `restrict=on` the guest "will not be able to contact the host and no guest IP packets will be routed" outside ([qemu-opts]). It cannot model DHCP options or a captive-portal check as freely as a namespace.
- The captive-portal ticket (#6) decides what the appliance probes. RFC 8910 defines DHCPv4 option 114 to announce a captive portal ([rfc8910]). The ISP namespace must be able to answer whatever probes #6 chooses.
- Cold boot offline: kill the QEMU process (power cut), keep the ISP detached, and start again.
- **Time:** QEMU `-rtc base=<datetime>,clock=vm` starts the guest clock at a chosen time ([qemu-opts]). Linux time namespaces cannot fake wall-clock time, because they "do not virtualize the CLOCK_REALTIME clock" ([timens]). So schedule tests can set time on the appliance VM, or use a fake NTP served from a VM, but not from a time namespace. An injectable clock in the core is still needed for unit tests (inferred).

### 1.4 Clients as VMs or network namespaces

| | Network namespace | Client VM |
|---|---|---|
| Start time and cost | milliseconds, a few MB | seconds, hundreds of MB |
| Own kernel | no (shares the host's) | yes |
| Runs a real browser, DHCP client, curl | yes | yes |
| Wi-Fi station on hwsim | only in the same kernel as the AP | yes, with vwifi |
| Fits a 2 vCPU, 8 GB CI runner | many | a few |

- `ip netns exec` bind-mounts `/etc/netns/<name>/resolv.conf` over `/etc/resolv.conf`, so each client can use the appliance as its DNS server ([ip-netns]).
- Run the test browser inside a client namespace. It then sees DHCP, DNS and the captive portal exactly as a phone on that port would (inferred).
- Recommendation: namespaces by default. Add a client VM type only for Wi-Fi across machines or OS-specific client behaviour.

### 1.5 VLAN trunks

- libvirt can only tag guest traffic on Open vSwitch, SR-IOV, and, since 11.0.0, standard Linux bridges ([libvirt-net], [libvirt-news]). Ubuntu 24.04 ships libvirt 10.0.0. Ubuntu 26.04 ships 12.0.0 ([lp-libvirt]).
- We don't need libvirt for this. A Linux bridge with VLAN filtering "start[s] forwarding frames ... based on their destination MAC address and VLAN tag" ([kernel-bridge]). `bridge vlan add` makes a port a trunk or an access port.
- **[tested]** In an unprivileged namespace: a VLAN-filtering bridge, an "appliance" namespace with a VLAN 20 subinterface on a trunk port, one client tagging VLAN 20 itself, one client on an untagged access port in VLAN 20, and one on VLAN 30. Both VLAN 20 clients reached the appliance. The VLAN 30 client did not.
- Two useful client shapes, both from an earlier private project:
  - One client namespace per access group, each with its own VLAN subinterface and fixed MAC, each getting a DHCP lease. A test then prints a reachability matrix between groups.
  - Access ports on the lab bridge, which model a managed switch.

### 1.6 Simulated Wi-Fi (mac80211_hwsim)

- `mac80211_hwsim` simulates any number of 802.11 radios. It copies "all transmitted frames to all other radios that are currently enabled and on the same channel" ([kernel-hwsim]). hostapd and wpa_supplicant run on it unchanged, with real encryption.
- Radios can be created at runtime over netlink (`HWSIM_CMD_NEW_RADIO`). A userspace program can take over frame delivery (`HWSIM_CMD_REGISTER`, `HWSIM_CMD_FRAME`) ([hwsim-h]).
- Frames only pass between radios in one kernel. Options to reach a client:
  1. **Station in a namespace inside the appliance VM.** No third-party code. The test station is then part of the appliance test image.
  2. **vwifi** relays hwsim frames between machines over vsock or TCP. Guests load `mac80211_hwsim radios=0` and run `vwifi-client`, and the host runs `vwifi-server` ([vwifi]). It is LGPL-3.0 and active in 2026 ([vwifi-repo]).
  3. **wmediumd** adds frame loss and delay through the same netlink API ([wmediumd]). Its last push was in 2021 ([wmediumd-repo]). Mininet-WiFi builds Wi-Fi labs on hwsim and wmediumd ([mininet-wifi]).
- Loading the module needs root in the initial namespace. User namespaces cannot load kernel modules ([userns]). So hwsim belongs inside a VM, where the guest is root.
- The base OS kernel must ship `mac80211_hwsim`. The host's Ubuntu-family kernel has it **[tested]** (`modinfo`). Whether the chosen base OS ships it is **[unverified]**: a check for #11 and #12.

## 2. Driving first boot

### 2.1 Headless browser through the captive portal

- Use Playwright Test as the scenario runner for browser flows. It writes JSON and JUnit reports, plus GitHub annotations ([pw-reporters]). Traces hold "complete DOM snapshots for each action" and network requests ([pw-trace]).
- The browser must sit in a client namespace. Two ways:
  - run the test process in the namespace; or
  - start a browser server in the namespace with `browserType.launchServer()` and attach with `browserType.connect()` ([pw-browsertype]).
- The GitHub `ubuntu-24.04` image already has Chrome 156, Firefox 159 and geckodriver 0.37.1 ([gh-image-2404]).

### 2.2 Passkeys through virtual authenticators

Three mechanisms exist:

| Mechanism | Browsers | What it exercises |
|---|---|---|
| CDP `WebAuthn` domain (`addVirtualAuthenticator`, `addCredential`, `setUserVerified`, …) | Chromium only. The domain is marked experimental ([cdp-pdl]). Reached from Playwright with `page.context().newCDPSession(page)` ([pw-cdp]). | The browser's own WebAuthn path, with CTAP2 or U2F, internal or USB transport, resident keys and user verification as options ([cdp-webauthn]). |
| WebDriver extension in WebAuthn Level 3, §11 (Add Virtual Authenticator, Add Credential, Set User Verified, …) | Chrome through chromedriver. Firefox through geckodriver 0.37.0+ with Firefox 152+, which "added full support" ([gecko-changes]). Earlier geckodriver versions called these endpoints unreliable. Selenium has bindings ([selenium-va]). | The browser's own WebAuthn path. It is a W3C Recommendation since 2026-08-25 ([webauthn-3]). |
| Playwright `browserContext.credentials` (1.61+) | All Playwright browsers, per the release notes ([pw-release]). | A virtual authenticator that "overrides `navigator.credentials.create()` and `navigator.credentials.get()`" in the page ([pw-credentials]). A Mozilla WebDriver developer called it "not standards-based" ([w3c-pw-thread]). |

Recommendations:

- Prove the passkey ceremony with the CDP authenticator in Chromium. Add the WebDriver path for Firefox if cross-browser proof matters.
- Use Playwright `credentials` to seed passkeys quickly in UI tests that are not about the ceremony. Whether its page-level shim skips the browser's origin and RP ID checks is **[unverified]**, so don't let it prove security properties.
- TLS matters. Since M110, Chrome blocks WebAuthn on pages with certificate errors, using the same rules as the "Not secure" warning ([chrome-tls]). `localhost` is exempt ([chrome-localhost]). The lab should install the appliance's test CA in the test browser profile and should not use `ignoreHTTPSErrors`. How the appliance gets a name and certificate is ticket #5's call.

### 2.3 The MCP link from an agent

- **Protocol tests (every CI run):** an MCP client connects to the appliance's MCP server, lists tools and calls them. The official Inspector has a CLI mode "for automation, CI, and fast agent feedback loops" ([mcp-inspector]). An SDK client inside the test suite does the same with assertions.
- **Real agents (opt-in smoke tests):**
  - Claude Code: `claude --bare -p ... --mcp-config <file> --output-format json`. The `system/init` event lists each MCP server with its status, and skipped servers appear in `mcp_server_errors`. Bare mode needs `ANTHROPIC_API_KEY`, not a subscription login ([cc-headless]).
  - Codex: `codex exec --json` prints JSON Lines events. An MCP server marked `required = true` that fails to start makes the run fail. OpenAI recommends API keys for automation and warns against ChatGPT-login auth "for public or open-source repositories" ([codex-exec]).
- So real-agent runs need secrets and cost money. Run them on a developer machine or on trusted triggers only, never on fork pull requests (inferred from [gh-secure-use]).
- How the owner's subscription-based link works is ticket #7's and #9's call. The lab only needs a way to drive it.

## 3. Tooling

### 3.1 Comparison

| Tool | Runs | Root? | Fit for us |
|---|---|---|---|
| **QEMU (plain)** | Full VMs; any image, kernel and firmware | No, with KVM group access and namespaced taps **[tested]** | **Core.** Boots the real image. Every needed knob is a flag or QMP command ([qemu-opts]). |
| **libvirt** | QEMU VMs through XML and a daemon | System mode runs a privileged daemon **[unverified]** | Optional, for humans who like virt-manager. Linux-bridge VLANs need 11.0+ ([libvirt-net]). It adds a daemon and global state that parallel agents would share (inferred). |
| **cloud-hypervisor** | VMs for "modern, cloud workloads", virtio only, "no requirement for legacy devices", 64-bit ([ch-readme]) | Tap networking needs privileges **[unverified]** | Small and written in Rust, but it emulates no Intel NICs and boots through its own firmware builds ([ch-readme]). No gain over QEMU here. |
| **systemd-nspawn** | Containers on the host kernel; `/sys` read-only; "kernel modules may not be loaded" ([nspawn]) | Yes, for most network options | Fine for clients with a full userland. Cannot test the appliance's kernel, boot or image. |
| **systemd-vmspawn** | Full VMs from an OS image, "similar to systemd-nspawn" ([vmspawn]) | `--network-tap` needs root ([vmspawn]) | Handy if the base OS is built with systemd tooling. Thin wrapper; no topology model. |
| **containerlab** | Docker containers; VMs packaged in containers by vrnetlab, linked with `tc` ([clab-vrnetlab]) | Yes: sudo or a SUID binary ([clab-install]) | Built for network-OS labs. Adds Docker and root, and each VM needs a container image. Not worth it. |
| **Vagrant** | VMs through providers; libvirt through the community `vagrant-libvirt` plugin ([vagrant-libvirt]) | Depends on provider | Another layer over libvirt. The latest release, 2.4.9, is under BSL 1.1. Its main branch went back to MIT on 2026-11-02, after that release ([vagrant-release], [vagrant-mit]). Not needed. |
| **NixOS test driver** | QEMU/KVM VMs and nspawn containers on VDE switches, scripted in Python (`start_all`, `wait_for_unit`, `succeed`) ([nixos-tests], [nixos-vlan]) | Needs `kvm` in Nix system features ([nixos-run]) | The best model to copy: declarative topology, one script, interactive mode. Nodes are NixOS configurations, so it only fits directly if the base OS is NixOS (#11). |
| **Mininet / Mininet-WiFi** | Hosts as network namespaces on one kernel; Wi-Fi via hwsim and wmediumd ([mininet-wifi]) | Yes | Same idea as our namespace clients, with more machinery than we need. |

### 3.2 Why our own thin lab tool

- Each listed tool brings a daemon, a container runtime, root, or a fixed OS. Our needs are small: one QEMU process per appliance, a few bridges, namespaces and veths.
- **[tested]** All of it works inside `unshare --user --map-root-user --net --mount`. It held a bridge, a tap, a veth into a nested namespace, a VLAN subinterface, and QEMU with KVM attached to the tap. A capability held in a user namespace covers the network namespaces it owns ([userns]).
- Caveat: Ubuntu 24.04 lets unconfined programs create user namespaces but "will deny the subsequent use of any capabilities within" them. `kernel.apparmor_restrict_unprivileged_userns=0` turns that off ([ubuntu-2404]). Developer hosts and CI runners may need that sysctl, an AppArmor profile, or root. Whether the GitHub runner image sets it is **[unverified]**. Hosted runners have passwordless sudo either way ([gh-runners]).
- What to copy from the NixOS driver: a topology file, a scenario script with `wait_for` helpers, an interactive mode for humans and agents, and one log per machine.

### 3.3 GitHub Actions: KVM, nested virtualization, limits

- **KVM:** GitHub-hosted Linux runners support hardware acceleration ([gh-runners]). Since April 2024 this covers 2-vCPU runners. The runner user needs access to `/dev/kvm` through a udev rule (`KERNEL=="kvm", GROUP="kvm", MODE="0666"`, then `udevadm trigger`) ([gh-kvm-2024]). Each runner is itself a VM ([gh-runners]), so our VMs are nested guests (inferred).
- **arm64 macOS runners:** "Nested-virtualization is not supported" ([gh-runners]). Use Linux x64 runners.
- **Sizes:** standard Linux x64 runners have 2 vCPU, 8 GB RAM and 14 GB SSD for private repos, and 4 vCPU, 16 GB and 14 GB for public repos ([gh-runners]). `ubuntu-24.04` and `ubuntu-26.04` labels exist ([gh-runners]). Ubuntu 26.04 packages QEMU 10.2.1 and libvirt 12.0.0, and 24.04 packages QEMU 8.2.2 and libvirt 10.0.0 ([lp-qemu], [lp-libvirt]).
- **Limits:** a job may run 6 hours on GitHub-hosted runners. GitHub Free includes 500 MB of artifact storage, and caches hold 10 GB per repo ([gh-limits]). Whether public repos are exempt from the artifact quota is **[unverified]**. Images should be built and tested in the same job, or cached, rather than stored as artifacts (inferred).
- **Cost:** standard hosted runners are free for public repos ([gh-billing]). A planned per-minute charge for self-hosted runners was postponed with no new date ([gh-pricing]).
- **Performance:** how long a nested appliance boot takes on a 2-vCPU runner is **[unverified]**. Measure it with the first prototype image.

## 4. Hardware-neutral tests

### 4.1 Test layers

1. **Unit tests** in Rust and TypeScript, on every push. The map asks for good coverage.
2. **Component tests** against a fake **HAL** (#16): API, MCP server and web UI against a simulated **platform**, with no VM. Fast, and they cover most logic.
3. **Lab scenarios:** the real image in the VM backend. First boot, WAN detection, passkey, MCP link, then **access groups**, **schedules**, **overrides**, isolation, cold boot offline and Wi-Fi.
4. **The same scenarios on real hardware** through the hardware backend, on a slower cadence.

### 4.2 One suite, two backends

- Scenarios talk to a testbed interface: `port(n)`, `isp.attach(port)` and `isp.cut()`, `client(name, port, vlan)`, `power.cycle()`, `console`, `appliance.api`. They never call QEMU directly.
- **VM backend:** bridges, taps, namespaces and QMP, as above.
- **Hardware backend:** a lab host with one NIC (or a VLAN trunk into a managed switch) per appliance port. It runs the same ISP and client namespaces on those NICs. Power goes through a switched outlet, and the console through USB serial. The earlier private project used a client PC with one trunk port and one namespace per VLAN on real hardware. Whether setting a host NIC down drops carrier on the appliance side is **[unverified]** per NIC.
- **Prior art:**
  - labgrid is a Python library (LGPL-2.1) that abstracts board control for pytest. It has a `QEMUDriver` and real-hardware drivers for serial, SSH, power and raw network interfaces ([labgrid], [labgrid-config], [labgrid-license]).
  - openQA's `generalhw` backend runs the same tests on real hardware over serial or SSH, with power scripts ([openqa-backends]).
  - Either can be a model or a dependency. The choice belongs to #17.
- Mark hardware-only and VM-only tests explicitly and skip them on the other backend. The earlier private project did this with a pytest marker driven by the target's environment file.

### 4.3 Building images in CI

- The image builder depends on the base OS (#11, #12). The lab only needs a bootable disk image (qcow2 or raw), the same one that ships, plus an optional test variant. The variant would carry hwsim test stations or vwifi-client.
- Boot each scenario from a read-only base image with a copy-on-write overlay. Throw the overlay away after the run. The earlier private project did this to run several named instances side by side.
- Disk is tight on hosted runners (14 GB, [gh-runners]). Keep images small and overlays thin.

### 4.4 Real hardware and CI

- GitHub: self-hosted runners "should almost never be used for public repositories", because any pull request can compromise them. Even ephemeral just-in-time runners are only a partial fix ([gh-secure-use]).
- So hardware runs should start only on trusted events, such as maintainer dispatch, tags or main. Or they run off GitHub and report back. Exactly how is an open question.

## 5. How agents start a scenario and read results

- One command line, the same on laptops and in CI, for example `lab up <scenario>`, `lab test <scenario>`, `lab shell <node>`, `lab down`. Instances are named, so several agents can work in parallel.
- Results go to one directory per run:
  - a JSON summary;
  - JUnit XML;
  - Playwright traces ([pw-reporters], [pw-trace]);
  - serial console logs per VM;
  - pcap files per bridge;
  - the appliance's own logs.
- Exit codes are meaningful. Nothing waits for a human. Drive the serial console by waiting for known prompts, never by typing blind. In the earlier private project, a stray keypress at boot opened an interactive installer step.
- Scenario files are small and declarative: topology, ISP state, clients, then steps. Agents can then add a scenario without touching the lab tool (inferred, modelled on [nixos-tests]).

## 6. Lessons from an earlier private project

An earlier private project built a VM lab and a physical bench lab for a router on a different OS. With identifying details removed, these lessons carry over:

- **VLAN trunks:** libvirt 10 could not tag ports on a Linux bridge. A plain isolated bridge carried the trunk, and guests did the tagging. Our own VLAN-filtering bridge is the cleaner version of this.
- **Behaviour tests from client namespaces:** one namespace per access group on one client, each with its own VLAN subinterface, fixed MAC and DHCP lease. One script printed a reachability matrix with DNS and internet checks per group.
- **One suite for VM and hardware:** a pytest suite chose its target from an environment file and skipped hardware-only tests in the VM.
- **Instances:** named, copy-on-write disks, several at once, unattended setup over the serial console.
- **WAN outage:** cut the ISP side, not the router's NIC, because one router NIC carried WAN and LAN together.
- **Wi-Fi:** hwsim radios meet only in one kernel. A station goes in a namespace beside the AP, or vwifi is needed.
- **Definition of done:** a change counts only when its config is captured in git and the tests pass. Known-good states got tags.

## 7. Local host check [tested]

Generic results from one x86-64 Linux desktop, read-only apart from the namespace test:

| Check | Result |
|---|---|
| `/dev/kvm` | present; CPU has hardware virtualization; nested KVM enabled |
| QEMU | 8.2.2 (Ubuntu 24.04 package) |
| libvirt | 10.0.0, so no Linux-bridge VLAN tags |
| systemd-nspawn, Docker, slirp4netns | present |
| cloud-hypervisor, containerlab, Vagrant, Nix, pasta | not installed |
| `mac80211_hwsim` | module available in the host kernel (7.0); not loaded |
| Unprivileged user namespaces | allowed; the AppArmor restriction sysctl is 0 on this host |
| Rootless lab test | bridge, tap, veth, nested namespaces, VLAN-filtering trunk and access ports and QEMU with KVM on a tap all worked inside one unprivileged user and network namespace |
| Resources | more than 200 GB free disk, about 60 GiB RAM: ample for many instances |

## Open questions

- **Harness language:** Playwright Test (TypeScript) for everything, a Rust harness, or Python with pytest as in the earlier project? Playwright suits the browser parts. The lab tool itself could be Rust or shell.
- **Test image variant:** may a test build of the appliance carry hwsim stations, vwifi-client or test hooks? Or must the shipped image be tested as is?
- **Base OS kernel:** does it ship `mac80211_hwsim`, `8021q`, virtio and the target NIC drivers? Add this to #11 and #12.
- **Time control:** VM RTC and fake NTP, or a test-only clock API in the core, or both? It matters for schedules and overrides.
- **Real hardware runs:** where they execute once the repo is public, what triggers them, and how results get back to GitHub.
- **ISP variants:** IPv6 with prefix delegation, PPPoE, static addressing. Which are in the first scenario set?
- **Runner fit:** boot time of a nested appliance on a 2-vCPU runner, and whether the runner image restricts unprivileged user namespaces.
- **igb link reporting:** does QEMU's igb report `set_link` carrier changes to the guest, or do we stay on virtio?
- **TLS in the lab:** the appliance's name and certificate come from #5. The lab must trust its CA in the test browser.

## Sources

- [qemu-opts] QEMU invocation options (`-netdev user`, `tap`, `socket`, `stream`, `dgram`, `passt`, `-rtc`): https://gitlab.com/qemu-project/qemu/-/raw/master/qemu-options.hx
- [qemu-qmp-net] QEMU QMP `set_link`: https://gitlab.com/qemu-project/qemu/-/raw/master/qapi/net.json
- [qemu-igb] QEMU igb device: https://gitlab.com/qemu-project/qemu/-/raw/master/docs/system/devices/igb.rst
- [libvirt-net] libvirt network XML, VLAN tags: https://libvirt.org/formatnetwork.html#setting-vlan-tag-on-supported-network-types-only
- [libvirt-news] libvirt 11.0.0 release notes: https://libvirt.org/news.html#v11-0-0-2025-01-15
- [virsh] virsh `domif-setlink`: https://www.libvirt.org/manpages/virsh.html
- [lp-libvirt] Ubuntu libvirt packages: https://launchpad.net/ubuntu/+source/libvirt
- [lp-qemu] Ubuntu QEMU packages: https://launchpad.net/ubuntu/+source/qemu
- [kernel-bridge] Linux bridge documentation: https://docs.kernel.org/networking/bridge.html
- [ip-netns] ip-netns(8): https://man7.org/linux/man-pages/man8/ip-netns.8.html
- [userns] user_namespaces(7): https://man7.org/linux/man-pages/man7/user_namespaces.7.html
- [timens] time_namespaces(7): https://man7.org/linux/man-pages/man7/time_namespaces.7.html
- [ubuntu-2404] Ubuntu 24.04 release notes, unprivileged user namespace restrictions: https://documentation.ubuntu.com/release-notes/24.04/
- [passt] passt and pasta: https://passt.top/passt/about/
- [rfc8910] RFC 8910, Captive-Portal identification in DHCP and RA: https://www.rfc-editor.org/rfc/rfc8910.html
- [kernel-hwsim] mac80211_hwsim documentation: https://docs.kernel.org/networking/mac80211_hwsim/mac80211_hwsim.html
- [hwsim-h] mac80211_hwsim netlink API: https://github.com/torvalds/linux/blob/master/drivers/net/wireless/virtual/mac80211_hwsim.h
- [vwifi] vwifi README: https://github.com/Raizo62/vwifi/blob/master/README.md
- [vwifi-repo] vwifi repository (licence, activity): https://github.com/Raizo62/vwifi
- [wmediumd] wmediumd README: https://github.com/bcopeland/wmediumd/blob/master/README.md
- [wmediumd-repo] wmediumd repository: https://github.com/bcopeland/wmediumd
- [mininet-wifi] Mininet-WiFi: https://github.com/intrig-unicamp/mininet-wifi
- [cdp-webauthn] Chrome DevTools Protocol, WebAuthn domain: https://chromedevtools.github.io/devtools-protocol/tot/WebAuthn/
- [cdp-pdl] WebAuthn domain definition: https://github.com/ChromeDevTools/devtools-protocol/blob/master/pdl/domains/WebAuthn.pdl
- [webauthn-3] W3C Web Authentication Level 3, §11 User Agent Automation: https://www.w3.org/TR/webauthn-3/#sctn-automation
- [gecko-changes] geckodriver changelog: https://github.com/mozilla-firefox/firefox/blob/main/testing/geckodriver/CHANGES.md
- [selenium-va] Selenium, Virtual Authenticator: https://www.selenium.dev/documentation/webdriver/interactions/virtual_authenticator/
- [pw-release] Playwright release notes (1.61 `credentials`): https://playwright.dev/docs/release-notes
- [pw-credentials] Playwright `Credentials` class: https://playwright.dev/docs/api/class-credentials
- [w3c-pw-thread] public-webauthn list, w3c/webauthn#2072, 2026-06-15: https://lists.w3.org/Archives/Public/public-webauthn/2026Jun/0026.html
- [pw-cdp] Playwright `CDPSession`: https://playwright.dev/docs/api/class-cdpsession
- [pw-browsertype] Playwright `BrowserType` (`launchServer`, `connect`, `connectOverCDP`): https://playwright.dev/docs/api/class-browsertype
- [pw-reporters] Playwright reporters: https://playwright.dev/docs/test-reporters
- [pw-trace] Playwright trace viewer: https://playwright.dev/docs/trace-viewer
- [chrome-tls] Chrome M110: no WebAuthn on sites with TLS errors: https://lists.w3.org/Archives/Public/public-webauthn/2022Nov/0135.html
- [chrome-localhost] Chromium commit, skip the TLS check on localhost: https://chromium.googlesource.com/chromium/src/+/719ceecd0a7d7f7930d8361dccda2aee4e805229
- [mcp-inspector] MCP Inspector README: https://github.com/modelcontextprotocol/inspector/blob/main/README.md
- [cc-headless] Claude Code, run programmatically: https://code.claude.com/docs/en/headless
- [codex-exec] Codex non-interactive mode: https://learn.chatgpt.com/docs/non-interactive-mode
- [ch-readme] Cloud Hypervisor README: https://github.com/cloud-hypervisor/cloud-hypervisor/blob/main/README.md
- [nspawn] systemd-nspawn(1): https://www.freedesktop.org/software/systemd/man/latest/systemd-nspawn.html
- [vmspawn] systemd-vmspawn(1): https://www.freedesktop.org/software/systemd/man/latest/systemd-vmspawn.html
- [clab-install] containerlab installation: https://containerlab.dev/install/
- [clab-kinds] containerlab kinds: https://containerlab.dev/manual/kinds/
- [clab-vrnetlab] containerlab and vrnetlab: https://containerlab.dev/manual/vrnetlab/
- [vagrant-libvirt] Vagrant libvirt provider: https://github.com/vagrant-libvirt/vagrant-libvirt
- [vagrant-release] Vagrant v2.4.9 licence (BSL 1.1): https://github.com/hashicorp/vagrant/blob/v2.4.9/LICENSE
- [vagrant-mit] Vagrant commit "Revert license update" (back to MIT), 2026-11-02: https://github.com/hashicorp/vagrant/commit/ab4fc5e3db1bd215ded614add4a26a81c7b5cbeb
- [nixos-tests] NixOS manual, writing NixOS tests: https://github.com/NixOS/nixpkgs/blob/master/nixos/doc/manual/development/writing-nixos-tests.section.md
- [nixos-run] NixOS manual, running tests and system requirements: https://github.com/NixOS/nixpkgs/blob/master/nixos/doc/manual/development/running-nixos-tests.section.md
- [nixos-vlan] NixOS test driver VLANs on `vde_switch`: https://github.com/NixOS/nixpkgs/blob/master/nixos/lib/test-driver/src/test_driver/vlan.py
- [labgrid] labgrid README: https://github.com/labgrid-project/labgrid/blob/master/README.rst
- [labgrid-config] labgrid drivers (`QEMUDriver`, `RawNetworkInterfaceDriver`, power, serial): https://github.com/labgrid-project/labgrid/blob/master/doc/configuration.rst
- [labgrid-license] labgrid licence (LGPL-2.1): https://github.com/labgrid-project/labgrid/blob/master/LICENSE
- [openqa-backends] os-autoinst backends (`generalhw`): https://github.com/os-autoinst/os-autoinst/blob/master/doc/backends.md
- [gh-runners] GitHub-hosted runners reference: https://docs.github.com/en/actions/reference/runners/github-hosted-runners
- [gh-kvm-2024] GitHub changelog, hardware-accelerated Android virtualization on Linux runners, 2024-04-02: https://github.blog/changelog/2024-04-02-github-actions-hardware-accelerated-android-virtualization-now-available/
- [gh-image-2404] GitHub runner image, Ubuntu 24.04 contents: https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md
- [gh-limits] GitHub Actions limits: https://docs.github.com/en/actions/reference/limits
- [gh-billing] GitHub Actions billing: https://docs.github.com/en/billing/concepts/product-billing/github-actions
- [gh-pricing] GitHub, 2026 pricing changes for Actions: https://github.com/resources/insights/2026-pricing-changes-for-github-actions
- [gh-secure-use] GitHub Actions secure use, self-hosted runners: https://docs.github.com/en/actions/reference/security/secure-use

[qemu-opts]: https://gitlab.com/qemu-project/qemu/-/raw/master/qemu-options.hx
[qemu-qmp-net]: https://gitlab.com/qemu-project/qemu/-/raw/master/qapi/net.json
[qemu-igb]: https://gitlab.com/qemu-project/qemu/-/raw/master/docs/system/devices/igb.rst
[libvirt-net]: https://libvirt.org/formatnetwork.html#setting-vlan-tag-on-supported-network-types-only
[libvirt-news]: https://libvirt.org/news.html#v11-0-0-2025-01-15
[virsh]: https://www.libvirt.org/manpages/virsh.html
[lp-libvirt]: https://launchpad.net/ubuntu/+source/libvirt
[lp-qemu]: https://launchpad.net/ubuntu/+source/qemu
[kernel-bridge]: https://docs.kernel.org/networking/bridge.html
[ip-netns]: https://man7.org/linux/man-pages/man8/ip-netns.8.html
[userns]: https://man7.org/linux/man-pages/man7/user_namespaces.7.html
[timens]: https://man7.org/linux/man-pages/man7/time_namespaces.7.html
[ubuntu-2404]: https://documentation.ubuntu.com/release-notes/24.04/
[passt]: https://passt.top/passt/about/
[rfc8910]: https://www.rfc-editor.org/rfc/rfc8910.html
[kernel-hwsim]: https://docs.kernel.org/networking/mac80211_hwsim/mac80211_hwsim.html
[hwsim-h]: https://github.com/torvalds/linux/blob/master/drivers/net/wireless/virtual/mac80211_hwsim.h
[vwifi]: https://github.com/Raizo62/vwifi/blob/master/README.md
[vwifi-repo]: https://github.com/Raizo62/vwifi
[wmediumd]: https://github.com/bcopeland/wmediumd/blob/master/README.md
[wmediumd-repo]: https://github.com/bcopeland/wmediumd
[mininet-wifi]: https://github.com/intrig-unicamp/mininet-wifi
[cdp-webauthn]: https://chromedevtools.github.io/devtools-protocol/tot/WebAuthn/
[cdp-pdl]: https://github.com/ChromeDevTools/devtools-protocol/blob/master/pdl/domains/WebAuthn.pdl
[webauthn-3]: https://www.w3.org/TR/webauthn-3/#sctn-automation
[gecko-changes]: https://github.com/mozilla-firefox/firefox/blob/main/testing/geckodriver/CHANGES.md
[selenium-va]: https://www.selenium.dev/documentation/webdriver/interactions/virtual_authenticator/
[pw-release]: https://playwright.dev/docs/release-notes
[pw-credentials]: https://playwright.dev/docs/api/class-credentials
[w3c-pw-thread]: https://lists.w3.org/Archives/Public/public-webauthn/2026Jun/0026.html
[pw-cdp]: https://playwright.dev/docs/api/class-cdpsession
[pw-browsertype]: https://playwright.dev/docs/api/class-browsertype
[pw-reporters]: https://playwright.dev/docs/test-reporters
[pw-trace]: https://playwright.dev/docs/trace-viewer
[chrome-tls]: https://lists.w3.org/Archives/Public/public-webauthn/2022Nov/0135.html
[chrome-localhost]: https://chromium.googlesource.com/chromium/src/+/719ceecd0a7d7f7930d8361dccda2aee4e805229
[mcp-inspector]: https://github.com/modelcontextprotocol/inspector/blob/main/README.md
[cc-headless]: https://code.claude.com/docs/en/headless
[codex-exec]: https://learn.chatgpt.com/docs/non-interactive-mode
[ch-readme]: https://github.com/cloud-hypervisor/cloud-hypervisor/blob/main/README.md
[nspawn]: https://www.freedesktop.org/software/systemd/man/latest/systemd-nspawn.html
[vmspawn]: https://www.freedesktop.org/software/systemd/man/latest/systemd-vmspawn.html
[clab-install]: https://containerlab.dev/install/
[clab-kinds]: https://containerlab.dev/manual/kinds/
[clab-vrnetlab]: https://containerlab.dev/manual/vrnetlab/
[vagrant-libvirt]: https://github.com/vagrant-libvirt/vagrant-libvirt
[vagrant-release]: https://github.com/hashicorp/vagrant/blob/v2.4.9/LICENSE
[vagrant-mit]: https://github.com/hashicorp/vagrant/commit/ab4fc5e3db1bd215ded614add4a26a81c7b5cbeb
[nixos-tests]: https://github.com/NixOS/nixpkgs/blob/master/nixos/doc/manual/development/writing-nixos-tests.section.md
[nixos-run]: https://github.com/NixOS/nixpkgs/blob/master/nixos/doc/manual/development/running-nixos-tests.section.md
[nixos-vlan]: https://github.com/NixOS/nixpkgs/blob/master/nixos/lib/test-driver/src/test_driver/vlan.py
[labgrid]: https://github.com/labgrid-project/labgrid/blob/master/README.rst
[labgrid-config]: https://github.com/labgrid-project/labgrid/blob/master/doc/configuration.rst
[labgrid-license]: https://github.com/labgrid-project/labgrid/blob/master/LICENSE
[openqa-backends]: https://github.com/os-autoinst/os-autoinst/blob/master/doc/backends.md
[gh-runners]: https://docs.github.com/en/actions/reference/runners/github-hosted-runners
[gh-kvm-2024]: https://github.blog/changelog/2024-04-02-github-actions-hardware-accelerated-android-virtualization-now-available/
[gh-image-2404]: https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md
[gh-limits]: https://docs.github.com/en/actions/reference/limits
[gh-billing]: https://docs.github.com/en/billing/concepts/product-billing/github-actions
[gh-pricing]: https://github.com/resources/insights/2026-pricing-changes-for-github-actions
[gh-secure-use]: https://docs.github.com/en/actions/reference/security/secure-use
