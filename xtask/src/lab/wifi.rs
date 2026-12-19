//! The two access points and simulated station of the household Wi-Fi lab.

use super::{Lab, console::Console, switch};
use ring::pbkdf2;
use std::{
    io::{self, Write},
    num::NonZeroU32,
    time::Duration,
};

pub fn cable(lab: &Lab, up: bool) -> Result<(), String> {
    switch::port_link(lab, &switch::ONE, 3, up)?;
    switch::port_link(lab, &switch::TWO, 2, up)
}

pub fn join(lab: &Lab, name: Option<&str>) -> Result<(), String> {
    let path = lab.state.join("wifi/station.con");
    if !path.exists() {
        return Err("start the station with lab/wifi/demo up first".into());
    }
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
    let result = associate(&mut Console::connect(&path)?, &network(name, &password))?;
    println!("{result}");
    if !result.contains("inet ") {
        return Err("no wireless lease. Check the credentials and AP status.".into());
    }
    Ok(())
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
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!("{} {}\n", hex(name.as_bytes()), hex(&key))
}

fn associate(console: &mut Console, network: &str) -> Result<String, String> {
    // The guest reads the key as data, outside interactive shell history, with echo disabled.
    // Split the markers so echoing the command can never count as a reply.
    let script = include_str!("station.sh").replace('\'', "'\\''");
    let command = format!("\x15\r/bin/busybox sh -c '{script}'; printf '\\nDONE-%s\\n' \"$?\"\r");
    let ready = console.exchange(&command, Duration::from_secs(5), |text| {
        text.lines().any(|line| line == "ECHO-OFF" || line.starts_with("DONE-"))
    })?;
    if !ready.lines().any(|line| line == "ECHO-OFF") {
        return Err("cannot disable station echo".into());
    }
    let result = console.exchange(network, Duration::from_secs(55), |text| {
        text.split_once("\nDONE-").is_some_and(|(_, status)| status.contains('\n'))
    })?;
    let (output, status) = result.split_once("\nDONE-").unwrap();
    if status.lines().next() != Some("0") {
        return Err("the station couldn't start Wi-Fi".into());
    }
    Ok(output.trim().to_owned())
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
}
