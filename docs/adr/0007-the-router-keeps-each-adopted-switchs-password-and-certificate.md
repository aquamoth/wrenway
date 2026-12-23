# The router keeps each adopted switch's password and certificate in its state

**Status: accepted** ([#217](https://github.com/aquamoth/wrenway/issues/217)), 2026-12-10. The owner accepted keeping them in the state as they are for now; a safer store, such as a key the hardware keeps, may come later. Whether the owner's own passwords belong in History is a separate question ([#133](https://github.com/aquamoth/wrenway/issues/133)).

The router picks a random admin password for each switch it adopts ([ADR 0005](0005-adoption-confirms-itself-and-the-router-keeps-the-credentials.md)). From then on it signs in with it to read and check the switch ([#214](https://github.com/aquamoth/wrenway/issues/214)). It must send that password to that switch alone, so it also pins the switch's HTTPS certificate: it keeps the certificate the switch first showed and checks it on every connection ([#218](https://github.com/aquamoth/wrenway/issues/218)).

**Both are kept in the state, as they are, by the switch's hardware address** (`State.adopted`, `AdoptedSwitch`): the password in the clear, and the certificate as its SHA-256 fingerprint. The owner's own password is kept only as a hash, but a switch's can't be hashed, since the router must send it. The state lives in the core's store on the box's own disk, as the RADIUS secret and the SNMP community do.

- **History.** A revision holds the whole state, so it carries them. A rollback, a revert or a restore to before an adoption keeps the adoption (`adoption::kept_from`), since the switch keeps its password whatever the router's revisions say.
- **The configuration file** (the backup, encrypted with the admin password) carries them, so a restore onto another box still manages the adopted switches.
- **A factory reset of the router** erases them with the store. Each adopted switch is then lost to the router until it is factory reset too, and adopted again.
- **Showing.** A password is shown to the owner only on its own request (`GET /api/v1/infrastructure/{id}/admin-password`, never cached), masked on the switch's sheet until asked for. It is never in a log, a status, the live stream or the AI link.
- **Rotation.** None for now.
- **A broken adoption.** A switch that refuses the kept password, or shows another certificate, isn't signed in to. Its check fails and says why, and the owner decides: a switch that was replaced or reset is adopted again.

## Considered options

- **Encrypt them with a key of their own on the box:** the key would sit on the same disk as the store, so it adds nothing against anyone who holds the disk. Reconsider with a key the hardware keeps, such as a TPM.
- **Keep them out of the revisions:** a rollback already keeps the newer adoption (`kept_from`), which is what matters for a switch. Taking them out would be a second place to back up and restore. #133 may move the owner's passwords out of History; if it does, these follow.
- **Rotate them now and then:** each rotation is a change on the switch that can fail halfway and lose it. There is no threat yet that rotation answers better than the pin does.
- **Pin by the public key rather than the certificate:** OpenWrt and the GS1900 make a certificate once and keep it, and the fingerprint of the whole certificate is simpler to show and compare.

## Consequences

- A stolen disk, or a configuration file with its password, gives every adopted switch's password. The same holds for the RADIUS secret and the SNMP community.
- The factory reset's confirmation should say that adopted switches must be factory reset too.
- A GS1900 adopted over plain HTTP by an earlier version has no pin. It is sent no password, and its check asks for a factory reset and a new adoption, as for an OpenWrt switch without one.
- A GS108T v1 serves no HTTPS, so its password is sent unencrypted and nothing is pinned. It is adopted all the same: using old hardware is the owner's choice.
