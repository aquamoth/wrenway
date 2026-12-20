//! The two access points and simulated station of the household Wi-Fi lab, and the station's way
//! onto the box's own radio (`lab/radio.rs`): its setup Wi-Fi, and Activate from it.

use super::{Lab, console::Console, radio, say, switch};
use ring::{pbkdf2, rand::SecureRandom};
use std::{
    io::{self, Write},
    num::NonZeroU32,
    time::{Duration, Instant},
};

pub fn cable(lab: &Lab, up: bool) -> Result<(), String> {
    switch::port_link(lab, &switch::ONE, 3, up)?;
    switch::port_link(lab, &switch::TWO, 2, up)
}

/// The station's console, once it runs.
fn station(lab: &Lab) -> Result<Console, String> {
    let path = lab.state.join("wifi/station.con");
    if !path.exists() {
        return Err("start the station with lab/wifi/demo up (or lab/wifi/demo box) first".into());
    }
    Console::connect(&path)
}

pub fn join(lab: &Lab, name: Option<&str>) -> Result<(), String> {
    let mut console = station(lab)?;
    let mut input = String::new();
    let name = match name {
        Some(name) => name,
        None => {
            eprint!("Wi-Fi name: ");
            io::stderr().flush().map_err(|e| e.to_string())?;
            io::stdin().read_line(&mut input).map_err(|e| e.to_string())?;
            input.trim_end_matches(['\r', '\n'])
        }
    };
    let password = rpassword::prompt_password("Wi-Fi password: ").map_err(|e| e.to_string())?;
    let result = associate(&mut console, &network(name, &password))?;
    println!("{result}");
    if !result.contains("inet ") {
        return Err("no wireless lease. Check the credentials and AP status.".into());
    }
    Ok(())
}

/// `lab wifi join --setup`: the station joins the box's own setup Wi-Fi, an open network, gets an
/// address, and reaches the wizard there.
pub fn join_setup(lab: &Lab) -> Result<(), String> {
    let mut console = station(lab)?;
    let name = radio::setup_name();
    let result = associate(&mut console, &format!("{} -\n", hex(name.as_bytes())))?;
    println!("{result}");
    if !result.contains("inet ") {
        return Err(format!("no lease on {name}; `cargo xtask lab wifi radio` gives the box its radio"));
    }
    let wizard = "printf 'PAGE-'; curl -sk --max-time 10 \"https://$r/\" | grep -o '<title>[^<]*' | cut -c8-\n\
        echo \"SETUP-$(api \"https://$r/api/v1/setup\") $(cat /tmp/answer)\"";
    let (output, _) = run(&mut console, &format!("{API}{wizard}"), None, Duration::from_secs(30))?;
    let page = line(&output, "PAGE-").unwrap_or_default();
    let (code, setup) = answer(&output, "SETUP-");
    if code != "200" || page.is_empty() {
        return Err(format!("the station doesn't reach the wizard (its page: {page:?}, setup answered {code})"));
    }
    say(&format!("the station reaches the wizard, \"{page}\", at its {} step", setup["spec"]["step"]));
    Ok(())
}

