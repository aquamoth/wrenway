# Tailscale

Reach home, and manage your router, from your own phone and computers, wherever they are. The plugin makes the router a machine in your [Tailscale](https://tailscale.com) network, so you need an account there, and Tailscale's app on each device you take along. No port is opened towards the internet.

## Set it up

1. **Settings › Plugins › Tailscale › Install.**
2. **Sign in** opens Tailscale. Sign in with the account your devices use. The router appears there as `wrenway`.
3. **Manage the router from outside:** open `https://wrenway` on a device with Tailscale, and sign in with the admin password. The plugin shows the address, which is another if you already had a machine called `wrenway`. The browser warns about the router's certificate the first time, as it did at home.
4. **Reach these from outside:** choose the access groups. None is chosen at first, and then only the router can be reached.
5. **Approve** what you chose. The plugin says so, with a link to Tailscale's list of machines: open `wrenway` there, then **Edit route settings**, and tick what is new. Tailscale asks again when you choose another group.

Then open what you want by its address, such as `192.0.2.20`. A device needs nothing set up, except one with Linux, which takes the home's addresses after `tailscale set --accept-routes`.

**Use home's internet from outside** makes the router an exit node: a device that chooses it in Tailscale's app has all its traffic go through home, as if it were there. It is approved in the same place.

**Tell Tailscale to keep the router signed in:** a sign-in lasts 180 days there. In the list of machines, **Disable key expiry** for `wrenway`. Otherwise the plugin says when the sign-in ends, from two weeks before. After that nothing at home can be reached from outside, and you sign in again at home.

## What it says

| It says | Do |
| --- | --- |
| Not signed in, or Signed out | **Sign in** |
| Approve the router, its subnets, or it as exit node | **Open Tailscale**, and approve it |
| Sign the router for the tailnet lock | Sign it from a device that may: you turned Tailscale's tailnet lock on |
| The sign-in ends on a date | **Open Tailscale**, and **Disable key expiry** for `wrenway` |
| Connected. The router is at https://wrenway | Open that address outside, to manage the router |
| Connected. Another machine serves the subnets. | Nothing: they are reached through that machine. The router takes over when it is gone, once its subnets are approved |
| Can't reach Tailscale | See whether the internet works. Devices already connected may go on for a while |
| Tailscale doesn't answer | Wait: it is started again by itself |
| Tailscale can't be set up | Restart the router. If it stays, please report it |

## What can be reached, and what can't

- **Of the home, only the chosen groups' addresses.** An access group that isn't chosen can't be reached, whatever Tailscale's own rules say: the router refuses it.
- **The router itself,** always: its web UI, with the admin password, at its address in Tailscale and at its address in a chosen group.
- **Switches and access points** have their addresses in the group the infrastructure is in. Choose that group, and their pages can be reached too.
- **With the exit node** a device reaches the internet, and of the home still only the chosen groups.
- **Who may:** the devices of your Tailscale network, as its access rules say. By default that is all of them, and those of anyone you shared the router with.

## Limits

- **At home, a device outside looks like the router.** It is in no access group, so no schedule or pause of the home applies to it, and what it does isn't told apart from the router's own traffic.
- **Names such as `nas.home.arpa` don't work outside,** unless the device uses the exit node. Use addresses.
- **TCP, UDP and ping only.** What finds devices by asking the whole home, such as casting or a printer that is looked for, doesn't work.
- **It reaches in, not out:** nothing at home can start a connection to a device outside.
- **It takes the router's processor** to encrypt, so a small box is slower through it than without. Well over a hundred downloads left paused at once can fill the plugin's memory: it then starts again by itself, and connections through it are cut.
- **Remove** erases the sign-in on the router but can't tell Tailscale: delete `wrenway` in the list of machines yourself. Installed again, it signs in as a new machine.
- **New versions of Tailscale** come as new versions of the plugin. The one in Tailscale's own list doesn't apply.

The router sends Tailscale no logs. Tailscale knows which machines are in your network, their addresses and the subnets you chose, but can't read the traffic.
