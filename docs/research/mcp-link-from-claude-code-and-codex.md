# Linking Claude Code and Codex to the appliance's MCP server on the LAN

- **Research date:** 2026-11-08
- **Ticket:** #7
- **Versions tested:** Claude Code 2.1.314 and Codex CLI 0.166.0 on Linux, against MCP spec revision 2026-07-28.

Labels used below:

- **[tested]**: I ran it myself against a throwaway mock appliance. See [How the tests were run](#how-the-tests-were-run).
- **[unverified]**: I found no primary source.
- Every other claim links to its source.

## TL;DR

1. **Both CLIs connect directly to an MCP server on the LAN.** They speak streamable HTTP, and the request leaves the owner's own machine. Setup is one command per client. [tested] ([Claude Code](https://code.claude.com/docs/en/mcp#option-1-add-a-remote-http-server), [Codex](https://learn.chatgpt.com/docs/extend/mcp))
2. **No API key is needed anywhere.** Both clients implement MCP OAuth: protected resource metadata, PKCE S256, the `resource` parameter, and client ID metadata documents (CIMD), with dynamic client registration (DCR) as a fallback. The appliance can be its own authorization server, and the owner approves the link in a browser. [tested]
3. **Two client rules force HTTPS and a hostname:**
   - Claude Code refuses to send an OAuth token request to plain `http://` on any host other than loopback ([docs](https://code.claude.com/docs/en/errors#refusing-to-send-credentials-to-non-https-token-endpoint)). [tested]
   - Codex refuses OAuth when the server is addressed by a private IP literal such as `192.0.2.1`. It works with a hostname. [tested] ([source](https://github.com/modelcontextprotocol/rust-sdk/blob/98a54789b80110ad210495c4ad845c89e1980471/crates/rmcp/src/transport/auth.rs#L1244-L1314))
4. **Passkeys add the same need.** WebAuthn works only on a domain name, not an IP address, and only on HTTPS with no certificate error ([WebAuthn L3](https://www.w3.org/TR/webauthn-3/#sctn-createCredential)). An appliance name that the browser and both CLIs trust is therefore the core requirement.
5. **Public CAs will not issue for `.local` names or private IPs** ([CA/B Forum BR 4.2.2](https://cabforum.org/working-groups/server/baseline-requirements/requirements/)). The real choice is between:
   - a per-device public name with an ACME certificate;
   - the owner's own domain;
   - a private CA the owner installs.

   Both CLIs accept a private CA through an environment variable. [tested]
6. **What the appliance's authorization server needs:**
   - RFC 9728 protected resource metadata, and a `401` that carries `WWW-Authenticate`;
   - RFC 8414 metadata that advertises `client_id_metadata_document_supported`, `iss` support (RFC 9207), S256 and token auth `none`;
   - acceptance of any loopback callback port;
   - DCR as a fallback.

   Both clients use a fixed, public CIMD URL. The appliance can therefore ship those two small documents and link offline.
7. **The simplest flow that works for both clients today.** The "Link an AI agent" page shows one copyable line per client, built from the address the browser is already using:
   - Claude Code: `claude mcp add --transport http --scope user wrenway https://<name>/mcp && claude mcp login wrenway`
   - Codex: `codex mcp add wrenway --url https://<name>/mcp`. Codex starts the sign-in by itself. [tested]

   The browser then opens the appliance's consent page. The owner taps their passkey, and the agent is linked.
8. **Revocation must live on the appliance.** Claude Code's `mcp logout` revokes tokens at the server (RFC 7009). Codex's `mcp logout` only deletes its local copy. [tested] Keep a grant list on the appliance, issue short-lived access tokens, and rotate refresh tokens.
9. **Support both protocol eras.** Claude Code asks for revision 2026-07-28 first and falls back to 2025-11-25. Codex uses 2025-06-18. [tested] The server must keep the `initialize` handshake.
10. **Fog: the hosted clients cannot reach a LAN-only appliance.**
    - claude.ai connectors, and remote connectors in Claude Desktop, call the server from Anthropic's cloud and reject private addresses ([troubleshooting](https://claude.com/docs/connectors/building/troubleshooting)).
    - ChatGPT needs a public HTTPS endpoint or OpenAI's Secure MCP Tunnel ([docs](https://developers.openai.com/plugins/deploy/connect-chatgpt)).

## 1. Clients: transports and setup routes

### What each client supports

| | Claude Code | Codex CLI |
|---|---|---|
| Remote transports | Streamable HTTP (`--transport http`), deprecated SSE, and WebSocket via JSON only ([docs](https://code.claude.com/docs/en/mcp#installing-mcp-servers)) | Streamable HTTP (`--url`) ([docs](https://learn.chatgpt.com/docs/extend/mcp)) |
| Local transport | stdio (`claude mcp add <name> -- <cmd>`) | stdio (`codex mcp add <name> -- <cmd>`) |
| One-line add | `claude mcp add --transport http <name> <url>` | `codex mcp add <name> --url <url>` |
| Where config is stored | `~/.claude.json` for local and user scope, `.mcp.json` for project scope ([docs](https://code.claude.com/docs/en/mcp#mcp-installation-scopes)) | `~/.codex/config.toml`, or `.codex/config.toml` in a trusted project ([docs](https://learn.chatgpt.com/docs/extend/mcp)) |
| Paste JSON or TOML | `claude mcp add-json <name> '<json>'` | Edit a `[mcp_servers.<name>]` table |
| Sign in | `claude mcp login <name>`, or `/mcp` inside a session | `codex mcp login <name>`. `codex mcp add` also starts the sign-in when it detects OAuth. [tested] |
| No local browser | `claude mcp login <name> --no-browser`, then paste the redirect URL ([docs](https://code.claude.com/docs/en/mcp#authenticate-from-the-command-line)) | `codex mcp login <name> --no-browser`, same paste step ([docs](https://learn.chatgpt.com/docs/extend/mcp)) |
| Static token instead of OAuth | `--header "Authorization: Bearer …"` or `headersHelper` ([docs](https://code.claude.com/docs/en/mcp#use-dynamic-headers-for-custom-authentication)) | `bearer_token_env_var`, `http_headers` or `http_headers_helper` ([docs](https://learn.chatgpt.com/docs/extend/mcp)) |
| Deep link | `claude-cli://open?q=<prompt>` fills in a prompt but does not add a server ([docs](https://code.claude.com/docs/en/deep-links)) | None found **[unverified]** |
| OS | macOS, Windows (native or WSL), Linux ([docs](https://code.claude.com/docs/en/setup)) | macOS, Linux, Windows ([docs](https://learn.chatgpt.com/docs/codex/cli)) |

### Notes

- **Scope.** Claude Code's default scope is `local`: the server shows up only in the folder where the owner ran the command. `--scope user` makes it available in every project, which suits a household appliance ([docs](https://code.claude.com/docs/en/mcp#mcp-installation-scopes)). A project `.mcp.json` asks for approval before it is used ([docs](https://code.claude.com/docs/en/mcp#project-scope)).
- **Shared Codex config.** The ChatGPT desktop app, Codex CLI and the IDE extension share the same Codex config, so one `codex mcp add` covers all three ([docs](https://learn.chatgpt.com/docs/extend/mcp)).
- **Server instructions.** Codex reads the server's `instructions` field and uses it as guidance. It treats the first 512 characters as most important ([docs](https://learn.chatgpt.com/docs/extend/mcp)). This is a cheap way to tell the agent how setup works.
- **Protocol versions.**
  - Claude Code 2.1.314 sent a `server/discover` request for revision 2026-07-28. When it got an empty `400`, it fell back to `initialize` with 2025-11-25. [tested]
  - Codex 0.166.0 sent `initialize` with 2025-06-18. [tested]
  - Revision 2026-07-28 drops the `initialize` handshake and sessions ([changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog)). The appliance must therefore serve both shapes ([backward compatibility](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http#backward-compatibility)).
  - Claude Code uses the newer revision only on its "v2" runtime ([docs](https://code.claude.com/docs/en/mcp#mcp-client-runtimes)).
- **Stdio bridge.** A local proxy such as `mcp-remote` turns a remote server into a stdio server. It can do OAuth itself, and it allows plain HTTP with `--allow-http` ([package](https://www.npmjs.com/package/mcp-remote)). It needs Node on the owner's machine and adds a moving part. Keep it as a fallback, not the main path.
- **Deep links.** A `claude-cli://open?q=…` link opens a terminal with a prompt filled in, such as "Add the appliance MCP server and sign in". The owner still presses Enter. GitHub-rendered Markdown strips these links, but the appliance's own web UI can show them ([docs](https://code.claude.com/docs/en/deep-links)). Neither CLI has an "install MCP server" link like VS Code's or Cursor's.

## 2. Authorization

### 2.1 What the MCP spec asks for (revision 2026-07-28)

- **Servers** MUST serve OAuth 2.0 protected resource metadata (RFC 9728) ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization)).
- **Authorization servers** MUST implement OAuth 2.1 and publish RFC 8414 or OpenID Connect discovery metadata ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization)).
- **CIMD** is SHOULD. **DCR** is MAY and is now deprecated in favour of CIMD ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration), [changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog)).
- **Client priority:** pre-registered client, then CIMD if `client_id_metadata_document_supported` is set, then DCR if a `registration_endpoint` exists ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration)).
- **HTTPS:** all authorization server endpoints MUST use HTTPS. Redirect URIs MUST be `localhost` or HTTPS ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/security-considerations)).
- **CIMD fetch:** with CIMD, the authorization server fetches the client's metadata document from the client's HTTPS URL. It SHOULD guard against SSRF ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/security-considerations)).
- **Localhost redirects:** CIMD cannot stop localhost redirect impersonation. The server MUST show the redirect URI's hostname during authorization and SHOULD warn about localhost-only redirect URIs ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/security-considerations)).
- **Issuer check:** the server SHOULD return `iss` in the authorization response (RFC 9207), and clients MUST check it ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization)).

### 2.2 What each client does in practice

| | Claude Code 2.1.314 | Codex 0.166.0 |
|---|---|---|
| Discovery | `401` + `WWW-Authenticate`, then RFC 9728, then RFC 8414 [tested] ([docs](https://code.claude.com/docs/en/mcp#override-oauth-metadata-discovery)) | Same, and it also probes `GET /mcp` and several well-known paths [tested] |
| CIMD client ID | `https://claude.ai/oauth/claude-code-client-metadata` [tested] | `https://chatgpt.com/oauth/codex/client.json` when the server supports `iss`. Otherwise a per-server document under `https://chatgpt.com/oauth/codex/<callback_id>/client.json`. [tested] ([docs](https://learn.chatgpt.com/docs/extend/mcp)) |
| Redirect URI | `http://localhost:<port>/callback` [tested] | `http://127.0.0.1:<port>/callback` [tested] |
| DCR fallback | Yes. Sends `client_name: "Claude Code (<server name>)"` and `application_type: native`. [tested] | Yes. Sends `client_name: "Codex"` and `application_type: native`. [tested] |
| Pre-registered client | `--client-id`, `--client-secret`, `--callback-port` ([docs](https://code.claude.com/docs/en/mcp#use-pre-configured-oauth-credentials)) | `--oauth-client-id`, `--oauth-client-secret` ([docs](https://learn.chatgpt.com/docs/extend/mcp)) |
| PKCE S256, `resource`, `state` | Yes [tested] | Yes [tested] |
| Scope requested | The `scope` from `WWW-Authenticate` [tested]. Can be pinned with `oauth.scopes` ([docs](https://code.claude.com/docs/en/mcp#restrict-oauth-scopes)). | The challenge scope, then PRM `scopes_supported`. Can be set with `scopes` or `--scopes` ([docs](https://learn.chatgpt.com/docs/extend/mcp)). |
| `iss` check | Yes on the v2 runtime ([docs](https://code.claude.com/docs/en/mcp#mcp-client-runtimes)) | Yes ([docs](https://learn.chatgpt.com/docs/extend/mcp)) |
| Plain-HTTP token endpoint on the LAN | Refused on the v2 runtime [tested]. `MCP_SDK_GENERATION=v1` works around it [tested], but the docs advise HTTPS instead ([docs](https://code.claude.com/docs/en/errors#refusing-to-send-credentials-to-non-https-token-endpoint)). | Accepted when the server is addressed by hostname [tested] |
| Server addressed by private IP literal | Works [tested] | OAuth discovery fails: "names authorization servers … but none published usable metadata" [tested]. The rule rejects private, CGNAT and link-local IP literals ([source](https://github.com/modelcontextprotocol/rust-sdk/blob/98a54789b80110ad210495c4ad845c89e1980471/crates/rmcp/src/transport/auth.rs#L1244-L1314), pinned by [Codex 0.166.0](https://github.com/openai/codex/blob/rust-v0.166.0/codex-rs/Cargo.toml#L468)). |
| Token storage | macOS keychain, or a credentials file ([docs](https://code.claude.com/docs/en/mcp#use-pre-configured-oauth-credentials)) | `mcp_oauth_credentials_store = auto \| file \| keyring` ([reference](https://learn.chatgpt.com/docs/config-file/config-reference)) |
| Logout | `claude mcp logout` revokes the refresh and access tokens at the revocation endpoint [tested] | `codex mcp logout` removes local credentials only. No revocation request was sent. [tested] |

The two public CIMD documents are tiny and stable. [tested]

- **Claude Code** registers `http://localhost/callback` and `http://127.0.0.1/callback` with no port ([document](https://claude.ai/oauth/claude-code-client-metadata)).
- **Codex** registers the same two URIs ([document](https://chatgpt.com/oauth/codex/client.json)).

The authorization server must therefore accept any port on a loopback redirect, as RFC 8252 requires ([RFC 8252 §7.3](https://www.rfc-editor.org/rfc/rfc8252#section-7.3), [Codex docs](https://learn.chatgpt.com/docs/extend/mcp)).

### 2.3 Can the appliance be the authorization server and approve with a passkey?

**Yes.** The spec lets the authorization server live with the MCP server ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization)), and Home Assistant does exactly this (section 5). The flow:

1. The CLI calls `/mcp` and gets `401`. It discovers the appliance as its own authorization server.
2. The CLI opens the owner's default browser on the appliance's `/authorize` page.
3. The page shows "Claude Code wants to manage this appliance", with the redirect host and the scopes.
4. The owner signs in and confirms with the root account's passkey.
5. The appliance redirects to the loopback callback. The CLI exchanges the code at `/token`.

**Constraints that come from the browser, not from MCP:**

- **A domain name is required.** WebAuthn throws `SecurityError` when the page's effective domain is not a valid domain ([WebAuthn L3](https://www.w3.org/TR/webauthn-3/#sctn-createCredential)). An IPv4 address is not a valid domain ([URL Standard](https://url.spec.whatwg.org/#valid-domain)), so `https://192.0.2.1/authorize` cannot use a passkey.
- **HTTPS without errors is required.** WebAuthn is exposed only to secure contexts. For web pages that means a secure transport "established without errors" ([WebAuthn L3](https://www.w3.org/TR/webauthn-3/)). A certificate the owner clicked through does not qualify.
- **The passkey is bound to a name.** It is tied to its RP ID, so the name the owner uses at first boot must be the name used for linking agents later **[unverified for this setup; follows from the RP ID rules above]**.

**Offline linking.** With CIMD the authorization server fetches the client's document from `claude.ai` or `chatgpt.com` ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration)). The appliance usually has internet at this point, but the offline rule says linking must not depend on it.

- **Option:** ship the two known documents pinned in the image, and fall back to DCR for unknown clients. Both clients fall back to DCR when CIMD is not advertised. [tested]
- **Open question:** how pinned documents get updated.

### 2.4 Scoping and revocation

**Scoping.** Neither CLI asks the owner to choose scopes by default.

- The server decides through the `scope` in its `401` challenge. Both clients requested exactly that scope. [tested]
- To ask for more later, the server answers `403` with `error="insufficient_scope"` and the needed scope ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization)). Claude Code then shows the server as needing a new sign-in ([docs](https://code.claude.com/docs/en/mcp#restrict-oauth-scopes)).
- The access token must be bound to the appliance's MCP URL through the `resource` parameter, and the server MUST check the audience ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/security-considerations)).

**Revocation.**

- The spec says access tokens SHOULD be short-lived, and refresh tokens for public clients MUST rotate ([spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/security-considerations)).
- Claude Code's `claude mcp remove` deletes local tokens but does not revoke them. `claude mcp logout` does revoke ([docs](https://code.claude.com/docs/en/mcp#managing-your-servers)) [tested].
- Codex never told the server [tested].

So the appliance's own list of linked agents, with a revoke button that kills the refresh token, is the real control. Show each grant as client name, time linked and time last used.

## 3. TLS: self-signed certificates, private CAs and plain HTTP

### Results [tested]

| Server (on a LAN address) | Claude Code | Codex |
|---|---|---|
| `http://`, no auth | Connects | Connects, and tool calls work |
| `http://`, OAuth | Browser step works, token request refused (v2 runtime) | Works by hostname. Discovery is refused by IP literal. |
| `https://`, private CA, nothing configured | `UNABLE_TO_VERIFY_LEAF_SIGNATURE` | Request fails |
| `https://`, private CA, CA passed by env var | Connects, OAuth works (`NODE_EXTRA_CA_CERTS`) | Connects, OAuth works (`CODEX_CA_CERTIFICATE`) |
| `https://`, self-signed leaf, that leaf in `NODE_EXTRA_CA_CERTS` | Connects | Not tested |

### Notes from the docs

- **Claude Code:**
  - It trusts its bundled Mozilla roots plus the OS store by default ([docs](https://code.claude.com/docs/en/network-config#ca-certificate-store)). A private CA installed in the OS store should therefore work with no variable **[unverified: not tested, to keep the test machine unchanged]**.
  - The docs warn against `NODE_TLS_REJECT_UNAUTHORIZED=0` ([docs](https://code.claude.com/docs/en/errors#ssl-certificate-errors)). There is no per-server "insecure" switch **[unverified: none found]**.
- **Codex:**
  - `CODEX_CA_CERTIFICATE`, with `SSL_CERT_FILE` as fallback, sets a PEM bundle for its HTTPS clients ([docs](https://learn.chatgpt.com/docs/config-file/environment-variables)).
  - Whether it also reads the OS store for MCP connections is **[unverified]**.
- **Home Assistant's docs** say Claude Code connects "over HTTPS only" ([docs](https://www.home-assistant.io/integrations/mcp_server/)). That is broader than what I saw: plain HTTP without OAuth works. Only the OAuth token request is blocked.

### Getting a certificate everyone trusts

Public CAs must not issue certificates for internal names such as `router.local`, or for reserved IP addresses such as RFC 1918 ([CA/B Forum BR 4.2.2](https://cabforum.org/working-groups/server/baseline-requirements/requirements/)). The options:

| Option | Owner effort | Needs | Notes |
|---|---|---|---|
| A. Per-device public name, such as `<id>.devices.example.com`, plus an ACME certificate obtained by DNS-01 through a project-run service | None | Internet at first link; a service run by the project | Plex does this with `*.plex.direct` names that encode the LAN IP **[unverified; primary page returned 403]** ([support article](https://support.plex.tv/articles/206225077-how-to-use-secure-server-connections/)). The appliance is the LAN's DNS server, so it can also answer its own name locally. |
| B. Owner's own domain plus DNS-01 | High | A domain and a DNS API token | Suits power users later |
| C. Private CA per appliance | Medium: install the CA in the OS once, and set env vars for the CLIs | Nothing online | Works fully offline. Both CLIs proven with env vars [tested]. Browsers need the CA in the OS or browser store before the passkey step. |
| D. Plain HTTP plus a static bearer token pasted into the add command | Low | Nothing | Works in both CLIs ([Claude Code](https://code.claude.com/docs/en/mcp#option-1-add-a-remote-http-server), [Codex](https://learn.chatgpt.com/docs/extend/mcp)). No passkey on the page, the token travels in clear on the LAN, and it is stored in a config file. A fallback at most. |

## 4. Other clients (fog)

- **claude.ai custom connectors:**
  - Calls come from Anthropic's servers. The server must be reachable from the public internet and from Anthropic's IP ranges ([help](https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp), [IP ranges](https://platform.claude.com/docs/en/api/ip-addresses)).
  - A hostname that resolves to `10/8`, `172.16/12` or `192.168/16` is rejected before any request is sent. Connectors are IPv4-only ([troubleshooting](https://claude.com/docs/connectors/building/troubleshooting)).
  - Auth can be OAuth with CIMD or DCR, a client ID and secret entered by the user, authless, or static headers (beta). PKCE S256 is required ([auth](https://claude.com/docs/connectors/building/authentication)).
  - The callback is `https://claude.ai/api/mcp/auth_callback` ([auth](https://claude.com/docs/connectors/building/authentication)).
- **Claude Desktop:**
  - Remote connectors there are brokered through the cloud too ([help](https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp)).
  - Local stdio servers in `claude_desktop_config.json` and `.mcpb` desktop extensions run on the owner's machine and can reach the LAN ([MCPB](https://claude.com/docs/connectors/building/mcpb)). A small `.mcpb` that proxies to the appliance is a possible later route.
- **Claude Code and claude.ai connectors:** Claude Code also loads the owner's claude.ai connectors, through `mcp-proxy.anthropic.com` ([docs](https://code.claude.com/docs/en/mcp#use-mcp-servers-from-claude-ai), [network](https://code.claude.com/docs/en/network-config)). That does not help a LAN-only appliance.
- **ChatGPT:**
  - It needs a public HTTPS endpoint or OpenAI's Secure MCP Tunnel ([docs](https://developers.openai.com/plugins/deploy/connect-chatgpt)).
  - The tunnel is a client program inside the network that calls out to OpenAI. It can reach a private HTTP or stdio server ([tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels)).
  - Auth: OAuth with CIMD, DCR or static client credentials ([auth](https://developers.openai.com/plugins/build/auth)).
  - Which plans can do this is **[unverified]**: the help center blocked automated fetches.
  - The ChatGPT desktop app shares Codex's local MCP config ([docs](https://learn.chatgpt.com/docs/extend/mcp)).
- **Tunnels:**
  - Anthropic suggests Cloudflare Tunnel or ngrok for testing ([testing](https://claude.com/docs/connectors/building/testing)).
  - Anthropic also has MCP tunnels for Enterprise in research preview ([overview](https://claude.com/docs/connectors/mcp-tunnels/overview)).

## 5. Prior art

**Home Assistant: the closest match.** Docs: [MCP server integration](https://www.home-assistant.io/integrations/mcp_server/).

- **Transport:** streamable HTTP at `/api/mcp` since 2025.10 ([PR 153779](https://github.com/home-assistant/core/pull/153779)).
- **OAuth:** it is its own authorization server. It added, in order:
  - RFC 9728 metadata ([PR 166213](https://github.com/home-assistant/core/pull/166213));
  - the CIMD flag ([PR 166220](https://github.com/home-assistant/core/pull/166220));
  - CIMD redirect checks ([PR 176286](https://github.com/home-assistant/core/pull/176286));
  - PKCE S256 ([PR 181957](https://github.com/home-assistant/core/pull/181957));
  - dynamic loopback ports for Claude Code and Codex ([PR 185544](https://github.com/home-assistant/core/pull/185544)).

  It does not support RFC 7591 DCR ([docs](https://www.home-assistant.io/integrations/mcp_server/)).
- **Setup UX:** Settings → System → AI has a Model Context Protocol card. The owner enables it and copies the URL ([release 2026.10](https://www.home-assistant.io/blog/2026/10/07/release-202610/), [docs](https://www.home-assistant.io/integrations/mcp_server/)). The docs give one command per client:
  - `claude mcp add --transport http home-assistant <url>`, then `claude mcp login home-assistant`;
  - `codex mcp add homeassistant --url <url>`.
- **Scoping:**
  - Admin account required by default.
  - A "Device control" tool set that sees only exposed entities.
  - A read-only option ([PR 185959](https://github.com/home-assistant/core/pull/185959), [docs](https://www.home-assistant.io/integrations/mcp_server/)).
- **TLS and remote access:** it points to its paid cloud service for TLS and remote access ([docs](https://www.home-assistant.io/integrations/mcp_server/)).

**Others:**

- **QNAP MCP Assistant (beta):** a setup assistant that covers Claude Code and Codex, plus a read-only mode ([product page](https://www.qnap.com/en/software/mcp-assistant)). Details are **[unverified]**.
- **TrueNAS MCP:** a local stdio binary that talks to the NAS over `wss://` with an API key. It has a `--tls-ca` flag for self-signed setups ([repo](https://github.com/truenas/truenas-mcp)).
- **Tailscale Aperture:** an MCP endpoint on the tailnet. Identity comes from the tailnet, so there is no client token ([docs](https://tailscale.com/docs/aperture/mcp-server)).
- **openwrt-mcp (community, on the router):**
  - The daemon listens on loopback only and is reached through an SSH tunnel.
  - A `pair` command prints a token, and grants carry scopes and an expiry ([repo](https://github.com/GlassOnTin/openwrt-mcp)).
- **GitHub's remote MCP server:** per-client one-liners for Claude Code and Codex, and install badges for VS Code and Cursor ([repo](https://github.com/github/github-mcp-server)).
- **No official MCP server** was found for OPNsense, pfSense, UniFi, MikroTik, Synology or Proxmox **[unverified negative]**.

**Patterns worth copying:**

1. One "Link an AI agent" card. It shows copyable commands built from the address the browser already uses (Home Assistant).
2. No secret to copy. Use OAuth with CIMD and accept any loopback port.
3. Safe defaults: admin-only, a read-only option, and per-agent grants with expiry.
4. Server `instructions` that tell the agent what to do first.

## Open questions

- **Naming and TLS.** Option A (project DNS plus ACME) is the only zero-effort path for both the passkey and the CLIs. It needs a project-run service, internet at link time and a privacy review. Option C is the offline fallback. This needs a decision, probably an ADR.
- **Internet for the owner's laptop.** The first-boot rule blocks routing until the root account exists. The AI client then needs internet for its model. When does the owner's device get WAN access?
- **CIMD documents.** Should the image pin Claude Code's and Codex's documents? How are they updated? Should unknown clients fall back to DCR?
- **Scope design.** One admin scope, or read and write split, with a per-agent expiry? This overlaps the MCP-server fog item on confirmation of risky changes.
- **Client changes to watch:**
  - whether the private-IP rule in Codex's SDK grows to check DNS answers, which would break `.local` and LAN names;
  - whether Codex adds token revocation on logout;
  - whether Codex adopts revision 2026-07-28.
- **Platforms.** macOS and Windows behaviour, and Codex's use of the OS trust store, were not tested.
- **A setup folder.** The appliance could offer a downloadable folder holding `.mcp.json`, `.codex/config.toml` and an `AGENTS.md` that tells the agent how to continue setup. Is that simpler than one command plus server `instructions`?

## How the tests were run

- **Mock appliance.** A throwaway Python mock served:
  - streamable HTTP in the `initialize` era, rejecting `server/discover` with an empty `400`;
  - an OAuth authorization server that approves every request automatically.

  The authorization server advertised RFC 9728 and RFC 8414 metadata, CIMD, `iss`, S256, token auth `none`, and optionally DCR and a revocation endpoint.
- **Variants.** Plain HTTP and HTTPS, with a private CA and with a self-signed leaf. Each variant was reached by a LAN IPv4 literal and by the test machine's mDNS name.
- **Isolation.** Claude Code ran with `CLAUDE_CONFIG_DIR`, and Codex with `CODEX_HOME`, both pointing to a scratch folder inside the worktree. The folder was deleted afterwards. The owner's global configs were not changed.
- **Sign-in.** `mcp login --no-browser` ran in a pseudo-terminal. A script fetched the printed authorization URL and pasted the callback URL back.
- **One Codex tool call.** A single `codex exec --ephemeral --ignore-user-config` run, with `-c` overrides, called a tool on the plain-HTTP and private-CA mocks.
- **Privacy.** Addresses and host names from the test machine are left out of this document.

## Sources

**MCP specification, revision 2026-07-28**

- Changelog: https://modelcontextprotocol.io/specification/2026-07-28/changelog
- Authorization: https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization
- Client registration: https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration
- Authorization server discovery: https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/authorization-server-discovery
- Security considerations: https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/security-considerations
- Streamable HTTP: https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http

**Claude Code**

- MCP: https://code.claude.com/docs/en/mcp
- Errors: https://code.claude.com/docs/en/errors
- Network config: https://code.claude.com/docs/en/network-config
- Deep links: https://code.claude.com/docs/en/deep-links
- Setup: https://code.claude.com/docs/en/setup
- Client metadata document: https://claude.ai/oauth/claude-code-client-metadata

**Codex**

- MCP: https://learn.chatgpt.com/docs/extend/mcp (redirected from https://developers.openai.com/codex/mcp)
- Environment variables: https://learn.chatgpt.com/docs/config-file/environment-variables
- Config reference: https://learn.chatgpt.com/docs/config-file/config-reference
- CLI: https://learn.chatgpt.com/docs/codex/cli
- Client metadata document: https://chatgpt.com/oauth/codex/client.json
- `rmcp` pin in Codex 0.166.0: https://github.com/openai/codex/blob/rust-v0.166.0/codex-rs/Cargo.toml#L468
- `rmcp` private-IP rule: https://github.com/modelcontextprotocol/rust-sdk/blob/98a54789b80110ad210495c4ad845c89e1980471/crates/rmcp/src/transport/auth.rs#L1244-L1314

**Web and PKI standards**

- WebAuthn Level 3: https://www.w3.org/TR/webauthn-3/
- URL Standard, valid domain: https://url.spec.whatwg.org/#valid-domain
- CA/Browser Forum Baseline Requirements (v2.3.1): https://cabforum.org/working-groups/server/baseline-requirements/requirements/
- RFC 8252 (loopback redirects): https://www.rfc-editor.org/rfc/rfc8252#section-7.3

**Fog: hosted clients**

- Claude custom connectors: https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp
- Connector troubleshooting: https://claude.com/docs/connectors/building/troubleshooting
- Connector authentication: https://claude.com/docs/connectors/building/authentication
- Anthropic IP ranges: https://platform.claude.com/docs/en/api/ip-addresses
- MCP bundles: https://claude.com/docs/connectors/building/mcpb
- Connector testing: https://claude.com/docs/connectors/building/testing
- Anthropic MCP tunnels: https://claude.com/docs/connectors/mcp-tunnels/overview
- ChatGPT connect: https://developers.openai.com/plugins/deploy/connect-chatgpt
- ChatGPT auth: https://developers.openai.com/plugins/build/auth
- OpenAI Secure MCP Tunnel: https://developers.openai.com/api/docs/guides/secure-mcp-tunnels

**Prior art**

- Home Assistant integration: https://www.home-assistant.io/integrations/mcp_server/
- Home Assistant 2026.10 release: https://www.home-assistant.io/blog/2026/10/07/release-202610/
- Home Assistant core PRs: [153779](https://github.com/home-assistant/core/pull/153779), [166213](https://github.com/home-assistant/core/pull/166213), [166220](https://github.com/home-assistant/core/pull/166220), [176286](https://github.com/home-assistant/core/pull/176286), [181957](https://github.com/home-assistant/core/pull/181957), [185544](https://github.com/home-assistant/core/pull/185544), [185959](https://github.com/home-assistant/core/pull/185959)
- QNAP MCP Assistant: https://www.qnap.com/en/software/mcp-assistant
- TrueNAS MCP: https://github.com/truenas/truenas-mcp
- Tailscale Aperture: https://tailscale.com/docs/aperture/mcp-server
- openwrt-mcp: https://github.com/GlassOnTin/openwrt-mcp
- GitHub MCP server: https://github.com/github/github-mcp-server
- mcp-remote: https://www.npmjs.com/package/mcp-remote
- Plex secure connections: https://support.plex.tv/articles/206225077-how-to-use-secure-server-connections/