/// `lab wifi activate`: from the station on the box's setup Wi-Fi, as a phone would, it takes setup
/// over, saves an admin password, takes the household Wi-Fi the box suggests, and activates. The
/// household Wi-Fi takes the setup Wi-Fi's place, under the confirm window; the station joins it
/// with its password and, when `confirm`, confirms. Unconfirmed, it waits for the setup Wi-Fi to come
/// back.
///
/// With `other_address` it joins the household Wi-Fi under another hardware address
/// ([`OTHER_ADDRESS`]), as an Android phone does by default (#300), and asks the router at the address
/// the setup Wi-Fi gave it, as the phone's page does.
pub fn activate(lab: &Lab, confirm: bool, other_address: bool) -> Result<(), String> {
    let mut console = station(lab)?;
    let (_, status) = run(&mut console, "test -s /tmp/router", None, Duration::from_secs(10))?;
    if status != "0" {
        return Err("the station isn't on the box's Wi-Fi; `cargo xtask lab wifi join --setup` joins it".into());
    }
    let admin = password()?;
    let script = format!("{API}{}", include_str!("activate.sh"));
    let (output, _) = run(&mut console, &script, Some(&format!("{admin}\n")), Duration::from_secs(90))?;
    let step = |prefix: &str| line(&output, prefix).unwrap_or_default();
    // Once the admin password exists, only a signed-in browser takes setup over: the station's session
    // from an earlier run on this box, kept in its cookie jar, as after Activate went unconfirmed.
    let (code, wifi) = answer(&output, "WIFI-");
    if step("TAKEOVER-") != "200" || code != "200" {
        return Err(format!(
            "taking setup over answered {}, saving the admin password {}: a box set up from elsewhere needs `cargo xtask lab reset`, then `cargo xtask lab wifi radio`",
            step("TAKEOVER-"),
            step("PASSWORD-")
        ));
    }
    let (Some(name), Some(key)) = (wifi["spec"]["name"].as_str(), wifi["spec"]["password"].as_str()) else {
        return Err("the box suggested no household Wi-Fi".into());
    };
    // The setup Wi-Fi the answer would come back on may be gone before it is sent.
    if !["201", "000"].contains(&step("ACTIVATE-").as_str()) {
        return Err(format!("Activate answered {}", step("ACTIVATE-")));
    }
    let activated = Instant::now();
    match step("PASSWORD-").as_str() {
        "201" => say(&format!("activated; the admin password is {admin}")),
        _ => say("activated, with the admin password an earlier `lab wifi activate` printed"),
    }
    say(&format!("the household Wi-Fi takes the setup Wi-Fi's place: {name}, password {key}"));

    if other_address {
        let change = format!(
            "cp /tmp/router /tmp/setup-router\nkillall wpa_cli wpa_supplicant udhcpc 2>/dev/null || true\n\
             ip link set wlan0 down\nip link set dev wlan0 address {OTHER_ADDRESS}\ncat /sys/class/net/wlan0/address"
        );
        let (output, status) = run(&mut console, &change, None, Duration::from_secs(10))?;
        if status != "0" {
            return Err(format!("the station couldn't take another hardware address: {}", output.trim()));
        }
        say(&format!("the station joins the household Wi-Fi as {OTHER_ADDRESS}"));
    }
    let result = associate(&mut console, &network(name, key))?;
    println!("{result}");
    if !result.contains("inet ") {
        return Err("the station got no lease on the household Wi-Fi; unconfirmed, the setup Wi-Fi comes back".into());
    }
    if other_address {
        // The page stays at the address it was opened at.
        run(&mut console, "cp /tmp/setup-router /tmp/router", None, Duration::from_secs(10))?;
    }
    if confirm {
        // As the page does, it tries again while it doesn't reach the router: the router may take it off
        // the Wi-Fi to move it to another group subnet, as when it joins it to the device that drove
        // setup (#300), and it then joins the household Wi-Fi again.
        for attempt in 1..=3 {
            if confirm_once(&mut console)? {
                say(&format!(
                    "the station confirmed over the household Wi-Fi, {} s after Activate: nothing waits any more",
                    activated.elapsed().as_secs()
                ));
                return Ok(());
            }
            if attempt == 3 {
                break;
            }
            say("the station doesn't reach the router: it joins the household Wi-Fi again");
            println!("{}", associate(&mut console, &network(name, key))?);
            if other_address {
                run(&mut console, "cp /tmp/setup-router /tmp/router", None, Duration::from_secs(10))?;
            }
        }
        return Err("the station never reached the router to confirm".into());
    }
    say("not confirmed: the box puts the setup Wi-Fi back 90 s after Activate");
    let back = format!(
        "killall wpa_cli wpa_supplicant udhcpc 2>/dev/null || true\nip addr flush dev wlan0\n\
         for n in $(seq 1 150); do\n\
         if iw dev wlan0 scan flush 2>/dev/null | grep -q 'SSID: {}$'; then echo BACK; exit 0; fi\n\
         sleep 1\ndone\nexit 1",
        radio::setup_name()
    );
    let (_, status) = run(&mut console, &back, None, Duration::from_secs(240))?;
    if status != "0" {
        return Err("the setup Wi-Fi didn't come back".into());
    }
    say(&format!(
        "the setup Wi-Fi {} is back, {} s after Activate; `cargo xtask lab wifi join --setup` joins it again",
        radio::setup_name(),
        activated.elapsed().as_secs()
    ));
    Ok(())
}

