# Passkeys on a new appliance with no name

Research date: 2026-11-08. Ticket #5.

**The question.** How can a new appliance register a passkey for the owner's phone or computer at first boot, and keep it working afterwards? At that moment the appliance has no domain name, no trusted certificate, maybe no internet, and the owner reaches it through a captive portal.

**Markers.**
- **[tested]**: we ran it ourselves. The setup is in [§1.4](#14-what-we-tested).
- **[unverified]**: no primary source was found, or it was not tested.
- Everything else links to a primary source: a spec, browser source code at a pinned commit, or vendor documentation.

**Examples.** `example.net` stands for a domain the project would run. `example.com` stands for an owner's own domain. `192.0.2.10` stands for the appliance's LAN address.

## TL;DR

- **Passkeys need a real host name and a certificate the device trusts.**
  - All three engines refuse an IP address ([§1](#1-webauthn-rules)) **[tested in Chromium]**.
  - Plain HTTP works only on `localhost`.
  - Chrome and Firefox refuse a self-signed certificate that the user clicked through. For Safari this is **[unverified]**.
  - A root the user installed on the device is enough for Chrome **[tested with an emulated root]**.
- **So a first boot with no internet can't register a passkey, unless the owner installs a local root first.** The passkey step needs either internet once (to get a public certificate) or a local CA. Without either, first boot sets the password only and offers the passkey later.
- **Most promising: a project-run domain with one random label per appliance, such as `k7q2xw9m.example.net`.**
  - A small project registration service lets the appliance get a Let's Encrypt certificate through DNS-01. This is how Tailscale and WebThings work.
  - The appliance answers its own name from its own DNS, so the name works offline.
  - The name doesn't need the LAN IP in it, which is unlike Plex's `plex.direct`.
  - Costs: a domain, an authoritative DNS server with an API, and a service the project must keep running.
  - Privacy cost: every name lands in public Certificate Transparency logs.
- **Make that stable label the RP ID, and treat it as part of the household's configuration, not of the box.**
  - Passkeys then survive later host name changes under the label **[tested]**.
  - They also survive a move to the owner's own domain, through Related Origin Requests (Chrome 128–129, Safari 18, Firefox 152). This only works while the old name still serves `/.well-known/webauthn`.
  - Backup and restore must carry the label, or every passkey is orphaned.
- **Offline after setup works until the certificate expires.**
  - Let's Encrypt advises renewing at about two thirds of the lifetime ([LE 90→45][le-45]). That leaves about 30 days of slack with today's 90-day certificates. That shrinks to about 21 days with 64-day certificates (from 2027-02-10), and about 15 days with 45-day ones (from 2028-02-16).
  - After expiry Chrome blocks passkeys. Firefox still allows them once the user overrides an *expired* certificate.
  - A password over a click-through is the fallback. So the appliance must not use HSTS, and the project domain must not be on an HSTS-preloaded TLD such as `.app` or `.dev`.
- **Captive-portal mini-browsers can't do passkeys. Hand over to the real browser.**
  - Android's login app is a WebView with WebAuthn off, and it refuses bad certificates.
  - GNOME's helper is built on WebKitGTK, which has no WebAuthn.
  - Apple's Captive Network Assistant is undocumented **[unverified]**.
  - Windows, Chrome and Firefox already open a real browser tab.
  - Android 12+ (with the January 2026 module) can open the portal in a Custom Tab of the user's browser. It needs an RFC 8908 API with a valid certificate.
  - On iOS, tapping Cancel drops the Wi-Fi, so ticket #6 must keep the phone associated.
- **Where the passkey is stored matters offline.**
  - Chrome's Google Password Manager passkeys on desktop sign through a Google cloud enclave, so they likely fail offline.
  - Hybrid sign-in ("use a phone") needs vendor tunnel servers on the internet. That can't work at first boot, while routing is blocked.
  - Prefer the phone's own passkey store, Windows Hello, iCloud Keychain or a security key. Use a QR code with a one-time enrolment link to add more devices.
- **Password QR codes: phones only show or open the text.**
  - No standard QR format saves a password into a password manager.
  - Better: run the password step on the final HTTPS name with `autocomplete="new-password"`, so the device's own password manager saves it.
  - When setup runs on a computer, the QR code should carry a one-time enrolment link for the phone, not the password.
- **A local CA on its own is private and works fully offline, but it is too heavy for household members.**
  - iOS needs a profile plus a trust toggle.
  - Most Android apps ignore user-added roots, and Firefox for Android ignores them by default.
  - It works as an advanced option for the owner, or as insurance next to the public certificate (§2.4).

## 1. WebAuthn rules

### 1.1 What the spec says

- **Secure context only.** Every WebAuthn interface is `[SecureContext]`. The spec adds that for web pages this "only includes those accessed via a secure transport (e.g., TLS) established without errors" ([WebAuthn L3 §5][wa-api]).
- **What counts as secure.** An origin is potentially trustworthy if its scheme is `https` or `wss`, if its host is in `127.0.0.0/8` or `::1`, or if it is `localhost` or ends in `.localhost` ([Secure Contexts §3.1][sc-trust]). A `.local` name or a LAN IP over HTTP is not secure.
- **The RP ID is a domain.** It must be a valid domain string, equal to the page's effective domain or "a registrable domain suffix" of it ([WebAuthn L3, RP ID][wa-rpid]).
  - `https` is required, except `http://localhost`.
  - For `https://login.example.com:1337`, both `login.example.com` and `example.com` are valid RP IDs.
- **No IP addresses.** "If effective domain is not a valid domain, then throw a 'SecurityError'". "Only the domain format of host is allowed here", in "recognition of various issues with using direct IP address identification in concert with PKI-based security" ([WebAuthn L3 §5.1.3][wa-create]).
- **Credentials are bound to their RP ID.** "A public key credential can only be used for authentication with the same entity (as identified by RP ID) it was registered with" ([WebAuthn L3, RP ID][wa-rpid]). The server checks the RP ID hash in every response ([§7.1][wa-reg], [§7.2][wa-verify]).
- **Status.** WebAuthn Level 3 became a W3C Recommendation on 2026-08-25 ([WebAuthn L3][wa-l3]).

### 1.2 What the browsers enforce

| Page | Chrome / Chromium | Safari / WebKit | Firefox |
|---|---|---|---|
| `http://192.0.2.10` or `http://router.local` | No API: not a secure context **[tested]** | No API ([WebKit IDL][wk-idl]) | No API ([source][ff-util-sc]) |
| `http://localhost` | Works **[tested]** | A secure context ([Secure Contexts][sc-trust]); WebAuthn there **[unverified]** | Works; loopback skips the TLS check ([source][ff-util-loop]) |
| `https://192.0.2.10`, any certificate | `SecurityError` "This is an invalid domain." ([source][cr-ip], [message][cr-msg-ip]) **[tested]** | `SecurityError` ([source][wk-ip]) | Refused ([source][ff-util-ip]) |
| HTTPS, self-signed or unknown CA, user clicked through | `NotAllowedError` "WebAuthn is not supported on sites with TLS certificate errors." ([source][cr-tls], [message][cr-msg-tls]) **[tested]** | **[unverified]**: the check is in closed-source AuthenticationServices | Refused unless a pref is set ([source][ff-util-tls], [pref][ff-pref]) |
| HTTPS, certificate *expired*, user clicked through | Refused (any certificate error) ([source][cr-tls]) | **[unverified]** | **Allowed**: `ERROR_TIME` passes ([source][ff-util-tls]) |
| HTTPS, root the user installed on the device | Works: the page is `SECURE` ([source][cr-seclevel]) **[tested, emulated]** | **[unverified]**, expected to work if the system trusts it | Works if Firefox trusts the root: no error category is set ([source][ff-util-tls], §2.3) |
| HTTPS, `router.local` with a trusted certificate | Works **[tested, emulated]** | **[unverified]** | **[unverified]** |
| HTTPS, public certificate | Works | Works | Works |

Details:

- **Chrome's TLS rule.** `IsSecurityLevelAcceptableForWebAuthn` returns true only in these cases ([source][cr-tls]):
  - the enterprise policy `AllowWebAuthnWithBrokenTlsCerts` is on;
  - the page is an extension or an isolated web app;
  - the host is `localhost`;
  - the security level is exactly `SECURE`;
  - Chrome was started with `--ignore-certificate-errors`.
  
  Chrome on Android calls the same function from its Android security checks, and returns `CERTIFICATE_ERROR` when it fails ([source][cr-tls-android]).
- **Private roots in Chrome.** The security level becomes `DANGEROUS` only on a certificate error ([source][cr-seclevel]). It doesn't ask whether the root is public. Chrome on Android reads user-added roots from the `AndroidCAStore` ([X509Util.java][cr-x509]).
- **Firefox's TLS rule.** `IsWebAuthnAllowedForTransportSecurityInfo` allows `ERROR_UNSET` and `ERROR_TIME`, and refuses `ERROR_TRUST` and `ERROR_DOMAIN` ([source][ff-util-tls]). The pref `security.webauthn.allow_with_certificate_override` defaults to `false` ([StaticPrefList][ff-pref]).
- **Safari.** The open-source part checks the secure context, IP addresses and the RP ID suffix ([AuthenticatorCoordinator.cpp][wk-ip]). Whether a certificate bypass blocks WebAuthn is decided in closed-source code **[unverified]**.
- **WKWebView in apps.** Apps get passkeys in a web view only for their own associated domains, or with the browser entitlement ([Apple: Supporting passkeys][apple-passkeys], [entitlement][apple-browser-ent]). This matters for future native apps (see Open questions).

### 1.3 Where the passkey is stored, and whether it works offline

- **Hybrid ("use a phone or tablet") needs the internet.**
  - CTAP's hybrid transport uses Bluetooth only to prove the phone is near. The data travels through a "tunnel service", which is "a highly available network service with a domain name" ([CTAP 2.3 §11.5][ctap-hybrid]).
  - CTAP 2.3 (2026-02-26) adds an optional Bluetooth L2CAP data channel ([§11.5.1.1.2][ctap-ble]).
  - Chromium knows two tunnel servers, `cable.ua5v.com` (Google) and `cable.auth.com` (Apple) ([source][cr-cable]).
  - Its tunnel-device code has no L2CAP channel on the main branch **[tested: searched the source]**.
  - At first boot, routing is blocked, so a laptop on the appliance can't reach a tunnel server. Hybrid can't work then. The earlier private project found the same thing.
- **Google Password Manager passkeys on desktop Chrome go through a cloud enclave.**
  - Desktop Chrome (Windows, macOS, Linux, ChromeOS) can save passkeys to Google Password Manager ([Chrome blog][cr-gpm-blog]).
  - In the source, every create and every sign-in with such a passkey is a `Transact(...)` call to `wss://enclave.ua5v.com/enclave` ([constants.cc][cr-enclave-url], [enclave_authenticator.cc][cr-enclave-get]).
  - So these passkeys most likely fail offline. We read this from the source and did not test it.
  - Android Chrome hands FIDO to Google Play services instead ([BUILD.gn][cr-build-android]).
- **iCloud Keychain, Android's Google Password Manager, Windows Hello.** Apple says passkeys sync end-to-end encrypted through iCloud Keychain ([Apple 102195][apple-passkey-sec]). No vendor says whether creating or using a passkey works with no internet **[unverified]**. This needs a test on real devices.
- **Security keys** (USB or NFC) work with no internet by design. They are a good backup for the owner.

### 1.4 What we tested

**Setup.**
- Browser: Chrome for Testing 145.0.7632.6, headless on Linux, driven over the DevTools protocol.
- Server: a local HTTPS server with a test CA, and a leaf certificate for `appliance.test`, `*.appliance.test`, `router.local` and `127.0.0.1`.
- Names: mapped to `127.0.0.1` with `--host-resolver-rules`.
- "Trusted private root" was emulated with `--ignore-certificate-errors-spki-list`. That flag makes Chrome accept the leaf as valid.
- A DevTools virtual authenticator skips Chrome's TLS check ([source][cr-virtual]). So we ran the TLS tests without one, and told them apart by the error:
  - an immediate `NotAllowedError` means the request was refused;
  - a 3-second timeout means the request reached the "waiting for an authenticator" step.

**Results.**

| Test | Result |
|---|---|
| `http://localhost:8080`, create | Created |
| `http://appliance.test:8080` | `isSecureContext` false, no `PublicKeyCredential` |
| `https://appliance.test:8443`, untrusted certificate, errors bypassed | `NotAllowedError: WebAuthn is not supported on sites with TLS certificate errors.` in 1 ms |
| Same page, trusted (emulated) | Waited for an authenticator (timed out at 3 s), so the check passed |
| `https://router.local:8443`, trusted (emulated) | Waited for an authenticator, so the check passed |
| `https://127.0.0.1:8443`, trusted (emulated) | `SecurityError: This is an invalid domain.` |
| Create on `x.appliance.test` with RP ID `appliance.test`, then sign in on `new.appliance.test` with RP ID `appliance.test` | Signed in: a parent RP ID covers sibling names |
| Create on `old.appliance.test` (default RP ID), then sign in on `new.appliance.test` | `NotAllowedError`: the passkey is not offered under the new name |
| On `new.appliance.test`, ask for RP ID `old.appliance.test` | `SecurityError: ... an attempt to fetch the .well-known/webauthn resource of the claimed RP ID failed.` |

## 2. Certificates without a household domain

**Rules that limit every option.**

- **No public certificate for internal names or private IPs.** "CAs SHALL NOT issue Certificates containing Internal Names or Reserved IP Addresses" ([BR §4.2.2][br]). That rules out `.local`, `.lan` and `192.168.x.x` from public CAs. Let's Encrypt IP certificates exist, but they are short-lived and for public addresses only ([LE 6-day and IP][le-ip], [LE first IP certificate][le-ip-first]). WebAuthn refuses IPs anyway (§1).
- **No shared key in the image.** If a key is compromised, the CA "SHALL revoke a Certificate within 24 hours" ([BR §4.9.1.1][br]). Let's Encrypt says of shipping a key in software: "Don't do this. It will put your users at risk, and your certificate may get revoked" ([LE: certificates for localhost][le-localhost]).
- **Lifetimes are shrinking.** CA/Browser Forum ballot SC-081v3 sets the maximum validity and the domain-validation reuse period ([ballot][cab-sc081], [BR §6.3.2][br]):

  | From | Max validity | Validation reuse |
  |---|---|---|
  | 2026-03-15 | 200 days | 200 days |
  | 2027-03-15 | 100 days | 100 days |
  | 2029-03-15 | 47 days | 10 days |

  Let's Encrypt moves to 64-day certificates on 2027-02-10 and to 45-day ones on 2028-02-16 ([LE 90→45][le-45], [LE 64-day][le-64]).

### 2.1 Comparison

| Option | Offline | Cost | Privacy |
|---|---|---|---|
| **A. Project domain, one label per appliance** (§2.2) | The name resolves through the appliance's own DNS. The certificate works until it expires. Renewal needs internet. | A domain, DNS with an API, a registration service, and a rate-limit request as installs grow. Certificates are free. | Every name is in public CT logs. The registration service sees the appliance's public IP. |
| **B. Owner's own domain** via ACME DNS-01 (later, maybe a plugin) | Same as A | The owner's domain; nothing for the project | Names in CT logs under the owner's domain |
| **C. Local CA on the appliance** (§2.3) | Fully offline, forever | Free | Nothing leaves the house. A root on every phone is a risk if the appliance is compromised. |
| **D. A + C together** (§2.4) | A's certificate while online; C's for long outages, with the same name and RP ID | A plus C | As A |
| **E. Tailscale `ts.net`** (owners who use Tailscale) | Needs Tailscale to issue; offline use **[unverified]** | A Tailscale account | "machine names are still published in the public ledger" ([Tailscale][ts-https]) |

### 2.2 A project-run domain (the plex.direct pattern)

**How others do it.**

- **Plex.**
  - Names look like `https://10-0-2-123.<32-hex id>.plex.direct:32400`: the LAN IP with dashes, under a per-server ID ([Plex API docs][plex-api]).
  - Certificates "are currently provided by 'Let's Encrypt'" ([Plex support][plex-support]).
  - Routers with "DNS rebinding protection" can break it. Plex's advice is to whitelist the domain or switch DNS ([Plex support][plex-support]).
  - `plex.direct` is not on the Public Suffix List ([PSL][psl]).
- **Tailscale.**
  - "Tailscale creates a `*.ts.net` DNS TXT record for your nodes to complete their DNS-01 challenges" ([Tailscale][ts-https]).
  - The private keys "are generated and stored locally on your machine and Tailscale never sees them" ([Tailscale][ts-https]).
  - `ts.net` is on the PSL ([PSL][psl]).
- **WebThings Gateway.**
  - It registers a subdomain with a registration server. Then "we call our registration server to setup the TXT record" for DNS-01 ([certificate-manager.ts][webthings]).
  - Its names point at a tunnel, not a LAN IP ([registration server][webthings-reg]).
- **Synology.** QuickConnect gets a Let's Encrypt certificate "automatically" ([Synology KB][synology-qc]). DDNS supports wildcard certificates ([Synology KB][synology-ddns]).

**What we would do differently.**

- **No IP in the name.** The appliance runs the LAN's DNS, so it can answer `k7q2xw9m.example.net` with its LAN address itself. That also works offline. Public DNS then only needs the TXT record for validation.
  - Plex has to encode the IP because it doesn't run the network's DNS (our reading).
  - Clients that bypass the local DNS (encrypted DNS, Private Relay, mobile data) are ticket #6's problem. If they must be served, public DNS can also hold an A record with the private address, as Plex does.
- **A wildcard certificate** for `k7q2xw9m.example.net` and `*.k7q2xw9m.example.net`. Then only the label appears in CT logs, never the names under it.
- **dns-persist-01, when available.**
  - One persistent TXT record at `_validation-persist.<name>` names the CA and the appliance's own ACME account. "Once this record exists, it can be reused for new issuance and all subsequent renewals" ([LE blog][le-persist]).
  - The registration service would then be needed only once, at registration. Renewals go straight from the appliance to the CA.
  - Status:
    - CA/B ballot SC-088v3 passed in October 2025 ([LE blog][le-persist]). The BR caps reuse of this validation at 10 days ([BR §3.2.2.4.22][br]).
    - Let's Encrypt said in June 2026 it would not deploy it until a draft issue was solved ([LE community][le-persist-status]). We found no production launch since **[unverified]**.
    - Google Trust Services supports draft 01 (announced 2026-09-28) ([GTS][gts-persist]). The IETF draft is at -02 ([draft][persist-draft]).
- **Renew with ARI.** ARI renewals "are exempt from all rate limits" ([LE rate limits][le-rl]). ACME Renewal Information is [RFC 9773][rfc9773].

**Costs and limits.**

- **Let's Encrypt rate limits.**
  - Up to 50 new certificates per registered domain every 7 days, refilling one every 202 minutes ([LE rate limits][le-rl]). This caps *new* appliances at about 50 a week. Renewals don't count.
  - An adjustment can be requested for a domain or an account. It "takes a few weeks to process" ([LE rate limits][le-rl]).
  - There is also a limit of 5 certificates per exact set of names every 7 days ([LE rate limits][le-rl]). A box that is reinstalled again and again must reuse its name and certificate.
- **The PSL won't help a new project** ([PSL guidelines][psl-guide]).
  - The PSL doesn't accept entries "for use as DNS wildcards, such that e.g. 1-2-3-4.foo.tld resolves as IP address 1.2.3.4".
  - It doesn't accept entries whose "sole purpose is to circumvent rate limits".
  - "projects not serving more then thousands of users are quite likely to be declined".
  - Without the PSL, all appliances share one registrable domain for cookies. So the appliance's session cookies should use the `__Host-` prefix. Such a cookie has no `Domain` attribute, which locks it "to a particular host, rather than allowing it to span subdomains" ([RFC 6265bis §4.1.3.2][cookie-host]).
- **Running it.**
  - A registered domain, an authoritative DNS server with an API, and a registration service with abuse limits.
  - If the project stops, renewals stop. Appliances need a way out: option B or C.
  - Anyone can register a label and get a valid certificate under the project domain. A look-alike phishing page is possible. Passkeys resist it, because they are bound to the exact label. Passwords don't.
- **Privacy.**
  - CT logs show each label and when it was issued. That reveals how many appliances exist, but not which household has which.
  - The registration service sees the WAN IP at registration, and at every renewal unless dns-persist-01 is used.

**HSTS.** Don't send HSTS from the appliance. Don't pick an HSTS-preloaded TLD such as `.app`, `.dev`, `.page`, `.new`, `.day`, `.foo`, `.mov` or `.zip` ([Chromium preload list][cr-hsts]). Under HSTS, certificate errors get "no user recourse" ([RFC 6797 §12.1][rfc6797]). That would remove the click-through fallback when a certificate expires offline.

### 2.3 A local CA on the appliance

**Installing the root.**
- **iOS.** Install the profile, then "go to Settings > General > About > Certificate Trust Settings. Under 'Enable full trust for root certificates,' turn on trust" ([Apple 102390][apple-trust]).
- **Android.** Settings › Security & privacy › More security settings › Encryption & credentials › Install a certificate ([Pixel Help][android-ca]).
  - Chrome on Android trusts user-added roots ([X509Util.java][cr-x509], [Chrome Root Store FAQ][cr-crs-faq]).
  - Apps targeting API 24+ trust only system roots by default ([Network security config][android-nsc]). Our own future app could opt in.
- **Firefox.**
  - Desktop imports OS roots by default (`security.enterprise_roots.enabled: true`) ([StaticPrefList][ff-pref-main]).
  - Firefox for Android has a hidden "Use third party CA certificates" setting that is off by default ([Fenix strings][fenix-ca]).

**Certificate rules.**
- Apple's iOS 13 rules apply to all TLS server certificates: a DNS name in the SAN, the serverAuth EKU, and a validity of 825 days or less ([Apple 103769][apple-tls]).
- The 398-day limit "will not affect certificates issued from user-added or administrator-added Root CAs" ([Apple 102028][apple-398]).
- The appliance is the CA, so it can renew its own leaf certificate offline.

**Limiting the risk.**
- A Name Constraints extension can restrict the root to one name space ([RFC 5280 §4.2.1.10][rfc5280]).
- Chrome enforces constraints in roots from the platform store since version 112. Since version 126 this can't be turned off ([Chrome Enterprise][cr-nc]).
- Apple and Firefox enforcement for user-added roots is **[unverified]**.

**Verdict.** It works fully offline and privately. But each phone needs several setup screens, which breaks the "household members never fight their phone" rule. It fits an owner who wants zero cloud.

### 2.4 Combining A and C for the same name

- The RP ID is a name, not a certificate. So a passkey made under `k7q2xw9m.example.net` keeps working whatever certificate the page shows, as long as the browser trusts it (§1.2).
- An owner who installs a local root constrained to `k7q2xw9m.example.net` gets offline insurance. When the public certificate is about to expire with no internet, the appliance switches to a locally issued certificate for the same name.
- Devices without the root fall back to the password path.
- This is our reading of §1 and §2.3. It is not tested on iOS **[unverified]**.

## 3. Captive-portal browsers and the handover

| Platform | What shows the portal | WebAuthn there | Way out to a full browser |
|---|---|---|---|
| **Android** (CaptivePortalLogin module) | A `WebView` | **No.** It never enables WebAuthn ([source][aosp-cpl-settings]), and WebView's default is "disables WebAuthn requests" ([WebSettingsCompat][android-wsc]). On a TLS error it calls `handler.cancel()` and never proceeds ([source][aosp-cpl-ssl]). | The menu has "Use this network as is" and "Do not use this network". The TLS error page has "Continue anyway via browser", which opens the default browser ([strings][aosp-cpl-strings], [source][aosp-cpl-browser]). |
| **Android 12+, module from Jan 2026** | A Custom Tab of the user's browser, if the RFC 8908 JSON has `"x-android-use-custom-tabs": 361335020` | Probably yes: it is the real browser **[unverified]** | Needs a valid certificate on the API: "If the certificate is invalid or self-signed, the device falls back to legacy captive portal behavior" ([AOSP][aosp-cct]) |
| **iOS / macOS** Captive Network Assistant | Apple's sheet | **[unverified]**. Apple staff: "Official documentation for the captive network subsystem is _very_ limited" ([Apple forums][apple-forum-cna]). The only WebKit reference to its bundle ID is a Lockdown Mode check, nothing about WebAuthn ([source][wk-cna]). | **[unverified]**. Note: "When you tap Cancel on the login screen, you disassociate the device from the captive Wi-Fi network." Joining through More Info offers "Without Internet", which stays associated ([Apple 102554][apple-captive]). |
| **Windows** | "immediately opening the web browser" ([Microsoft][ms-captive]) | Normal browser rules | It is already the full browser |
| **Chrome desktop** | A normal tab in the user's profile (a popup when secure DNS is on) ([source][cr-captive-tab]) | Normal rules **[unverified: not tested]** | Already the full browser |
| **ChromeOS** | An off-the-record window ([source][cr-captive-os]) | **[unverified]**; a passkey made there may not persist | Open a normal tab |
| **Firefox** | A normal tab, `gBrowser.addWebTab` ([source][ff-captive]) | Normal rules | Already the full browser |
| **GNOME** | A WebKitGTK helper with an ephemeral session that accepts any certificate ([source][gnome-helper]) | **No.** WebKitGTK builds WebAuthn `OFF` by default ([WebKitFeatures.cmake][wk-gtk]). | Open the normal browser |

**RFC 8908 and RFC 8910 need a valid certificate.**
- The API "MUST be accessed over HTTP using an https URI".
- "If the client is unable to validate the certificate presented by the API server, it MUST NOT proceed with any of the behavior for API interaction".
- The `user-portal-url` "MUST be accessed over TLS" ([RFC 8908][rfc8908]).
- The URI "SHOULD NOT contain an IP address literal" ([RFC 8910 §2][rfc8910]).
- Apple supports the API from iOS 14 and macOS Big Sur ([Apple][apple-captive-api]). Android supports DHCP option 114 from Android 11 ([Android 11][android-11-captive]).
- So the API is only possible after the appliance has a trusted certificate.

**A handover that follows from this.**
1. The captive page is plain HTTP. It shows one big button, "Open setup in your browser", plus the HTTPS URL. On a computer it also shows a QR code of the URL.
2. Once the appliance has a name and a certificate (§2.2), it serves the RFC 8908 API with the Android Custom Tabs opt-in. Android then opens setup in the user's browser.
3. On iOS, closing the sheet with Cancel drops the setup Wi-Fi. Ticket #6 must find how to keep the phone associated (for example by letting the probe succeed once setup has started) **[unverified]**.
4. The password and the passkey are both set on the final HTTPS name, never on the captive page. A password manager saves passwords per site, so a password saved on the captive page would never autofill later.

## 4. Later name changes

**What breaks.**
- A passkey is bound to its RP ID (§1.1).
- After a rename, the browser doesn't offer the old passkey. Asking for the old RP ID from the new name fails **[tested]**.
- The server would also reject it, because the RP ID hash wouldn't match ([§7.2][wa-verify]).
- A webauthn-rs code comment warns: "you can NOT change your rp_id ... without invalidating all webauthn credentials" ([webauthn-rs][webauthn-rs-rpid]).

**Ways to keep passkeys working.**

1. **Pick an RP ID that never changes.** Use the appliance's label (`k7q2xw9m.example.net`) and serve the UI on it or on names under it. A parent RP ID covers every name below it **[tested]**. A new LAN subnet, a new IP or a new sub-name then changes nothing.
2. **Related Origin Requests**, for moving to a different domain such as the owner's `router.example.com`.
   - The new origin keeps using the old RP ID. The browser fetches `https://<old RP ID>/.well-known/webauthn` and checks that the new origin is listed ([WebAuthn L3 §5.11][wa-ror]).
   - Chrome allows at most 5 labels ([web.dev][webdev-ror]).
   - Support: Chrome, announced for versions 128–129 ([Chrome blog][cr-ror-blog], [web.dev][webdev-ror]); Safari 18.0 ([WebKit][wk-s18]); and Firefox 152 ([Bugzilla 2010193][ff-ror]).
   - The old name must still resolve and still have a valid certificate at every sign-in. In our test nothing served the old name on port 443, and the request failed with that error **[tested]**.
3. **Re-enrol.** Serve both names for a while. A person signs in on the old name and creates a passkey on the new one, or the owner shows a one-time enrolment QR code.
   - The Signal API then hides stale passkeys in password managers: `signalAllAcceptedCredentials` marks any passkey not in the list as hidden ([Chrome docs][cr-signal], [WebAuthn L3 §5.1.10][wa-signal]).
   - Support: Chrome 132 ([Chrome docs][cr-signal]) and Safari 26.0 ([WebKit][wk-s26]). Mozilla has no position yet ([standards-positions #1075][moz-signal]).
4. **Recover** when the passkeys are lost:
   - the root password (saved in a password manager, §5);
   - a one-time enrolment link from another signed-in device;
   - a physical path such as a console or reset button (security-model ticket).

**What the appliance must keep.**
- The label, the stored credentials, the ACME account and the DNS registration secret belong to the household's configuration.
- If backup and restore carry them, a replacement box keeps every passkey.
- A factory reset that picks a new label orphans every passkey. Signal API can't clean those up, because the old RP ID no longer exists.

## 5. Password QR code

**What phones do with the QR code.**
- **iPhone.** Apple documents QR codes "for websites, apps, coupons, tickets, and more": "Tap the link that appears" ([iPhone User Guide][apple-qr]). Apple does not document what happens with a plain-text code **[unverified]**.
- **Android.**
  - Camera from Google can "open a browser, view text, or open apps" ([Google Help][google-camera-qr]).
  - Pixel's Camera "shows a bubble or link", and Quick Settings has a scanner ([Pixel Help][pixel-qr]).
  - Copying the text is not documented **[unverified]**.
- **Password managers.** We found no standard QR or URI format that saves a password into a phone's password manager **[unverified: a search that found nothing]**. Apple's Passwords app scans `otpauth://` setup codes for one-time codes, not passwords **[unverified]**.

**So a password QR code at best puts the text on screen.** The owner then has to copy it into a password manager by hand. That is not simple.

**Better options.**
- **Setup on a phone.** The password field uses `autocomplete="new-password"`. Then Safari, Chrome or the phone's password manager suggests a strong password and saves it for the site ([Apple: Password AutoFill][apple-autofill]). No QR code is needed.
- **Setup on a computer.** The computer's browser saves the password the same way. The QR code then carries a **one-time enrolment link** for the phone, as in the earlier private project.
  - The phone opens `https://k7q2xw9m.example.net/enrol/<token>`.
  - It creates its own passkey there, and can also save the password from a pre-filled form **[unverified: whether Safari offers to save a password the page filled in]**.
- **If the password itself is in the QR code:**
  - keep it on screen only until the owner confirms;
  - never put it in a URL, because URLs end up in history.
- **Bind both to the final name.** Saved passwords, like passkeys, are tied to the site name. A password saved on the captive page or on an IP address would never autofill later.

**The setup Wi-Fi's own QR code** (`WIFI:` format) is part of ticket #6.

## Open questions

- **Safari's TLS rule.** Does Safari allow WebAuthn after a certificate click-through, or after an expired certificate? A test on a real iPhone is needed.
- **Apple's Captive Network Assistant.** Does it support WebAuthn? How can a page in it hand over to Safari? Needs real devices.
- **Passkey providers with no internet.** Can iCloud Keychain, Google Password Manager on Android, and Windows Hello create and use a passkey when the device has no internet? Does a desktop Google Password Manager passkey really fail offline, as the source suggests?
- **The first-boot path with no internet.** Is a password-only start (passkey added later) good enough? Or must a local CA be offered at first boot? This is a product decision.
- **Running the project domain.** Which domain and TLD? Who runs the DNS and the registration service? What abuse limits? Use Let's Encrypt, Google Trust Services or both? When is it worth asking for a rate-limit adjustment?
- **dns-persist-01.** When does Let's Encrypt ship it, and does the final draft change the record format?
- **Native apps later.**
  - iOS apps need the RP ID as an associated domain. Apple fetches `apple-app-site-association` files through its CDN, which needs a public server ([Apple: Supporting associated domains][apple-aasa]).
  - Does one `*.example.net` entry served from `example.net` cover every appliance label? **[unverified]**
  - Android's Digital Asset Links raise the same question.
- **Android Custom Tabs captive flow.** Does WebAuthn work in that Custom Tab? Is the January 2026 module widely rolled out?
- **Name constraints on iOS.** Does iOS honour Name Constraints on a user-installed root? This decides whether option D is safe to offer.
- **Shared parent domain without the PSL.** Besides cookies (§2.2), what else does a shared registrable domain expose? Examples: site-wide browser permissions, password manager matching across appliances, and Safari's handling of RP IDs.

## Sources

**Specs and standards**

- `wa-l3`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/>
- `wa-api`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-api>
- `wa-rpid`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#rp-id>
- `wa-create`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-createCredential>
- `wa-reg`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-registering-a-new-credential>
- `wa-verify`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-verifying-assertion>
- `wa-ror`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-related-origins>
- `wa-signal`: <https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-signal-methods>
- `sc-trust`: <https://www.w3.org/TR/secure-contexts/#is-origin-trustworthy>
- `ctap-hybrid`: <https://fidoalliance.org/specs/fido-v2.3-ps-20260226/fido-client-to-authenticator-protocol-v2.3-ps-20260226.html#sctn-hybrid>
- `ctap-ble`: <https://fidoalliance.org/specs/fido-v2.3-ps-20260226/fido-client-to-authenticator-protocol-v2.3-ps-20260226.html#hybrid-ble-channel>
- `rfc8908`: <https://www.rfc-editor.org/rfc/rfc8908>
- `rfc8910`: <https://www.rfc-editor.org/rfc/rfc8910#section-2>
- `rfc6797`: <https://www.rfc-editor.org/rfc/rfc6797#section-12.1>
- `rfc5280`: <https://www.rfc-editor.org/rfc/rfc5280#section-4.2.1.10>
- `rfc9773`: <https://www.rfc-editor.org/rfc/rfc9773>
- `cookie-host`: <https://datatracker.ietf.org/doc/html/draft-ietf-httpbis-rfc6265bis#section-4.1.3.2>
- `persist-draft`: <https://datatracker.ietf.org/doc/draft-ietf-acme-dns-persist/>
- `br`: <https://cabforum.org/working-groups/server/baseline-requirements/requirements/>
- `cab-sc081`: <https://cabforum.org/2025/04/11/ballot-sc081v3-introduce-schedule-of-reducing-validity-and-data-reuse-periods/>
- `psl`: <https://publicsuffix.org/list/public_suffix_list.dat>
- `psl-guide`: <https://github.com/publicsuffix/list/wiki/Guidelines>

**Chromium (pinned at `583bbf02cefc4bb6abd92f546d4d872f83725193`)**

- `cr-tls`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/chrome/browser/chrome_content_browser_client.cc#7403>
- `cr-tls-android`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/content/browser/renderer_host/render_frame_host_impl.cc#19958>
- `cr-msg-tls`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/third_party/blink/renderer/modules/credentialmanagement/authentication_credentials_container.cc#1457>
- `cr-msg-ip`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/third_party/blink/renderer/modules/credentialmanagement/authentication_credentials_container.cc#1321>
- `cr-ip`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/components/webauthn/core/browser/webauthn_security_utils.cc#44>
- `cr-seclevel`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/components/security_state/core/security_state.cc#84>
- `cr-virtual`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/content/browser/webauth/authenticator_common_impl.cc#922>
- `cr-x509`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/net/android/java/src/org/chromium/net/X509Util.java#455>
- `cr-cable`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/cable/v2_handshake.cc#111>
- `cr-enclave-url`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/enclave/constants.cc#20>
- `cr-enclave-get`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/enclave/enclave_authenticator.cc#345>
- `cr-build-android`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/BUILD.gn#81>
- `cr-captive-tab`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/chrome/browser/ssl/chrome_security_blocking_page_factory.cc#451>
- `cr-captive-os`: <https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/chrome/browser/ui/ash/network/network_portal_signin_controller.cc#207>
- `cr-hsts`: <https://chromium.googlesource.com/chromium/src/+/main/net/http/transport_security_state_static.json>
- `cr-crs-faq`: <https://chromium.googlesource.com/chromium/src/+/main/net/data/ssl/chrome_root_store/faq.md>
- `cr-nc`: <https://chromeenterprise.google/policies/enforce-local-anchor-constraints-enabled/>
- `cr-gpm-blog`: <https://developer.chrome.com/blog/passkeys-gpm-desktop>
- `cr-signal`: <https://developer.chrome.com/docs/identity/webauthn-signal-api>
- `webdev-ror`: <https://web.dev/articles/webauthn-related-origin-requests>
- `cr-ror-blog`: <https://developer.chrome.com/blog/passkeys-updates-chrome-129>

**WebKit and Apple**

- `wk-ip`: <https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/WebCore/Modules/webauthn/AuthenticatorCoordinator.cpp#L186-L190>
- `wk-idl`: <https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/WebCore/Modules/webauthn/PublicKeyCredential.idl#L33>
- `wk-cna`: <https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/WTF/wtf/cocoa/RuntimeApplicationChecksCocoa.mm#L506>
- `wk-gtk`: <https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/cmake/WebKitFeatures.cmake#L349>
- `wk-s18`: <https://webkit.org/blog/15865/webkit-features-in-safari-18-0/>
- `wk-s26`: <https://webkit.org/blog/17333/webkit-features-in-safari-26-0/>
- `apple-passkeys`: <https://developer.apple.com/documentation/authenticationservices/supporting-passkeys>
- `apple-browser-ent`: <https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser.public-key-credential>
- `apple-aasa`: <https://developer.apple.com/documentation/xcode/supporting-associated-domains>
- `apple-passkey-sec`: <https://support.apple.com/en-us/102195>
- `apple-trust`: <https://support.apple.com/en-us/102390>
- `apple-tls`: <https://support.apple.com/en-us/103769>
- `apple-398`: <https://support.apple.com/en-us/102028>
- `apple-captive`: <https://support.apple.com/en-us/102554>
- `apple-captive-api`: <https://developer.apple.com/news/?id=q78sq5rv>
- `apple-forum-cna`: <https://developer.apple.com/forums/thread/834869>
- `apple-qr`: <https://support.apple.com/guide/iphone/scan-a-qr-code-iphe8bda8762/ios>
- `apple-autofill`: <https://developer.apple.com/documentation/security/enabling-password-autofill-on-an-html-input-element>

**Firefox (pinned at `b42441b06bc2b98160f12ee2dff262dd55583a9f`)**

- `ff-util-ip`: <https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L165-L167>
- `ff-util-sc`: <https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L168-L172>
- `ff-util-loop`: <https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L174-L176>
- `ff-util-tls`: <https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L178-L218>
- `ff-pref`: <https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/modules/libpref/init/StaticPrefList.yaml#L19396-L19398>
- `ff-pref-main`: <https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml>
- `ff-captive`: <https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/browser/base/content/browser-captivePortal.js#L391>
- `fenix-ca`: <https://github.com/mozilla-firefox/firefox/blob/main/mobile/android/fenix/app/src/main/res/values/static_strings.xml>
- `ff-ror`: <https://bugzilla.mozilla.org/show_bug.cgi?id=2010193>
- `moz-signal`: <https://github.com/mozilla/standards-positions/issues/1075>

**Android and Google**

- `aosp-cpl-settings`: <https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java#566>
- `aosp-cpl-ssl`: <https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java#1181>
- `aosp-cpl-browser`: <https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java#974>
- `aosp-cpl-strings`: <https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/res/values/strings.xml#7>
- `aosp-cct`: <https://source.android.com/docs/core/connect/android-custom-tabs-captive-portal>
- `android-wsc`: <https://developer.android.com/reference/androidx/webkit/WebSettingsCompat>
- `android-11-captive`: <https://developer.android.com/about/versions/11/features/captive-portal>
- `android-nsc`: <https://developer.android.com/privacy-and-security/security-config>
- `android-ca`: <https://support.google.com/pixelphone/answer/2844832>
- `google-camera-qr`: <https://support.google.com/camerafromgoogle/answer/12033278?hl=en>
- `pixel-qr`: <https://support.google.com/pixelphone/answer/16561572?hl=en>
- `gts-persist`: <https://developers.google.com/public-key-infrastructure/updates/september2026-dns-persist-01>

**Other**

- `ms-captive`: <https://learn.microsoft.com/en-us/windows-hardware/drivers/mobilebroadband/captive-portals>
- `gnome-helper`: <https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/7904014f5b1a104c003aa481d1e4d0b9c7fe7f79/js/portalHelper/main.js#L157>
- `le-rl`: <https://letsencrypt.org/docs/rate-limits/>
- `le-persist`: <https://letsencrypt.org/2026/02/18/dns-persist-01/>
- `le-persist-status`: <https://community.letsencrypt.org/t/dns-persist-01-deployment-status-and-timeline/246468>
- `le-45`: <https://letsencrypt.org/2025/12/02/from-90-to-45/>
- `le-64`: <https://letsencrypt.org/2026/10/07/64-day-certs/>
- `le-ip`: <https://letsencrypt.org/2026/01/15/6day-and-ip-general-availability/>
- `le-ip-first`: <https://letsencrypt.org/2025/07/01/issuing-our-first-ip-address-certificate/>
- `le-localhost`: <https://letsencrypt.org/docs/certificates-for-localhost/>
- `plex-api`: <https://developer.plex.tv/pms/>
- `plex-support`: <https://support.plex.tv/articles/206225077-how-to-use-secure-server-connections/>
- `ts-https`: <https://tailscale.com/kb/1153/enabling-https>
- `webthings`: <https://github.com/WebThingsIO/gateway/blob/ea50ccb0b5a15aba7c7adde95ff52d0c18018b3a/src/certificate-manager.ts#L151>
- `webthings-reg`: <https://github.com/WebThingsIO/registration_server>
- `synology-qc`: <https://kb.synology.com/en-global/DSM/tutorial/What_are_the_differences_between_QuickConnect_and_DDNS>
- `synology-ddns`: <https://kb.synology.com/en-global/DSM/help/DSM/AdminCenter/connection_certificate?version=7>
- `webauthn-rs-rpid`: <https://github.com/kanidm/webauthn-rs/blob/6d8d4d13b5596c323ffad96006eac5347c247944/tutorial/server/axum/src/startup.rs#L10-L14>

<!-- link reference definitions -->
[wa-l3]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/
[wa-api]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-api
[wa-rpid]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#rp-id
[wa-create]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-createCredential
[wa-reg]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-registering-a-new-credential
[wa-verify]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-verifying-assertion
[wa-ror]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-related-origins
[wa-signal]: https://www.w3.org/TR/2026/REC-webauthn-3-20260825/#sctn-signal-methods
[sc-trust]: https://www.w3.org/TR/secure-contexts/#is-origin-trustworthy
[ctap-hybrid]: https://fidoalliance.org/specs/fido-v2.3-ps-20260226/fido-client-to-authenticator-protocol-v2.3-ps-20260226.html#sctn-hybrid
[ctap-ble]: https://fidoalliance.org/specs/fido-v2.3-ps-20260226/fido-client-to-authenticator-protocol-v2.3-ps-20260226.html#hybrid-ble-channel
[rfc8908]: https://www.rfc-editor.org/rfc/rfc8908
[rfc8910]: https://www.rfc-editor.org/rfc/rfc8910#section-2
[rfc6797]: https://www.rfc-editor.org/rfc/rfc6797#section-12.1
[rfc5280]: https://www.rfc-editor.org/rfc/rfc5280#section-4.2.1.10
[rfc9773]: https://www.rfc-editor.org/rfc/rfc9773
[cookie-host]: https://datatracker.ietf.org/doc/html/draft-ietf-httpbis-rfc6265bis#section-4.1.3.2
[persist-draft]: https://datatracker.ietf.org/doc/draft-ietf-acme-dns-persist/
[br]: https://cabforum.org/working-groups/server/baseline-requirements/requirements/
[cab-sc081]: https://cabforum.org/2025/04/11/ballot-sc081v3-introduce-schedule-of-reducing-validity-and-data-reuse-periods/
[psl]: https://publicsuffix.org/list/public_suffix_list.dat
[psl-guide]: https://github.com/publicsuffix/list/wiki/Guidelines
[cr-tls]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/chrome/browser/chrome_content_browser_client.cc#7403
[cr-tls-android]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/content/browser/renderer_host/render_frame_host_impl.cc#19958
[cr-msg-tls]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/third_party/blink/renderer/modules/credentialmanagement/authentication_credentials_container.cc#1457
[cr-msg-ip]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/third_party/blink/renderer/modules/credentialmanagement/authentication_credentials_container.cc#1321
[cr-ip]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/components/webauthn/core/browser/webauthn_security_utils.cc#44
[cr-seclevel]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/components/security_state/core/security_state.cc#84
[cr-virtual]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/content/browser/webauth/authenticator_common_impl.cc#922
[cr-x509]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/net/android/java/src/org/chromium/net/X509Util.java#455
[cr-cable]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/cable/v2_handshake.cc#111
[cr-enclave-url]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/enclave/constants.cc#20
[cr-enclave-get]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/enclave/enclave_authenticator.cc#345
[cr-build-android]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/device/fido/BUILD.gn#81
[cr-captive-tab]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/chrome/browser/ssl/chrome_security_blocking_page_factory.cc#451
[cr-captive-os]: https://chromium.googlesource.com/chromium/src/+/583bbf02cefc4bb6abd92f546d4d872f83725193/chrome/browser/ui/ash/network/network_portal_signin_controller.cc#207
[cr-hsts]: https://chromium.googlesource.com/chromium/src/+/main/net/http/transport_security_state_static.json
[cr-crs-faq]: https://chromium.googlesource.com/chromium/src/+/main/net/data/ssl/chrome_root_store/faq.md
[cr-nc]: https://chromeenterprise.google/policies/enforce-local-anchor-constraints-enabled/
[cr-gpm-blog]: https://developer.chrome.com/blog/passkeys-gpm-desktop
[cr-signal]: https://developer.chrome.com/docs/identity/webauthn-signal-api
[webdev-ror]: https://web.dev/articles/webauthn-related-origin-requests
[cr-ror-blog]: https://developer.chrome.com/blog/passkeys-updates-chrome-129
[wk-ip]: https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/WebCore/Modules/webauthn/AuthenticatorCoordinator.cpp#L186-L190
[wk-idl]: https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/WebCore/Modules/webauthn/PublicKeyCredential.idl#L33
[wk-cna]: https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/WTF/wtf/cocoa/RuntimeApplicationChecksCocoa.mm#L506
[wk-gtk]: https://github.com/WebKit/WebKit/blob/a278105a350447bea3f013b7c9c1b99b1f9b2e38/Source/cmake/WebKitFeatures.cmake#L349
[wk-s18]: https://webkit.org/blog/15865/webkit-features-in-safari-18-0/
[wk-s26]: https://webkit.org/blog/17333/webkit-features-in-safari-26-0/
[apple-passkeys]: https://developer.apple.com/documentation/authenticationservices/supporting-passkeys
[apple-browser-ent]: https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser.public-key-credential
[apple-aasa]: https://developer.apple.com/documentation/xcode/supporting-associated-domains
[apple-passkey-sec]: https://support.apple.com/en-us/102195
[apple-trust]: https://support.apple.com/en-us/102390
[apple-tls]: https://support.apple.com/en-us/103769
[apple-398]: https://support.apple.com/en-us/102028
[apple-captive]: https://support.apple.com/en-us/102554
[apple-captive-api]: https://developer.apple.com/news/?id=q78sq5rv
[apple-forum-cna]: https://developer.apple.com/forums/thread/834869
[apple-qr]: https://support.apple.com/guide/iphone/scan-a-qr-code-iphe8bda8762/ios
[apple-autofill]: https://developer.apple.com/documentation/security/enabling-password-autofill-on-an-html-input-element
[ff-util-ip]: https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L165-L167
[ff-util-sc]: https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L168-L172
[ff-util-loop]: https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L174-L176
[ff-util-tls]: https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/dom/webauthn/WebAuthnUtil.cpp#L178-L218
[ff-pref]: https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/modules/libpref/init/StaticPrefList.yaml#L19396-L19398
[ff-pref-main]: https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml
[ff-captive]: https://github.com/mozilla-firefox/firefox/blob/b42441b06bc2b98160f12ee2dff262dd55583a9f/browser/base/content/browser-captivePortal.js#L391
[fenix-ca]: https://github.com/mozilla-firefox/firefox/blob/main/mobile/android/fenix/app/src/main/res/values/static_strings.xml
[ff-ror]: https://bugzilla.mozilla.org/show_bug.cgi?id=2010193
[moz-signal]: https://github.com/mozilla/standards-positions/issues/1075
[aosp-cpl-settings]: https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java#566
[aosp-cpl-ssl]: https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java#1181
[aosp-cpl-browser]: https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/src/com/android/captiveportallogin/CaptivePortalLoginActivity.java#974
[aosp-cpl-strings]: https://android.googlesource.com/platform/packages/modules/CaptivePortalLogin/+/8c97766cbe1763840181f66e5960b5d3ac0a4d66/res/values/strings.xml#7
[aosp-cct]: https://source.android.com/docs/core/connect/android-custom-tabs-captive-portal
[android-wsc]: https://developer.android.com/reference/androidx/webkit/WebSettingsCompat
[android-11-captive]: https://developer.android.com/about/versions/11/features/captive-portal
[android-nsc]: https://developer.android.com/privacy-and-security/security-config
[android-ca]: https://support.google.com/pixelphone/answer/2844832
[google-camera-qr]: https://support.google.com/camerafromgoogle/answer/12033278?hl=en
[pixel-qr]: https://support.google.com/pixelphone/answer/16561572?hl=en
[gts-persist]: https://developers.google.com/public-key-infrastructure/updates/september2026-dns-persist-01
[ms-captive]: https://learn.microsoft.com/en-us/windows-hardware/drivers/mobilebroadband/captive-portals
[gnome-helper]: https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/7904014f5b1a104c003aa481d1e4d0b9c7fe7f79/js/portalHelper/main.js#L157
[le-rl]: https://letsencrypt.org/docs/rate-limits/
[le-persist]: https://letsencrypt.org/2026/02/18/dns-persist-01/
[le-persist-status]: https://community.letsencrypt.org/t/dns-persist-01-deployment-status-and-timeline/246468
[le-45]: https://letsencrypt.org/2025/12/02/from-90-to-45/
[le-64]: https://letsencrypt.org/2026/10/07/64-day-certs/
[le-ip]: https://letsencrypt.org/2026/01/15/6day-and-ip-general-availability/
[le-ip-first]: https://letsencrypt.org/2025/07/01/issuing-our-first-ip-address-certificate/
[le-localhost]: https://letsencrypt.org/docs/certificates-for-localhost/
[plex-api]: https://developer.plex.tv/pms/
[plex-support]: https://support.plex.tv/articles/206225077-how-to-use-secure-server-connections/
[ts-https]: https://tailscale.com/kb/1153/enabling-https
[webthings]: https://github.com/WebThingsIO/gateway/blob/ea50ccb0b5a15aba7c7adde95ff52d0c18018b3a/src/certificate-manager.ts#L151
[webthings-reg]: https://github.com/WebThingsIO/registration_server
[synology-qc]: https://kb.synology.com/en-global/DSM/tutorial/What_are_the_differences_between_QuickConnect_and_DDNS
[synology-ddns]: https://kb.synology.com/en-global/DSM/help/DSM/AdminCenter/connection_certificate?version=7
[webauthn-rs-rpid]: https://github.com/kanidm/webauthn-rs/blob/6d8d4d13b5596c323ffad96006eac5347c247944/tutorial/server/axum/src/startup.rs#L10-L14
