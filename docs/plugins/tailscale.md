# Tailscale

Reach home, and manage your router, from your own phone and computers, wherever they are. The plugin makes the router a machine in your [Tailscale](https://tailscale.com) network, so you need an account there, and Tailscale's app on each device you take along. No port is opened towards the internet, and none is asked for on a router in front of this one.

## Set it up

**Settings › Plugins › Tailscale › Install.** The plugin then lists what to do under **Set up**, and ticks each step off by itself:

1. **Sign in** opens Tailscale. Sign in with the account your devices use. The router appears there as `wrenway`, and the plugin says whose network it is connected to. **Everyone in that network reaches the router's sign-in page**, so choose your own, not a company's.
2. **Choose what to reach from outside:** the access groups, under **Reach these from outside**. None is chosen at first, and then only the router can be reached: that a device is in Home isn't enough.
3. **Approve** each group. **Open Tailscale** opens the router's own page there: press **Edit route settings**, tick the subnets the plugin names, and save. Tailscale asks again when you choose another group, and so does the plugin.

**Try it** from a phone with Tailscale's app, off the home's Wi-Fi:

- **The router** is at `https://wrenway`: sign in with the admin password. The plugin shows the address, which is another if you already had a machine called `wrenway`. The browser warns about the router's certificate, as it did at home, and may do so again each week. **Go on only while Tailscale's app says it is connected, and with its DNS on,** as it is unless you turned it off: otherwise what answers may not be your router.
- **Each group** has a **Try it** of its own, which opens the router at its address in that group. When that works, open the devices there the same way, each by its own address, such as `192.0.2.20`: it is on the device's sheet, under **Devices**.

A device outside needs nothing set up, except one with Linux, which takes the home's addresses after `tailscale set --accept-routes`.

**Use home's internet from outside** makes the router an exit node: a device that chooses it in Tailscale's app has all its traffic go through home, as if it were there. It is approved in the same place.

**Tell Tailscale to keep the router signed in:** a sign-in lasts 180 days there, unless you chose another time. In the list of machines, **Disable key expiry** for `wrenway`. Otherwise the plugin says when the sign-in ends, from two weeks before. After that nothing at home can be reached from outside, and you sign in again at home.

## What it says

| It says | Do |
| --- | --- |
| Not signed in, or Signed out | **Sign in** |
| Approve the router, `192.0.2.0/24` or the exit node | **Open Tailscale**, and approve it as the step says |
| Sign the router for the tailnet lock | Sign it from a device that may: you turned Tailscale's tailnet lock on |
| Turn off randomizeClientPort in Tailscale to use home's internet | **Open Tailscale**, and take `randomizeClientPort` (or `randomize-client-port`) out of the access rules. While it is on, the router can't tell who at home would take the internet through it, so it isn't offered, from half a minute after it was turned on at the latest; the rest works. If it isn't there, restart the router |
| The sign-in ends on a date | **Open Tailscale**, and **Disable key expiry** for `wrenway` |
| Connected to example.com. Only the router can be reached, at https://wrenway | Choose the access groups to reach, if you want more than to manage the router |
| Connected to example.com. The router is at https://wrenway | Open that address outside, to manage the router. If the network isn't yours, **Remove** the plugin |
| Connected. Another machine serves the subnets. | Nothing: they are reached through that machine. The router takes over when it is gone, once its subnets are approved |
| Can't reach Tailscale | See whether the internet works. Devices already connected may go on for a while |
| Tailscale doesn't answer | Wait: it is started again by itself |
| Tailscale can't be set up | Restart the router. If it stays, please report it |

## What can be reached, and what can't

- **Of the home, only the chosen groups' addresses.** An access group that isn't chosen can't be reached, whatever Tailscale's own rules say: the router refuses it. A device you move out of a chosen group can be reached until it takes its new address.
- **The router itself,** always, at its address in Tailscale and at its address in a chosen group: its web UI, with the admin password, and its DNS, which looks up names on the internet. At its address in a group with a family filter, its DNS refuses what that group is refused.
- **Switches and access points** that you trust are on the Infrastructure network, which can't be chosen: their pages can't be reached from outside. One you don't trust is reached as any device in its group.
- **With the exit node** a device reaches the internet, and of the home still only the chosen groups.
- **Who may:** the devices of your Tailscale network, as its access rules say. By default that is all of them, and those of everyone you invited. Someone you only **shared** the router with reaches the router, but no group, and home's internet only if you allowed that when sharing. To let only some in, change the access rules in Tailscale.
- **A device at home that has Tailscale too** reaches the chosen groups and the router's sign-in page through it, whatever its own group may reach.
- **Your Tailscale account is a key to the home.** Whoever signs in to it can add a device of their own. Turn on two-factor sign-in where you sign in with (Google, Microsoft, Apple or another).

## A device is lost

1. Outside: remove it in Tailscale's list of machines. It is out within seconds, or, if Tailscale's service is down just then, once it is back. If the router's web UI was open on it, change the admin password too, which signs it out: there is no page for that yet, only the REST API (`PATCH /api/v1/accounts/root`).
2. At home: move it to the Black hole.

## Approving without Tailscale's page

Tailscale can approve the groups by itself, by a rule of yours (`autoApprovers`). It has to be written by hand into the network's access rules, with the subnets and who may have them approved, so it takes more than ticking them once, and pays off only if you choose other groups often:

```json
"autoApprovers": { "routes": { "192.0.2.0/24": ["you@example.com"] } }
```

## Limits

- **At home, a device outside looks like the router.** It is in no access group, so no schedule or pause of the home applies to it, and what it does isn't told apart from the router's own traffic. They all look the same, too: while one keeps trying wrong passwords, none of them can sign in. Remove it in Tailscale's list of machines. A browser that is signed in goes on, but for what asks for the password again, and nobody at home waits.
- **At home, Tailscale is no way around the internet being off.** A device whose group has no internet, or has it off now, can't use the router as its exit node either.
- **What is at home is opened by its address:** the router's DNS has no names for the devices there.
- **TCP, UDP and ping only.** What finds devices by asking the whole home, such as casting or a printer that is looked for, doesn't work.
- **It reaches in, not out:** nothing at home can start a connection to a device outside.
- **It takes the router's processor** to encrypt, so a small box is slower through it than without. Well over a hundred downloads left paused at once can fill the plugin's memory: it then starts again by itself, and connections through it are cut.
- **A router that is reinstalled or replaced** comes back as the same `wrenway`, signed in, from a configuration file with **Everything**. Turn the old router off first: two can't be the same machine. From one with **Settings** alone it signs in as a new machine: delete the old one in the list of machines.
- **Remove** erases the sign-in on the router, once the change is confirmed, but can't tell Tailscale: delete `wrenway` in the list of machines yourself. Installed again once it is gone, it signs in as a new machine.
- **New versions of Tailscale** come as new versions of the plugin, which you install with **Update**. The one in Tailscale's own list doesn't apply.

The router sends Tailscale no logs. Tailscale knows which machines are in your network, their addresses and the subnets you chose, but can't read the traffic.
