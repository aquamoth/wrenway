# Telling from the router which sites and apps a device uses, and for how long

Findings for [#388](https://github.com/aquamoth/wrenway/issues/388), on the map [#372](https://github.com/aquamoth/wrenway/issues/372). They decide nothing; [#389](https://github.com/aquamoth/wrenway/issues/389) decides.

**Every domain counts, not a list of chosen services** (the owner, 25 December 2026). The trial began with four services, and the tables under "Naming a connection" still show them; everything after that is about domains.

## In short

- **The router can put a domain on every byte** of ordinary browsing, without opening any traffic. Only a virtual private network, iCloud Private Relay, or encrypted DNS and encrypted names together, hide it.
- **Showing every domain would be noise:** 24 sites in 9 minutes used 246 domains. A rule without any list brings that to 29: a domain has a minute when it moved at least 100 KB in it, and at least a tenth of what the device moved.
- **The minutes are right for video, live streams, radio, music and reading,** within a few minutes on ten. Little or nothing is counted while a video is paused. They are too few where a whole hour is downloaded at once, and for a very quiet game such as chess.
- **Big services deliver from domains nobody knows,** such as `ttvnw.net` for Twitch and `googlevideo.com` for YouTube. A small table that joins them under one name is needed. What isn't in it shows as its own domain, so the table never decides what is tracked.
- **The bytes have to be counted for each connection,** since servers are shared. The kernel can do that by itself at no cost that could be measured.
- **Not measured:** apps on a real phone, Roblox and Minecraft while they are played, and the load on the Raspberry Pi 5.

## How it was measured

Chrome 159 in a container with an IPv4 network of its own, as the router serves its LAN, and every packet recorded, on 25 December 2026. Each session used one thing, so what a trace says can be held against what was really used. A domain is the part that is registered (`bbc.co.uk` for `www.bbc.co.uk`), by the ICANN part of the [Public Suffix List](https://publicsuffix.org/). Its private part must be left out: it makes a domain of its own of every name under `googleapis.com`.

## Naming a connection

- **Lookup:** the last name this device asked for that was answered with this server's address.
- **Opening:** the server's name in the first packets of a TLS or QUIC connection.
- **Same server:** a connection with no name in its opening goes by this device's last named one to the same server.
- **Addresses:** the address blocks a service has registered.
- **nDPI 6.1,** the library.

How much of a service's bytes each way finds alone:

| Session | MB | Lookup | Opening | Opening and same server | Addresses | nDPI |
| --- | --- | --- | --- | --- | --- | --- |
| YouTube, short videos | 22.5 | 99.8 % | 89.6 % | 100 % | 0 % | 89.6 % |
| YouTube, encrypted DNS on | 12.1 | 0 % | 100 % | 100 % | 0 % | 100 % |
| Spotify's web page, signed out | 9.3 | 100 % | 81.9 % | 100 % | 0 % | 81.9 % |
| Roblox's web pages | 39.7 | 100 % | 100 % | 100 % | 4.4 % | 100 % |
| Minecraft's web pages | 14.6 | 100 % | 100 % | 100 % | 0 % | 0 % |

Any domain at all, by the opening, else the lookup, else the same server:

| Session | MB | With a domain |
| --- | --- | --- |
| 24 ordinary sites | 207 | 100 % |
| Google's own services | 92 | 100 % |
| The four sessions above without encrypted DNS | 171 | 100 % |
| Ordinary sites, encrypted DNS on | 37 | 82.6 %, the rest under encrypted names |
| An Android phone nobody touches, an hour | 1.9 | 99.99 % |

## Which domains to show

24 ordinary sites in 9 minutes used 246 domains: advertising, measuring, fonts, consent dialogs. How many are left by a few rules, each asked minute by minute:

| A domain has the minute when it moved | Domains | Minutes given out |
| --- | --- | --- |
| at least 100 KB | 80 | 111 |
| at least 100 KB, and isn't on an advertising list of 3,571 names | 68 | 92 |
| **at least 100 KB and a tenth of the device's minute** | **29** | **32** |
| at least 100 KB and a quarter of the device's minute | 8 | 8 |
| the most of all | 9 | 9 |

The tenth does far more than the advertising list and needs no upkeep. A quarter loses sites that were really read.

## Minutes

Kilobytes a minute, then the minutes counted by the rule above, with a service's own domains joined and gaps of up to five minutes between two such minutes bridged:

| Used | Really | A playing minute | A minute paused, page open | Counted |
| --- | --- | --- | --- | --- |
| Video (SVT Play) | 10 min | 13,000 to 28,000 | under 1 | 11 |
| Live stream (Twitch) | 10 min | 12,000 to 17,000 | 45 to 280 | 14 |
| Radio (Sveriges Radio) | 10 min | 2,500 to 4,400 | 55 | 11 |
| Reading (Wikipedia, four articles) | 8 min | 0 to 1,100 | | 7 |
| Music, song by song (freemusicarchive.org) | 19 min | 0 to 10,300 | | 18 |
| Audio book (archive.org) | 16 min | 8,000 for a chapter of 11 minutes, then 1 | | 5 |
| Watching chess (lichess.org) | 8 min | 5 to 80, 570 at the start | | 1 |

- **The minute too many** is the clock: ten minutes from half past a minute touch eleven.
- **A page left open** may go on fetching: Twitch got 3 of the 4 minutes its stream was paused, for the pictures around it.
- **A video advertisement counts as a site.** The music page played one beside the songs all the time, and its domain, `connatix.com`, got 15 minutes of its own. It is on the advertising list, so the table that joins domains can call such ones advertising.
- **Bridging** is what makes music and reading right. Ten minutes instead of five would mend the book, and would join two visits that had nothing to do with each other.
- **A least amount of 50 KB** gives chess 6 of its 8 minutes, and the paused radio 3 it shouldn't have.
- **A phone nobody touches** got 2 minutes in an hour, both Google's own upkeep. It wasn't signed in; one with an account does more.
- **It is always time on the network,** not time in front of the screen: music plays in a pocket, and a game without a network isn't seen at all.

## Names nobody knows

Where the minutes above landed: Twitch's on `ttvnw.net`, YouTube's on `googlevideo.com`, Roblox's on `rbxcdn.com`, Spotify's on `scdn.co`, and SVT Play's and the radio's on `svt.se` and `sr.se`. For well-known services a table joins such domains under the name people use. Lists that exist don't fit:

| | From | Terms | For us |
| --- | --- | --- | --- |
| [nDPI](https://github.com/ntop/nDPI) | ntop, Italy | LGPL v3; since 6.0 some parts need a paid licence for business use | Found no more than the opening's name does, and doesn't know Minecraft |
| [AdGuard's services](https://github.com/AdguardTeam/HostlistsRegistry) | AdGuard, Cyprus | GPL v3 | 148 services with their names, but its terms don't fit ours |
| One of our own | | | Up to ten names for each service |

**Servers with no name at all.** An app may get a server's address from its own service and never look up a name: games and voice calls do. Reverse names help little: nothing for Roblox's addresses or Discord's. Roblox has address blocks of its own, which the same table can hold. The rest can only be shown as traffic without a name.

## What ruins it

- **Encrypted DNS** hides every lookup and no opening. A browser with it switched on was recognised all the same.
- **Encrypted names** (Encrypted Client Hello) hide the opening and no lookup: such an opening says only `cloudflare-ech.com`, and the lookup gives it away.
- **Both together** hide the site. So does a virtual private network, and Apple's iCloud Private Relay, which is part of a paid subscription.
- **A connection that moves.** Chrome moved a running QUIC connection to another port, with no new opening. Going by the same server finds it.
- **Shared servers.** The servers that deliver YouTube's videos deliver Google's app downloads as well (`gvt1.com` beside `googlevideo.com`), and Minecraft's pages come from the same servers as its maker's other services. So the bytes have to be counted for each connection. Counted for each server, and named by the newest connection to it, 5 % of the ordinary sites' bytes got another domain, and 68 % of Minecraft's.

## Minecraft's games

- **Java Edition** says what it is: its first packet names the server the player typed, unencrypted, in a form of its own, on any port. Checked against six public servers with the ping their server list sends.
- **Bedrock Edition** (phones, tablets, consoles) changed in version 26.60, planned for 27 October 2026: servers are reached over WebRTC and no longer over RakNet ([GeyserMC](https://geysermc.org/blog/preparing-for-nethernet)). How it looks now isn't known.

## What it costs

- **Counting per connection:** the kernel does it itself once told to (`nf_conntrack_acct`). It cost less than the measurement could tell, under 0.1 µs a packet, and listing 8000 connections with their bytes took 40 ms. A connection that ends between two listings is told by an event with its last count.
- **Counting per device and server** in nftables instead: 0.25 to 0.3 µs a packet, as today's rule per device costs, and no more with 4000 servers in the set.
- Both were measured between two namespaces on a desktop computer, not on the Raspberry Pi 5. Full speed on a gigabit line is some 82,000 packets a second.
- **Reading the names** takes only the DNS answers and the first packets of each connection, which a filter in the kernel picks out.
- **nDPI** took 0.5 to 0.9 µs a packet on the same computer, once the packets are out of the kernel, some 100 MB of memory and more, and 14 MB on the disk.
