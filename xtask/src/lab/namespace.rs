//! Inside the lab's namespace, which pasta made: wires the cables and the ISP (with its speed
//! test), starts the machines, says when they run, starts the box again after `lab reset`, and ends when both have
//! stopped. Its output, and the ISP's, go to `target/lab/lab.log`.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

/// The ISP's cable, a veth pair: the ISP's own end, with its address, and the end plugged into a
/// box port's bridge.
const ISP_SIDE: &str = "isp";
pub const ISP_CABLE: &str = "isp-cable";
/// The client's cable: its NIC's tap, plugged into a box port's bridge.
pub const CLIENT_CABLE: &str = "client";

/// The ISP's side of the box's WAN port: its address, and the leases it hands out.
pub const ISP: &str = "203.0.113.1";
const ISP_PREFIX: u8 = 24;
const ISP_LEASES: &str = "203.0.113.100,203.0.113.199,255.255.255.0,1h";

/// The ISP's NAT out of pasta's interface, which never reaches a private or link-local address: the
/// lab touches nothing on the computer's own network.
///
/// pasta (2024-02) sends a window update without the ACK flag on a new connection. Connection
/// tracking takes it for invalid, so it isn't translated back and reaches the namespace itself,
/// which answers with a reset that kills the box's connection. So invalid packets from pasta are
/// dropped.
const RULESET: &str = r#"
table ip lab {
	chain input {
		type filter hook input priority filter; policy accept;
		iifname "uplink" ct state invalid drop
	}
	chain forward {
		type filter hook forward priority filter; policy accept;
		oifname "uplink" ip daddr { 10.0.0.0/8, 100.64.0.0/10, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16 } drop
	}
	chain postrouting {
		type nat hook postrouting priority srcnat; policy accept;
		oifname "uplink" masquerade
	}
}
"#;

pub fn run(plan: &Path) -> ExitCode {
    match supervise(plan) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            say(&e);
            ExitCode::FAILURE
        }
    }
}

fn say(what: &str) {
    eprintln!("lab: {what}");
}

/// How long a machine `lab reset` stopped waits to be let go before the lab gives up on it.
const HOLD: Duration = Duration::from_secs(300);

/// A machine as `lab up` planned it. While its `hold` file exists, stopping doesn't end it: the
/// lab writes its `stopped` file, and starts it again, with the same command line, once `hold` is
/// gone, with the command line the plan has then. That is how `lab reset` empties the box's disk
/// and plugs its stick in under a running lab.
struct Machine {
    name: String,
    argv: Vec<String>,
    log: PathBuf,
    qmp: PathBuf,
    hold: PathBuf,
    stopped: PathBuf,
}

impl Machine {
    /// Starts its QEMU, its output appended to its log.
    fn start(&self) -> Result<Child, String> {
        self.start_as(&self.argv)
    }

    /// Starts its QEMU with this command line, its output appended to its log.
    fn start_as(&self, argv: &[String]) -> Result<Child, String> {
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .map_err(|e| format!("{}: {e}", self.log.display()))?;
        let err = log.try_clone().map_err(|e| e.to_string())?;
        Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(err)
            .spawn()
            .map_err(|e| format!("can't start the {}: {e}", self.name))
    }
}

/// Children that are killed if the lab doesn't come up.
struct Started(Vec<(String, Child)>);

impl Drop for Started {
    fn drop(&mut self) {
        for (_, child) in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn supervise(plan_file: &Path) -> Result<(), String> {
    let plan = plan_file;
    let text = fs::read_to_string(plan).map_err(|e| format!("{}: {e}", plan.display()))?;
    let plan: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", plan.display()))?;
    let path = |v: &Value| PathBuf::from(v.as_str().unwrap_or_default());
    let dns: Vec<String> =
        plan["dns"].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(String::from)).collect();
    let machines: Vec<Machine> = plan["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| Machine {
            name: m["name"].as_str().unwrap_or_default().into(),
            argv: m["argv"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect(),
            log: path(&m["log"]),
            qmp: path(&m["qmp"]),
            hold: path(&m["hold"]),
            stopped: path(&m["stopped"]),
        })
        .collect();

    wire()?;
    let mut started = Started(Vec::new());
    started.0.push(("ISP's dnsmasq".into(), isp(&dns)?));
    // dnsmasq stops at once when it can't start.
    thread::sleep(Duration::from_millis(500));
    if let Ok(Some(status)) = started.0[0].1.try_wait() {
        return Err(format!("the ISP's dnsmasq stopped at once ({status})"));
    }
    speed_test();
    for machine in &machines {
        fs::File::create(&machine.log).map_err(|e| format!("{}: {e}", machine.log.display()))?;
        started.0.push((machine.name.clone(), machine.start()?));
    }
    // Each machine is running once QEMU listens on its QMP socket.
    let since = Instant::now();
    for machine in &machines {
        while !machine.qmp.exists() {
            for (name, child) in &mut started.0 {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(format!("the {name} stopped at once ({status}); see its log"));
                }
            }
            if since.elapsed() > Duration::from_secs(30) {
                return Err(format!("the {}'s QEMU didn't start; see {}", machine.name, machine.log.display()));
            }
            thread::sleep(Duration::from_millis(100));
        }
        say(&format!("the {} is running", machine.name));
    }
    let ready = path(&plan["ready"]);
    fs::write(&ready, "").map_err(|e| format!("{}: {e}", ready.display()))?;

