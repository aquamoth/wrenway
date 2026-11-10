# An AI agent running on the appliance itself

- **Research date:** 2026-11-10
- **Ticket:** #26
- **Versions checked:** Claude Code 2.1.319 and Codex CLI 0.167.0 (tag `rust-v0.167.0`, released 2026-11-06), both on Linux x86_64. Vendor docs were read on the research date.

Labels used below:

- **[tested]**: I ran it myself on a Linux workstation, with a throwaway config directory and without finishing any sign-in. See [How the checks were run](#how-the-checks-were-run).
- **[measured]**: a number read off processes or files on that workstation, not on appliance hardware.
- **[unverified]**: I found no primary source, or the sources leave the point open.
- Every other claim links to its source.

## TL;DR

1. **Yes, both agents can run on the appliance, but only on hardware with real headroom.** Both CLIs are thin clients (the model runs at the vendor) and ship for Linux on x64 and arm64. Each binary is about 0.3 GB on disk and each running agent takes about 0.25–0.35 GB of RAM [measured]. Anthropic asks for "4 GB+ RAM" on the machine ([setup](https://code.claude.com/docs/en/setup#system-requirements)); OpenAI publishes no minimum [unverified]. An x86 NUC-class box with 8 GB or more qualifies. A Raspberry Pi 5 with 8 GB should, and a 4 GB one only meets Anthropic's bare minimum. Small routers don't.
2. **Sign-in works from a phone for both, by different routes:**
   - **Codex** has a real device-code flow. `codex login --device-auth` prints `https://auth.openai.com/codex/device` and a one-time code that lasts 15 minutes. The owner opens it on the phone and nothing has to travel back to the appliance [tested]. The owner must first turn on device-code login in ChatGPT's security settings, and the flow is marked beta ([auth](https://learn.chatgpt.com/docs/auth)).
   - **Claude Code** has no device-code flow. Without a browser it prints a claude.com URL whose redirect is `https://platform.claude.com/oauth/code/callback`. The page shows a code, and the CLI waits at `Paste code here if prompted >` [tested]. So the code has to get from the phone back into the CLI on the appliance. Anthropic forbids third parties to "collect, store, or intermediate Claude.ai credentials or session tokens" ([legal](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)). Whether relaying that code through the router's web UI counts is **unclear: ask Anthropic**.
3. **The vendors' terms point the two agents at different phone surfaces:**
   - **Claude Code:** use **Remote Control** with the Claude phone app. It is the vendor's own phone UI for a local session, needs a Pro, Max, Ultra, Team or Enterprise login, and makes outbound connections only ([Remote Control](https://code.claude.com/docs/en/remote-control)). Anthropic doesn't allow a third party to drive the owner's subscription from its own chat page, Agent SDK or `claude -p` ([Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview), [legal](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)).
   - **Codex:** use **a chat page in the router's own web UI**, built on `codex app-server`. OpenAI documents the app-server for embedding Codex "inside your own product", with a device-code login type. It says local or open-source apps that use its ChatGPT sign-in "can continue using it", and that this was "never permitted for commercial or hosted services" ([app-server](https://learn.chatgpt.com/docs/app-server#auth-endpoints)).
   - **Codex in the ChatGPT phone app** is documented only for hosts running the ChatGPT desktop app on macOS or Windows. Setup "can't [be set] up from the Codex CLI" ([remote connections](https://learn.chatgpt.com/docs/remote-connections#before-you-set-up-remote)). The CLI already carries an experimental `codex remote-control` command [tested], but it is undocumented: don't build on it yet.
4. **Confinement to the router's MCP tools is possible for both, in files the read-only image can own:**
   - **Claude Code** reads `/etc/claude-code/managed-settings.json` and `/etc/claude-code/managed-mcp.json`. They remove tools by name, allow only `mcp__wrenway__*`, and pin the MCP server set ([managed MCP](https://code.claude.com/docs/en/managed-mcp#exclusive-control-with-managed-mcp-json), [permissions](https://code.claude.com/docs/en/permissions)).
   - **Codex** reads `/etc/codex/requirements.toml`. It turns off the shell tool, forces the read-only sandbox, turns off web search and allows only listed MCP servers ([config reference](https://learn.chatgpt.com/docs/config-file/config-reference#requirementstoml), [managed configuration](https://learn.chatgpt.com/docs/enterprise/managed-configuration)).
   - **Neither is the boundary.** Claude Code's tool list grows with updates, and a deny list can't name future tools. The real boundary is the systemd unit: a dedicated user, a read-only system, a writable state directory only, and no path to the core's own files.
5. **Lifecycle fits the A/B image differently for each:**
   - **Codex** is Apache-2.0 and ships static musl binaries with sigstore signatures for x86_64 and aarch64 ([repo](https://github.com/openai/codex), [release](https://github.com/openai/codex/releases/tag/rust-v0.167.0)). It can go into the image (or a signed system extension) at a pinned version.
   - **Claude Code** is "All rights reserved". Preinstalling or running it in a product requires Anthropic's Commercial Terms, with the binary unmodified and every sign-in method intact ([legal](https://code.claude.com/docs/en/legal-and-compliance#can-customers-offer-claude-code-in-their-products)). The safer shape is for the appliance to download it from Anthropic's signed repository into the data partition after the owner opts in.
   - **Sign-in state** lives in one directory per agent (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`). Keep it on the data partition *outside* the per-slot configuration copy, so a fallback to the older slot doesn't bring back stale tokens.
6. **The open question to settle with the vendors before building:**
   - **Anthropic:** whether an open-source appliance image may download and host Claude Code for its owner, and may relay the sign-in code.
   - **OpenAI:** whether an appliance's built-in chat page counts as a "local or open-source application" for app-server ChatGPT sign-in. Its replacement, Sign in with ChatGPT, has no phone-friendly flow (see [2.3](#23-codex-sign-in-with-chatgpt-is-not-a-way-out-yet)).

## 1. Hardware

### What the agent needs

Both agents send the model work to the vendor and run only the client loop, tools and MCP connections locally. The appliance pays for a large binary, a few hundred MB of RAM per running agent, an outbound HTTPS connection, and some disk for session logs.

| | Claude Code 2.1.319 | Codex CLI 0.167.0 |
| --- | --- | --- |
| Published requirements | "4 GB+ RAM, x64 or ARM64 processor". Debian 10+, Ubuntu 20.04+, Alpine 3.19+. Internet connection required ([setup](https://code.claude.com/docs/en/setup#system-requirements)) | None published for the CLI **[unverified]** |
| Linux builds | Native binary for `linux-x64`, `linux-arm64` and their musl variants ([setup](https://code.claude.com/docs/en/setup#install-with-npm)). Signed apt, dnf and apk repositories ([setup](https://code.claude.com/docs/en/setup#install-with-linux-package-managers)) | Static musl builds for `x86_64` and `aarch64`, each with a `.sigstore` file ([release assets](https://github.com/openai/codex/releases/tag/rust-v0.167.0)) |
| Binary on disk | 340 MB single file [measured] | 320 MB `codex`, plus `codex-code-mode-host` (79 MB) and `codex-exec-server` (82 MB) in the daemon package. 516 MB for one version of that package [measured] |
| Download | Not measured | `codex-x86_64-unknown-linux-musl.tar.gz` 123 MB, aarch64 114 MB ([release assets](https://github.com/openai/codex/releases/tag/rust-v0.167.0)) |
| Versions kept | The native installer keeps the current version, any running one and the two newest ([setup](https://code.claude.com/docs/en/setup#install-on-network-storage)), so about 1 GB | One per install unless the updater keeps more **[unverified]** |
| RAM of a running agent | About 330 MB RSS per `claude` process in `stream-json` mode, for sessions with long conversations [measured] | About 233 MB RSS for `codex app-server` plus 72 MB for its daemon [measured] |
| CPU | Not measured. Both mostly wait on the network. | Not measured |

The RAM figures come from a workstation running a desktop session, not from appliance hardware. They are a ceiling for a short setup conversation, not a floor.

### Which platforms qualify

- **x86 NUC-class (the first platform, ADR 0001):** qualifies. Such boxes usually carry 8–16 GB of RAM and tens of GB of storage, so 1–2 GB of disk and up to 0.5 GB of RAM for an optional agent is affordable.
- **Raspberry Pi 5:**
  - **Architecture:** both CLIs ship arm64 Linux builds.
  - **Memory:** the 8 GB and 16 GB models fit comfortably. The 4 GB model meets Anthropic's "4 GB+" with the routing daemons sharing it, which is tight.
  - **Storage:** an SD card or NVMe drive with at least 2 GB free for the agent area is enough.
  - **Not tested on a Pi 5 [unverified].** Check the kernel's memory page size when it is. Raspberry Pi's own kernels use larger pages on the Pi 5 than Debian's generic arm64 kernel. I found no vendor statement either way for these binaries.
- **Small routers** (a few hundred MB of RAM, flash measured in MB): don't qualify. A single agent binary is larger than their whole storage. That matches the owner's premise.

The appliance should offer the on-router agent only when the hardware and the WAN are both up to it. That follows the rule [offer only what this device can use](../design/ai-link.md#principles). Both agents need the internet: Claude Code says so ([setup](https://code.claude.com/docs/en/setup#system-requirements)), and Codex sends every turn to OpenAI.

## 2. Sign-in without a computer

### 2.1 Codex: device code

- `codex login --device-auth` prints a link and a one-time code [tested]:

  ```text
  Follow these steps to sign in with ChatGPT using device code authorization:
  1. Open this link in your browser and sign in to your account
     https://auth.openai.com/codex/device
  2. Enter this one-time code (expires in 15 minutes)
     XXXX-XXXX
  Continue only if you started this login in Codex. If a website or another person gave you this code, cancel.
  ```

- The app-server has the same flow as `account/login/start` with `type: "chatgptDeviceCode"`. It returns `verificationUrl` and `userCode`, and "the frontend owns the UX" ([app-server](https://learn.chatgpt.com/docs/app-server#3b-log-in-with-chatgpt-device-code-flow)). The router's web UI can show both as a tappable link and a large code. Nothing the owner does on the phone has to come back to the appliance.
- **Precondition:** device-code login is beta and must be enabled "in your ChatGPT security settings" (personal accounts) or in workspace permissions (workspace admins) ([auth](https://learn.chatgpt.com/docs/auth)). The wizard has to say so before showing the code.
- **Wording clash:** Codex's own warning says to cancel "if a website … gave you this code". Here the router's own page does. The wizard should say that the owner started the login from the router. Codex can't be changed to say otherwise.
- **Tokens:** "Codex refreshes tokens automatically during use before they expire" ([auth](https://learn.chatgpt.com/docs/auth)). No lifetime is published **[unverified]**.
- **Storage:** credentials go in `CODEX_HOME/auth.json`, or the OS keyring, chosen by `cli_auth_credentials_store = file | keyring | auto | ephemeral`. A managed `requirements.toml` can enforce it ([config reference](https://learn.chatgpt.com/docs/config-file/config-reference)). An appliance has no desktop keyring, so `file` under the agent's state directory is the right choice.

### 2.2 Claude Code: URL and pasted code

- `claude auth login` has `--claudeai`, `--console`, `--email` and `--sso`, and no device option [tested].
- With no browser, it prints an authorize URL whose `redirect_uri` is `https://platform.claude.com/oauth/code/callback`, then waits at `Paste code here if prompted >` [tested]. The docs describe the same step: "If your browser shows a login code instead of redirecting back after you sign in, paste it into the terminal" ([authentication](https://code.claude.com/docs/en/authentication#log-in-to-claude-code)).
- **The owner can do that from a phone only if the appliance gives them a way to type into the CLI.** That means a web terminal attached to the `claude` process, or a field that writes to its standard input.
- **Credentials and lifetime:**
  - Credentials go in `~/.claude/.credentials.json` (mode 0600), or under `CLAUDE_CONFIG_DIR` when that is set ([authentication](https://code.claude.com/docs/en/authentication#credential-management)).
  - The login does expire. Claude Code warns "Your login expires in 3 days · run /login to renew", and a Remote Control session "that outlives the login stops making progress" ([authentication](https://code.claude.com/docs/en/authentication#renew-an-expiring-login)). The lifetime isn't published **[unverified]**.
- **`claude setup-token` doesn't help.** It mints a one-year token for `CLAUDE_CODE_OAUTH_TOKEN`, but "it can't establish Remote Control sessions" ([authentication](https://code.claude.com/docs/en/authentication#generate-a-long-lived-token)), and Remote Control then fails with "requires a full-scope login token" ([Remote Control](https://code.claude.com/docs/en/remote-control#remote-control-requires-a-full-scope-login-token)). It also prints a long-lived secret that someone would have to copy around.

### 2.3 Codex: Sign in with ChatGPT is not a way out yet

OpenAI recommends that open-source apps move from app-server sign-in to **Sign in with ChatGPT** ([app-server](https://learn.chatgpt.com/docs/app-server#auth-endpoints)). Its open-source token-sharing mode doesn't fit an appliance today:

- It is browser OAuth with "an HTTP loopback callback on `127.0.0.1`" and no device grant ([sign-in](https://developers.openai.com/siwc/token-sharing-open-source/sign-in)). The callback reaches only the machine running the browser.
- For machines without a browser, OpenAI's guide is to sign in on another computer and copy the credential file over ([self-hosted VMs](https://developers.openai.com/siwc/token-sharing-open-source/self-hosted-vms)). That is the computer this ticket is trying to do without.
- Client IDs are "currently offered to a select group of commercial partners" by waitlist ([request a client ID](https://developers.openai.com/siwc/request-client-id)). The open-source mode uses dynamic registration instead ([sign-in](https://developers.openai.com/siwc/token-sharing-open-source/sign-in)).

So the device-code path through Codex's own sign-in (2.1) is the one that works from a phone today.

### 2.4 What the terms say about running it on an appliance

| | Anthropic | OpenAI |
| --- | --- | --- |
| Subscription use by the owner, on their own machine | Allowed. The legal page says nothing prevents "an end user from signing in to the unmodified Claude Code binary with their own Claude subscription, including where a platform hosts Claude Code" ([legal](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)). The Consumer Terms (effective 8 October 2025) forbid automated access "except … where we otherwise explicitly permit it" ([consumer terms](https://www.anthropic.com/legal/consumer-terms)). Claude Code is that permission. | ChatGPT sign-in is the documented way to use Codex with a subscription, in the CLI and app-server ([auth](https://learn.chatgpt.com/docs/auth)). I couldn't fetch OpenAI's Terms of Use (HTTP 403), so their wording is **[unverified]**. |
| A product that ships or runs the agent | "Preinstalling or running Claude Code in your products or services … requires agreeing to our Commercial Terms". The binary must stay unmodified, no built-in sign-in method may be removed or restricted, and each end user signs in with their own credentials ([legal](https://code.claude.com/docs/en/legal-and-compliance#can-customers-offer-claude-code-in-their-products)). | App-server ChatGPT sign-in "has never been permitted for commercial or hosted services". Local and open-source apps "can continue using it" ([app-server](https://learn.chatgpt.com/docs/app-server#auth-endpoints)). |
| The appliance's own chat UI on the owner's subscription | Not allowed without approval. "Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users" ([legal](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)). The Agent SDK page adds "including agents built on the Claude Agent SDK" ([Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview)). `claude -p` is "the Agent SDK via the CLI" ([headless](https://code.claude.com/docs/en/headless)). | Allowed for a local, open-source app, per the row above. OpenAI asks integrators to set `clientInfo.name` so their client shows up in compliance logs ([app-server](https://learn.chatgpt.com/docs/app-server)). |
| Credentials passing through the appliance's code | "Developers may not collect, store, or intermediate Claude.ai credentials or session tokens — sign-in to a Claude account must complete through Anthropic's own flow" ([legal](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)). The pasted code in 2.2 passes through the appliance. Whether that counts is **unclear: ask Anthropic**. | The device code is shown, not collected. Tokens stay in Codex's own `auth.json`. |
| Name and logo | "You can accurately say, in plain text, that your product has Claude Code preinstalled or that it runs Claude Code", but not use the names or logos as your own branding ([legal](https://code.claude.com/docs/en/legal-and-compliance#can-customers-offer-claude-code-in-their-products)) | Not researched |

**Open legal question for Anthropic.** Wrenway is an open-source project, and the owner installs its image. Does the project have to accept the Commercial Terms for the appliance to download and run Claude Code for the owner? Does a web terminal that carries the pasted code count as intermediating?

## 3. Talking to the agent from a phone

### 3.1 Claude Code: Remote Control and the Claude app

Remote Control connects the Claude app on iOS or Android, or claude.ai/code, to a Claude Code session running on the host. "Claude keeps running locally the entire time" ([Remote Control](https://code.claude.com/docs/en/remote-control)).

- **Plans:** "Pro, Max, Ultra, Team, and Enterprise plans. API keys are not supported." On Team and Enterprise, an Owner must enable it first ([requirements](https://code.claude.com/docs/en/remote-control#requirements)).
- **Network:** "outbound HTTPS requests only and never opens inbound ports". Transcripts are stored on Anthropic's servers while connected ([connection and security](https://code.claude.com/docs/en/remote-control#connection-and-security)). That fits an appliance behind its own firewall.
- **Server mode:** `claude remote-control` stays running and waits for sessions from the phone. `--spawn session` serves exactly one session. `--permission-mode` sets the starting mode ([start](https://code.claude.com/docs/en/remote-control#start-a-remote-control-session)). The phone finds it under **Code** in the Claude app, by name.
- **What doesn't suit an unattended service:**
  - A one-time `Enable Remote Control? (y/n)` and a workspace-trust question are asked in a terminal. "When its standard input or output isn't a terminal, the command can't ask and exits" ([requirements](https://code.claude.com/docs/en/remote-control#requirements)). The owner has to answer them once, through the same web terminal as the sign-in. The appliance shouldn't answer a vendor's consent prompt for the owner.
  - After about 10 minutes offline, server mode "gives up … and the `claude remote-control` process exits" ([limitations](https://code.claude.com/docs/en/remote-control#limitations)). A systemd `Restart=` brings it back, and `--continue` reattaches within about four hours ([resume](https://code.claude.com/docs/en/remote-control#resume-sessions-after-stopping-the-server)).
  - Global flags such as `--settings` aren't carried into the sessions the server spawns, and Claude Code "refuses to start" with them ([start](https://code.claude.com/docs/en/remote-control#start-a-remote-control-session)). Confinement therefore has to come from settings files, which is where it belongs anyway (section 4).
  - Setting `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` or `DISABLE_GROWTHBOOK` makes Remote Control unavailable ([requirements](https://code.claude.com/docs/en/remote-control#requirements)), so the appliance can't use them to quieten the CLI.
  - Running server mode under systemd without a terminal, once trusted, is **[unverified]**. Expect to give it a pseudo-terminal.
- **The phone experience is the vendor's.** Remote Control forwards permission prompts and push notifications to the app ([mobile push](https://code.claude.com/docs/en/remote-control#mobile-push-notifications)). It also lists the commands that work from mobile, such as `/mcp` as a text summary ([limitations](https://code.claude.com/docs/en/remote-control#limitations)).
- **What the owner needs on the phone:** the Claude app, signed in to the same account. The appliance's wizard can show the session name or a link to claude.ai/code.

Building a chat page in the router's UI on top of `claude -p --input-format stream-json` or the Agent SDK is technically easy. Section 2.4 says it isn't permitted on a subscription without Anthropic's approval.

### 3.2 Codex: a chat page in the router's web UI

`codex app-server` is "the interface Codex uses to power rich clients". OpenAI documents it for a "deep integration inside your own product: authentication, conversation history, approvals, and streamed agent events" ([app-server](https://learn.chatgpt.com/docs/app-server)).

- **Transport:** JSON-RPC over stdio by default. WebSocket is "experimental and unsupported" ([protocol](https://learn.chatgpt.com/docs/app-server#protocol)). The router's core would own the stdio pipe and relay it to its own authenticated web UI. The app-server itself never listens on the network.
- **What the page can show:** the device-code sign-in (2.1), streamed turns, approval requests, MCP server status, and the MCP OAuth login (`mcpServer/oauth/login`) ([app-server](https://learn.chatgpt.com/docs/app-server)).
- **Fits the wizard:** the page can sit beside the setup steps, the way the [linking design](../design/ai-link.md#principles) keeps the wizard on screen while the agent works.
- **OpenAI's warnings:** "Don't expose app-server transports directly on a shared or public network" ([remote connections](https://learn.chatgpt.com/docs/remote-connections#authentication-and-network-exposure)), and "Don't expose Codex execution in untrusted or public environments" ([auth](https://learn.chatgpt.com/docs/auth)). The chat page must therefore be owner-only: behind the session cookie, and not reachable from Untrusted or Visitors.

### 3.3 Codex: the ChatGPT phone app (not yet)

- **Documented setup:** "Remote access supports hosts running the ChatGPT desktop app on macOS and Windows", and "you can't set it up from the Codex CLI or IDE extension" ([remote connections](https://learn.chatgpt.com/docs/remote-connections#before-you-set-up-remote), [mobile](https://learn.chatgpt.com/docs/mobile)).
- **What the CLI already has:** CLI 0.167.0 has `codex remote-control start | stop | pair`, marked experimental. `pair` prints "a short-lived manual pairing code" [tested]. The source has Windows- and macOS-specific branches but no Linux exclusion ([`remote_control_cmd.rs`](https://github.com/openai/codex/blob/rust-v0.167.0/codex-rs/cli/src/remote_control_cmd.rs), [`host_device.rs`](https://github.com/openai/codex/blob/rust-v0.167.0/codex-rs/app-server-transport/src/transport/remote_control/host_device.rs)).
- **Not tested:** whether OpenAI's relay and the phone app accept a Linux CLI host. I didn't try it, because pairing registers a host on a real account **[unverified]**. Watch it. If it becomes documented, it would give Codex a vendor phone UI as well.

## 4. Confinement: only the router's MCP tools

The goal is no shell, no file access and no web access: the agent can only call the router's MCP tools. Each vendor has a policy layer the read-only image can own, and the operating system adds the boundary underneath.

### 4.1 Claude Code

- **Exclusive MCP set.** With `/etc/claude-code/managed-mcp.json` present, Claude Code "loads only these MCP servers". Users "can't add, modify, or use any other MCP servers, including plugin-provided servers and servers passed with the `--mcp-config` CLI flag" ([managed MCP](https://code.claude.com/docs/en/managed-mcp#exclusive-control-with-managed-mcp-json)).
  - The file accepts stdio servers. An on-box stdio bridge to the core avoids TLS and the OAuth link entirely.
  - `managedMcpServers` in managed settings accepts only `https://` URLs and no `${VAR}` ([managed MCP](https://code.claude.com/docs/en/managed-mcp#what-an-entry-can-contain)). It suits the remote case, not this one.
- **Removing built-in tools.** "A bare tool name like `Bash` removes the tool from Claude's context entirely" ([permissions](https://code.claude.com/docs/en/permissions)).
  - The deny list goes in `/etc/claude-code/managed-settings.json`, which "no user, project, local, or `--settings` value overrides" ([managed settings](https://code.claude.com/docs/en/managed-settings)).
  - `allowManagedPermissionRulesOnly` makes it the only source of rules. `disableBypassPermissionsMode` locks out bypass mode ([permissions](https://code.claude.com/docs/en/permissions)).
- **Allow only the router's tools.** `mcp__wrenway__*` as an allow rule, and `defaultMode: "dontAsk"`, which "auto-denies every tool call that would otherwise prompt" ([permission modes](https://code.claude.com/docs/en/permission-modes)). In practice: no prompts on the phone for router tools, and refusal for anything new that would prompt.
- **What a deny list can't do:**
  - `"*"` "matches every tool", including MCP tools, and deny beats allow. A rule of "everything except `mcp__wrenway__*`" can't be written ([permissions](https://code.claude.com/docs/en/permissions#tool-name-wildcards)).
  - The deny list must name each built-in tool. The 2.1.319 tools reference lists more than 40 ([tools reference](https://code.claude.com/docs/en/tools-reference)), and updates add more.
  - `dontAsk` still runs "actions that need no approval in Manual mode, such as file reads inside your working directories" ([permission modes](https://code.claude.com/docs/en/permission-modes)).
- **Flags that help, but don't reach Remote Control:** `--tools ""` removes every built-in tool and `--restricted` removes command tools and WebFetch ([CLI reference](https://code.claude.com/docs/en/cli-reference)). They work for `claude` and `claude -p`. Remote Control's server mode refuses to pass flags into its sessions (3.1).
- **Not to use:** `forceLoginMethod` or anything else that removes a sign-in method. The product terms forbid restricting "any authentication method built into it" ([legal](https://code.claude.com/docs/en/legal-and-compliance#can-customers-offer-claude-code-in-their-products)).

A sketch of the managed settings. I haven't run it, and the tool names come from the 2.1.319 reference:

```json
{
  "allowManagedPermissionRulesOnly": true,
  "allowManagedHooksOnly": true,
  "disableClaudeAiConnectors": true,
  "permissions": {
    "defaultMode": "dontAsk",
    "disableBypassPermissionsMode": "disable",
    "allow": ["mcp__wrenway__*"],
    "deny": [
      "Bash", "PowerShell", "Monitor", "Read", "Write", "Edit", "NotebookEdit",
      "Glob", "Grep", "LSP", "WebFetch", "WebSearch", "Agent", "Workflow",
      "Skill", "CronCreate", "RemoteTrigger", "EnterWorktree", "Artifact"
    ]
  }
}
```

### 4.2 Codex

- **Policy file:** `/etc/codex/requirements.toml` is the system requirements file on Unix ([managed configuration](https://learn.chatgpt.com/docs/enterprise/managed-configuration)). Users can't override it ([config reference](https://learn.chatgpt.com/docs/config-file/config-reference#requirementstoml)).
- **No shell:** `features.shell_tool` means "Enable command execution tools". Requirements can pin `[features]` "by the same canonical keys that `config.toml` uses" ([config reference](https://learn.chatgpt.com/docs/config-file/config-reference#requirementstoml)).
  - `unified_exec` is different. "Managed requirements can disable resumable processes and `write_stdin`, leaving one-shot `exec_command` available."
  - So whether `shell_tool = false` alone removes every command tool needs a test **[unverified]**.
- **Sandbox and approvals:** `allowed_sandbox_modes = ["read-only"]` and `allowed_approval_policies = ["never"]` stop the agent writing files or asking to escalate. Whether the file-edit tool (`apply_patch`) can be removed outright isn't documented **[unverified]**.
- **No web:** `allowed_web_search_modes = []` "effectively allows only `disabled`". `features.browser_use = false` and `features.computer_use = false` turn off the browser and desktop tools ([config reference](https://learn.chatgpt.com/docs/config-file/config-reference#requirementstoml)).
- **MCP allowlist:** "If `mcp_servers` is present but empty, the local client disables all MCP servers". Entries match a server by `identity = { command = … }` or `{ url = … }` ([managed configuration](https://learn.chatgpt.com/docs/enterprise/managed-configuration)).
- **Updates and tokens:** `check_for_update_on_startup = false` and `cli_auth_credentials_store = "file"` can both be enforced there ([config reference](https://learn.chatgpt.com/docs/config-file/config-reference#requirementstoml)).

A sketch, not run:

```toml
allowed_sandbox_modes = ["read-only"]
allowed_approval_policies = ["never"]
allowed_web_search_modes = []
check_for_update_on_startup = false
cli_auth_credentials_store = "file"

[features]
shell_tool = false
browser_use = false
computer_use = false

[mcp_servers.wrenway]
identity = { command = "/usr/lib/wrenway/wrenway-mcp" }
```

### 4.3 The boundary underneath: the systemd unit

Anthropic itself calls permission rules a decision layer, not a security boundary. A Bash rule "isn't a security boundary around the program", and it recommends sandboxing "for defense-in-depth, since sandbox restrictions still apply even if a prompt injection bypasses Claude's decision-making" ([permissions](https://code.claude.com/docs/en/permissions)). On an appliance the sandbox is the service unit, and ADR 0001 picked Debian partly for systemd's service sandboxing:

- **User and filesystem:** a dedicated user. `ProtectSystem=strict`, `ProtectHome=yes` and `PrivateTmp=yes`, with the agent's state directory as its only writable path. No read access to the core's state or secrets, so even a file tool that slipped through finds nothing.
- **Privileges:** `NoNewPrivileges=yes`, an empty capability set, and a system-call filter for ordinary services.
- **Network:** only loopback or a Unix socket to the MCP bridge, plus outbound HTTPS to the vendor. No access to the LAN or to the appliance's own management ports.
- **Grant:** the MCP bridge gives the agent its own grant with the owner role, so the router's identity model, not the vendor's settings, decides what the agent may change.

Whether hiding shell binaries from the unit (`InaccessiblePaths=`) breaks either CLI wasn't tested **[unverified]**. Neither should need a shell with its command tools off.

## 5. Lifecycle on a read-only A/B image

### 5.1 Installing

- **Codex (Apache-2.0):** can be built into the image at a pinned version ([licence](https://github.com/openai/codex)). Each release asset has a sigstore bundle ([release](https://github.com/openai/codex/releases/tag/rust-v0.167.0)).
  - At about 0.5 GB per version, a signed systemd system extension fits better than the base image. Only hardware that can carry it downloads it, and systemd-sysupdate can update extensions too **[unverified for this use]**.
- **Claude Code (proprietary):** the licence file reads "© Anthropic PBC. All rights reserved. Use is subject to Anthropic's Commercial Terms of Service" ([LICENSE.md](https://github.com/anthropics/claude-code/blob/main/LICENSE.md)). Preinstalling it is covered by the product conditions in 2.4.
  - **Until Anthropic answers,** download on the owner's opt-in instead of preinstalling.
  - **Source:** Anthropic's signed apt repository, signing key fingerprint `31DD DE24 DDFA B679 F42D 7BD2 BAA9 29FF 1A7E CACE`. Or its release bucket, with the GPG-signed `manifest.json` checked before use ([binary integrity](https://code.claude.com/docs/en/setup#binary-integrity-and-code-signing)). Linux binaries "are not individually code-signed", so the manifest check is the integrity check.
  - **Target:** a directory on the data partition, not `/usr`. That partition must allow executables.
- **Policy files in the image:** both vendors read them from `/etc`, which the image owns: `/etc/claude-code/managed-settings.json` and `managed-mcp.json` for Claude Code, `/etc/codex/requirements.toml` for Codex. An image update can change the policy, and the owner can't loosen it.

### 5.2 Updating

- **Claude Code:**
  - **Auto-update:** native installs update themselves "on startup and periodically while running", into `~/.local/share/claude/versions/` ([updates](https://code.claude.com/docs/en/setup#auto-updates)). With `HOME` on the data partition, that works on a read-only image.
  - **Channel:** `autoUpdatesChannel: "stable"` follows a version "about one week old, skipping releases with major regressions" ([release channel](https://code.claude.com/docs/en/setup#configure-release-channel)).
  - **Pinning instead:** `DISABLE_UPDATES` blocks every update path, for when "you distribute Claude Code through your own channels" ([disable auto-updates](https://code.claude.com/docs/en/setup#disable-auto-updates)).
  - **Recommendation:** let it auto-update on the stable channel. New models can require a newer version than the stable channel serves ([release channel](https://code.claude.com/docs/en/setup#configure-release-channel)), so a pinned agent on an appliance would fall behind the vendor's backend.
- **Codex:**
  - **Pinned in the image:** if it ships in the image or an extension, it updates with them. Disable its own update check in `requirements.toml`.
  - **The risk:** OpenAI's backend moving ahead of the image's version. OpenAI publishes no support window for old CLI versions **[unverified]**.
  - **Fallback:** let the agent update from the data partition, as with Claude Code.
- **ADR 0001 fallback:** an update that falls back to the previous image must not take the agent with it. Keep the agent binary on the data partition, or in an extension versioned apart from the image.

### 5.3 Staying signed in across reboots and updates

- **One directory per agent:** each agent keeps its sign-in in one place (`CLAUDE_CONFIG_DIR/.credentials.json`, `CODEX_HOME/auth.json`). Put it on the data partition; it survives reboots as it is.
- **Keep it outside the per-slot configuration:** ADR 0001 has each slot keep "its own copy of the configuration", copied and converted on update. Agent credentials shouldn't follow that path:
  - They need no conversion.
  - The vendors may rotate refresh tokens, which neither documents **[unverified]**. The copy left in the older slot would then be dead after a fallback.
  - So keep them in one slot-independent state directory, and delete it on factory reset.
- **Expiry:** Codex refreshes by itself ([auth](https://learn.chatgpt.com/docs/auth)). Claude Code's sign-in expires and is renewed with `/login`, with a three-day warning ([authentication](https://code.claude.com/docs/en/authentication#renew-an-expiring-login)). The appliance can read `claude auth status` (JSON, exit code 1 when signed out) ([CLI reference](https://code.claude.com/docs/en/cli-reference)) and offer to sign in again, through the same web terminal as the first time.
- **Signing out** belongs on the appliance's own identity page: `claude auth logout` or `codex logout`, then delete the state directory. The appliance should also withdraw the agent's MCP grant itself. Codex's `mcp logout` doesn't revoke at the server (see the earlier research on linking).

## 6. What this suggests for Wrenway

- **Offer it only when it fits:** hardware with about 8 GB of RAM and 2 GB free for the agent, a working WAN, and an owner who opted in. Never as a required step.
- **Codex on the router:** the router's own chat page over `codex app-server` (stdio), signed in by device code, confined by `/etc/codex/requirements.toml` and the service unit, and shipped as a signed extension. It needs nothing on the phone but the browser already open on the router's page.
- **Claude Code on the router:** downloaded from Anthropic on opt-in, confined by `/etc/claude-code/managed-*.json` and the service unit, and reached through Remote Control in the Claude app.
  - Sign-in and the one-time Remote Control confirmations need a web terminal in the router's UI. That terminal should be visible only to the owner, during setup and re-sign-in.
  - **Hold this path until Anthropic confirms** it accepts the hosting and the relayed sign-in code.
- **For both agents, the router drives,** as in the computer-side flow: the MCP server's instructions tell the agent what to do, and the wizard stays on screen. The phone-only owner would talk to Codex on the router's page and to Claude Code in the Claude app.

## Open questions and unverified points

- **Anthropic:** may an open-source appliance image download and host Claude Code for its owner, without the project accepting the Commercial Terms? Does relaying the pasted sign-in code through the router's web UI count as intermediating credentials?
- **OpenAI:** does an appliance's built-in chat page count as a "local or open-source application" for app-server ChatGPT sign-in? Will Sign in with ChatGPT gain a device flow, or will the device-code path stay?
- **OpenAI's Terms of Use** couldn't be fetched (HTTP 403).
- **Not run on appliance hardware:** RAM, CPU and storage were measured on a workstation only. Not run on a Raspberry Pi 5, or on a kernel with large memory pages.
- **Not tested:**
  - `claude remote-control` under systemd without a terminal.
  - Codex `shell_tool = false` with `unified_exec` still enabled.
  - Codex `apply_patch` under the read-only sandbox.
  - Codex's experimental `remote-control` with a Linux host.
- **Undocumented by the vendors:** token lifetimes and refresh-token rotation for both, and any support window for old Codex CLI versions.

## How the checks were run

- **Versions and commands:** `claude --version` (2.1.319) and `codex --version` (0.167.0). `claude auth login --help`, `claude remote-control --help`, `codex login --help`, `codex remote-control --help` and `codex features list` were read for the options quoted above.
- **Sign-in prompts:**
  - `claude auth login` ran under `script` with `CLAUDE_CONFIG_DIR` set to an empty scratch directory, no display and `BROWSER=/bin/true`. It was stopped after a few seconds, at the paste prompt.
  - `codex login --device-auth` ran the same way, with `CODEX_HOME` set to an empty scratch directory. It was stopped before the code was entered.
  - Neither login was finished, no credentials were written, and both scratch directories were deleted.
- **Measurements:** RSS was read with `ps` from processes already running on the workstation (`claude` in `stream-json` mode, `codex app-server` and its daemon). Binary sizes were read with `ls`. Release asset sizes and licences came from the GitHub API.
