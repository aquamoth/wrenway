# Wrenway

An open-source management system for a home router appliance. It manages; it doesn't route. A REST API sits at the core, with a web UI and an MCP server on top, and one HAL per platform reaches the routing, firewall, DHCP, DNS and VPN packages each platform already has. Features start in the core; optional and third-party ones can become plugins later.

## Privacy: nothing sensitive in this repo

This repo is private now and will become public. Never put any of the following in files, commit messages, issues, comments or pull requests:

- names of real people, or anything else that identifies the author or the author's household;
- addresses, locations, domains, ISPs, public IP addresses, MAC addresses, serial numbers, credentials or tokens;
- names or paths of the author's private projects.

Use roles (owner, household member, child) and generic examples (`example.com`, `192.0.2.0/24`, `198.51.100.0/24`, made-up device names). Cite earlier private work as "an earlier private project".

## Branches

- `development` is the working branch and the default branch. Nothing is committed on it directly: every piece of work (an issue, or a few small ones together) gets a branch of its own, `feature/<issue>-<slug>`, cut from `development`. Commit and push the branch as often as you like.
- **Merging**: bring the branch up to date (`git fetch origin && git merge origin/development`), run `cargo xtask test --full` on it, and only when that exits 0, merge it without a fast-forward and push: `git switch --detach origin/development && git merge --no-ff feature/<issue>-<slug> && git push origin HEAD:development` (this works in any worktree, even while another one has `development` checked out). Then delete the branch, locally and on `origin`. Should the push be refused because `development` moved meanwhile, go back to the branch, merge `origin/development` into it again, and run `--full` again before merging. No pull requests.
- `main` receives nothing until a first stable version, which is merged into it by pull request. The policy after that is still open.
- Research findings go on throwaway `research/<slug>` branches cut from `development` and are never merged.

## Development

How to build, run and test, and the conventions every slice follows (where a resource, HAL area, simulator command or page goes): [`docs/development.md`](docs/development.md) and the pages it links in `docs/development/`. While working, run `cargo xtask test`: the quick suites (lint, the Rust tests, the web UI's checks), well under a minute. Before merging into `development`, run `cargo xtask test --full`: every suite, the behaviour suite and the end-to-end tests too, several minutes. Both exit 0 only when everything they ran passed, and leave their results in `test-results/`.

Work that changes how the web UI behaves ends with a short video of it working, shown to the owner with the report: the real flow on the shared lab's router running the branch where it can show it, otherwise on the simulator (a Playwright context with `recordVideo` does it, with `ignoreHTTPSErrors` for the router's own certificate). Show only the steps that show the change, and put back whatever the recording changed in the lab. The video goes to the owner, never into the repo or the tracker: it shows the lab as it is.

In the hands-on lab ([`docs/development/lab.md`](docs/development/lab.md)), `cargo xtask lab up` boots the debug image (`--shipped` boots the one owners run). After a change to the core, the HAL or the web UI, `cargo xtask lab deploy` puts it onto the running router in about a minute, and the router keeps its state and the switches and computers stay as they are; a change to the image itself needs `cargo xtask image --debug` and `cargo xtask lab reset`.

## Agent skills

### Issue tracker

GitHub issues on `aquamoth/wrenway`, via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
