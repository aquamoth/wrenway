# PROTOTYPE — AI link stub

Throwaway. Question: how does Claude Code or Codex on the owner's computer come to trust the router's self-signed certificate, and link to it, with one copied command and no admin rights? (Prototype: linking an AI agent.)

`ai-link-stub` serves the router's MCP endpoint, its own OAuth authorization server (approving at once, with no consent page yet), its certificate at `/cert.pem`, and the link scripts in `link/`.

```sh
cargo run -- <host> <port> <cert.pem> <key.pem> ./link --ui http://localhost:5188   # consent on the web UI
cargo run -- <host> <port> <cert.pem> <key.pem> ./link --auto-approve              # scripted link tests
```

With `--ui`, `/authorize` sends the browser to the first-boot prototype's consent page (`prototypes/daily-phone-ui`, run with `STUB_URL=https://localhost:<port> pnpm dev`), which checks the admin password the wizard saved. The wizard reaches the stub through Vite's `/stub` proxy, as the real web UI will reach its own router: it gets the copied commands from `/link/info` and polls `/link/status` until the agent has linked.

The router accepts a link request only while the setup page waits for that agent: showing the command calls `/link/start` for it, and Cancel (or Back) calls `/link/cancel`, which also withdraws open consent requests and unexchanged codes. A CLI run that was cancelled, or one for the other agent, lands on the consent page's "No longer waiting" view. Both need the owner's session.

Address the router by a name, never by an IP address. Codex 0.167.0 (through the MCP Rust SDK, `rmcp`) refuses an authorization server at a private, shared (`100.64.0.0/10`) or link-local IP literal, even the resource's own, and fails with "names authorization servers …, but none published usable metadata" without fetching it. The same router reached by a name works, even when the name resolves to a private or unique-local address. Loopback is allowed only for a loopback resource. Claude Code accepts both.

The certificate must be a `CA:FALSE` leaf with the host in its subject alternative names; Codex refuses a `CA:TRUE` one even when trusted. Backdate its start (`notBefore`): a computer whose clock runs behind, as a dual-booted Windows often does, rejects a certificate made minutes ago as "not time valid", and the router itself may not know the time at first boot.

## The copied command

The router's page shows one command per client and OS, with the certificate's SHA-256 fingerprint in it. The command downloads the certificate without trusting it, checks the fingerprint, then fetches the link script over a connection that trusts only that certificate.

The script is saved and then run, not piped into `sh`, so the terminal stays its input: the sign-ins need it, and on macOS Claude Code (Bun) cannot reopen `/dev/tty` (`EINVAL`, kqueue).

macOS and Linux, for `claude.sh` or `codex.sh`:

```sh
mkdir -p ~/.wrenway && curl -fsSk <base>/cert.pem -o ~/.wrenway/router.pem && openssl x509 -in ~/.wrenway/router.pem -noout -fingerprint -sha256 | grep -qi '=<fingerprint>$' && curl -fsS --cacert ~/.wrenway/router.pem <base>/link/claude.sh -o ~/.wrenway/link.sh && sh ~/.wrenway/link.sh
```

Windows PowerShell, for `claude.ps1` or `codex.ps1` (`curl.exe` ships with Windows; Schannel needs `--ssl-no-revoke` for a self-signed certificate):

```powershell
$d="$HOME\.wrenway"; $p="$d\router.pem"; New-Item -ItemType Directory -Force $d | Out-Null; curl.exe -fsSk <base>/cert.pem -o $p; $c=New-Object Security.Cryptography.X509Certificates.X509Certificate2 $p; if (([BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($c.RawData)) -replace '-',':') -eq '<fingerprint>') { curl.exe -fsS --ssl-no-revoke --cacert $p <base>/link/claude.ps1 | Out-String | Invoke-Expression } else { Write-Host 'The certificate does not match the router page.' }
```

## What each script does

- **Claude Code:** sets `NODE_EXTRA_CA_CERTS` in the `env` block of `~/.claude/settings.json` (which adds to the normal roots), then `claude mcp add --scope user` and `claude mcp login`. With no JSON tool to rely on, the sh script edits the file as Claude Code writes it, and changes nothing if it doesn't recognise the layout.
- **Codex on macOS and Linux:** writes a bundle of the computer's roots plus the router's certificate to `~/.wrenway/codex-roots.pem` and sets `SSL_CERT_FILE` to it in `~/.codex/.env` (it replaces the system's roots), then `codex mcp add`, which starts the sign-in by itself.
- **Codex on Windows:** reads neither `~/.codex/.env` nor the Windows certificate store, so the script sets a user-level environment variable, `CODEX_CA_CERTIFICATE`, to the router's certificate. It adds to Codex's roots rather than replacing them, needs no admin rights, reaches new terminals, and only Codex reads it.

## Tested

| | Linux | macOS | Windows |
| --- | --- | --- | --- |
| Claude Code | 2.1.319: links and connects; settings with and without `env`, empty `env`, and a second run | Sonoma 14.8, 2.1.322: links and connects, with the system `curl` (SecureTransport) and LibreSSL | 11 (build 26200), native 2.1.322: links and connects; `curl.exe` (Schannel) pins with `--ssl-no-revoke`. The old npm build 2.1.114 has no `claude mcp login` |
| Codex 0.167.0 | Links; the bundle still reaches OpenAI | Sonoma 14.8: links; bundle from `/etc/ssl/cert.pem` (129 roots) still reaches OpenAI | 11: `.env` (with or without a bundle) and the user's Root store all fail. `CODEX_CA_CERTIFICATE` as a user variable links, still reaches OpenAI, and works in a new terminal |

Tests ran in a scratch `HOME`, with a stand-in for the browser that follows `/authorize` and delivers the callback. Codex on macOS ignores `BROWSER`, so there the stand-in was given the URL Codex prints. On Windows the real Edge opened and showed the certificate warning, clicked through once. Windows' own dialog for adding a root certificate warns about a "certification authority" and names it by a SHA-1 thumbprint, not the page's SHA-256 fingerprint: one more reason to stay out of the OS store. Neither CLI was signed in to its vendor, so a full chat through the model with the new trust settings is still unchecked; the bundle was checked against `api.openai.com` and `chatgpt.com` with `curl` instead.
