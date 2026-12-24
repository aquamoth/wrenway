//! The ports of a switch built into the box, as DSA has them (the EA7500 v2's `lan1` to `lan4`). In a
//! bridge, such a switch would carry traffic between its ports by itself, past the firewall, so none
//! of them goes into one: each gets a device of its own on top, a macvlan that passes everything
//! through, and that is the port as the port table names it: `port-lan1`. The switch then hands every
//! frame to the box, and the box's bridge has them all.

use std::path::Path;

use crate::tools::run;

/// The name of the port on top of `switch_port`.
fn on_top(switch_port: &str) -> String {
    format!("port-{switch_port}")
}

/// The switch's ports in `sys` (normally `/sys`) that have nothing on top yet, by name.
fn bare(sys: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(sys.join("class/net")) else { return vec![] };
    let mut bare: Vec<String> = entries
        .flatten()
        .filter(|link| {
            let uevent = std::fs::read_to_string(link.path().join("uevent")).unwrap_or_default();
            uevent.lines().any(|line| line == "DEVTYPE=dsa")
        })
        .filter_map(|link| link.file_name().into_string().ok())
        .filter(|name| !sys.join("class/net").join(on_top(name)).exists())
        .collect();
    bare.sort();
    bare
}

/// Puts a port on top of each of the switch's ports that has none.
pub async fn make_missing(sys: &Path) -> Result<(), String> {
    for switch_port in bare(sys) {
        let port = on_top(&switch_port);
        let add = ["link", "add", "link", &switch_port, "name", &port, "type", "macvlan", "mode", "passthru"];
        run("ip", &add).await?;
        tracing::info!("made {port} on the switch's {switch_port}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_of_the_switchs_ports_without_one_on_top_is_found_and_no_other_link() {
        let sys = tempfile::tempdir().unwrap();
        for (link, uevent) in [
            ("eth0", "INTERFACE=eth0\nIFINDEX=2\n"),
            ("wan", "INTERFACE=wan\nIFINDEX=3\n"),
            ("lan2", "DEVTYPE=dsa\nOF_NAME=port\nINTERFACE=lan2\n"),
            ("lan1", "DEVTYPE=dsa\nOF_NAME=port\nINTERFACE=lan1\n"),
            ("lan3", "DEVTYPE=dsa\nOF_NAME=port\nINTERFACE=lan3\n"),
            ("port-lan3", "INTERFACE=port-lan3\n"),
        ] {
            let dir = sys.path().join("class/net").join(link);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("uevent"), uevent).unwrap();
        }

        assert_eq!(bare(sys.path()), ["lan1", "lan2"]);
    }
}
