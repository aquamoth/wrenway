# Linking an AI agent

How the owner links Claude Code or Codex on their own computer to the router, as settled by [Prototype: linking an AI agent](https://github.com/aquamoth/wrenway/issues/9). These rules are for the implementation and its tests. What comes next, the agent actually working the setup, is [Task: the agent works the setup with the owner](https://github.com/aquamoth/wrenway/issues/27).

## Starting point for the implementation

- Branch `prototype/ai-link`, closed at `e82fc4d`.
- `prototypes/ai-link-stub`: a Rust stub of the router's side. It serves the MCP endpoint, its own OAuth authorization server, the certificate and the link scripts. Its README holds the commands, what each script does, and the test table.
- `prototypes/daily-phone-ui/src/firstboot/`: the wizard's agent step and the consent page, talking to the stub through Vite's `/stub` proxy.

## Principles

- **The web workflow is the product.** It works from a phone and from a computer, with no AI and no internet. An agent is an optional accelerator.
- **Offer only what this device can use.** The offer appears only on a computer that can run an agent, never on a phone, and never as "do this on another device".
- **The router drives.** The MCP server's instructions tell the agent what to do and in what order. The wizard stays on screen and updates live as the agent works. The agent may press Activate once the owner agrees.
- **The owner's own subscription.** No API key is held by the router (an API-key path stays open on the map). The router running an agent itself is [Research: an AI agent running on the router](https://github.com/aquamoth/wrenway/issues/26).

## Where it appears

1. **Admin password page**, when there is internet: "Set up with an AI agent", a leave-action under Next. Not shown while busy or on a phone. A computer on the setup Wi-Fi gets it too. (It moved here from the check page in [Grilling: first-boot claim and lockdown rules](https://github.com/aquamoth/wrenway/issues/10), because the link is approved with the password already set.)
2. Choosing it saves the password, which also gives this computer internet for the agent's model, and goes to the **agent step**.
3. **The offer**: what the agent does, and that it needs Claude Code or Codex with the owner's own subscription. Two large choices, Claude Code or Codex. The primary is "Link Claude Code" (or Codex); "Continue without an agent" removes the step.
4. **The command**, only after "Link …": an operating-system choice (preselected from the browser) and the command, with Copy in the box's corner. The primary reads "Waiting for the link…", disabled, and becomes Next once the agent has linked.
5. **While waiting**, the only way out is **Cancel**, and Back does the same: both withdraw the link and return to the offer, where the owner can pick the other agent or continue without one. Forward is hidden.

## The copied command

One command per agent and operating system, with the certificate's SHA-256 fingerprint in it:

1. Download the router's certificate without trusting it.
2. Check its fingerprint against the one on the page.
3. Fetch the link script over a connection that trusts only that certificate, save it, then run it. Never pipe it into `sh`: the sign-in needs the terminal, and Claude Code on macOS can't reopen `/dev/tty`.

On Windows it is a PowerShell one-liner using `curl.exe` (which ships with Windows, and needs `--ssl-no-revoke` for a self-signed certificate).

The scripts make each CLI trust the router **without admin rights and without the OS certificate store**:

| | Trust | Then |
| --- | --- | --- |
| Claude Code | `NODE_EXTRA_CA_CERTS` in the `env` block of `~/.claude/settings.json` (adds to the normal roots) | `claude mcp add --scope user`, `claude mcp login` |
| Codex, macOS and Linux | A bundle of the system roots plus the router's certificate, named by `SSL_CERT_FILE` in `~/.codex/.env` (it replaces the roots, hence the bundle) | `codex mcp add`, which starts the sign-in |
| Codex, Windows | The user-level environment variable `CODEX_CA_CERTIFICATE` (adds to the roots; Codex there reads neither `.env` nor the Windows store) | `codex mcp add` |

Each script removes an earlier `wrenway` entry before adding it again, so running it twice is safe.

## Rules

- **The certificate** is a `CA:FALSE` leaf with the router's names in its subject alternative names, backdated by a day or more. Codex refuses a `CA:TRUE` one even when trusted. A computer whose clock runs behind (a dual-booted Windows often does) rejects a certificate made minutes ago, and the router may not know the time at first boot.
- **Address the router by name**, `router.local` or `router.home.arpa` (or `wrenway.local` or `wrenway.home.arpa`), never by an IP address. Codex refuses an authorization server at a private, shared (`100.64.0.0/10`) or link-local IP literal, even the resource's own, while the same router under a name works.
- **Consent** happens on the router's own web UI. `/authorize` sends the browser to a consent page: "Link Claude Code?", with "Link Claude Code" and "Don't link".
  - In a browser that holds the owner's session it is one tap. The session cookie is set when the admin password is saved: HttpOnly, Secure, SameSite=Strict.
  - In any other browser it asks for the admin password.
  - The consent form carries an anti-forgery token bound to the session and the request.
- **The router accepts a link request only while the setup page waits for that agent.** Showing the command starts the wait for that one agent; Cancel ends it and withdraws open consent requests and approvals not yet exchanged for a token. A cancelled run, or one for the other agent, lands on "No longer waiting for Claude Code" and links nothing.
- **Linked agents** appear on the page as they link (the page polled in the prototype; the real web UI uses the live channel over WebSockets).
- **A linked agent is not a device that drives setup.** It acts for the root account through its grant; a takeover by another device leaves it linked.
- **The setup Wi-Fi rename**: a computer on the setup Wi-Fi drops off when the Wi-Fi takes the household name. The router's instructions tell the agent to warn the owner first, make the rename its last action in that turn, and ask the owner to rejoin under the new name and then say so. Its MCP entry points at `router.local`, which doesn't change, so it carries on after the rejoin; it registers again only if it has to.

## Scenarios to test

- Both agents on Linux, macOS and Windows: link, then a real conversation through the vendor's model with the trust settings in place.
- Consent in the browser that saved the password (no password asked) and in another browser (password asked; a wrong one refused).
- Cancel after the command was copied but before the browser opened; after the consent page opened; then linking the other agent.
- No offer on a phone or without internet; the offer on the password page, not the check page.
- A computer on the setup Wi-Fi: link, let the agent rename the Wi-Fi, rejoin, and the agent carries on.
- A takeover by another device while an agent is linked: the agent stays linked.
- A computer whose clock runs an hour behind.

## Not prototyped, to implement and test

- **Tested so far:** a conversation through the model only with Codex on Linux. Both CLIs link and connect on all three systems.
- **Old Claude Code builds** (the npm build 2.1.114) have no `claude mcp login`. The script should check the version and say what to update.
- **After Cancel**, the CLI in the terminal keeps waiting until the owner presses Ctrl+C. The router can't stop it.
- **The prototype's Copy** falls back to an older copy method on plain HTTP. The real router serves HTTPS and doesn't need it.
- **The prototype's offer** is still on the check page; the real one is on the admin password page.
- **Unlinking**, and the list of linked agents with their grants, belong to identity on the map.
