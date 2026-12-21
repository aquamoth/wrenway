# TUF release signing for Wrenway

**Recommendation.** Ship a trusted root in the image. Treat an uploaded release as an untrusted local TUF repository. Keep root keys offline, require release approval for targets, and automate snapshot and timestamp renewal. TUF separates authority over target hashes from authority to refresh metadata ([TUF specification, roles and client workflow](https://theupdateframework.github.io/specification/latest/)).

## On the router

- Stage metadata and targets in separate directories. Give [`RepositoryLoader`](https://docs.rs/tough/0.24.1/tough/struct.RepositoryLoader.html) their directory URLs and select [`FilesystemTransport`](https://docs.rs/tough/0.24.1/src/tough/transport.rs.html#180-211) explicitly for file-only reads. Reject links and paths escaping staging during unpacking. Read the expected target into a temporary file and consume the stream to successful completion before installation. [Bytes can arrive before checksum verification](https://docs.rs/tough/0.24.1/src/tough/lib.rs.html#460-485).
- Create a protected, persistent [datastore](https://docs.rs/tough/0.24.1/tough/struct.RepositoryLoader.html#method.datastore) outside staging and the replaceable image. The default is temporary. Keep timestamp, snapshot and targets history across reboots for rollback checks. Serialize updates. [The loader starts with the caller's root and replaces the stored root by removing then creating it](https://docs.rs/tough/0.24.1/src/tough/lib.rs.html#701-850). Supply the last trusted root on restart, even after a later metadata failure. Plan crash recovery for that replacement gap. Never silently reset missing established trust to the factory root.
- Include every intervening numbered root. Each `N+1.root.json` must satisfy both old and new thresholds. [The client checks expiry after walking the chain](https://docs.rs/tough/0.24.1/src/tough/lib.rs.html#750-850), so an expired root can lead to a current one. A missing successor ends the search. An unexpired older root can still be used.
- Keep expiry checks enabled. Establish reliable time before loading. [The datastore checks for a backwards clock](https://docs.rs/tough/0.24.1/src/tough/datastore.rs.html#88-119) and [target reads recheck expiry](https://docs.rs/tough/0.24.1/src/tough/lib.rs.html#399-408). An archived bundle can expire while offline. Publish refreshed metadata before deadlines even when the image is unchanged, and offer a fresh bundle for offline installs.

## Signing from GitHub Actions

Start with [TUF-on-CI](https://github.com/theupdateframework/tuf-on-ci#readme) for infrequent releases. It supports distributed hardware signing and online signing through AWS, Azure, Google Cloud or Sigstore. Prove the selected key types and metadata work with the pinned client before adoption.

For a Rust publisher, [`tough-kms`](https://docs.rs/tough-kms/latest/src/tough_kms/lib.rs.html) calls AWS KMS GetPublicKey and Sign using RSA-PSS with SHA-256. Give only the signing job `id-token: write`, restrict [OIDC trust](https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments/oidc-in-aws) to the expected audience and protected repository environment, and scope [signing permission](https://docs.aws.amazon.com/kms/latest/APIReference/API_Sign.html) to the relevant key. Keep scheduled renewal jobs unable to sign targets. [GitHub artifact attestations](https://docs.github.com/en/actions/concepts/security/artifact-attestations) can additionally document build provenance. The router still needs TUF role signatures.

**Acceptance test.** Rotate the root, fail timestamp validation, restart, and attempt an old release. Also test interrupted root replacement, an expired bundle, clock rollback and a corrupt final target chunk. No case should install unverified bytes or silently lose trusted state.

## Wrenway decisions to test

The [upgrade design under review](https://github.com/aquamoth/wrenway/blob/7a68173f/docs/design/upgrades.md) shares the upgrade record across both slots. Keep trust history shared too. Going back to an installed slot must preserve knowledge of revoked signers. Test this across factory reset and power loss. Recheck the merged design before implementation.

Keep the one-file experience by packaging current metadata alongside the firmware target in an outer container. A target cannot contain metadata that hashes that same file. Compare the cost of refreshing the whole USB download with refreshing metadata alone. Retain the platform, profile, layout and version checks. [TUF metadata](https://theupdateframework.io/docs/metadata/) authenticates bytes and repository history. Wrenway decides compatibility.

Plan renewal monitoring independently of publication. [GitHub schedule events](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule) can be dropped, and public repositories can lose scheduled workflows after 60 days without activity.
