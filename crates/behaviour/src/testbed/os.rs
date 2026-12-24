//! The OS of the box the Debian HAL runs on, and what of the testbed's is told to it: how it boots, how
//! its services are restarted, stopped and killed, how the HAL's own settings are given to it, and
//! where it logs. The Debian appliance is one container, its testbed's tools and cables in it. An
//! OpenWrt box is a container of its own (procd as PID 1, Wrenway's OpenWrt packages and files), and
//! the Debian one beside it, in the same network namespace, holds only the tools and the cables.

use std::time::{Duration, Instant};

use super::{EVIDENCE, PORTS};
use crate::podman::exec;

/// Picks the box's OS: `openwrt`, or the Debian appliance unless set.
pub const BOX: &str = "WRENWAY_BEHAVIOUR_BOX";

/// The box's OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Debian,
    OpenWrt,
}

/// One of the box's services that a test does something to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Service {
    Hal,
    Dhcp,
    Resolver,
    Radius,
}

impl Service {
    fn unit(self) -> &'static str {
        match self {
            Service::Hal => "wrenway-hal.service",
            Service::Dhcp => "wrenway-dnsmasq.service",
            Service::Resolver => "unbound.service",
            Service::Radius => "freeradius.service",
        }
    }

    fn procd(self) -> &'static str {
        match self {
            Service::Hal => "wrenway-hal",
            Service::Dhcp => "wrenway-dnsmasq",
            Service::Resolver => "wrenway-unbound",
            Service::Radius => "wrenway-freeradius",
        }
    }
}

/// What an OpenWrt box's container runs: its init, once the testbed has made its ports.
pub(super) const ONCE_PORTS_ARE_THERE: &str = "while [ ! -e /run/ports ]; do sleep 1; done; exec /sbin/init";

/// Shell lines that wait until the HAL listens on its socket, on OpenWrt, where nothing holds the
/// socket for it. The socket of the one before is gone when they start.
const UNTIL_THE_HAL_LISTENS: &str = "for i in $(seq 15); do [ -S /run/wrenway/hal.sock ] && break; sleep 1; done\n\
                                     [ -S /run/wrenway/hal.sock ] || { echo the HAL never listened; exit 1; }\n";

impl Os {
    /// The OS this run's boxes have.
    pub fn of_this_run() -> Os {
        match std::env::var(BOX).as_deref() {
            Ok("openwrt") => Os::OpenWrt,
            Ok("debian") | Err(_) => Os::Debian,
            Ok(other) => panic!("{BOX}={other}: the suite's boxes are debian and openwrt"),
        }
    }

