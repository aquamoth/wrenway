# Wrenway

An open-source management system for a home router appliance. It manages; it doesn't route. A REST API sits at the core, with a web UI and an MCP server on top, and platform adapters reach the routing, firewall, DHCP, DNS and VPN packages each platform already has.

## Privacy: nothing sensitive in this repo

This repo is private now and will become public. Never put any of the following in files, commit messages, issues, comments or pull requests:

- names of real people, or anything else that identifies the author or the author's household;
- addresses, locations, domains, ISPs, public IP addresses, MAC addresses, serial numbers, credentials or tokens;
- names or paths of the author's private projects.

Use roles (owner, household member, child) and generic examples (`example.com`, `192.0.2.0/24`, `198.51.100.0/24`, made-up device names). Cite earlier private work as "an earlier private project".

## Agent skills

### Issue tracker

GitHub issues on `aquamoth/wrenway`, via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
