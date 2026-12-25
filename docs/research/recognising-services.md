# Recognising YouTube, Spotify, Roblox and Minecraft from the router

Findings for [#388](https://github.com/aquamoth/wrenway/issues/388), on the map [#372](https://github.com/aquamoth/wrenway/issues/372). They decide nothing; [#389](https://github.com/aquamoth/wrenway/issues/389) decides.

**Unfinished.** Part 1 was measured with a browser, on 25 December 2026. Part 2, the real apps on a real phone, waits for the owner's hands. Until then nothing here says how near "time" comes, nor how the two games look while they are played.

## How it was measured

Chrome 159 in a container with an IPv4 network of its own, as the router serves its LAN, and every packet recorded. Each session used one service, or none of them, so what a trace says can be held against what was really used. Each connection was then named in five ways, each on its own:

- **Lookup:** the last name this device asked for that was answered with this server's address.
- **Opening:** the server's name in the first packets of a TLS or QUIC connection.
- **Same server:** a connection with no name in its opening goes by this device's last named one to the same server.
- **Addresses:** the address blocks a service has registered.
- **nDPI 6.1,** the library.

## Part 1: in a browser

How much of a service's bytes each way finds alone:

| Session | MB | Lookup | Opening | Opening and same server | Addresses | nDPI |
| --- | --- | --- | --- | --- | --- | --- |
| YouTube, short videos | 22.5 | 99.8 % | 89.6 % | 100 % | 0 % | 89.6 % |
| YouTube, encrypted DNS on | 12.1 | 0 % | 100 % | 100 % | 0 % | 100 % |
| Spotify's web page, signed out | 9.3 | 100 % | 81.9 % | 100 % | 0 % | 81.9 % |
| Roblox's web pages | 39.7 | 100 % | 100 % | 100 % | 4.4 % | 100 % |
| Minecraft's web pages | 14.6 | 100 % | 100 % | 100 % | 0 % | 0 % |

**Mistaken for a service:** in 207 MB from 24 ordinary sites and 92 MB of Google's own services, only names that are the services' own: `pixels.spotify.com` (an advertising pixel on other sites, 0.03 MB), `accounts.youtube.com` (Google's sign-in) and YouTube's thumbnails among Google's search results (0.7 MB together). The first two belong on no list, and a thumbnail is why a minute needs a least amount.

**A phone nobody touches:** an emulated Android phone with the YouTube app, not signed in, lay idle for an hour and moved 1.9 MB. One connection was YouTube's, 44 KB as the recording began, just after the app had been open, and nothing for the 59 minutes after. A signed-in phone gets notifications too, so it may say more.

## What ruins it

- **Encrypted DNS** hides every lookup and no opening. A browser with it switched on was recognised all the same.
- **Encrypted names** (Encrypted Client Hello) hide the opening and no lookup. None of the four services publishes the key for it today, looked up on 25 December 2026. Discord does: its opening said only `cloudflare-ech.com`, and the lookup gave it away.
- **Both together** hide the service. So does a VPN, and Apple's iCloud Private Relay, which is part of a paid subscription.
- **A connection that moves.** Chrome moved a running QUIC connection to another port, with no new opening. Going by the same server finds it.
- **Shared servers.** The servers that deliver YouTube's videos deliver Google's app downloads as well (`gvt1.com` beside `googlevideo.com`). A server's address alone would count an app's update as YouTube.

## Minecraft's games

- **Java Edition** says what it is: its first packet names the server the player typed, unencrypted, in a form of its own, on any port. Checked against six public servers with the ping their server list sends. nDPI doesn't know it.
- **Bedrock Edition** (phones, tablets, consoles) changed in version 26.60, planned for 27 October 2026: servers are reached over WebRTC and no longer over RakNet ([GeyserMC](https://geysermc.org/blog/preparing-for-nethernet)). Rules written for its old port or protocol no longer fit. How it looks now is for part 2.

## What it costs

- **Counting per device and server** in nftables, beside today's counting per device: 0.25 to 0.3 µs a packet, as today's rule costs, and no more with 4000 servers in the set. Measured between two namespaces on a desktop computer. Full speed on a gigabit line is some 82,000 packets a second, so about 2.5 % of one such core. Not measured on the Raspberry Pi 5.
- **Reading the names** takes only the DNS answers and the first packets of each connection, which a filter in the kernel picks out.
- **nDPI** took 0.5 to 0.9 µs a packet on the same computer, once the packets are out of the kernel, some 100 MB of memory and more, and 14 MB on the disk.

## nDPI, and the lists there are

| | From | Terms | For us |
| --- | --- | --- | --- |
| [nDPI](https://github.com/ntop/nDPI) | ntop, Italy | LGPL v3; since 6.0 some parts need a paid licence for business use | Found no more than the opening's name does, and doesn't know Minecraft |
| [AdGuard's services](https://github.com/AdguardTeam/HostlistsRegistry) | AdGuard, Cyprus | GPL v3 | 148 services with their names, all four among them, but its terms don't fit ours |
| One of our own | | | About ten names for each service |
