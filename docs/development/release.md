# Release keys

Who may sign an official upgrade file, and how a box knows. Settled on [Map: lasting trust in Wrenway firmware releases](https://github.com/aquamoth/wrenway/issues/324); the format is in [`design/upgrades.md`](../design/upgrades.md), "Keys".

## Development builds

Nothing to do. `cargo xtask image` signs every upgrade file with the development key, `release/development-key.pem`, committed and public on purpose, and every image it builds takes files signed with it. Official images never carry it: `xtask/src/upgrade_file.rs` refuses to lay it into one (`check_official`), and its tests prove it.

## The release keys, made once

The maintainer makes them, once, on their own computer:

```sh
cargo xtask release keys ~/wrenway-keys
```

It asks for a password for each key, twice, or reads `WRENWAY_ROOT_PASSWORD` and `WRENWAY_RELEASE_PASSWORD`, and writes:

- `root.pem`: the offline root, which signs the signers file and nothing else;
- `release-1.pem`: the first release key, which official upgrade files are signed with;
- `release/signers.md` in the repository: both, signed by the root. Commit it through a branch as any change; every image and upgrade file built after carries it.

Each key is Ed25519, as PKCS#8 encrypted with its password (PBES2: scrypt with OpenSSL's cost, AES-256-CBC), so `openssl pkey -in root.pem -noout` opens it. The folder must be outside the repository, and nothing is overwritten: an existing key or signers file stops the command.

Back up the folder, with an offline copy, and keep the passwords apart from it. A lost root can't be replaced: every box trusts it.

## Later

Official builds, signed with the release key, come only from CI on `main` ([#330](https://github.com/aquamoth/wrenway/issues/330)). Revoking or retiring a release key, withdrawing a release and handing the root over are each built by the release that first needs them; a box understands only `root` and `signer` rows until then, and reads past the rest.
