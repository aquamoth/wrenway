//! The box's power, and the OS's part of a factory reset: what the HAL asks of PID 1 for them. Root
//! asking PID 1 needs no polkit and no capability, so the HAL's sandbox (only `CAP_NET_ADMIN` and
//! `CAP_NET_RAW`) is enough.
//!
//! - **Power off and reboot** start `poweroff.target` or `reboot.target` ([`target`]), as
//!   `systemctl poweroff` does when logind isn't asked: replacing every other job ([`JOB_MODE`]),
//!   and without waiting, since the HAL is stopped on the way down. The HAL asks PID 1 itself, over
//!   the system bus (`bus::start_unit`), not through `systemctl`: a child of the HAL is stopped with
//!   it as soon as the job starts, often before it could say the job was queued. The call answers
//!   once the job is queued.
//! - **The factory reset** starts the image's [`FACTORY_RESET_UNIT`] with `systemctl` and waits for
//!   it ([`factory_reset`]): it stops the DHCP server, then deletes its lease file and the journal.
//!   The HAL's own sandbox may write neither, so the unit does it, as `wrenway-dnsmasq.service` runs
//!   the DHCP server for it.

/// The unit that erases what the OS keeps of the household on `/var`: the DHCP server's leases and
/// the journal. In the image, `image/mkosi.extra/usr/lib/systemd/system/`.
pub const FACTORY_RESET_UNIT: &str = "wrenway-factory-reset.service";

/// How a power off or a reboot is queued: in place of every other job, and for good.
pub const JOB_MODE: &str = "replace-irreversibly";

/// What the core asks of the box's power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    Off,
    Reboot,
}

/// The target that turns the box off or restarts it.
pub fn target(power: Power) -> &'static str {
    match power {
        Power::Off => "poweroff.target",
        Power::Reboot => "reboot.target",
    }
}

/// `systemctl`'s arguments for the OS's part of a factory reset: the unit, waited for.
pub fn factory_reset() -> [&'static str; 2] {
    ["start", FACTORY_RESET_UNIT]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_off_and_reboot_start_their_target_replacing_every_other_job_for_good() {
        assert_eq!((target(Power::Off), JOB_MODE), ("poweroff.target", "replace-irreversibly"));
        assert_eq!(target(Power::Reboot), "reboot.target");
    }

    #[test]
    fn the_factory_reset_starts_the_images_unit_and_waits_for_it() {
        assert_eq!(factory_reset(), ["start", "wrenway-factory-reset.service"]);
    }
}
