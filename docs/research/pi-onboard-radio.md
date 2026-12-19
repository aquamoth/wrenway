# What the onboard radio of a 3B+ and a Pi 5 can do as an access point

Findings for [#262](https://github.com/aquamoth/wrenway/issues/262), part of the map [#261](https://github.com/aquamoth/wrenway/issues/261). Written 2026-12-19.

**The script has not run on a board yet.** This page holds the method, a script that runs the whole check in one go ([`pi-onboard-radio/radio-check`](pi-onboard-radio/radio-check)), what the firmware package, the driver's source and hostapd's source say to expect, and how the HAL can tell each thing. A few facts were read by hand from a Pi 5 in another thread the same day; they are marked **[P5]**, and the board went down during that. The ticket stays open until both boards have filled the tables at the end.

Marks: **[I]** an inference from a source that was read, not something that was run. **[N]** not run or not established. **[P5]** read by hand on a Pi 5 with the standard firmware, kernel 6.18.65, in another thread; not by this script.

## Answer in short, all of it still to confirm on the boards

- **Both boards carry the same radio and load the same firmware file**, through one switch: the alternative `cyfmac43455-sdio.bin`, which is `standard` (7.45.265) or `minimal` (7.45.241). Read from the package.
- **The minimal firmware, which the map chose for its 19 devices, has no channel survey**: its build lacks `obss-obssdump`, and Raspberry Pi's note says so. Automatic channel selection can't work on it **[I]**.
- **The standard firmware has the survey, and the stock module options switch it off** (`feature_disable=0x282000` in a file that comes with the firmware package, so the image gets it too). As shipped, neither variant gives hostapd a survey **[I]**.
- **Fast handover (`FT-PSK`) is not refused by the driver.** It logs `Invalid key mgmt info` and starts the network as plain WPA2 **[I]**. Whether a device can then join is the open question: hostapd's own handshake still announces both, and the radio's beacon may not. It needs a device.
- **Enhanced Open is refused**: the driver returns "invalid argument" for a network that requires protected management frames with a key management it doesn't know **[I]**. hostapd then gives up at once, with exit code 1.
- **One network at a time on the standard firmware**: the Pi 5 reports `#{ AP } <= 1` **[P5]**. So no Enhanced Open pair, and by the map's decision the setup Wi-Fi there is a single open network. Minimal is not read yet **[N]**.
- **The HAL picks the wrong band on this radio.** `iw` prints `2412.0 MHz`, and `radios()` looks for `2412 MHz`: it concludes `a`, and would write `hw_mode=a` **[P5]**.
- **Nothing keeps the radio off 5 GHz without a country.** With none set, the Pi 5 lists channels 36 to 48 and 149 to 165 as usable, and 12 to 14 as disabled **[P5]**: the firmware's own default, not the world domain's. "Without an answer the radio stays on 2.4 GHz" has to be the HAL's own rule.
- **A Pi 5 went down at its first access point**, started by hand with no country set. The cause is not known. The script is built around that: see "If the board goes down".
- **hostapd ends with exit code 0 when it gives up late** (channel selection, or waiting for the country to take). Only an immediate refusal is exit code 1. The unit's `Restart=on-failure` and its exit code can't be the HAL's signal; the interface's type and channel can.
- **Client isolation, taking a device off, and the survey are all calls the driver has** (`change_bss`, `del_station`, `dump_survey`). Whether the firmware then sends isolated traffic up to the bridge, or drops it, needs two devices.
- **Stock Raspberry Pi OS soft blocks the radio until a country is set**, with one module option from its own package. Plain Debian has neither the option nor the tool that lifts it: nothing blocks, and nothing sets a country **[I]**.

## How to run it

From the repository root, on the dev host, with the board on the wired lab network and booted from the stock Raspberry Pi OS card (Lite, 64-bit, SSH on, a user with sudo without a password):

```
docs/research/pi-onboard-radio/radio-check measure HOST KEY --country CC
docs/research/pi-onboard-radio/radio-check devices HOST KEY --country CC
```

`HOST` is the board's name or address, `KEY` the path of the SSH key, `CC` the two letters of the country the board is in. None of the three is written into the repo.

- **`measure`** needs nobody. It measures the firmware variant the board runs, with the country set before the first access point starts; switches to the other, reboots and measures that; switches back, reboots, and only then, last, starts access points with no country set. 15 to 40 minutes, four reboots.
- **`devices`** needs a person with two Wi-Fi devices for about five minutes. It runs on the minimal firmware unless told otherwise (`--variant`), and reboots before and after if it has to switch.
- **`restore HOST KEY`** puts the board back after a run that was cut short.
- **`scrub RESULT_DIR OUT_DIR`** writes a copy of a result directory that may go in the repo: hardware addresses replaced by made-up ones, the country by `XX`, and what still looks like an address listed to read.

Results land in `target/pi-radio/<date>-<board>/`, never committed: `summary.txt` first, then `run.log` (what the board said, step by step), then one directory per phase (`stock`, `standard`, `standard-survey`, `minimal`, `no-country`, `devices-<variant>`, `after`, and `postmortem` if the board went down) with one directory per hostapd run in it (`hostapd.conf`, `hostapd.log`, `hostapd-debug.log` when it did not come up, `state.txt`, `kernel.log`, `result.txt`).

**A board behind a jump host** (on another lab network than the dev host): give an SSH configuration that names the way there, and use its name for the board as `HOST`:

```
docs/research/pi-onboard-radio/radio-check measure HOST KEY --country CC --ssh-config FILE
```

The script adds `-F FILE` to every `ssh`, never shares a connection (a shared one that outlived a reboot would hang the next step), and leaves host-key checking to that file.

Other options: `--variants current` (one variant, no switching), `--skip-no-country` (leave the last phase out), `--skip NAME[,NAME]` (leave out named hostapd runs), `--skip-survey`, `--hostapd rpi`, `--user NAME`. Exit codes: 0 done and the board as found, 1 a step failed, 3 the board did not answer, 4 the board went down during a step.

The card works in both boards. Run both commands on one board, shut it down, move the card, run them again.

### What it does to the board, and puts back

- It never touches the wired interface, and stops if the board's default route goes over the radio.
- hostapd is fetched from the board's package sources and unpacked under `/var/lib`, not installed. The default is Debian's build, which the image ships; `--hostapd rpi` takes Raspberry Pi's (`+rpt`), which stock apt would pick. `nftables`, and for `devices` `tcpdump` and `dnsmasq-base`, are installed only if missing, and purged at the end.
- NetworkManager is told to leave the radio alone and wpa_supplicant is stopped, as on the appliance, where neither exists.
- A bridge named `lan` is made, as the HAL writes it, with nothing in it but the radio. Nothing from the test network reaches the board itself but DHCP and ping, and the board does not forward.
- The soft block is lifted with `rfkill unblock`, the country set with `iw reg set`, and the firmware variant switched with `update-alternatives --set`. Nothing is written to the boot partition.
- At the end: hostapd stopped, the bridge removed, the alternative, the soft block and NetworkManager's switch put back, the packages purged, a reboot, and a comparison with how the board was found (`after/verify.txt`). The radio's firmware keeps a country until the reboot.
- Every wait is bounded. The test network's password is random per run.

### If the board goes down

- **Every step is written to the card before it begins** (`steps.log`, synced), and the results are kept on the card, not in memory. What was measured before a crash survives it.
- **The board is told to come back by itself**: `kernel.panic=10`, `kernel.panic_on_oops=1`, and systemd's hardware watchdog at 20 seconds, all set for the run only and gone at a reboot. The summary's `safety` line says what took.
- **The dev host tells a dead board from a failed step.** When SSH stops answering it names the last step begun, waits four minutes, and if the board is back fetches everything, the previous boot's kernel log and the under-voltage flags (`postmortem/`), puts the board back, and ends with exit code 4. If it is not back, it says so; after a power cycle, `radio-check restore HOST KEY` fetches what the card kept and puts the board back.
- **The start that killed a Pi 5 comes last**, in a phase of its own (`no-country`), after everything else is measured and fetched. `--skip-no-country` leaves it out; `--skip NAME` leaves out any one run.
- **Each result records the power flags** (`vcgencmd get_throttled`), and each snapshot the Pi 5's supply readings, to tell a weak supply from a kernel fault.

Two differences from the start by hand that went wrong, either of which may matter: NetworkManager and wpa_supplicant are taken off the radio before it is unblocked, and the first access point starts with a country set.

## The steps, and where each answer lands

| The ticket asks | Step | Where |
|---|---|---|
| Model, kernel, firmware, radio firmware | `snapshot` | `board.txt`, `firmware.txt` in each phase |
| Interface combinations, access points at once | `iw phy`, and the HAL's own reading of it | `iw-phy.txt`; `combinations` and `hal-reads` in the summary |
| Channel survey | a scan, then `iw dev … survey dump`; again on the standard firmware with the driver's survey feature switched on | `survey.txt`; phase `standard-survey` |
| An open network, bridged | `open-2g` (and `asfound-open-2g`: hostapd against the soft block, when the card has one) | one directory each |
| WPA2 on a fixed channel, 2.4 GHz | `wpa2-2g`, the first access point of every variant | |
| WPA2 on 5 GHz with a country | `wpa2-5g` (after `iw reg set`) | |
| The same with no country, last | phase `no-country`: `wpa2-2g-no-country`, `open-2g-no-country`, `wpa2-5g-no-country`, `wpa2-5g-country-in-conf` (the country only in hostapd's file) | `no-country/` |
| Automatic channel selection alone | `acs` | |
| Fast handover alone | `ft` | |
| Enhanced Open alone, two networks alone, the pair | `owe-alone`, `two-networks`, `owe-pair` | |
| All together, as the HAL writes them | `hal-household`, `hal-setup` (and both again with `hw_mode=g` if the HAL would pick `a`, see below) | |
| Client isolation accepted, hairpin, taking a device off, the firewall's hooks | `isolate`, with hairpin set, hostapd restarted behind it, `station del` of an address that is not there, and `netdev` chains loaded | `isolation.txt` |
| What must be set before the radio may send | the board as found | `stock/regulatory.txt`, `stock/as-found.txt` |
| Beyond the HAL's lines: 802.11n and 802.11ac, and the radio still sound at the end | `n-2g`, `ac-5g`, `control` | |
| Traffic between two devices, isolation, how many join | `devices` | `devices-<variant>/` |

For every hostapd run, `result.txt` records what a program could look at:

- `verdict`: `up` (hostapd announced `AP-ENABLED`), `refused` (it ended by itself with an exit code other than 0), `gave-up-exit-0` (it ended by itself with exit code 0), `running-not-up` (it still ran, never enabled);
- the exit code, and the exit code when asked to stop;
- after how many milliseconds `AP-ENABLED` came, and after how many the HAL's own test held (`iw dev … info` shows `type AP` and a `channel` line on every network's interface; `apply()` waits 7 seconds for it);
- hostapd's `state=` over its control socket, the `type`, `channel` and `ssid` lines of `iw dev … info`, the lines hostapd printed about a failure, and how many error lines the driver put in the kernel log.

Each configuration is the HAL's, line for line, plus a `ctrl_interface` line for the control socket, with made-up names in place of the ones the HAL derives from the hardware address.

## The two firmware variants

Read from `firmware-brcm80211` `1:20260519-1~bpo13+1+rpt4` in Raspberry Pi's archive for trixie ([package](https://archive.raspberrypi.com/debian/pool/main/f/firmware-nonfree/firmware-brcm80211_20260519-1~bpo13+1+rpt4_all.deb), SHA-256 `45fd359a…6f42f0`, fetched 2026-12-19).

- **One file for both boards.** `/usr/lib/firmware/brcm/brcmfmac43455-sdio.raspberrypi,3-model-b-plus.bin` and `…,5-model-b.bin` are both links to `../cypress/cyfmac43455-sdio.bin`, which is the alternative.
- **The switch** is in the package's `postinst`: `update-alternatives --install /usr/lib/firmware/cypress/cyfmac43455-sdio.bin cyfmac43455-sdio.bin …-standard.bin 50`, and `…-minimal.bin 10`. Standard is the automatic choice. To change it: `update-alternatives --set cyfmac43455-sdio.bin /usr/lib/firmware/cypress/cyfmac43455-sdio-minimal.bin`, then a reboot. Raspberry Pi's own note gives `sudo update-alternatives --config cyfmac43455-sdio.bin` ([README](https://github.com/RPi-Distro/firmware-nonfree/blob/trixie/debian/added-firmware/cypress/README.txt)).
- **What each build is**, from the string inside the file:

| | standard | minimal |
|---|---|---|
| Version | 7.45.265 (28bca26 CY), 2023-08-29, FWID 01-b677b91b | 7.45.241 (1a2f2fa CY), 2021-11-01, FWID 01-5209c09 |
| Build name | `43455_sdio-pno-aoe-pktfilter-pktctx-wfds-mfp-dfsradar-wowlpf-noclminc-clm_min-obss-obssdump-swdiv-gtkoe-roamprof-txbf-ve-extsae-dpp-sr-okc-bpd` | `43455_sdio-pno-aoe-pktfilter-pktctx-lpc-pwropt-txbf-wl11u-wfds-mfp-wowlpf-idsup-idauth-maxclients-noclminc-clm_min` |
| Only here | `dfsradar`, `obss-obssdump`, `swdiv`, `ve`, `extsae`, `dpp`, `okc` | `maxclients`, `idsup`, `idauth`, `lpc`, `pwropt`, `wl11u` |

- **Raspberry Pi's note on minimal**: "tuned to maximise the number of clients in AP mode while still supporting STA mode. The expected number of supported clients using this firmware is now 19." Removed for it: 802.11k, 802.11v and 802.11r, `dfsradar`, "obss-obssdump - ACS (Auto Channel Support)", and antenna diversity. It gives no number for standard **[N]**.
- **The package's changelog** reverted this radio's firmware from 7.45.286 back to 7.45.265 on 2026-12-09, two weeks after raising it. A card flashed in between runs another build; `firmware.txt` records which.
- **Module options come with the firmware.** The package installs `/usr/lib/modprobe.d/rpi-brcmfmac.conf`: `options brcmfmac roamoff=1 feature_disable=0x282000`. Its own comments name the three features switched off: the firmware doing the WPA2 handshake (`0x002000`), the firmware doing WPA3 (`0x080000`), and `DUMP_OBSS` (`0x200000`), "asking the firmware for a survey of other networks on each channel. The request fails and fills the kernel log with `brcmf_set_channel: set chanspec fail, reason -52`."

For the image: the alternative's link lives in `/etc/alternatives`, and the package's `postinst` makes it. An image with a read-only `/usr` has to carry the link pointing at minimal itself **[I]**.

## What to expect, and how the HAL can tell

The driver is read from Raspberry Pi's kernel, branch `rpi-6.18.y` at [`0ee8ea68`](https://github.com/raspberrypi/linux/tree/0ee8ea6879f3fb11df93ec906ccc37a7ef93fc1f/drivers/net/wireless/broadcom/brcm80211/brcmfmac) (6.18.68; the archive ships 6.18.65, whose driver files were not compared **[N]**). hostapd is Debian trixie's, `2:2.10-24` ([source](https://sources.debian.org/src/wpa/2:2.10-24/)). Line numbers are in those two.

| Capability | Expect | Why | How the HAL can tell |
|---|---|---|---|
| Access-point mode at all | yes | `brcmf_setup_ifmodes` always sets it (`cfg80211.c:7870`) | `* AP` in `iw phy … info`, as `radios()` reads today |
| Two networks at once | standard: no, `#{ AP } <= 1` **[P5]**. Minimal **[N]** | With `mbss` in the firmware's capability string the driver adds a combination `#{ AP } <= 4` (`cfg80211.c:7940`, `feature.c:36`); without it the most is `#{ AP } <= 1` | `simultaneous_aps()` already reads this. `hal-reads` in the summary is what it concludes on the board |
| Channel survey | minimal: no. Standard: only with the module option changed **[I]** | The driver offers `dump_survey` only when the feature `DUMP_OBSS` is on (`cfg80211.c:8793`); it probes the firmware for it (`feature.c:339`) and then drops what `feature_disable` names (`feature.c:355`) | `iw dev … survey dump` after a scan: an error, or entries without `noise:`, mean none. Nothing in `iw phy` says it: `survey` is not among its listed commands either way **[I]** |
| Automatic channel selection | fails on both as shipped **[I]** | No survey. hostapd then logs `ACS: Failed to get survey data` and ends (`acs.c:1016`) | hostapd is gone, with exit code 0; the interface never shows `type AP`. Cheaper: don't ask for it on a radio whose survey dump is empty |
| WPA2, fixed channel, 2.4 GHz | works | The usual use of this radio | `type AP` and `channel` in `iw dev … info` |
| 5 GHz | may start without a country: the HAL has to hold it back itself | With none set, `iw phy` lists 36 to 48 and 149 to 165 without `no IR` **[P5]**. The driver registers regulatory rules of its own (`cfg80211.c:8778`) and applies the firmware's channel list over the kernel's each time the domain changes (`cfg80211.c:8676`) | `iw reg get` says whether a country is set; `iw phy` does not say the radio may not send. `wpa2-5g-no-country` shows what hostapd does |
| Fast handover | hostapd starts; the network is WPA2 without it **[I]** | The driver walks the key managements hostapd announces, knows PSK, PSK-SHA256, 802.1X and SAE, and for any other only logs `Invalid key mgmt info` (`cfg80211.c:4749` to `4777`). Minimal has no 802.11r at all | Nothing in `iw` or hostapd's state: both say the network is up. The kernel log line is the only trace. Whether a device can join decides it: `devices --network ft` |
| Enhanced Open | refused **[I]** | Enhanced Open requires protected management frames. The driver returns `-EINVAL` for that unless the key management is PSK-SHA256, 802.1X-SHA256 or SAE (`cfg80211.c:4790`) | hostapd ends at once with exit code 1 and `Failed to set beacon parameters` / `Interface initialization failed` **[I]** |
| The Enhanced Open pair | refused: by the second network if `mbss` is missing, by Enhanced Open if not **[I]** | as the two rows above | `pair` false already keeps the HAL from writing it. With `pair` true it still fails: Enhanced Open needs its own test, by trying |
| `ap_isolate=1` | accepted **[I]** | hostapd hands it over with the beacon (`beacon.c:1709`); the driver sets the firmware's `ap_isolate` (`cfg80211.c:6136`) | No read-back exists. A failure shows as `ap_isolate iovar failed` in the kernel log |
| Hairpin on the radio's bridge port | takes **[I]** | A bridge-port flag, not the driver's | `bridge -d link show dev …` reads `hairpin on`. Expect it gone after hostapd restarts: hostapd takes the interface out of the bridge and puts it back |
| Taking a device off | works **[I]** | `del_station` asks the firmware to deauthenticate (`cfg80211.c:5591`) | The exit code of `iw dev … station del`, then `station dump` |
| Signal per device | reported **[I]** | The driver fills it (`cfg80211.c:3201`) | `signal:` in `iw dev … station dump` |
| How many devices | 19 on minimal, fewer on standard | Raspberry Pi's note | No call reads the limit **[N]**. Only joining devices shows it |

### How hostapd ends, which the HAL has to read

From `hostapd/main.c:883` to `897` and `src/ap/hostapd.c:2208` to `2219`:

- **Refused at once** (the driver rejects the beacon, a second interface can't be made, the channel is not allowed): `hostapd_setup_interface` fails while hostapd starts, and hostapd ends with **exit code 1**.
- **Gives up later** (channel selection, or after waiting for the country to take, which `country_code=` makes it do): the failure comes from inside the event loop, which is told to end, and hostapd ends with **exit code 0**.
- **Soft blocked**: hostapd ends at once with exit code 1 and `rfkill: WLAN soft blocked` **[P5]**.

`wrenway-wifi.service` has `Restart=on-failure`. After a late failure the unit is simply inactive, with a clean exit. `apply()` already does the right thing for both: it waits for `type AP` and a `channel` on every interface and ignores how the unit ended. Two things to check against the results: its 7 seconds, against how long channel selection takes where it works (`ap_enabled_after_ms` of `acs` in `standard-survey`); and that it does not start hostapd on a radio it could know will fail.

### Three things in the HAL to check against the results

- **The band.** `radios()` picks `g` when `iw phy … info` contains `2412 MHz`. The `iw` on the board prints `2412.0 MHz` **[P5]** ([the output](pi-onboard-radio/results/pi5-standard-iw-phy.txt), line 49), so the HAL concludes `a` and writes `hw_mode=a` for this two-band radio: the script's own copy of that reading gives `ap=yes pair=no band=a`. The script runs the HAL's two configurations both ways, as the HAL would write them and with `g`.
- **The second network's address.** hostapd derives it from the first and refuses a start address whose low bits don't fit the block (`Invalid BSSID mask`) **[I]**. Whether a board is hit depends on its hardware address. `two-networks` shows it.
- **The rates.** The HAL writes neither `ieee80211n=1` nor `ieee80211ac=1`. Whether the firmware then serves 802.11n anyway, or only 54 Mbit/s, shows in the `width:` of `iw dev … info` for `wpa2-2g` against `n-2g`, and `wpa2-5g` against `ac-5g`.

## Before the radio may send

What stock Raspberry Pi OS does, from its sources:

- **A soft block by default.** `raspberrypi-sys-mods` installs `/etc/modprobe.d/rfkill_default.conf`: `options rfkill default_state=0` ([file](https://github.com/RPi-Distro/raspberrypi-sys-mods/blob/15fa44812659b8cfab0b8605ac2b525c1277ff51/etc/modprobe.d/rfkill_default.conf)). Every radio starts soft blocked. The documentation: "On Raspberry Pi devices equipped with dual-band wireless, networking is automatically disabled as a safety measure until a Wireless LAN (WLAN) country is set. This applies from Raspberry Pi 3B+ onwards" ([configuration, "Enable wireless networking"](https://github.com/raspberrypi/documentation/blob/691dd2728542b8fe9942d92e195616a04547ee27/documentation/asciidoc/computers/configuration/configuring-networking.adoc)).
- **Setting the country lifts it.** `raspi-config`'s `do_wifi_country` ([source, line 816](https://github.com/RPi-Distro/raspi-config/blob/22cea75ecbcb8e6f6e2e80a7f565d6cfe154bc02/raspi-config#L816)) appends `cfg80211.ieee80211_regdom=CC` to `/boot/firmware/cmdline.txt`, runs `iw reg set CC`, turns the radio on (`nmcli radio wifi on`, or `rfkill unblock wifi`), and writes `0` into `/var/lib/systemd/rfkill/*:wlan` so that the block stays off at the next boot.
- **A login message** says so until then (`/etc/profile.d/wifi-check.sh` in `raspberrypi-net-mods`).

On plain Debian with only the kernel and the firmware from Raspberry Pi's archive, none of the three files is there **[I]**:

- **No soft block.** The kernel's default is unblocked. `rfkill list` is still the thing to read: a saved state under `/var/lib/systemd/rfkill` would be restored.
- **No country.** The kernel's regulatory domain is the world's, `00`, and the radio's own settings file names none either (`brcmfmac43455-sdio.txt` has no `ccode`). But the radio then runs on its firmware's default list, which opens channels 1 to 11, 36 to 48 and 149 to 165 **[P5]**. Nothing stops an access point on 5 GHz. The map's rule, 2.4 GHz until the country is answered, is the HAL's to keep: write `hw_mode=g` and a channel from 1 to 11 until then.
- **Setting one.** The driver passes a country on to the firmware whenever the kernel's domain changes (`brcmf_cfg80211_reg_notifier`, `cfg80211.c:8617`), so `iw reg set CC`, `cfg80211.ieee80211_regdom=CC` on the command line, or hostapd's `country_code=CC` should each do **[I]**. Going back to `00` does not clear the firmware's country: the driver keeps the one already set (`cfg80211.c:8634`). Only a reboot does.

`stock/regulatory.txt` records all of it as found: `iw reg get`, the command line, `rfkill list`, the module option, the saved states, and NetworkManager's switch. `asfound-open-2g` is hostapd started against the soft block. The phase `no-country` is what a radio with nothing set does.

On the stock Lite card `rfkill` is not installed and `iw` is in `/usr/sbin`, off a normal user's path **[P5]**. The script installs the first if missing and removes it again.

## The steps with devices

`radio-check devices` brings up `wrenway-check` (WPA2, 2.4 GHz, a random password it prints) on the bridge, hands out addresses from `192.0.2.0/24` with no gateway and no name server, and captures what passes between the two devices in three places: on the bridge, on the radio's interface coming in, and on it going out. It says one line per step:

1. Join the network with device A.
2. Join it with device B.
3. On A, ping B's address (a computer), or open `http://<B's address>/` in the browser (a phone). Answer whether A got an answer.
4. The network restarts with client isolation. Step 3 again, without hairpin.
5. Step 3 again, with hairpin on.
6. Nothing to do: A is dropped at the radio by `netdev` chains, taken off with `station del`, and watched for 45 seconds to see whether it joins again.
7. Join every other device at hand; press Enter.

Computers are best. A phone has to have mobile data off, or it sends the test elsewhere, and "an answer" on a phone is the browser saying at once that it can't connect.

What each outcome of an attempt means:

| A got an answer | Frames from A to B the box saw | Meaning |
|---|---|---|
| yes | none | The radio passed it itself. No rule of the box applies between two devices on its Wi-Fi |
| yes | up from the radio and back out | It went through the bridge. The box's rules apply |
| yes | up, not back out | The radio passed it itself and the box saw a copy |
| no | up and back out | The bridge sent it back and the radio did not deliver it |
| no | up, not back out | It reached the bridge and stopped: the two don't reach each other |
| no | none | The radio dropped it itself |

What the map needs is the pair of step 3 and step 5:

- **Step 3 "yes, none"** is the expected one without isolation **[I]**: the firmware forwards between its own devices.
- **Step 5 "yes, up and back out"** means #275's design holds on this radio.
- **Step 5 "no, none"** means the firmware's isolation drops instead of sending up. Two devices on the box's Wi-Fi then never reach each other, whatever their groups allow.
- **Step 5 "yes, none"** means the firmware ignores `ap_isolate`, and the groups' rules don't hold between two devices on the box's Wi-Fi.
- **Step 4** should be "no": with isolation on and no hairpin, even A's question for B's hardware address is not sent back down.

`devices --network ft` (or `owe-alone`, `two-networks`, `owe-pair`, `open`, `hal-household`, `hal-setup`) brings up that configuration instead and waits two minutes for one device to join. That is the test for "starts and serves nobody".

### What #275 left for the hardware

| | Covered by |
|---|---|
| 1. Isolation sends traffic up | `devices`, steps 3 to 5 |
| 2. Hairpin survives hostapd | `measure`: `hairpin-after-restart` |
| 3. The `netdev` hooks load on the radio's interface and drop there | `measure`: `netdev-hooks` (they load); `devices` step 6 (they drop, by the counters and a ping from the box) |
| 4. `station del` | `measure`: the call and its exit code for an address that is not there; `devices` step 6: a real device, and hostapd's log of it |
| 5. A dropped device can join again | `devices` step 6: whether A is back within 45 seconds while still dropped |
| 6. No signal reported | `devices`: `signal:` lines in `station dump`. The driver fills it, so the core could have one **[I]** |
| 7. An extender on the box's Wi-Fi | not covered: no extender in this setup **[N]** |

## Results

None from the script yet.

| | 3B+ standard | 3B+ minimal | Pi 5 standard | Pi 5 minimal |
|---|---|---|---|---|
| `measure` | not run | not run | not run; some facts by hand **[P5]** | not run |
| `devices` | not run | not run | not run | not run |

**By hand on the Pi 5, 2026-12-19, in another thread** (passed on to this one; not repeated here):

- Standard firmware 7.45.265, kernel `6.18.65+rpt-rpi-2712`.
- Interface combinations: `#{ managed } <= 2, #{ P2P-device } <= 1, #{ P2P-client, P2P-GO } <= 1, total <= 3, #channels <= 2`, and `#{ managed } <= 1, #{ AP } <= 1, #{ P2P-client } <= 1, #{ P2P-device } <= 1, total <= 4, #channels <= 1`. One access point at a time. No AP/VLAN, no software interface modes.
- Ciphers WEP, TKIP, CCMP-128 and CMAC. Extended features `CQM_RSSI_LIST` and `DFS_OFFLOAD` only.
- `survey` is not among the supported commands, as expected with the stock module options.
- The whole `iw phy` output: [`results/pi5-standard-iw-phy.txt`](pi-onboard-radio/results/pi5-standard-iw-phy.txt).
- Soft blocked, hostapd ends at once with exit code 1 and `rfkill: WLAN soft blocked`.
- **The board went down at the first access point on an unblocked radio**: `rfkill unblock wlan`, no country, hostapd with an open network on `hw_mode=g`, `channel=6`, `bridge=lan`, the bridge holding the radio only. Within seconds it stopped answering on its wired port and did not come back; after a power cycle it showed a black screen and no link on the wired port. The cause is not known: power, firmware or kernel.
- The stock card's first-boot setup had installed neither the SSH key nor sudo without a password; both were put on by hand. hostapd (`+rpt`), tcpdump, dnsmasq-base, bridge-utils and rfkill were installed with apt. That card is no longer quite stock.

**This thread's attempt the same day.** The board's name resolved from the dev host, and neither ping nor SSH reached it in six tries over 100 seconds, nor in a later try of 25 seconds with the script itself: it is on another lab network than the dev host, reached only through the lab's router. Nothing of this script ran on it.

When results exist, a scrubbed copy of each result directory goes beside this page, under `pi-onboard-radio/results/`, and the tables above and the marks **[I]** in this page are settled from them.

## Not established

- Anything by this script on a board. Every **[I]** above.
- Why the Pi 5 went down, and whether a 3B+ does too.
- Whether the minimal firmware allows a second network.
- How many devices the standard firmware holds.
- Whether Raspberry Pi's hostapd (`2:2.10-24+rpt3+deb13u2`) behaves differently from Debian's on this radio. Its patches were not read. `--hostapd rpi` runs the same steps with it.
- Whether the driver in the packaged 6.18.65 differs from the branch head that was read.
- Whether the firmware is loaded from the initramfs, in which case switching the variant would need the initramfs rebuilt. The script checks after its reboot that the variant it asked for is the one running, and stops if not.
- The script itself has not run against a board. Its reading of `iw phy` is tested (`radio-check selftest`, and against the Pi 5's real output). Its phases on the board were run start to end in a Debian trixie container with the board's shell and `awk`, a stand-in for the radio and for hostapd, and real `ip`, `bridge` and `nft`: that found and fixed one fault (the board's `awk` is stricter than the dev host's). The parts that talk to a real radio, the reboots, and the path through a jump host are unproven until the first run.

## Sources

- `firmware-brcm80211` `1:20260519-1~bpo13+1+rpt4`, Raspberry Pi's archive, trixie: `postinst`, `prerm`, the two firmware files' build strings, `rpi-brcmfmac.conf`, the changelog.
- [`RPi-Distro/firmware-nonfree`, branch `trixie`](https://github.com/RPi-Distro/firmware-nonfree/tree/trixie/debian): `added-firmware/cypress/README.txt`, `rpi-brcmfmac.conf`.
- [`raspberrypi/documentation` at `691dd272`](https://github.com/raspberrypi/documentation/blob/691dd2728542b8fe9942d92e195616a04547ee27/documentation/asciidoc/computers/configuration/configuring-networking.adoc): "Enable wireless networking (set WLAN country)". The documentation does not mention the firmware variants.
- [`RPi-Distro/raspi-config` at `22cea75e`](https://github.com/RPi-Distro/raspi-config/blob/22cea75ecbcb8e6f6e2e80a7f565d6cfe154bc02/raspi-config): `get_wifi_country`, `do_wifi_country`.
- [`RPi-Distro/raspberrypi-sys-mods` at `15fa4481`](https://github.com/RPi-Distro/raspberrypi-sys-mods/tree/15fa44812659b8cfab0b8605ac2b525c1277ff51) and [`raspberrypi-net-mods` at `0a37fc9e`](https://github.com/RPi-Distro/raspberrypi-net-mods/tree/0a37fc9e764f4fca8910c5293524478a1cfbeb44): the rfkill default and the login message.
- [`raspberrypi/linux` at `0ee8ea68`](https://github.com/raspberrypi/linux/tree/0ee8ea6879f3fb11df93ec906ccc37a7ef93fc1f/drivers/net/wireless/broadcom/brcm80211/brcmfmac): `cfg80211.c`, `feature.c`, `feature.h`.
- [Debian's `wpa` `2:2.10-24`](https://sources.debian.org/src/wpa/2:2.10-24/): `hostapd/main.c`, `src/ap/hostapd.c`, `src/ap/acs.c`, `src/ap/beacon.c`, `src/drivers/driver_nl80211.c`.
- The HAL: `crates/debian-hal/src/hal/wifi.rs` and `image/mkosi.extra/usr/lib/systemd/system/wrenway-wifi.service` on `feature/261-raspberry-pi` at `d49ae96c`.
