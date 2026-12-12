# The debug image keeps the admin password readable, for development only

**Status: accepted**, 2026-12-12. The owner asked for it: "Make support for fetching the password during DEVELOPMENT ONLY", and a reset where it can't be fetched.

The core keeps the admin password only as an Argon2id hash (`crates/core/src/credentials.rs`), so nobody can read it back, and there is no password reset: an owner who forgets it has the recovery, a factory reset at the box ([`CONTEXT.md`](../../CONTEXT.md), "Recovery"). In the hands-on lab that costs the whole setup each time the owner, or an agent driving the lab for them, forgets a password typed at first boot.

**A debug image's core also keeps the admin password as it is, and answers it, or a new one, to root on the box.**

- **What turns it on.** The marker `/usr/lib/wrenway/debug/keep-admin-password`, which only the debug profile lays into the image (`image/mkosi.profiles/debug/mkosi.extra/`), or the core's flag `--keep-admin-password`, for a core run from source. The shipped and debug images run the same core: the core looks for the marker as it starts.
- **The copy.** `debug/admin-password` beside the store (`/var/lib/wrenway/` on the box), written each time the admin password is saved, changed or reset, mode 0600, in a directory of mode 0700: the core's own user and root read it, nobody else. A factory reset erases it with the store. The core says once in its log, as it starts, that it keeps it; the log never holds the password.
- **The channel.** A Unix socket in that same directory, `debug/admin-password.sock`, so it is reached by the core's user and root alone: on the debug image, root on its console or over SSH. `wrenway-core debug-admin-password` asks it to fetch the password or, with `--reset`, to reset it. The running core does both, so nothing writes the store behind its back.
- **A fetch** answers the copy only once it checks against the hash. A password saved before the core kept it, saved by a core without this, or brought back by a rollback or a restore, isn't kept, and the answer says to reset it.
- **A reset** gives the root account a new random password (16 letters and digits, as an adopted switch's), as the owner changing it would: from Activate on, a revision by root on the command line ("Reset the password of root on the box itself, for development"), refused while no HAL is connected, as any change is then. Unlike a change the owner makes, every session of root ends, and every sign-in handed over: whoever forgot it signs in again with the new one. The copy is then the new password.
- **The lab.** `cargo xtask lab password [--reset]` runs that command on the debug box's serial console, a root shell, within 30 seconds, and prints the password. QEMU logs the console (`target/lab/box-serial.log`), so the lab asks for it sealed to a key it makes for that one run and keeps in memory (`crates/core/src/sealed.rs`: X25519, HKDF-SHA256, ChaCha20-Poly1305): the log holds the key's public half and the seal, never the password. On the shipped image it fails at once.

**How a shipped image is kept from it.** Its `/usr`, and `/etc` with it, is read-only and checked by dm-verity against the root hash on the unified kernel image's command line, so it can't gain the marker, and its core's unit, in that same `/usr`, passes no flag. Neither comes from the environment or the kernel command line, which a person at a box with Secure Boot off could change. Without either the core writes no copy and opens no channel: nothing changes. The shipped image has no login of any kind either, so nobody could run the command there anyway.

## Considered options

- **Only a reset, never a fetch:** the password can't be fetched where only its hash is kept, but most often the copy is there, and fetching it keeps every browser signed in.
- **The lab reads the copy itself (`cat` on the console):** simpler, but the console's log would hold the password, and a stale copy after a rollback would be printed as if it were the password.
- **A route of the REST API, turned on by the marker:** the API listens on the network, so a debug image's network would reach it. A socket that only root and the core reach doesn't.
- **Write a new hash into the store from outside the core:** the running core holds the store, and its sessions, History and live updates would not hear of it.
- **A debug build of the core (`debug_assertions`) instead of a flag:** the behaviour suite and every test would keep a copy unasked; a flag says so where the core is started.
- **An environment variable instead of the marker:** systemd takes environment from the kernel command line (`systemd.setenv=`), which a shipped box with Secure Boot off lets a person at it change.

## Consequences

- On a debug image, anyone with root on the box reads the admin password. A debug image already lets root in on its console with no password, so this adds nothing a person at a debug box didn't have.
- The configuration file is encrypted with the password typed when it is downloaded, so a reset doesn't change a file downloaded before it: it still opens with the old password, and restoring it brings the old password back, which the copy then isn't. A file downloaded after the reset opens with the new one.
- A reset made while a confirm window is open joins it, as any change does, and reverts with it unless the window is confirmed; the copy is then no longer the admin password, and `lab password` says to reset it again.
- An install from the stick carries the store onto the box's disk but not the copy, which was in the stick's RAM drive: after an install, `lab password` says to reset it.
