# Wrenway

An open-source management system for a home router appliance. It manages; it doesn't route. A REST API sits at the core, with a web UI and an MCP server on top, and one HAL per platform reaches the routing, firewall, DHCP, DNS and VPN packages each platform already has. Features start in the core; optional and third-party ones can become plugins later.

## Privacy: nothing sensitive in this repo

This repo is private now and will become public. Never put any of the following in files, commit messages, issues, comments or pull requests:

- names of real people, or anything else that identifies the author or the author's household;
- addresses, locations, domains, ISPs, public IP addresses, MAC addresses, serial numbers, credentials or tokens;
- names or paths of the author's private projects.

Use roles (owner, household member, child) and generic examples (`example.com`, `192.0.2.0/24`, `198.51.100.0/24`, made-up device names). Cite earlier private work as "an earlier private project".

## Branches

- `development` is the working branch and the default branch. Work is merged into it directly, without pull requests.
- `main` receives nothing until a first stable version, which is merged into it by pull request. The policy after that is still open.
- Research findings go on throwaway `research/<slug>` branches cut from `development` and are never merged.

## Development

How to build, run and test, and the conventions every slice follows (where a resource, HAL area, simulator command or page goes): [`docs/development.md`](docs/development.md). Before calling a change done, run `cargo xtask test`; it exits 0 only when everything passed and leaves its results in `test-results/`.

## Agent skills

### Issue tracker

GitHub issues on `aquamoth/wrenway`, via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