/// Confirms what waits to be confirmed, from the station: `false` while it doesn't reach the router.
fn confirm_once(console: &mut Console) -> Result<bool, String> {
    let (output, _) = run(console, &format!("{API}{PENDING}"), None, Duration::from_secs(30))?;
    let (code, pending) = answer(&output, "PENDING-");
    if code == "000" {
        return Ok(false);
    }
    let id = pending["id"].as_str().filter(|id| id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)));
    let Some(id) = id else { return Err(format!("nothing waits to be confirmed (it answered {code})")) };
    // The latest change in it: with another hardware address, the station's joining it to the one that
    // drove setup joined the window too (#300).
    let revisions = pending["status"]["revisions"].as_array().cloned().unwrap_or_default();
    let revision =
        revisions.last().and_then(|r| r["id"].as_str()).filter(|r| r.bytes().all(|b| b.is_ascii_digit())).unwrap_or(id);
    let summaries: Vec<&str> = revisions.iter().filter_map(|r| r["status"]["summary"].as_str()).collect();
    say(&format!("waiting to be confirmed: {}", summaries.join(", ")));
    let confirmed = format!(
        "echo \"CONFIRM-$(api -X POST -H 'content-type: application/json' -d '{{\"id\":\"{id}\",\"revision\":\"{revision}\"}}' \"https://$r/api/v1/changesets/pending/confirm\")\"\n{PENDING}"
    );
    let (output, _) = run(console, &format!("{API}{confirmed}"), None, Duration::from_secs(30))?;
    let (confirm, after) = (line(&output, "CONFIRM-"), answer(&output, "PENDING-").0);
    match (confirm.as_deref(), after.as_str()) {
        (Some("204"), "404") => Ok(true),
        (Some("000"), _) | (_, "000") => Ok(false),
        _ => Err(format!("confirming answered {confirm:?}; the box still waits ({after})")),
    }
}

/// The hardware address the station takes on the household Wi-Fi with `activate --other-address`.
const OTHER_ADDRESS: &str = "02:00:00:00:30:62";

/// What every script that asks the box starts with: the router's address the station got its lease
/// from, and `api`, which asks it over HTTPS as a browser would (its session kept in a cookie jar, the
/// anti-forgery header the web UI sends), leaving the answer in /tmp/answer and printing its status.
const API: &str = "r=$(cat /tmp/router)\n\
    api() { curl -sk --max-time 20 -b /tmp/jar -c /tmp/jar -H 'wrenway-anti-forgery: 1' -o /tmp/answer -w '%{http_code}' \"$@\"; }\n";

/// What waits to be confirmed, after [`API`].
const PENDING: &str = "echo \"PENDING-$(api \"https://$r/api/v1/changesets/pending\") $(cat /tmp/answer)\"";

/// The text after `prefix` on the first line that starts with it.
fn line(output: &str, prefix: &str) -> Option<String> {
    output.lines().find_map(|l| l.trim_end().strip_prefix(prefix)).map(str::to_owned)
}

/// The status and the JSON on a line `prefix` printed as `<status> <JSON>`.
fn answer(output: &str, prefix: &str) -> (String, serde_json::Value) {
    let text = line(output, prefix).unwrap_or_default();
    let (code, body) = text.split_once(' ').unwrap_or((&text, ""));
    (code.to_owned(), serde_json::from_str(body).unwrap_or_default())
}

/// A new admin password for the box: 20 letters and digits.
pub(super) fn password() -> Result<String, String> {
    const CHARS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 20];
    ring::rand::SystemRandom::new().fill(&mut bytes).map_err(|_| "no randomness".to_string())?;
    Ok(bytes.iter().map(|b| CHARS[*b as usize % CHARS.len()] as char).collect())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// The WPA-PSK derivation. Neither field can introduce shell or configuration syntax.
