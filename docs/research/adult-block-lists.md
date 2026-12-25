# Block lists for adult sites, and what gets around them

Research for [#381](https://github.com/aquamoth/wrenway/issues/381), 25 December 2026. It names no adult site. "Measured" means tried for this document; the rest is what the makers say themselves.

## In short

- **The list: HaGeZi's NSFW list.** One maintainer in Germany, GPL-3.0, updated several times a day, 316,000 names in 5 MB. It knows 94% of the popular sites that two family resolvers agree are adult. The router downloads it from the source; Wrenway doesn't ship it.
- **How: tagged local zones in Unbound.** The list is in memory once, whatever the number of groups: 175 MiB for 316,000 names. Response policy zones take twice as much, and three times as long to load.
- **What the router can close without breaking other things:** DNS servers typed in by hand, encrypted DNS in browsers and phones, iCloud Private Relay, and the built-in VPN of Firefox and Opera by name.
- **What it can't:** mobile data, a VPN app that isn't on a list, and a site that is on no list yet.
- **On a small x86 box** (Core i3-7100U, 4 GB) the list takes the same memory and is ready in 1.5 s. The Raspberry Pi 5 is not measured yet.

## The lists

| List | Who and where | Licence | Names | Updated |
| --- | --- | --- | --- | --- |
| [HaGeZi NSFW](https://github.com/hagezi/dns-blocklists) | one person, Germany (profile) | GPL-3.0 | 315,681 | several times a day |
| [OISD NSFW](https://oisd.nl) | one person, Helmond, the Netherlands (profile) | GPL-3.0 | 507,488 | at least daily |
| [IPFire DBL, Pornography](https://www.ipfire.org/dbl) | the IPFire firewall project, Germany; still a beta | CC BY-SA 4.0 | 306,260 | when it changes |
| [UT1, adult](https://dsi.ut-capitole.fr/blacklists/) | Université Toulouse Capitole, France | CC BY-SA 4.0 | 4,599,292 | about daily |
| [Bon-Appetit porn-domains](https://github.com/Bon-Appetit/porn-domains) | anonymous, no place given | CC BY-SA 4.0 | 443,087 | daily |
| [ShadowWhisperer, Adult](https://github.com/ShadowWhisperer/BlockLists) | one person, place given as "Earth" | Unlicense | 218,013 | several times a week |
| [StevenBlack, porn only](https://github.com/StevenBlack/hosts) | one person, Canada | MIT | 64,339 | several times a week |

The Block List Project was archived in October 2026, and Shallalist and others are gone.

**Made in China?** No maintainer above is known to be based there. Two lists are merged from others whose origin is unclear, which counts against them:

- **OISD** takes in about 95 lists. One is `v2fly/domain-list-community`, of a project that gives its place as "Mars".
- **Bon-Appetit** takes in that one too, and several rule sets of the same family with no place given.
- **HaGeZi's NSFW list** has two sources besides its own additions: NetAPI (CodeRockers Ltd, Cyprus) and ShadowWhisperer (place unclear: "Earth").

### How often each is right

Measured: the 10,000 most popular names of the [Tranco](https://tranco-list.eu) ranking, and every name among the first 100,000 that is on some list, 13,890 in all, were asked of Cloudflare's and OpenDNS's family resolvers. Both said adult for 3,077, and at least one for 3,810.

| List | Finds, of those both call adult | Finds, of those either does | Lists, though neither does |
| --- | --- | --- | --- |
| **HaGeZi** | **94%** | **87%** | 410 of 3,728 |
| Bon-Appetit | 93% | 87% | 643 of 3,951 |
| OISD | 90% | 80% | 189 of 3,254 |
| IPFire | 78% | 73% | 398 of 3,186 |
| ShadowWhisperer | 74% | 68% | 181 of 2,752 |
| StevenBlack | 55% | 50% | 113 of 2,015 |
| UT1 | 47% | 43% | 153 of 1,794 |

These are popular sites only. Nobody knows how many there are on the long tail, so no list can say what share it has of all.

**What is wrong in them,** from reading the 45 most popular names of each last column:

- **HaGeZi:** dating apps, chat with invented characters, comics and drawings, and servers that adult sites load from. No news, school or shopping giants. A comics site many teenagers read is on it, so an owner needs a way to allow a site.
- **OISD:** the fewest, but some large companies' names.
- **IPFire:** a site for Minecraft add-ons, a newspaper, magazines and a photo library. Not good enough yet.
- **Bon-Appetit:** a large blog host and many advertising companies.

HaGeZi's tracker has 59 reports with "nsfw" in the title since June 2026. Of the 15 looked at, 14 were closed within a day and one took four.

**It can jump.** HaGeZi's list went from 102,000 names to 328,000 on 20 December 2026, when a source was added. Four days later 15,000 went away in a day. So the router needs an upper limit, and keeps the list it has when a new one is over it.

### May Wrenway use it?

- **Download it:** yes. The router fetches it from the maintainer, as every ad blocker does, and Wrenway passes nothing on. GitHub, or a mirror, then sees that the household's address fetched this list.
- **Ship it in the plugin:** GPL-3.0 allows it, with the licence and its terms on the list. But the plugin file would then mix GPL data with Wrenway's own licence, and the list would be old by the time it is installed. Downloading avoids both.
- Name the list and its licence where the owner sees them.

This is a reading of the licences, not a lawyer's.

### Other kinds of lists

All in the same format, so each is one more list for the same mechanism. HaGeZi has gambling, social media, piracy, advertising and trackers, and IPFire has violence, games, dating and streaming too. Violence is thin everywhere (IPFire: 295 names).

## What it costs in Unbound

Measured in Debian 13's Unbound (1.26.3), with the HAL's settings and three group listeners. The memory is the same on both computers; the times are of one core of a fast desktop processor (Ryzen 9 7950X), and of a small x86 box running Wrenway (Core i3-7100U, 4 GB), beside its own resolver:

| | Memory | Ready after, desktop | Ready after, small x86 box |
| --- | --- | --- | --- |
| No list | 17 MiB | 0.01 s | 0.02 s |
| **HaGeZi, tagged local zones, any number of groups** | **191 MiB** | **0.7 s** | **1.5 s** |
| HaGeZi, response policy zone | 381 MiB | 2.0 to 2.7 s | 5.6 s |
| HaGeZi, in one group's view | 142 MiB | 0.4 to 0.6 s | |
| HaGeZi, in three groups' views | 345 MiB | 1.2 to 1.6 s | |
| OISD, tagged local zones | 299 MiB | 1.1 to 1.6 s | 2.5 s |
| OISD, response policy zone | 605 MiB | 3.6 to 4.7 s | |
| UT1, tagged local zones | 2,705 MiB | 13 to 17 s | |
| UT1, response policy zone | 5,521 MiB | 51 to 55 s | |

- **Tagged local zones win.** `define-tag`, `local-zone-tag` on each name and `interface-tag` on a group's listener. They work with the view each group has already (`view-first: yes`): the appliance's own names still answer.
- A listed name and everything under it is "no such name", for every kind of lookup. The other groups and the LAN's listener aren't touched.
- **A new list into a running Unbound:** `unbound-control fast_reload` swaps the list, and which groups have it, with no pause: the slowest answer took 24 ms on the desktop. But it holds both lists meanwhile and never gives the memory back: 518 MiB from then on, or 343 with `MALLOC_ARENA_MAX=1`. A restart takes as long as loading, loses the cache, and stays at 191.
- `reload_keep_cache` paused DNS for 0.95 s and, in the one test, left the group that had the list before still blocked. Not to be used.
- **An allowed name:** a `transparent` zone with the same tag opens one name under a listed one. The same line in the group's view doesn't.
- **`.test` can't be used to try it:** Unbound answers all of it "no such name" by itself. `example.com` and `example.net` work.

## Safe search

Each of these is a name that the search engine answers with its strict mode; the network answers the ordinary name with a `CNAME` to it. Measured: Unbound does it with a tagged `redirect` zone, for the chosen groups alone.

| | Ordinary names | Answered with |
| --- | --- | --- |
| Google | `www.google.com` and its [country names](https://www.google.com/supported_domains), 187 in all | `forcesafesearch.google.com` ([Google](https://support.google.com/websearch/answer/186669)) |
| Bing | `www.bing.com`, `edgeservices.bing.com` | `strict.bing.com` ([Microsoft](https://support.microsoft.com/en-us/topic/946059ed-992b-46a0-944a-28e8fb8f1814)) |
| DuckDuckGo | `duckduckgo.com` | `safe.duckduckgo.com` ([DuckDuckGo](https://duckduckgo.com/duckduckgo-help-pages/features/safe-search)) |
| YouTube | five names, such as `www.youtube.com` | `restrict.youtube.com` (strict) or `restrictmoderate.youtube.com` ([Google](https://support.google.com/a/answer/6214622)) |

- **Without it a blocked site's pictures still show in an image search.** For the search engines it costs nothing else.
- **YouTube is another matter.** Its Restricted Mode hides many ordinary videos and all comments, so children notice it at once. It isn't about adult sites, which YouTube has none of.
- Other search engines have no such name. HaGeZi has a list of 100 of them, to block.

## What gets around it

Measured with real browsers behind a resolver that refused `example.com`: Chromium and Firefox ESR from Debian 13.

| Way around | Can the router close it? | Breaks |
| --- | --- | --- |
| **A DNS server typed in by hand** (8.8.8.8) | Yes: the group's DNS (port 53) to any address goes to the router's own resolver, as a captive group's does today | Nothing |
| **Asking the router at another of its addresses** | Yes, by the same rule | Nothing |
| **Browsers as installed** | Nothing to close: both refused the site | |
| **Encrypted DNS chosen in the browser** | Yes, by refusing the providers' names. Chromium with Google's or Cloudflare's, and Firefox on Max Protection, got the site before and not after | That browser opens nothing until the setting is taken back |
| **The same, as an address** (`https://1.1.1.1/…`) | Only by dropping the addresses. Refusing names didn't stop it; dropping six well-known addresses did | Nothing seen: those addresses serve only DNS |
| **Private DNS on Android** (port 853) | Yes, by refusing port 853. The "Automatic" setting falls back to the router's | A phone with a provider typed in has no internet until it is taken back |
| **iCloud Private Relay** (paid iCloud+) | Yes: "no such name" for `mask.icloud.com` and `mask-h2.icloud.com`, which is [Apple's own way](https://developer.apple.com/icloud/prepare-your-network-for-icloud-private-relay/) | The phone says that Private Relay is off on this network |
| **Firefox's built-in VPN** ([free](https://blog.mozilla.org/en/firefox/built-in-vpn/), since 2026 on phones too) and **Opera's** | By refusing their names, which are on HaGeZi's list. Not tried | |
| **VPN apps** | The known ones, by name. Any other, no | Those VPNs, for that group |
| **An address typed in instead of a name** | No, and few sites open that way | |
| **Mobile data, a neighbour's Wi-Fi** | Never: it doesn't pass the router | |

- **HaGeZi has these names as a list too:** encrypted DNS alone (3,591 names), or with VPNs, Tor and web proxies (15,435). Among its popular names are only such services, but also some that adults use for work, so it belongs to the children's group and not to all.
- **IPv6** isn't a way around yet: the router serves none on the LAN.
- **It stops accidents and the curious, not a determined teenager.** The owner should be told so where they switch it on.

## The other way: a public family resolver

The children's lookups go to a resolver such as Cloudflare's or DNS4EU's, which refuses adult sites itself.

- **For:** no list, no memory, nothing to update.
- **Against:** its operator is told every name the children look up, with the household's address. Unbound can't forward one group's lookups elsewhere, so it takes a second resolver or a detour past the router's, and then the router's own names are gone. The owner can't allow a site.
- **No better at it:** [AV-Comparatives](https://www.av-comparatives.org/wp-content/uploads/2025/09/avc_dns_eval_2025.pdf) tried six in July 2025 on 1,000 adult sites. They stopped between 52% and 92%, with no false alarm among 200 children's sites.

Not recommended.

## What this means for a plugin

- **The plugin can** fetch the list, check it, keep the last good one, hold the settings and say how it goes.
- **It can't** refuse a name, redirect the group's DNS, or drop port 853: that is the router's resolver and firewall, so the HAL's.
- **5 MB doesn't fit** in a plugin's answer, which is at most 64 KiB, so a list has to come in pieces or as a file.
- **The memory is Unbound's, not the plugin's,** so what the plugin says it needs has to count it.
