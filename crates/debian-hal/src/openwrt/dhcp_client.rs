//! The DHCP client on a port that isn't served: busybox's `udhcpc`, one service of procd's per port,
//! so a lease outlives a HAL that restarts. What it does with a lease is the HAL's own script's
//! ([`SCRIPT`]), as networkd does it on Debian: the address without its subnet's route, every route in
//! the port's own table, and the lease written into a record the HAL reads ([`Record`]).

use std::{collections::BTreeMap, net::Ipv4Addr, path::PathBuf};

use super::procd::{self, Daemon};
use crate::readback::networkd::Lease;

/// What `udhcpc` runs at each event.
const SCRIPT: &str = include_str!("udhcpc.sh");

/// Where the script and the records are: the HAL's runtime directory.
const DIR: &str = "/run/wrenway-hal/dhcp";

/// SIGUSR1, on which `udhcpc` asks now, and SIGUSR2, on which it lets its lease go, by number: procd
/// takes no name, and MIPS counts its signals its own way.
const USR1: u32 = if MIPS { 16 } else { 10 };
const USR2: u32 = if MIPS { 17 } else { 12 };
const MIPS: bool = cfg!(any(target_arch = "mips", target_arch = "mips64"));

/// The DHCP client a port's file asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Client {
    /// The table its lease's routes go into.
    pub table: u32,
    /// The box's own DHCP server, whose leases it doesn't take.
    pub deny: Option<Ipv4Addr>,
}

/// How a port's client is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Seen {
    pub running: bool,
    pub lease: Option<Record>,
}

/// The lease a client holds, as the script wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Option<Ipv4Addr>,
    pub server: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
}

impl Record {
    /// The record in `text`: a `key=value` a line, `dns` once a server.
    fn parse(text: &str) -> Option<Record> {
        let all = |key: &'static str| {
            text.lines().filter_map(move |line| line.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
        };
        let address = |key: &'static str| all(key).next().and_then(|v| v.parse().ok());
        Some(Record {
            address: address("address")?,
            prefix: all("prefix").next()?.parse().ok()?,
            gateway: address("gateway"),
            server: address("server"),
            dns: all("dns").filter_map(|v| v.parse().ok()).collect(),
        })
    }

    pub fn lease(&self) -> Lease {
        Lease { address: self.address, prefix: self.prefix, gateway: self.gateway, server: self.server }
    }
}

/// The service of `link`'s client.
fn service(link: &str) -> String {
    format!("wrenway-dhcp-{link}")
}

fn file(name: &str) -> PathBuf {
    PathBuf::from(DIR).join(name)
}

/// What `link`'s client runs, naming the box `hostname`.
fn daemon(link: &str, client: &Client, hostname: &str) -> Daemon {
    let path = |name: &str| file(name).display().to_string();
    let mut command: Vec<String> =
        ["/sbin/udhcpc", "-f", "-R", "-t", "0", "-i", link, "-s"].iter().map(ToString::to_string).collect();
    command.extend([path("udhcpc.sh"), "-p".into(), path(&format!("{link}.pid")), "-O".into(), "staticroutes".into()]);
    if !hostname.is_empty() {
        command.extend(["-x".into(), format!("hostname:{hostname}")]);
    }
    let env = BTreeMap::from([
        ("TABLE".to_string(), client.table.to_string()),
        ("DENY".to_string(), client.deny.map(|d| d.to_string()).unwrap_or_default()),
        ("RECORD".to_string(), path(link)),
        ("PATH".to_string(), "/usr/sbin:/usr/bin:/sbin:/bin".to_string()),
    ]);
    Daemon { command, env, ..Daemon::default() }
}

/// Writes the script, unless it is there as this HAL has it. Another port's client may be running it,
/// so a new one takes its place whole.
fn write_script() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let script = file("udhcpc.sh");
    if std::fs::read_to_string(&script).is_ok_and(|there| there == SCRIPT) {
        return Ok(());
    }
    let new = file("udhcpc.sh.new");
    std::fs::write(&new, SCRIPT)?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&new, &script)
}