fn network(name: &str, password: &str) -> String {
    let mut key = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA1,
        NonZeroU32::new(4096).unwrap(),
        name.as_bytes(),
        password.as_bytes(),
        &mut key,
    );
    format!("{} {}\n", hex(name.as_bytes()), hex(&key))
}

fn associate(console: &mut Console, network: &str) -> Result<String, String> {
    let (output, status) = run(console, include_str!("station.sh"), Some(network), Duration::from_secs(55))?;
    if status != "0" {
        return Err("the station couldn't start Wi-Fi".into());
    }
    Ok(output.trim().to_owned())
}

/// Runs `script` in the station's shell, and waits up to `within` for it to end: what it printed, and
/// its exit status. With `input`, the script turns echo off and says so first (`ECHO-OFF`), then reads
/// it: a key or a password goes to the station as data, outside its shell's history, and never shows
/// on its console.
fn run(console: &mut Console, script: &str, input: Option<&str>, within: Duration) -> Result<(String, String), String> {
    // Split the markers so echoing the command can never count as a reply.
    let script = script.replace('\'', "'\\''");
    let command = format!("\x15\r/bin/busybox sh -c '{script}'; printf '\\nDONE-%s\\n' \"$?\"\r");
    let ended = |text: &str| text.split_once("\nDONE-").is_some_and(|(_, status)| status.contains('\n'));
    let result = match input {
        None => console.exchange(&command, within, ended)?,
        Some(input) => {
            let ready = console.exchange(&command, Duration::from_secs(5), |text| {
                text.lines().any(|line| line == "ECHO-OFF" || line.starts_with("DONE-"))
            })?;
            if !ready.lines().any(|line| line == "ECHO-OFF") {
                return Err("cannot disable station echo".into());
            }
            console.exchange(input, within, ended)?
        }
    };
    let (output, status) = result.split_once("\nDONE-").expect("ended");
    let status = status.lines().next().unwrap_or_default().trim().to_owned();
    Ok((output.to_owned(), status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::UnixListener,
    };

    #[test]
    fn only_a_hex_name_and_derived_key_go_to_the_station_after_echo_is_off() {
        let path = std::env::temp_dir().join(format!("station-{}.con", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let mut console = Console::connect(&path).unwrap();
        let (mut socket, _) = listener.accept().unwrap();
        std::fs::remove_file(path).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let station = std::thread::spawn(move || {
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut command = vec![];
            reader.read_until(b'\r', &mut command).unwrap();
            reader.read_until(b'\r', &mut command).unwrap();
            socket.write_all(&command).unwrap();
            socket.write_all(b"\r\nECHO-OFF\r\n").unwrap();
            let mut received = String::new();
            reader.read_line(&mut received).unwrap();
            socket.write_all(b"inet 192.0.2.1\r\nDONE-0\r\n").unwrap();
            received
        });
        let network = network("a' b", &std::process::id().to_string());
        assert!(network.starts_with("61272062 "));
        assert_eq!(network.trim().split_once(' ').unwrap().1.len(), 64);
        assert_eq!(associate(&mut console, &network).unwrap(), "inet 192.0.2.1");
        assert_eq!(station.join().unwrap(), network);
    }

    #[test]
    fn a_step_is_read_from_its_own_line_and_never_from_the_command_the_shell_echoed() {
        let output = "/bin/busybox sh -c 'echo \"TAKEOVER-$(api ...)\"\r\n> echo \"WIFI-$(api ...)\"\r\nTAKEOVER-200\r\nWIFI-200 {\"spec\":{\"name\":\"Den\"}}\r\n";
        assert_eq!(line(output, "TAKEOVER-").as_deref(), Some("200"));
        let (code, wifi) = answer(output, "WIFI-");
        assert_eq!((code.as_str(), wifi["spec"]["name"].as_str()), ("200", Some("Den")));
        assert_eq!(answer("PENDING-000 \r\n", "PENDING-"), ("000".into(), serde_json::Value::Null));
    }

    #[test]
    fn an_admin_password_is_long_enough_and_plain() {
        let password = password().unwrap();
        assert_eq!(password.len(), 20);
        assert!(password.bytes().all(|b| b.is_ascii_alphanumeric()));
    }
}
