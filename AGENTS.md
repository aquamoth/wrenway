# Wrenway

A source-available management system for a home router appliance. It manages; it doesn't route. A REST API sits at the core, with a web UI and an MCP server on top, and one HAL per platform reaches the routing, firewall, DHCP, DNS and VPN packages each platform already has. Features start in the core; optional and third-party ones can become plugins later.

## Privacy: nothing sensitive in this repo

This repo is private now and will become public. Never put any of the following in files, commit messages, issues, comments or pull requests:

- names of real people other than the author, who signs `LICENSE.md` and the commits, or anything else that identifies the author's household;
- addresses, locations, domains, ISPs, public IP addresses, MAC addresses, serial numbers, credentials or tokens;
- names or paths of the author's private projects.

Use roles (owner, household member, child) and generic examples (`example.com`, `192.0.2.0/24`, `198.51.100.0/24`, made-up device names). Cite earlier private work as "an earlier private project".

## Branches

- `main` is the trunk and the default branch. Nothing is committed on it directly: every piece of work (an issue, or a few small ones together) gets a branch of its own, `feature/<issue>-<slug>`, cut from `main`, pushed as often as you like.
- **Merging** is by pull request into `main`, once CI has passed on it (`.github/workflows/ci.yml`: the quick suites, the heavy ones, plugins and the release key, gated by its `CI` status check and `main` branch protection). Bring the branch up to date with `main` first. The pull request is merged with a merge commit, never squashed or rebased: a version's patch counts the commits on `main`'s first-parent line. Every merge is built and published as the canary build (`canary.yml` on `main`; trigger it by hand on a branch via `workflow_dispatch` when testing image changes). Then delete the branch. One exception: a workflow merges Dependabot's security updates by itself when they are green ([`docs/development/release.md`](docs/development/release.md#rebuilds-with-security-fixes)).
- **Releases** are tags the maintainer pushes on `main`: `vX.Y` for a release, `vX.Y-rcN` for a release candidate; nightly builds come by themselves ([`docs/development/release.md`](docs/development/release.md)).
- Research findings go on throwaway `research/<slug>` branches cut from `main` and are never merged.

## Development

How to build, run and test, and the conventions every slice follows (where a resource, HAL area, simulator command or page goes): [`docs/development.md`](docs/development.md) and the pages it links in `docs/development/`. While working, run `cargo xtask test`: the quick suites (lint, the Rust tests, the web UI's checks), well under a minute. `cargo xtask test --full` runs every suite, the behaviour suite and the end-to-end tests too, several minutes: CI runs them on every pull request, so run them yourself only for a change to code they cover. A change to text or data alone needs neither. Both exit 0 only when everything they ran passed, and leave their results in `test-results/`.

Work that changes how the web UI behaves ends with a short video of it working, shown to the owner with the report: the real flow on the shared lab's router running the branch where it can show it, otherwise on the simulator (a Playwright context with `recordVideo` does it, with `ignoreHTTPSErrors` for the router's own certificate). Show only the steps that show the change, and put back whatever the recording changed in the lab. The video goes to the owner, never into the repo or the tracker: it shows the lab as it is.

In the hands-on lab ([`docs/development/lab.md`](docs/development/lab.md)), `cargo xtask lab up` boots the debug image (`--shipped` boots the one owners run). After a change to the core, the HAL or the web UI, `cargo xtask lab deploy` puts it onto the running router in about a minute, and the router keeps its state and the switches and computers stay as they are; a change to the image itself needs `cargo xtask image --debug` and `cargo xtask lab reset`.

## Agent skills

### Issue tracker

GitHub issues on `aquamoth/wrenway`, via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