    // The lab runs until both machines have stopped. One that is held to start again counts as
    // stopped: when the other stops too, the lab is going down.
    let mut children = std::mem::take(&mut started.0);
    let mut isp = children.remove(0).1;
    let mut held: Vec<(String, Instant)> = Vec::new();
    while !children.is_empty() {
        thread::sleep(Duration::from_millis(500));
        children.retain_mut(|(name, child)| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                say(&format!("the {name} stopped ({status})"));
                if let Some(machine) = machines.iter().find(|m| m.name == *name).filter(|m| m.hold.exists()) {
                    let _ = fs::write(&machine.stopped, "");
                    held.push((name.clone(), Instant::now()));
                }
                false
            }
            Err(_) => false,
        });
        let mut again = Vec::new();
        held.retain(|(name, since)| {
            let Some(machine) = machines.iter().find(|m| m.name == *name) else { return false };
            if machine.hold.exists() {
                if since.elapsed() < HOLD {
                    return true;
                }
                say(&format!("the {name} was held longer than {} seconds, so it stays off", HOLD.as_secs()));
            } else {
                // As the plan says now: `lab reset` may have changed it (the box's stick).
                let argv = argv_now(plan_file, name).unwrap_or_else(|| machine.argv.clone());
                match machine.start_as(&argv) {
                    Ok(child) => {
                        say(&format!("the {name} starts again"));
                        again.push((name.clone(), child));
                    }
                    Err(e) => say(&e),
                }
            }
            let _ = fs::remove_file(&machine.stopped);
            false
        });
        children.extend(again);
    }
    let _ = isp.kill();
    let _ = isp.wait();
    let _ = fs::remove_file(&ready);
    say("down");
    Ok(())
}

/// A machine's command line as the plan file says it now.
fn argv_now(plan: &Path, name: &str) -> Option<Vec<String>> {
    let plan: Value = serde_json::from_str(&fs::read_to_string(plan).ok()?).ok()?;
    let machine = plan["machines"].as_array()?.iter().find(|m| m["name"] == name)?;
    Some(machine["argv"].as_array()?.iter().filter_map(|a| a.as_str().map(String::from)).collect())
}

/// The cables: a bridge per box port, the box's taps on them, the ISP's end of its cable on port 1
/// and the client's tap on port 2, the ISP's address on its own end, and forwarding with NAT out of
/// pasta's interface. `lab isp` moves the far ends of the cables, the ISP's and the client's, from
/// one bridge to the other.
///
/// IPv6 is off in the namespace before any of them is made: the lab is IPv4 only, and otherwise
/// each bridge, tap and veth end would take a link-local address and send neighbour discovery and
/// MLD with its own hardware address, which the box would hear on its ports as devices, though a
/// real cable or unmanaged switch sends nothing.
fn wire() -> Result<(), String> {
    for conf in ["all", "default"] {
        let sysctl = format!("/proc/sys/net/ipv6/conf/{conf}/disable_ipv6");
        fs::write(&sysctl, "1").map_err(|e| format!("can't turn IPv6 off ({sysctl}): {e}"))?;
    }
    let isp = format!("{ISP}/{ISP_PREFIX}");
    let steps: &[&[&str]] = &[
        &["link", "set", "lo", "up"],
        &["link", "add", "port1", "type", "bridge"],
        &["link", "add", "port2", "type", "bridge"],
        &["tuntap", "add", "box1", "mode", "tap"],
        &["tuntap", "add", "box2", "mode", "tap"],
        &["tuntap", "add", CLIENT_CABLE, "mode", "tap"],
        &["link", "add", ISP_SIDE, "type", "veth", "peer", "name", ISP_CABLE],
        &["link", "set", "box1", "master", "port1", "up"],
        &["link", "set", "box2", "master", "port2", "up"],
        &["link", "set", ISP_CABLE, "master", "port1", "up"],
        &["link", "set", CLIENT_CABLE, "master", "port2", "up"],
        &["link", "set", "port1", "up"],
        &["link", "set", "port2", "up"],
        &["address", "add", &isp, "dev", ISP_SIDE],
        &["link", "set", ISP_SIDE, "up"],
    ];
    for step in steps {
        ip(Command::new("ip").args(*step))?;
    }
    fs::write("/proc/sys/net/ipv4/ip_forward", "1").map_err(|e| format!("can't turn forwarding on: {e}"))?;
    let mut nft = Command::new("nft")
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run nft: {e}"))?;
    nft.stdin.take().expect("piped").write_all(RULESET.as_bytes()).map_err(|e| format!("nft: {e}"))?;
    let status = nft.wait().map_err(|e| format!("nft: {e}"))?;
    if !status.success() {
        return Err(format!("nft failed ({status})"));
    }
    say(&format!("wired: port1 (the ISP, {isp}) and port2 (the client)"));
    Ok(())
}