/// Runs `client` on `link`, starting it again when it runs already.
pub async fn start(link: &str, client: &Client) -> Result<(), String> {
    std::fs::create_dir_all(DIR).and_then(|()| write_script()).map_err(|e| format!("{DIR}: {e}"))?;
    let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    tracing::info!("{link}: asking for a lease");
    procd::start_as(&service(link), &daemon(link, client, hostname.trim())).await
}

/// Stops `link`'s client, which lets its lease go; without one, nothing.
pub async fn stop(link: &str) -> Result<(), String> {
    if !file(&format!("{link}.pid")).exists() {
        return Ok(());
    }
    procd::stop_service(&service(link)).await?;
    for name in [format!("{link}.pid"), link.to_string(), format!("{link}.denied")] {
        let _ = std::fs::remove_file(file(&name));
    }
    Ok(())
}

/// How `link`'s client is now, from its process and its record.
pub fn seen(link: &str) -> Seen {
    let read = |name: &str| std::fs::read_to_string(file(name)).ok();
    let running = read(&format!("{link}.pid")).is_some_and(|pid| {
        std::fs::read_to_string(format!("/proc/{}/comm", pid.trim())).is_ok_and(|comm| comm.trim() == "udhcpc")
    });
    Seen { running, lease: read(link).and_then(|text| Record::parse(&text)) }
}

/// Has `link`'s client let its lease go, and wait: its cable was pulled.
pub async fn release(link: &str) -> Result<(), String> {
    tracing::info!("{link}: its cable was pulled: its lease goes");
    procd::signal(&service(link), USR2).await
}

/// Has `link`'s client ask at once: its cable is in.
pub async fn ask(link: &str) -> Result<(), String> {
    procd::signal(&service(link), USR1).await
}

/// How long a client that got its lease from the box's own DHCP server waits before it asks again.
const ASK_AGAIN_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// Has `link`'s client ask again a while after it got a lease from the box's own server, which it
/// doesn't take: another server may answer by then.
pub async fn retry_denied(link: &str) -> Result<(), String> {
    let denied = file(&format!("{link}.denied"));
    let Ok(since) = std::fs::metadata(&denied).and_then(|m| m.modified()) else { return Ok(()) };
    if since.elapsed().is_ok_and(|waited| waited < ASK_AGAIN_AFTER) {
        return Ok(());
    }
    let _ = std::fs::remove_file(&denied);
    procd::signal(&service(link), USR2).await?;
    procd::signal(&service(link), USR1).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_tells_the_lease_and_the_dns_servers_in_their_order() {
        let text = "address=198.51.100.7\nprefix=24\ngateway=198.51.100.1\nserver=198.51.100.2\n\
                    dns=198.51.100.3\ndns=192.0.2.53\n";

        let record = Record::parse(text).unwrap();

        assert_eq!(record.lease().gateway, Some("198.51.100.1".parse().unwrap()));
        assert_eq!(record.dns, ["198.51.100.3".parse::<Ipv4Addr>().unwrap(), "192.0.2.53".parse().unwrap()]);
    }

    #[test]
    fn a_lease_without_a_gateway_has_none_and_half_a_record_is_no_lease() {
        let record = Record::parse("address=198.51.100.7\nprefix=24\ngateway=\nserver=\n").unwrap();

        assert_eq!((record.gateway, record.server), (None, None));
        assert_eq!(Record::parse("address=198.51.100.7\n"), None);
    }

    #[test]
    fn the_client_puts_its_routes_in_its_ports_table_and_leaves_the_boxs_own_server_alone() {
        let client = Client { table: 105, deny: Some("192.168.37.1".parse().unwrap()) };

        let daemon = daemon("wan", &client, "wrenway");

        assert_eq!(daemon.env["TABLE"], "105");
        assert_eq!(daemon.env["DENY"], "192.168.37.1");
        assert_eq!(daemon.env["RECORD"], "/run/wrenway-hal/dhcp/wan");
        assert!(daemon.command.contains(&"hostname:wrenway".to_string()));
    }
}