    /// Waits until the OS has booted `container`, failing fast if the container already exited.
    pub(super) async fn wait_booted(self, container: &str) -> Result<(), String> {
        let (ask, up): (&str, &[&str]) = match self {
            Os::Debian => ("systemctl is-system-running --wait || true", &["running", "degraded"]),
            // The HAL listens.
            Os::OpenWrt => ("[ -S /run/wrenway/hal.sock ] && echo running || echo starting", &["running"]),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let state = exec(container, ask).await;
            match state.as_deref().map(str::trim) {
                Ok(state) if up.contains(&state) => return Ok(()),
                Err(e) if e.contains("container state improper") => return Err(e.to_string()),
                _ if Instant::now() > deadline => return Err(format!("{state:?}")),
                _ => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }

    /// Shell lines that make every port of the box, their cables in the namespace `to`. The cables' ends
    /// are made one after the other, so each has the number it has on Debian: an OpenWrt switch at the
    /// other end takes its own port of that number for the one under its port.
    pub(super) fn ports_made(self, to: &str) -> String {
        let lines = PORTS.map(|n| self.port_made(n, to));
        let nth = |i| lines.iter().filter_map(move |made| made.lines().nth(i));
        nth(0).chain(nth(1)).map(|line| format!("{line}\n")).collect()
    }

    /// Shell lines that make the box's port `n`, the far end of its cable in the namespace `to`: a NIC
    /// of its own on Debian. On OpenWrt a port of a built-in switch, `swN`, with the HAL's port on top
    /// of it, as the HAL makes it on such a box: the kernel has no switch to try it with.
    pub(super) fn port_made(self, n: u32, to: &str) -> String {
        match self {
            Os::Debian => format!("ip link add wp{n} type veth peer name cable{n} netns {to}\n"),
            Os::OpenWrt => format!(
                "ip link add sw{n} type veth peer name cable{n} netns {to}\n\
                 ip link add link sw{n} name wp{n} type macvlan mode passthru\n"
            ),
        }
    }

    /// Shell lines that take port `n` out of the box, its cable with it.
    pub(super) fn port_taken_out(self, n: u32) -> String {
        match self {
            Os::Debian => format!("ip link del wp{n}\n"),
            Os::OpenWrt => format!("ip link del sw{n}\n"),
        }
    }

    /// Restarts the HAL, as an update of it would.
    pub(super) fn restart_hal(self) -> String {
        match self {
            Os::Debian => "systemctl restart wrenway-hal.service".into(),
            Os::OpenWrt => format!(
                "set -e\n\
                 pid=$(pidof wrenway-debian-hal)\n\
                 /etc/init.d/wrenway-hal stop\n\
                 while [ -d /proc/$pid ]; do sleep 1; done\n\
                 rm -f /run/wrenway/hal.sock\n\
                 /etc/init.d/wrenway-hal start\n\
                 {UNTIL_THE_HAL_LISTENS}"
            ),
        }
    }

    /// Kills `service`, as a crash would. The OS starts it again.
    pub(super) fn kill(self, service: Service) -> String {
        match (self, service) {
            (Os::Debian, _) => format!("systemctl kill --signal=KILL {}", service.unit()),
            (Os::OpenWrt, Service::Hal) => {
                format!("rm -f /run/wrenway/hal.sock\n{}\n{UNTIL_THE_HAL_LISTENS}", signal(Service::Hal, 9))
            }
            (Os::OpenWrt, _) => signal(service, 9),
        }
    }

    /// Stops `service` for good.
    pub(super) fn stop(self, service: Service) -> String {
        match self {
            Os::Debian => format!("systemctl stop {}", service.unit()),
            Os::OpenWrt => format!("ubus call service delete '{{\"name\":\"{}\"}}'", service.procd()),
        }
    }

    /// Restarts `service` on its files.
    pub(super) fn restart(self, service: Service) -> String {
        match self {
            Os::Debian => format!("systemctl restart {}", service.unit()),
            Os::OpenWrt => signal(service, 15),
        }
    }

    /// Gives the HAL `vars` in its environment, as the setting `name`. On Debian the core's first
    /// connection starts the HAL, and it has them then; on OpenWrt it runs since the boot, and is
    /// started again with them.
    pub(super) fn hal_env(self, name: &str, vars: &[(&str, String)]) -> String {
        match self {
            Os::Debian => {
                let mut lines = String::from("[Service]\\n");
                for (key, value) in vars {
                    lines.push_str(&format!("Environment={key}={value}\\n"));
                }
                format!(
                    "set -e\n\
                     mkdir -p /run/systemd/system/wrenway-hal.service.d\n\
                     printf '{lines}' > /run/systemd/system/wrenway-hal.service.d/{name}.conf\n\
                     systemctl daemon-reload\n"
                )
            }
            Os::OpenWrt => {
                let vars: Vec<_> = vars.iter().map(|(key, value)| format!("{key}={value}")).collect();
                format!(
                    "sed -i 's|procd_set_param respawn|procd_append_param env {}\\n\\t&|' /etc/init.d/wrenway-hal\n{}",
                    vars.join(" "),
                    self.restart_hal()
                )
            }
        }
    }

    /// Someone takes `port` out of the box's bridge: with a file of their own ahead of the HAL's where
    /// networkd has the links, by hand where nothing but the HAL does.
    pub(super) fn port_out_of_the_bridge(self, port: u32) -> String {
        match self {
            Os::Debian => format!(
                "set -e\n\
                 printf '[Match]\\nName=wp{port}\\n\\n[Network]\\nLinkLocalAddressing=no\\n' \
                   > /run/systemd/network/05-by-hand.network\n\
                 networkctl reload\n\
                 networkctl reconfigure wp{port}\n"
            ),
            Os::OpenWrt => format!("ip link set wp{port} nomaster"),
        }
    }

    /// Something on the box logs `line`.
    pub(super) fn log(self, line: &str) -> String {
        match self {
            Os::Debian => format!("echo '{line}' | systemd-cat --identifier=wrenway-behaviour\njournalctl --sync\n"),
            Os::OpenWrt => format!("logger -t wrenway-behaviour '{line}'; sleep 1"),
        }
    }

    /// Prints what something logged with [`Os::log`], one line each.
    pub(super) fn logged(self) -> &'static str {
        match self {
            Os::Debian => "journalctl --no-pager --quiet --output=cat --identifier=wrenway-behaviour || true",
            Os::OpenWrt => "logread | sed -n 's/.* wrenway-behaviour: //p'",
        }
    }

    /// What the box's OS leaves as a failing test's evidence, as a script run in `EVIDENCE`: the
    /// logs, the services, the firewall, the shaping, the links' state and files, the resolver's
    /// forwarders and local data, the DHCP server's leases, and the HAL's runtime files.
    pub(super) fn evidence(self) -> String {
        let ports = PORTS.map(|n| format!("wp{n}")).join(" ");
        let logs = match self {
            Os::Debian => {
                "journalctl --namespace='*' -b --no-pager -o short-precise > journal.txt 2>&1\n\
                 systemctl list-units --all --no-pager > units.txt 2>&1\n\
                 networkctl --json=short status > box.networkd.json 2>&1\n\
                 ls -lR /var/lib/wrenway-plugins /var/lib/private > plugins.txt 2>&1 || true\n"
            }
            Os::OpenWrt => {
                "logread -t > log.txt 2>&1\n\
                 ubus call service list > services.json 2>&1\n\
                 ps w > ps.txt 2>&1\n"
            }
        };
        format!(
            "cd {EVIDENCE}\n\
             {logs}\
             nft -j list ruleset > box.nft.json 2>&1\n\
             tc -j -s qdisc show > box.tc-qdisc.json 2>&1\n\
             for p in {ports} lan; do\n\
               tc -j -s class show dev $p > box.tc-class.$p.json 2>&1\n\
               tc -j filter show dev $p > box.tc-filter.$p.json 2>&1\n\
             done\n\
             cp -r /run/systemd/network networkd 2>/dev/null || true\n\
             unbound-control -c /run/wrenway-hal/unbound.conf forward > unbound-forward.txt 2>&1\n\
             unbound-control -c /run/wrenway-hal/unbound.conf list_local_data > unbound-local-data.txt 2>&1\n\
             unbound-control -c /run/wrenway-hal/unbound.conf view_list_local_data captive > unbound-captive.txt 2>&1\n\
             cp /var/lib/misc/dnsmasq.leases . 2>/dev/null || true\n\
             cp -r /run/wrenway-hal hal-run 2>/dev/null || true\n"
        )
    }
}

/// Sends signal number `number` to `service`'s process, as procd has it.
fn signal(service: Service, number: u32) -> String {
    format!("ubus call service signal '{{\"name\":\"{}\",\"signal\":{number}}}'", service.procd())
}