/// The ISP's dnsmasq on its own end of its cable: DHCP for the box's WAN port, and DNS forwarded to
/// the computer's servers. Its leases are kept in memory only (its AppArmor profile lets it write
/// nowhere of ours), and its log is copied into ours.
fn isp(dns: &[String]) -> Result<Child, String> {
    let mut command = Command::new("dnsmasq");
    command
        .args(["--keep-in-foreground", "--conf-file=/dev/null", "--pid-file", "--user=root", "--group="])
        .arg(format!("--interface={ISP_SIDE}"))
        .args(["--bind-interfaces", "--no-hosts", "--no-resolv", "--leasefile-ro"])
        .arg(format!("--dhcp-range={ISP_LEASES}"))
        .arg(format!("--dhcp-option=option:router,{ISP}"))
        .args(["--dhcp-authoritative", "--log-facility=-"]);
    for server in dns {
        command.arg(format!("--server={server}"));
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run dnsmasq: {e}"))?;
    let stderr = child.stderr.take().expect("piped");
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            eprintln!("isp: {line}");
        }
    });
    Ok(child)
}

fn ip(command: &mut Command) -> Result<(), String> {
    let line = format!("{} {}", command.get_program().to_string_lossy(), {
        let args: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        args.join(" ")
    });
    let status = command.stdin(Stdio::null()).status().map_err(|e| format!("can't run {line}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{line} failed ({status})")) }
}

/// The ISP's speed test, on port 80 of its address: each GET downloads as many zero bytes as its
/// `bytes=` asks, as `speed.cloudflare.com/__down` does, so a rate limit can be measured from the
/// client. A download from the internet can't measure one: pasta, which carries it into the
/// namespace, sends as much as the receiver's window lets it, with no congestion control, and
/// resends all of it on two duplicate ACKs (no SACK), so behind any bottleneck narrower than the
/// computer's own link it fills the queue, which drops, and most of what crosses is resent bytes.
/// The ISP's sender is the namespace's own TCP stack, which backs off as any server does.
/// Each connection gets its own thread; the listener ends with the lab.
fn speed_test() {
    let listener = match TcpListener::bind((ISP, SPEED_TEST_PORT)) {
        Ok(listener) => listener,
        Err(e) => return say(&format!("no speed test on {ISP}:{SPEED_TEST_PORT}: {e}")),
    };
    thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            thread::spawn(move || {
                let _ = serve_download(stream);
            });
        }
    });
    say(&format!("the speed test is at http://{ISP}/__down?bytes=N"));
}

const SPEED_TEST_PORT: u16 = 80;

/// How long a download is when its request names no size: 100 MB.
const DOWNLOAD: u64 = 100_000_000;

/// Answers one HTTP request: a download of [`download_size`] zero bytes, then the connection
/// closes.
fn serve_download(stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 && !line.trim().is_empty() {
        line.clear();
    }
    let mut out = stream;
    let Some(size) = download_size(request.trim_end()) else {
        return out.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    write!(
        out,
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
    )?;
    let zeros = [0u8; 64 * 1024];
    let mut left = size;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        out.write_all(&zeros[..n])?;
        left -= n as u64;
    }
    Ok(())
}

/// How many bytes an HTTP request line asks to download: its query's `bytes`, or [`DOWNLOAD`]
/// when it names none. None for anything but a GET.
fn download_size(request: &str) -> Option<u64> {
    let mut words = request.split_whitespace();
    if words.next() != Some("GET") {
        return None;
    }
    let target = words.next()?;
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or_default();
    Some(query.split('&').find_map(|pair| pair.strip_prefix("bytes=").and_then(|n| n.parse().ok())).unwrap_or(DOWNLOAD))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_is_as_long_as_its_bytes_ask() {
        assert_eq!(download_size("GET /__down?bytes=50000000 HTTP/1.1"), Some(50_000_000));
        assert_eq!(download_size("GET /?measId=7&bytes=1000 HTTP/1.1"), Some(1000));
    }

    #[test]
    fn a_download_that_names_no_size_is_the_default() {
        assert_eq!(download_size("GET / HTTP/1.1"), Some(DOWNLOAD));
        assert_eq!(download_size("GET /__down?bytes=lots HTTP/1.1"), Some(DOWNLOAD));
    }

    #[test]
    fn a_download_sends_its_head_then_as_many_bytes_as_it_asked() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || serve_download(listener.accept().unwrap().0));
        let mut client = TcpStream::connect(address).unwrap();
        client.write_all(b"GET /__down?bytes=200000 HTTP/1.1\r\nHost: 203.0.113.1\r\n\r\n").unwrap();
        let mut answer = Vec::new();
        std::io::Read::read_to_end(&mut client, &mut answer).unwrap();
        server.join().unwrap().unwrap();
        let head = b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 200000\r\nConnection: close\r\n\r\n";
        assert_eq!(&answer[..head.len()], head);
        assert_eq!(answer.len() - head.len(), 200_000);
    }

    #[test]
    fn anything_but_a_get_is_no_download() {
        assert_eq!(download_size("POST /__up HTTP/1.1"), None);
        assert_eq!(download_size(""), None);
    }
}
