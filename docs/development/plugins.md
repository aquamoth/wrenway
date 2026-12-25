# Plugins

How to write a plugin, pack it, and try it on a box. What a plugin is and how it runs is in [`design/plugins.md`](../design/plugins.md); publishing one is in [`release.md`](release.md#plugins).

```sh
cargo xtask plugin                  # every plugin under plugins/, for both platforms, into target/plugins/
cargo xtask plugin example          # one
cargo xtask plugin --arch arm64     # for one platform: x86-64 or arm64
```

It needs Linux, rootless podman, as building the image does, and `curl` and `tar`. The first run makes the container it builds in, about a minute with it; after that a run takes seconds.

## Write one

Copy `plugins/example` to `plugins/<id>`, and add it to `members` and `default-members` in the repository's `Cargo.toml`. In the folder:

- **`Cargo.toml`**: a package of any name, with one program of the same name. Its version is the plugin's: raise it for every version published.
- **`plugin.json`**: the plugin's id, which is the folder's name, its name and one-line summary as the owner reads them, the version of the plugin interface it speaks, the lowest that has what it uses (`wrenway_plugin::INTERFACES`), what it needs of the router ([below](#what-it-needs)), and its settings. The core draws and checks them; the plugin only gets their values.
- **The program** implements the `Plugin` trait (`crates/plugin`) and calls `run`. It keeps what it must remember in the folder `STATE_DIRECTORY` names, the only one it may write. A version leaves that data readable to the versions before it: test the new version, then the old, on the same folder.
- **A plugin that needs something done elsewhere,** such as a sign-in, tells its steps with its status (`Step`; [`design/plugins.md`](../design/plugins.md#steps)). The example has some while **Ask me to sign in** is on.
- **A plugin that has names refused** says so with its status (`Filter`; [`design/plugins.md`](../design/plugins.md#filters)), and speaks interface 3. `plugins/family-filter-hagezi` is one. Its `needs` count the router's resolver, which holds the lists.
- **Rust alone.** The program is built static for musl, and there is no C compiler for arm64 in the container, so a crate that builds C code (`ring`) doesn't build.
- **`downloads.json`**, only when it brings third-party programs (below).

By hand, without a box: `cargo run -p wrenway-plugin-example -- --listen unix:/tmp/example.sock`, then `varlinkctl call unix:/tmp/example.sock org.wrenway.Plugin1.GetInfo '{}'`.

## What it needs

`needs` in `plugin.json` says how much memory the plugin takes, all its programs together, in MiB: `usual_mib` in ordinary use, which the router sets aside for it, and `most_mib`, which it is held to and ended above. `hardware` names the boxes it is for, any one of them (`raspberry-pi`); leave it out for one that runs on all. What a router does with them is in [`design/plugins.md`](../design/plugins.md#what-a-plugin-needs).

**Measure the memory before publishing,** on a box, with the plugin set up and at what it is for (for a VPN, eight downloads through it at once):

```sh
systemctl show -p MemoryCurrent -p MemoryPeak wrenway-plugin@example
```

Set `usual_mib` somewhat above what it takes then, and `most_mib` so that a bad moment doesn't end it. Tailscale took 32 MiB idle and 45 with eight downloads at once, and says 64 and 256.

## Third-party programs

`downloads.json` lists the archives a plugin takes programs from:

```json
[
  {
    "name": "Example Tool 1.2.0 (MIT)",
    "licence": "licences/example-tool.txt",
    "x86-64": {
      "url": "https://example.com/tool_1.2.0_amd64.tgz",
      "sha256": "<64 hex digits>",
      "take": { "tool_1.2.0_amd64/tool": "tool" }
    },
    "arm64": {
      "url": "https://example.com/tool_1.2.0_arm64.tgz",
      "sha256": "<64 hex digits>",
      "take": { "tool_1.2.0_arm64/tool": "tool" }
    }
  }
]
```

- Each archive is a tar archive, compressed in any way `tar` knows. It is fetched once, checked against its SHA-256, and kept in `~/.cache/wrenway/plugin-downloads/`.
- `take` names each file wanted, and where it goes in the plugin's root folder: the program above is `/tool` as the plugin runs. A program stays one by its mode in the archive.
- `name`, and the text in the file `licence` of the plugin's folder, go into the plugin's third-party notices.
- The programs must be static too. Packing fails for one that isn't, or that is for the other platform.

## What packing does

1. It builds the program in a container with Rust on Debian 13, pinned by digest, so the same source gives the same bytes on any computer.
2. It puts the plugin's root folder together: `plugin`, `third-party-notices.txt` (every crate in the program, musl, and what `downloads.json` brings; a licence that isn't on the list in `xtask/src/notices.rs` fails it), and the third-party programs.
3. It packs that into `<id>-<version>-<platform>.wrenway-plugin`, signed with the development key, and opens and unpacks the file as a router does.
4. It writes `index.tar`, the index of what this run packed. Its serial number is the time. The core neither checks nor remembers a folder's serial number, so a box goes back to the project's releases afterwards.

`target/plugins/` holds what the last run packed and nothing else. Delete it to go back to none.

## Try it on a box

A debug image takes files signed with the development key. In the hands-on lab, or on a board ([`lab.md`](lab.md)):

```sh
cargo xtask plugin example
cargo xtask lab deploy              # or `cargo xtask board deploy <host>`
```

The deploy takes `target/plugins/` along, the files for the box's platform, when it is there. The box's core then takes its plugins from there and not from the project's releases (`--plugins-from`, which takes a folder or an `https` address), until a deploy without plugins. Install it on the Settings tab, under **Plugins**.

**Try an update** with the example, which can pass for another version, or a broken one:

```sh
cargo xtask plugin example                                  # 1.0.0: deploy, and install it
cargo xtask plugin example --as 1.1.0                       # deploy: Update to 1.1.0
cargo xtask plugin example --as 1.2.0 --misbehave crash     # deploy: the update fails, and 1.1.0 runs again
```

`--misbehave` takes `crash` (it stops as it starts), `hang` (it answers nothing) or `flood` (it answers without end). An update is on trial for a minute.

**What it logs** is in a journal of the plugins' own: on the box, `journalctl --namespace=wrenway-plugins -u wrenway-plugin@example`. That systemd started or stopped it is in the box's own journal, without `--namespace`.

**What needs a new image.** A deploy carries programs, the web UI and plugins, never the image's own files. So these need `cargo xtask image --debug` and `cargo xtask lab reset`, or a new image written to the board:

- a change to a systemd unit, such as how `wrenway-plugin@.service` confines a plugin, to a user or group, or to the firewall at boot;
- a new program of the HAL's or the core's, since a deployed program goes over one the image has;
- a box whose image is from before plugins: it takes the deploy, and has nothing to run a plugin with.

## Tailscale

`plugins/tailscale` brings tailscaled alone, and talks to it on its socket as Tailscale's own command does (`ipn/localapi` in its source, `src/local_api.rs` here). Its tests answer on that socket in tailscaled's place.

**A new version of tailscaled** is told of by an issue, which `.github/workflows/tailscale.yml` opens when it looks, once a day (GitHub stops such workflows in a repository without a commit for 60 days):

1. In `downloads.json`, change the version, and the SHA-256 of both archives (`https://pkgs.tailscale.com/stable/<archive>.sha256`). Raise the plugin's own version.
2. Write the licences again: `plugins/tailscale/licences/render-licences path/to/tailscaled`.
3. Read what changed in tailscaled's flags, in `feature/` (what `src/daemon.rs` leaves out by name), in what it starts with (`ipn/conf.go`), in the preferences and the status fields `src/tailnet.rs` names (`ipn/prefs.go`, and `Status` and `PeerStatus` in `ipn/ipnstate`), in what `wgengine/netstack` does with a connection to the router's own address, in how a machine's page in the admin console is addressed (`client/web`, `AdminLink`), and in how it takes its port (`wgengine/userspace.go`, `wgengine/magicsock`): the firewall goes by 41641, and the plugin offers no exit node on another. A preference it no longer knows, or a status without what it always said, shows as "Tailscale can't be set up".
4. Try it as below: the new version, then the old, on the same data.

**Try it without an account,** with [headscale](https://github.com/juanfont/headscale), a control server of one's own, in a throwaway network. `WRENWAY_TAILSCALE_CONTROL`, which nothing sets on a router, names it:

```sh
WRENWAY_TAILSCALE_CONTROL=https://control.example.net STATE_DIRECTORY=/tmp/state ./plugin --listen unix:/tmp/tailscale.sock
varlinkctl call unix:/tmp/tailscale.sock org.wrenway.Plugin1.Configure '{"configuration":{"settings":{"exit_node":false},
  "groups":{"groups":[{"id":"home","name":"Home","subnets":["192.0.2.0/24"]}]}}}'
varlinkctl call unix:/tmp/tailscale.sock org.wrenway.Plugin1.Status '{}'    # the link to sign in with
headscale auth register --user owner --auth-id <the link's last part>
headscale nodes approve-routes -i 1 -r 192.0.2.0/24
headscale nodes expire -i 1 -e 2030-01-03T10:00:00Z                         # when the sign-in ends
```

`plugin` needs `tailscaled` beside it, as in the packed plugin's folder, headscale needs a certificate the plugin's computer trusts, and the device outside runs Tailscale's own command with `--login-server` and `--accept-routes`. Worth trying from the device outside: the router's web UI at its address in the tailnet, whatever is chosen, and at its address in a chosen group; and that a group that wasn't chosen can't be reached.
