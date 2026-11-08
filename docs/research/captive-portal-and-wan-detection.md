# Research: captive portal and WAN detection at first boot

Research date: 2026-11-08. Ticket: #6. Scope: the network side of first boot on a two-NIC x86 box running Linux. WebAuthn inside captive-portal browsers belongs to #5.

**Question.** On first boot every port acts as a captive portal. How do we make phones and computers open the setup page reliably? How do we find the port with internet so that it becomes the WAN? How do we keep forwarding blocked while serving exactly one client?

Markers:

- **[tested]**: I ran it myself, in a network-namespace lab on an Ubuntu-based Linux desktop (see [section 7](#7-lab-notes)), or with `curl` against the public endpoint.
- **[unverified]**: no primary source found. It comes from my own understanding, a user report or a secondary source.
- Claims taken from source code cite the file. Source code was read on its main branch on the research date.

---

## TL;DR

- **Offline, only classic interception works.** RFC 8910 and RFC 8908 need an HTTPS API with a certificate the client trusts ([RFC 8908 §4.1](https://www.rfc-editor.org/rfc/rfc8908#section-4.1)). A fresh box with no name can't get one: public CAs may not issue for private IPs or internal names ([CA/B Forum BR §4.2.2](https://github.com/cabforum/servercert/blob/main/docs/BR.md)). So answer every DNS query with one address and send every HTTP request a `302` to the setup page by IP literal. Don't send DHCP option 114 at first boot.
- **Each OS probes a fixed plain-HTTP URL** and opens a portal window when the answer is wrong. Apple uses `captive.apple.com`, Android `connectivitycheck.gstatic.com`, Windows `www.msftconnecttest.com`, GNOME a distro-set URL. A wildcard interceptor catches them all, so we don't need a list [tested]. Answer with `302`. Android counts any 2xx–3xx except 204 as a portal, but `511` as a failure ([CaptivePortalProbeResult.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/common/captiveportal/src/android/net/captiveportal/CaptivePortalProbeResult.java)).
- **Phones and laptops keep using their other connection while ours is captive** ([NetworkRanker.java](https://android.googlesource.com/platform/packages/modules/Connectivity/+/refs/heads/main/service/src/com/android/server/connectivity/NetworkRanker.java), [NetworkManager.conf](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/man/NetworkManager.conf.xml)). The OS portal window is the reliable way in. Android closes that window by itself as soon as the network validates ([CaptivePortalLoginActivity.java](https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/refs/heads/main/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java)). So the owner's device must stay "captive" until the in-window step is done.
- **Serve first-boot pages over plain HTTP on an IP literal.** Android's portal window shows a certificate error page with no way to continue (same file). HSTS sites can't be intercepted at all. From Chrome 154 (planned for October 2026), Chrome warns before plain HTTP to public names but not to private IPs ([Chrome Security blog](https://blog.google/security/https-by-defau/)). Never tell the owner to "open any website".
- **Per port, listen before you serve.** On link-up, send a DHCPDISCOVER (and an IPv6 RS and a PPPoE PADI) before starting a DHCP server or the portal. If anything upstream answers, that port is upstream: no DHCP server, no portal, inbound closed. OpenWrt's dnsmasq start script does this same DHCP check ([dnsmasq.init](https://github.com/openwrt/openwrt/blob/main/package/network/services/dnsmasq/files/dnsmasq.init)) [tested in the lab].
- **An upstream with a working internet probe becomes the WAN.** Odd cases need rules: none (offline, so on a two-NIC box the WAN is "the port the owner isn't on"), PPPoE (found by PADO, needs credentials), two upstreams on the same segment (use one, never serve DHCP on the other), both ports upstream (no port left for setup), and late-booting modems (keep probing).
- **"One client" has no strong identifier on its own** ([RFC 8952 §3](https://www.rfc-editor.org/rfc/rfc8952#section-3)). Recommended: the claim goes to the first client that presses "Start setup", not the first that connects. Bind it to port, MAC, IP and a server-side session token. Add a one-time transfer link, an inactivity timeout and "reboot clears the claim". Show everyone else "setup in progress".
- **Prior art doesn't combine our three goals.** OpenWrt, OPNsense and pfSense use a fixed LAN IP with no portal. Consumer mesh systems need an app, a cloud account and working internet. eero accepts the modem on any port, which is the closest to auto-WAN ([eero](https://support.eero.com/hc/en-us/articles/207937603)).
- **Block forwarding with a reject, not a silent drop**, so HTTPS probes fail fast. The HTTP probe is what decides "portal" anyway [tested in the lab].

---

## 1. How each OS detects a captive portal

### 1.1 Summary table

| OS | Probe | "Online" answer | Treated as portal when | What opens | RFC 8910/8908 |
|---|---|---|---|---|---|
| iOS, iPadOS, macOS | `captive.apple.com` on ports 80 and 443 ([Apple](https://support.apple.com/en-us/101555)); `http://captive.apple.com/hotspot-detect.html` [tested] | `200` with a small "Success" HTML page [tested] | The probe is intercepted, on joining a network for the first time ([Apple developer news](https://developer.apple.com/news/?id=q78sq5rv)) | The captive portal login page ([Apple developer news](https://developer.apple.com/news/?id=q78sq5rv)) | Yes, since iOS 14 and macOS Big Sur, via DHCP or RA ([Apple developer news](https://developer.apple.com/news/?id=q78sq5rv)) |
| Android | HTTP `http://connectivitycheck.gstatic.com/generate_204` and HTTPS `https://www.google.com/generate_204` in parallel. Fallbacks `http://www.google.com/gen_204` and `http://play.googleapis.com/generate_204` ([config.xml](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/res/values/config.xml)) | `204` [tested] | The HTTP probe gets any 2xx–3xx except 204. A `200` with 4 bytes or less counts as failure ([NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java), [CaptivePortalProbeResult.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/common/captiveportal/src/android/net/captiveportal/CaptivePortalProbeResult.java)) | A "sign in" prompt by default (`CAPTIVE_PORTAL_MODE_PROMPT`, [NetworkStackUtils.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/networkstack/util/NetworkStackUtils.java)). It opens the CaptivePortalLogin app | DHCPv4 option 114 only. The RA option is a TODO ([IpClient.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/android/net/ip/IpClient.java), [Android 11 docs](https://developer.android.com/about/versions/11/features/captive-portal)) |
| Windows 10 and 11 | DNS for `www.msftconnecttest.com`, then `http://www.msftconnecttest.com/connecttest.txt`, then DNS for `dns.msftncsi.com` ([Microsoft Learn](https://learn.microsoft.com/en-us/troubleshoot/windows-client/networking/internet-explorer-edge-open-connect-corporate-public-network)) | `200` with "Microsoft Connect Test" ([NCSI overview](https://learn.microsoft.com/en-us/windows-server/networking/ncsi/ncsi-overview)) [tested] | The probe gets a response whose payload doesn't match ([NCSI overview](https://learn.microsoft.com/en-us/windows-server/networking/ncsi/ncsi-overview)) | The default browser, showing the sign-in page ([Microsoft Learn](https://learn.microsoft.com/en-us/troubleshoot/windows-client/networking/internet-explorer-edge-open-connect-corporate-public-network)) | No Microsoft document found. Community reports say Windows 11 ignores option 114 **[unverified]** |
| Linux with NetworkManager | The `[connectivity] uri`. It is unset upstream and set by the distro ([NetworkManager.conf](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/man/NetworkManager.conf.xml)). Examples: `http://nmcheck.gnome.org/check_network_status.txt`, `http://connectivity-check.ubuntu.com/` [tested] | Header `X-NetworkManager-Status: online`, or a body that starts with the expected text, or `204` for an empty expectation ([NetworkManager.conf](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/man/NetworkManager.conf.xml), [nm-connectivity.c](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/src/core/nm-connectivity.c)) | An unexpected body or an unexpected non-empty reply sets state `PORTAL` ([nm-connectivity.c](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/src/core/nm-connectivity.c)) | GNOME Shell shows a "Sign in to Network" notification. Clicking it opens the portal helper on NetworkManager's check URI, or on `http://nmcheck.gnome.org` if none is given ([network.js](https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/main/js/ui/status/network.js), [portalHelper](https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/main/js/portalHelper/main.js)) | NetworkManager knows option 114 by name but doesn't request it by default ([nm-dhcp-options.c](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/src/core/dhcp/nm-dhcp-options.c)). Nothing in its NEWS mentions RFC 8910 ([NEWS](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/NEWS)) |
| Chrome (desktop) | Its own detector, default `http://connectivitycheck.gstatic.com/generate_204` ([captive_portal_detector.cc](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/components/captive_portal/core/captive_portal_detector.cc)) | `204` | Used when pages fail to load, for example on TLS errors **[unverified]** | A captive-portal error page with a login link **[unverified]** | Not researched |
| Firefox | `captivedetect.canonicalURL` = `http://firefox-portal-detection.com/generate_204` ([all.js](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/all.js)) | `204` [tested] | Not read in source **[unverified]** | A notification bar **[unverified]** | Not researched |

All probe hosts above answered as expected over plain HTTP on the research date [tested]. None of `google.com`, `www.google.com`, `gstatic.com`, `apple.com` or `firefox.com` has a force-HTTPS entry in Chromium's HSTS preload list [tested, lookup in [transport_security_state_static.json](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/net/http/transport_security_state_static.json)]. That is why probes can be intercepted.

### 1.2 What makes each window open

- **Apple.** iOS and macOS send a probe when joining a network for the first time and show the login page if it is intercepted ([Apple developer news](https://developer.apple.com/news/?id=q78sq5rv)). A user on Apple's developer forums reports that joining by scanning a Wi-Fi QR code in the Camera app doesn't show the portal window until Settings > Wi-Fi is opened. Apple staff didn't confirm it ([forum thread](https://developer.apple.com/forums/thread/852321)) **[unverified]**. That matters if the setup Wi-Fi uses a QR code. Whether macOS opens the window on wired Ethernet: **[unverified]**.
- **Android.** NetworkMonitor runs the HTTP and HTTPS probes in parallel. A portal answer on the HTTP probe is conclusive at once. Otherwise a successful HTTPS probe means "validated". A failed HTTPS probe plus a successful HTTP probe means "partial connectivity" ([NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java), `sendHttpAndHttpsParallelWithFallbackProbes`). While in portal state it re-probes every 10 minutes (`CAPTIVE_PORTAL_REEVALUATE_DELAY_MS`, same file).
- **Android, private-IP rule.** There is an experiment flag. When it is on, a probe hostname that resolves to a private, link-local or ULA address means "no internet", not "portal" (`DNS_PROBE_PRIVATE_IP_NO_INTERNET_VERSION` in [NetworkStackUtils.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/networkstack/util/NetworkStackUtils.java), `hasPrivateIpAddress` in [NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java)). The force-enable overlay is `false` by default, and its comment warns that enabling it could misclassify valid portals ([config.xml](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/res/values/config.xml)). Whether Google has turned the experiment on for real devices: **[unverified]**. This affects how we answer DNS (section 3.1).
- **Android, Private DNS.** Probes run on a network handle that bypasses Private DNS (`getPrivateDnsBypassNetwork`, [NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java)). So a user's strict Private DNS setting doesn't stop portal detection.
- **Windows.** NCSI probes run when any network interface changes ([Microsoft Learn](https://learn.microsoft.com/en-us/troubleshoot/windows-client/networking/internet-explorer-edge-open-connect-corporate-public-network)). It sends IPv4 and IPv6 probes in parallel and either success counts ([NCSI overview](https://learn.microsoft.com/en-us/windows-server/networking/ncsi/ncsi-overview)).
- **GNOME.** The window doesn't open by itself. The user clicks a notification ([network.js](https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/main/js/ui/status/network.js)). Without a distro-configured URI, NetworkManager does no check at all ([NetworkManager.conf](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/man/NetworkManager.conf.xml)).

### 1.3 Captive networks don't become the default route

- RFC 8952 lets a device keep its default route on another network until the captive one is opened ("make before break", [RFC 8952 §2.1](https://www.rfc-editor.org/rfc/rfc8952#section-2.1)).
- Android ranks validated networks above unvalidated ones, unless the user accepted the unvalidated network ([NetworkRanker.java](https://android.googlesource.com/platform/packages/modules/Connectivity/+/refs/heads/main/service/src/com/android/server/connectivity/NetworkRanker.java), [FullScore.java](https://android.googlesource.com/platform/packages/modules/Connectivity/+/refs/heads/main/service/src/com/android/server/connectivity/FullScore.java)). A phone with mobile data keeps using it.
- The Android portal app binds itself to the captive network (`bindProcessToNetwork`, [CaptivePortalLoginActivity.java](https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/refs/heads/main/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java)). A normal browser tab is not bound. It may send even a request for the box's private IP over mobile data **[unverified]**.
- NetworkManager adds 20000 to the route metric of a device without full connectivity. A laptop on Wi-Fi with internet keeps that as its default route while a cable to the box is captive ([NetworkManager.conf](https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/man/NetworkManager.conf.xml)). The box's own subnet stays reachable through its connected route.

**So:** the OS portal window is the dependable entry point on phones. The IP literal is the fallback on laptops.

---

## 2. RFC 8910 and RFC 8908

### 2.1 What they define

- **RFC 8910** adds a "Captive-Portal" option: DHCPv4 option 114, DHCPv6 option 103 and IPv6 RA option 37. It carries the URI of a captive portal API ([RFC 8910 §2](https://www.rfc-editor.org/rfc/rfc8910#section-2)). It replaces RFC 7710, which used DHCP code 160 by mistake ([RFC 8910 §1](https://www.rfc-editor.org/rfc/rfc8910#section-1)).
- Servers MAY send option 114 unrequested ([RFC 8910 §2](https://www.rfc-editor.org/rfc/rfc8910#section-2)). The URI SHOULD NOT be an IP literal, with an exception for networks where DNS doesn't work until the portal is satisfied (same section).
- A network without a portal can send `urn:ietf:params:capport:unrestricted` to let clients skip detection (same section).
- RFC 8910 itself says portals will still need interception for legacy clients, and clients will still probe ([RFC 8910 §2](https://www.rfc-editor.org/rfc/rfc8910#section-2)).
- **RFC 8908** defines the API: a JSON document of type `application/captive+json` with a required `captive` boolean. Optional keys include `user-portal-url`, `venue-info-url`, `seconds-remaining`, `bytes-remaining` and `can-extend-session` ([RFC 8908 §5](https://www.rfc-editor.org/rfc/rfc8908#section-5)).
- The API MUST be reached over an `https` URI. The client MUST validate the certificate against the provisioned hostname. If validation fails, the client MUST ignore the API and falls back to the old behaviour ([RFC 8908 §4](https://www.rfc-editor.org/rfc/rfc8908#section-4), [§4.1](https://www.rfc-editor.org/rfc/rfc8908#section-4.1)). The `user-portal-url` MUST also be reached over TLS ([RFC 8908 §5](https://www.rfc-editor.org/rfc/rfc8908#section-5)).
- Android enforces the HTTPS rule in code. It rejects any non-`https` API URL except `localhost` on test networks ([NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java), `sendCapportApiProbe`). Apple says the API server "must be running on a host with TLS encryption" ([Apple developer news](https://developer.apple.com/news/?id=q78sq5rv)).

### 2.2 Why we can't use them at first boot

- A first-boot box has no public name and is often offline. A publicly trusted certificate needs one or the other.
- Public CAs "SHALL NOT issue Certificates containing Internal Names or Reserved IP Addresses" ([CA/B Forum BR §4.2.2](https://github.com/cabforum/servercert/blob/main/docs/BR.md)). So no certificate is possible for `192.168.x.1` or a made-up local name.
- A self-signed certificate fails validation, so clients ignore the API ([RFC 8908 §4.1](https://www.rfc-editor.org/rfc/rfc8908#section-4.1)).
- Sending option 114 with an unusable URI gains nothing. It also makes Android try the API before each HTTP probe, and stop trusting a successful HTTPS probe on its own (`isConclusiveResult`, `evaluateCapportResult`, [NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java)).
- **Recommendation:** don't send option 114 at first boot. Revisit it once the appliance has a trusted name and certificate. Ticket #5 explores that for WebAuthn.

### 2.3 Server-side facts for later

- dnsmasq has no name for option 114, but `--dhcp-option=114,"https://…"` works. It sent the option only to clients that listed 114 in their parameter request list [tested]. `--dhcp-option-force` sends an option even when not requested ([dnsmasq man page](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html)).
- RFC 8910 asks for identical URIs across DHCPv4, DHCPv6 and RA, and for at most 255 bytes ([RFC 8910 §2](https://www.rfc-editor.org/rfc/rfc8910#section-2)).

---

## 3. Interception: DNS, HTTP, HTTPS and HSTS

### 3.1 DNS

- **Wildcard answers.** dnsmasq's `--address=/#/<ip>` returns that IP for every name ([dnsmasq man page](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html)). In the lab, all four OS probe names resolved to the box. The answer TTL was 1 second with `--local-ttl=1` [tested]. A short TTL limits how long clients keep fake answers after setup ends.
- **Firefox's DoH canary.** Firefox disables its automatic DNS-over-HTTPS when `use-application-dns.net` returns NXDOMAIN or only local addresses ([DoHHeuristics.sys.mjs](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/doh/DoHHeuristics.sys.mjs)). `--address=/use-application-dns.net/` returned NXDOMAIN while the wildcard stayed in place [tested].
- **Android's private-IP experiment** (section 1.2) argues against answering probe names with a private IP. Two ways around it:
  - **When the WAN is up:** forward DNS upstream and answer honestly. Intercept only TCP port 80 with DNAT. No fake answers are needed.
  - **When offline:** fake answers are unavoidable. Answer with one fixed non-private address and DNAT TCP port 80 to the box. In the lab, the wildcard answered `192.0.2.1` and a DNAT rule sent port 80 to the box. The probe got the same `302` [tested]. `192.0.2.0/24` is a documentation block that "SHOULD NOT appear on the public Internet" ([RFC 5737 §3](https://www.rfc-editor.org/rfc/rfc5737#section-3)). Using it as an internal sinkhole is my own idea and unproven on devices **[unverified]**.
- AAAA queries: if the setup network sends no IPv6 router advertisements, clients only have link-local IPv6 and use IPv4 for probes **[unverified]**. Keeping first boot IPv4-only is simpler.

### 3.2 HTTP

- Answer every HTTP request on every Host with `302 Found` and `Location: http://<box-ip>/setup` (or similar). Add `Cache-Control: no-store`. In the lab the Android-style probe got exactly this [tested].
- By Android's rules a 3xx is a portal, and the redirect target becomes the login URL ([CaptivePortalProbeResult.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/common/captiveportal/src/android/net/captiveportal/CaptivePortalProbeResult.java), [NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java)).
- Avoid `511 Network Authentication Required`. It was made for portals ([RFC 6585 §6](https://www.rfc-editor.org/rfc/rfc6585#section-6)), but Android treats any status outside 200–399 as failure, not portal ([CaptivePortalProbeResult.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/common/captiveportal/src/android/net/captiveportal/CaptivePortalProbeResult.java)).
- Avoid a `200` with an empty or tiny body. Android counts a body of 4 bytes or less as failure ([NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java)).
- Use an IP literal in `Location`. It needs no DNS and Chrome treats private IPs as private sites ([Chrome Security blog](https://blog.google/security/https-by-defau/)). A friendly alias under `home.arpa`, which is reserved for home networks ([RFC 8375](https://www.rfc-editor.org/rfc/rfc8375)), can come later. How Chrome classifies such names: **[unverified]**.

### 3.3 HTTPS probes and blocked forwarding

- HTTPS can't be intercepted without a trusted certificate. The HTTPS probe should simply fail, and fail fast.
- With no listener on 443, the lab's HTTPS probe failed at once with "connection refused" [tested]. Forwarded traffic should be **rejected** (TCP reset or ICMP), not silently dropped, so clients don't wait for timeouts. Android doesn't need the HTTPS probe to finish once the HTTP probe says "portal" (`isConclusiveResult`, [NetworkMonitor.java](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java)).

### 3.4 HSTS and HTTPS-first browsers

- A site with HSTS can't be redirected. The browser refuses plain HTTP for it. Many big sites send HSTS: `www.apple.com` and `www.wikipedia.org` did on the research date [tested]. Whole TLDs such as `.dev` and `.app` are preloaded as force-HTTPS, as are `wikipedia.org` and `github.com` [tested, lookup in [transport_security_state_static.json](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/net/http/transport_security_state_static.json)].
- Chrome planned "Always Use Secure Connections" for public sites by default in Chrome 154, October 2026. It warns before the first plain-HTTP visit to a public site but not to private IPs or single-label names ([Chrome Security blog](https://blog.google/security/https-by-defau/)). Whether it shipped as planned: **[unverified]**. Either way, typing `example.com` now leads to a warning before the redirect.
- **So the setup instructions should say "open http://<ip>" and never "open any website".**

### 3.5 HTTPS on the setup page itself

- Android's portal window loads the page in a WebView. On a main-frame certificate error it shows its own error page. The code never calls `proceed()`, so the user can't continue ([CaptivePortalLoginActivity.java](https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/refs/heads/main/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java)). Newer builds can use a Custom Tab of the default browser instead, behind a feature flag and not with strict Private DNS (same file).
- GNOME's portal helper accepts any certificate and marks the page as insecure (`_onLoadFailedWithTlsErrors`, [portalHelper](https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/main/js/portalHelper/main.js)).
- Apple's portal window and self-signed certificates: **[unverified]**.
- **So the first-boot pages inside the portal window should be plain HTTP.** Steps that need a secure context, such as WebAuthn, belong to #5.

### 3.6 Leaving captivity

- Android's portal app re-checks the network on every page load and closes itself when the network validates ([CaptivePortalLoginActivity.java](https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/refs/heads/main/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java), `handleCapabilitiesChanged`).
- So the box decides when the window closes. As long as the owner's device still gets the `302`, the window stays. When the box lets that device's probes through, Android closes the window at the next re-check, and every page load in the window triggers one.
- After the root account exists, the owner's device needs real internet for the AI-link step, if a WAN exists. The box should open forwarding for that device only at a deliberate moment, after the in-window step says "done".
- Offline, there is no internet to open. Phones will show "no internet" and stay on mobile data (section 1.3). The owner then reaches the box by IP.

---

## 4. WAN detection per port

### 4.1 Proposed port state machine

1. **Link down:** idle.
2. **Link up → probing.** Before serving anything:
   - send a DHCPDISCOVER from `0.0.0.0` with the port's real MAC. RFC 2131 requires the zero source address ([RFC 2131 §4.1](https://www.rfc-editor.org/rfc/rfc2131#section-4.1)). Retry at about 4 s and 8 s, as RFC 2131 suggests (same section);
   - send an IPv6 Router Solicitation and listen for Router Advertisements ([RFC 4861](https://www.rfc-editor.org/rfc/rfc4861));
   - send a PPPoE PADI and listen for a PADO. Discovery needs no credentials ([RFC 2516 §5](https://www.rfc-editor.org/rfc/rfc2516#section-5)). `pppoe-discovery` does exactly this without starting a session ([pppoe-discovery(8)](https://github.com/ppp-project/ppp/blob/master/pppd/plugins/pppoe/pppoe-discovery.8)).
3. **Something answered → upstream.** No DHCP server, no DNS, no portal on this port. Inbound traffic is closed except DHCP, DHCPv6, ND and PPPoE discovery replies. Then:
   - take the DHCP lease (or note the PADO) and check internet: resolve and fetch several known probe URLs over plain HTTP and check the exact expected answer (section 1.1) [tested for the public endpoints];
   - expected answers → **WAN**;
   - a redirect or wrong body → **upstream has its own portal**, for example an ISP activation page or a hotel;
   - no answers → **upstream without internet**.
4. **Nothing answered → client side.** Start the DHCP server and the portal. Keep watching for foreign DHCP offers and RAs. A modem or ONT can boot after the box. If an upstream appears later, stop serving and go back to step 3.

OpenWrt does step 2 for DHCP. Its dnsmasq start script runs `udhcpc` once per interface. If another DHCP server answers, it logs "found already running DHCP-server … refusing to start, use 'option force 1' to override" ([dnsmasq.init](https://github.com/openwrt/openwrt/blob/main/package/network/services/dnsmasq/files/dnsmasq.init)). The lab repeated this. A DHCPDISCOVER from the box's port got an OFFER with server ID and router when an upstream server was present, and nothing in 8 s when the port faced a silent client [tested].

### 4.2 Not exposing the setup page to the WAN side

- Bind the portal's DNS and HTTP listeners only to addresses on client-side ports.
- Add nftables input rules that accept setup traffic only on client-side ports and only from the setup subnet.
- A modem in bridge mode can hand the box a public address. A setup page reachable there would be open to the internet with no password. That is the reason for the strict rule.
- Run no DHCP server on an upstream port. A box plugged into an existing home LAN would otherwise hand out leases to the household's devices and cut them off. OpenWrt's check exists for this reason ([dnsmasq.init](https://github.com/openwrt/openwrt/blob/main/package/network/services/dnsmasq/files/dnsmasq.init)).
- Use a short lease time during setup, for example 2 minutes, so that any wrongly served client recovers quickly. In the lab, dnsmasq served 2-minute leases [tested].

### 4.3 Odd cases

| Case | How to see it | Proposed handling |
|---|---|---|
| No port has an upstream (offline) | Step 2 finds nothing anywhere | All ports serve the portal. On a two-NIC box, once the owner claims setup on one port, propose the other port as WAN. OpenWrt's x86 default has `eth0` as LAN and `eth1` as WAN ([99-default_network](https://github.com/openwrt/openwrt/blob/main/package/base-files/files/etc/board.d/99-default_network)), a usable fallback. |
| One upstream with internet | Step 3 succeeds | WAN. The other port serves the portal. |
| PPPoE | PADO received, no DHCP | WAN candidate. Ask the owner for credentials in setup. |
| VLAN-tagged WAN or static IP | Nothing answers on the untagged port | Indistinguishable from "offline". The owner must enter it. eero, for example, configures PPPoE, static IP and VLAN in its app ([eero](https://support.eero.com/hc/articles/209605453)). |
| Upstream gives a private address | Lease in [RFC 1918](https://www.rfc-editor.org/rfc/rfc1918) space | Behind another router (double NAT). Works, but show it to the owner. |
| Upstream gives `100.64.0.0/10` | Lease in shared address space ([RFC 6598](https://www.rfc-editor.org/rfc/rfc6598)) | Carrier-grade NAT. Works for outbound traffic. Show it to the owner, since it matters for inbound VPN plugins. |
| Two ports see the same upstream | Same DHCP server ID or gateway MAC | Both are on one segment, for example an existing home LAN. Use one as WAN. Never serve DHCP on the other. |
| Two ports see different upstreams | Different server IDs and subnets | Dual WAN. Use the first that passes the internet check and ask the owner. |
| Both ports upstream on a two-NIC box | Step 3 on both | No port is left for the portal. The owner must unplug one cable. Tell them on the console where a display exists. |
| Upstream that blocks a new MAC | DHCP times out on a cable modem | eero's setup asks owners to power off the modem first ([eero](https://support.eero.com/hc/en-us/articles/207937603)). That modems bind to the first MAC they see: **[unverified]**. Show "restart your modem" as a hint. |
| Owner's laptop shares its internet | The laptop answers DHCP on the owner's port | The port looks upstream and the owner gets no portal. Rare. Show it on the console. |
| Setup subnet collides with upstream | The upstream lease is in the setup subnet | Choose the setup subnet only after step 3 so it can avoid the upstream's. OpenWrt and OPNsense both default to `192.168.1.1` ([config_generate](https://github.com/openwrt/openwrt/blob/main/package/base-files/files/bin/config_generate), [OPNsense](https://docs.opnsense.org/manual/install.html)). |

---

## 5. Prior art

| Product | First-boot address and credentials | Portal at first boot | How the WAN is chosen | Needs internet, app or account |
|---|---|---|---|---|
| OpenWrt (x86) | LAN `192.168.1.1` on `eth0` ([config_generate](https://github.com/openwrt/openwrt/blob/main/package/base-files/files/bin/config_generate), [99-default_network](https://github.com/openwrt/openwrt/blob/main/package/base-files/files/etc/board.d/99-default_network)). No root password. LuCI shows "There is no password set on this router" ([header.ut](https://github.com/openwrt/luci/blob/master/themes/luci-theme-bootstrap/ucode/template/themes/bootstrap/header.ut)) | None found **[unverified]** | Fixed: `eth1` is the WAN with DHCP. Wi-Fi stays disabled unless the board supplies an SSID and key ([mac80211.uc](https://github.com/openwrt/openwrt/blob/main/package/network/config/wifi-scripts/files/lib/wifi/mac80211.uc)) | No |
| OPNsense | LAN `192.168.1.1`, `root` / `opnsense` ([install docs](https://docs.opnsense.org/manual/install.html)) | None found **[unverified]** | Console prompt to assign interfaces. Defaults apply if ignored (same docs) | No |
| pfSense | Not read | Not read | Console auto-detection: unplug all cables, press `a`, plug in the WAN cable, wait for link-up ([Netgate docs](https://docs.netgate.com/pfsense/en/latest/install/assign-interfaces.html)) | No |
| eero | App only | No | "Plug the included Ethernet cable into any port on your eero" ([eero](https://support.eero.com/hc/en-us/articles/207937603)) | eero App and internet (same page) |
| Google Nest Wifi Pro | Google Home app, scan QR code or type setup code | No | Fixed WAN port. Modem must be online first ([Google](https://support.google.com/googlenest/answer/9548301?hl=en)) | App, Google Account, internet (same page) |
| Netgear (example: PR60X) | `https://www.routerlogin.net`, "a security message, which you can ignore". Default `admin` / `password`, then a new password is required ([Netgear KB](https://kb.netgear.com/000065726/How-do-I-install-my-PR60X-router-using-the-router-web-interface)) | Not stated | "The router detects your Internet connection" (same page) | No |

Lessons:

- None of these opens the setup page by itself on a phone while offline. That part is new for us.
- pfSense's link-up detection is a proven way to tell ports apart by physical action. It can double as proof of presence (section 6).
- OpenWrt's "don't serve DHCP if another server answers" is the safety rule we need on every port.
- OpenWrt keeps Wi-Fi off when it has no credentials to use. That supports treating the setup Wi-Fi as its own security decision.
- Consumer routers accept a certificate warning on a vendor name (Netgear). Consumer mesh systems avoid the browser entirely with an app and a cloud account. Neither fits an offline, open-source appliance.

---

## 6. What "only one client" can mean

### 6.1 What the box can see

On a client-side port the box sees the physical port, the client's MAC, its IP address and lease, and its HTTP requests. On a setup Wi-Fi it also sees the station association. RFC 8952 says a good identifier is unique, hard to spoof, and visible both to the API server and to the enforcement point ([RFC 8952 §3.2](https://www.rfc-editor.org/rfc/rfc8952#section-3.2)). Our box is both, so visibility is easy. Uniqueness and spoofing are the hard parts.

### 6.2 Options and their weaknesses

| Option | What it means | Weaknesses |
|---|---|---|
| First MAC address | The first MAC that gets a lease or talks HTTP | Visible to anyone on the segment and easy to copy **[unverified]**. RFC 8952 doesn't vouch for MACs and leaves them to its §3.2 criteria ([RFC 8952 §3.4.3](https://www.rfc-editor.org/rfc/rfc8952#section-3.4.3)). Any device that wanders onto the port claims it, even a printer or a household device served by mistake (section 4.2). Phones use per-network random MACs. On networks with weak or no security, Apple rotates them every 2 weeks ([Apple](https://support.apple.com/en-us/102509)). Android uses a persistent per-network MAC by default ([AOSP](https://source.android.com/docs/core/connect/wifi-mac-randomization-behavior)). Fine within one setup session. |
| First IP or lease | The first client to get an address | Same as MAC, plus IP spoofing on a shared segment ([RFC 8952 §3.4.2](https://www.rfc-editor.org/rfc/rfc8952#section-3.4.2)). |
| First session | A server-side token in a cookie, set on the first page view | Strong against other devices on the segment, if the page is the only way in. On Android the portal window is a separate app with its own WebView ([CaptivePortalLoginActivity.java](https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/refs/heads/main/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java)), so it likely doesn't share cookies with the normal browser **[unverified]**. Custom Tabs mode (see 3.5) would. Moving to a full browser, or from phone to laptop, then needs a transfer step. |
| Physical port | Only clients on a given port | Unspoofable while one device is on the port ([RFC 8952 §3.4.1](https://www.rfc-editor.org/rfc/rfc8952#section-3.4.1)). A switch on the port breaks uniqueness. RFC 8952 says state must be dropped when the attached device changes (same section). Doesn't cover Wi-Fi. |
| One Wi-Fi station | hostapd's `max_num_sta=1` on the setup SSID ([hostapd.conf](https://w1.fi/cgit/hostap/plain/hostapd/hostapd.conf)) | Blocks a second phone while the first stays associated. Anyone in range can be first. A phone that drops off frees the slot. |
| Code on the console | The box shows a short code on HDMI or serial that the owner types | Proves physical access. Many boxes are headless. A generic image can't print a per-device code on a label. |
| Physical action | Unplug and replug the cable on the claimed port, seen as link down and up, like pfSense's port detection ([Netgate docs](https://docs.netgate.com/pfsense/en/latest/install/assign-interfaces.html)) | Proves presence on a direct cable. Fails through a switch and on Wi-Fi. Using it as a claim step is my own idea **[unverified]**. |

### 6.3 Recommendation

1. **Claim on an explicit action.** The first client to press "Start setup" on the portal page holds the claim. Merely connecting or being probed claims nothing. OS probes from other devices don't block the owner.
2. **Bind the claim to several things.** Port, MAC, IP and a server-side session token. The setup API and any forwarding exception check all of them.
3. **Transfer on purpose.** The claimed session can show a one-time link or short code that moves the claim to another browser or device. This covers "portal window to full browser" and "phone to laptop". #5 may need it for WebAuthn.
4. **Release cleanly.** The claim ends after a period of inactivity, for example 10 to 15 minutes, on link-down of a claimed wired port, and on every reboot while no root account exists. A stuck or wrong claim then never bricks setup.
5. **Others see "setup in progress".** Show it with a hint: "If this isn't you, restart the box."
6. **Contested claims.** Where a display exists, offer the console code. Otherwise offer the cable replug.
7. **Default to wired on the two-NIC platform.** The setup Wi-Fi (later hardware) is the weak spot. Anyone in range can claim first, and an open SSID sends the suggested password in clear over the air. That needs its own decision (see open questions).

---

## 7. Lab notes

What I ran [tested], on the research date:

- **Setup.** Two network namespaces joined by a veth pair, created with `unshare -rn` (no root needed). The "box" had a private `/24` (`192.168.77.1`). The "client" was a nested namespace. dnsmasq 2.91 ran with `--address=/#/<ip>`, `--address=/use-application-dns.net/`, `--local-ttl=1`, a DHCP range with 2-minute leases and `--dhcp-option=114,…`. A small Python HTTP server answered every request with `302` to `/setup`.
- **DNS.** `connectivitycheck.gstatic.com`, `captive.apple.com`, `www.msftconnecttest.com` and `nmcheck.gnome.org` all resolved to the box, TTL 1 s. `use-application-dns.net` gave NXDOMAIN.
- **HTTP.** `GET http://connectivitycheck.gstatic.com/generate_204` got `302 Location: http://192.168.77.1/setup`.
- **HTTPS.** A connection to the box on 443 was refused at once.
- **DNAT variant.** With wildcard answers of `192.0.2.1` and an nftables `dnat` of TCP 80 to the box, the same probe got the same `302`. Forwarded traffic to other ports failed.
- **Option 114.** dnsmasq sent it when the DISCOVER's parameter request list included 114, and left it out otherwise.
- **WAN check.** A DHCPDISCOVER from the box's port got an OFFER (server ID, router) when a second dnsmasq acted as upstream, and nothing in 8 s otherwise. Caveat: my probe used a plain UDP socket, so its source was the box's address and I had to turn off `rp_filter`. A real implementation should send from `0.0.0.0` as RFC 2131 requires ([RFC 2131 §4.1](https://www.rfc-editor.org/rfc/rfc2131#section-4.1)).
- **Public endpoints.** `curl` against each probe URL in section 1.1 returned the documented answer.
- **Not tested:** any real phone, tablet or laptop. Every OS behaviour above comes from source or vendor docs.

The same namespace setup can become a VM-lab test for the port state machine.

---

## Open questions

1. **Android's private-IP experiment.** Is `dns_probe_private_ip_no_internet` on for current devices? Should offline fake answers use a non-private sinkhole address, and which one? Needs real-device tests.
2. **Apple portal window details.** Does it appear after a QR-code join? On macOS wired Ethernet? Does it close or show "Done" when probes start to succeed? Does it share cookies with Safari? Can it continue past a self-signed certificate? Needs device tests.
3. **Windows and RFC 8910.** No Microsoft document says whether Windows 11 uses option 114.
4. **Hand-off out of the portal window.** On Android, does a normal browser reach the box's IP while mobile data is on? This decides whether the transfer link (6.3) works on a phone. Ties to #5.
5. **Setup Wi-Fi security.** Open, Enhanced Open (OWE, [RFC 8110](https://www.rfc-editor.org/rfc/rfc8110)), or WPA2 with a key shown on the console? And how to stop a neighbour from claiming first.
6. **Both ports upstream on a two-NIC box.** Is a console message enough, or should one port fall back to serving the portal after a timeout?
7. **Which endpoints the box probes for its own internet check.** Vendor endpoints leak a little to Google, Apple or Microsoft. A project-run endpoint needs infrastructure. Neither works offline, which is fine.
8. **Timing.** How long to probe before serving DHCP on a port, and how often to re-probe while serving, given modems that boot slowly.
9. **When to release the owner's device from captivity** once the root account exists, given that Android closes the window on validation.
10. **Option 114 later.** Once the appliance has a trusted name and certificate (#5), should it advertise RFC 8910/8908, at least for the "unrestricted" URN after setup?

---

## Sources

RFCs and standards:

- RFC 8910, Captive-Portal Identification in DHCP and RAs: https://www.rfc-editor.org/rfc/rfc8910
- RFC 8908, Captive Portal API: https://www.rfc-editor.org/rfc/rfc8908
- RFC 8952, Captive Portal Architecture: https://www.rfc-editor.org/rfc/rfc8952
- RFC 6585 §6, 511 Network Authentication Required: https://www.rfc-editor.org/rfc/rfc6585#section-6
- RFC 2131, DHCP: https://www.rfc-editor.org/rfc/rfc2131
- RFC 2516, PPPoE: https://www.rfc-editor.org/rfc/rfc2516
- RFC 4861, IPv6 Neighbor Discovery: https://www.rfc-editor.org/rfc/rfc4861
- RFC 1918, private address space: https://www.rfc-editor.org/rfc/rfc1918
- RFC 6598, shared address space: https://www.rfc-editor.org/rfc/rfc6598
- RFC 5737, documentation address blocks: https://www.rfc-editor.org/rfc/rfc5737
- RFC 8375, `home.arpa`: https://www.rfc-editor.org/rfc/rfc8375
- RFC 8110, Opportunistic Wireless Encryption: https://www.rfc-editor.org/rfc/rfc8110
- CA/Browser Forum Baseline Requirements, §4.2.2: https://github.com/cabforum/servercert/blob/main/docs/BR.md

Apple:

- How to modernize your captive network (developer news): https://developer.apple.com/news/?id=q78sq5rv
- Use Apple products on enterprise networks: https://support.apple.com/en-us/101555
- Use private Wi-Fi addresses on Apple devices: https://support.apple.com/en-us/102509
- Developer forums, portal window after a QR-code join (user report): https://developer.apple.com/forums/thread/852321

Android (AOSP and Android docs):

- NetworkMonitor.java: https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java
- NetworkStack config.xml: https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/res/values/config.xml
- NetworkStackUtils.java: https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/networkstack/util/NetworkStackUtils.java
- CaptivePortalProbeResult.java: https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/common/captiveportal/src/android/net/captiveportal/CaptivePortalProbeResult.java
- DhcpPacket.java: https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/android/net/dhcp/DhcpPacket.java
- IpClient.java: https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/android/net/ip/IpClient.java
- CaptivePortalLoginActivity.java: https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/refs/heads/main/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java
- NetworkRanker.java: https://android.googlesource.com/platform/packages/modules/Connectivity/+/refs/heads/main/service/src/com/android/server/connectivity/NetworkRanker.java
- FullScore.java: https://android.googlesource.com/platform/packages/modules/Connectivity/+/refs/heads/main/service/src/com/android/server/connectivity/FullScore.java
- Android 11 captive portal API support: https://developer.android.com/about/versions/11/features/captive-portal
- MAC randomization behavior: https://source.android.com/docs/core/connect/wifi-mac-randomization-behavior

Microsoft:

- NCSI overview: https://learn.microsoft.com/en-us/windows-server/networking/ncsi/ncsi-overview
- A browser window opens when connecting to a network: https://learn.microsoft.com/en-us/troubleshoot/windows-client/networking/internet-explorer-edge-open-connect-corporate-public-network

Linux desktops:

- NetworkManager.conf man page source: https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/man/NetworkManager.conf.xml
- nm-connectivity.c: https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/src/core/nm-connectivity.c
- nm-dhcp-options.c: https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/src/core/dhcp/nm-dhcp-options.c
- NetworkManager NEWS: https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/blob/main/NEWS
- GNOME Shell portal helper: https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/main/js/portalHelper/main.js
- GNOME Shell network status: https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/main/js/ui/status/network.js

Browsers:

- Chromium captive_portal_detector.cc: https://chromium.googlesource.com/chromium/src/+/refs/heads/main/components/captive_portal/core/captive_portal_detector.cc
- Chromium HSTS preload list: https://chromium.googlesource.com/chromium/src/+/refs/heads/main/net/http/transport_security_state_static.json
- Chrome Security blog, "HTTPS by default" (2025-10-28): https://blog.google/security/https-by-defau/ (redirected from https://security.googleblog.com/2025/10/https-by-default.html)
- Firefox default prefs (all.js): https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/all.js
- Firefox DoHHeuristics.sys.mjs: https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/doh/DoHHeuristics.sys.mjs

OpenWrt:

- dnsmasq.init: https://github.com/openwrt/openwrt/blob/main/package/network/services/dnsmasq/files/dnsmasq.init
- 99-default_network: https://github.com/openwrt/openwrt/blob/main/package/base-files/files/etc/board.d/99-default_network
- config_generate: https://github.com/openwrt/openwrt/blob/main/package/base-files/files/bin/config_generate
- mac80211.uc: https://github.com/openwrt/openwrt/blob/main/package/network/config/wifi-scripts/files/lib/wifi/mac80211.uc
- LuCI bootstrap header.ut: https://github.com/openwrt/luci/blob/master/themes/luci-theme-bootstrap/ucode/template/themes/bootstrap/header.ut

Firewall distributions and consumer products:

- OPNsense installation: https://docs.opnsense.org/manual/install.html
- pfSense, Assign Interfaces: https://docs.netgate.com/pfsense/en/latest/install/assign-interfaces.html
- eero, How do I set up eero?: https://support.eero.com/hc/en-us/articles/207937603
- eero, Can I use eero with my current ISP or modem?: https://support.eero.com/hc/articles/209605453
- Google Nest Wifi setup: https://support.google.com/googlenest/answer/9548301?hl=en
- Netgear PR60X web setup: https://kb.netgear.com/000065726/How-do-I-install-my-PR60X-router-using-the-router-web-interface

Tools:

- dnsmasq man page: https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html
- hostapd.conf: https://w1.fi/cgit/hostap/plain/hostapd/hostapd.conf
- pppoe-discovery(8): https://github.com/ppp-project/ppp/blob/master/pppd/plugins/pppoe/pppoe-discovery.8
