//! `lab switch [1|2] in|out|reset`, `lab client 2 in|out` and `lab chain`: what is cabled behind
//! the box's LAN port. Up to two OpenWrt switches in a chain, switch 1 in the box's LAN port and
//! switch 2 in switch 1's `lan2`, the client in switch 1's `lan1` (or the box's LAN port without
//! it), and client 2 in switch 2's `lan1` (or switch 1's `lan3` without it).
//!
//! Each command says what the chain should be ([`target`]), boots what it needs that isn't
//! running, moves the cables there (`cables::recable`), and switches off or shuts down what is
//! left out:
//!
//! - a switch comes in behind the ones before it: `lab switch 2 in` brings switch 1 in first;
//! - a switch goes out with the ones behind it: `lab switch 1 out` with switch 2 in takes switch 2
//!   out too, so the client goes back into the box's LAN port, both switches are off, and client 2,
//!   if it runs, has its cable in nothing until a switch is in again;
//! - client 2 is never cabled into the box, which has two ports: `lab client 2 in` brings switch 1
//!   in first when no switch is in.

use std::fs;

use super::{
    DESKTOP2, Lab, PORTS, SHUTDOWN,
    cables::{self, Layout},
    client, namespace, open_window, say,
    switch::{self, Switch},
};

/// What a command asks of the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    SwitchIn(u8),
    SwitchOut(u8),
    Client2In,
    Client2Out,
    Chain,
}

/// `lab switch <n> in|out|reset`.
pub fn switch(lab: &Lab, switch: &Switch, action: &str) -> Result<(), String> {
    match action {
        "in" => change(lab, Change::SwitchIn(switch.number)),
        "out" => change(lab, Change::SwitchOut(switch.number)),
        "reset" => reset(lab, switch),
        _ => unreachable!("the command line is checked"),
    }
}

/// `lab client 2 in|out`.
pub fn client2(lab: &Lab, plug: bool) -> Result<(), String> {
    change(lab, if plug { Change::Client2In } else { Change::Client2Out })
}

/// `lab chain`: both switches and both clients in.
pub fn chain(lab: &Lab) -> Result<(), String> {
    change(lab, Change::Chain)
}

/// The chain a command asks for, from the one there is.
fn target(now: Layout, change: Change) -> Layout {
    match change {
        Change::SwitchIn(n) => Layout { switches: now.switches.max(n), ..now },
        Change::SwitchOut(n) => Layout { switches: now.switches.min(n - 1), ..now },
        Change::Client2In => Layout { switches: now.switches.max(1), client2: true, ..now },
        Change::Client2Out => Layout { client2: false, ..now },
        Change::Chain => Layout { switches: 2, client2: true, ..now },
    }
}

/// The chain as it is: the box's LAN port (the one the ISP isn't on), the switches whose uplinks
/// are cabled in, and whether client 2 runs.
fn now(lab: &Lab, inside: u32) -> Result<Layout, String> {
    let isp = cables::bridge_of(inside, namespace::ISP_CABLE)?;
    let lan = PORTS.into_iter().find(|&port| port != isp).expect("two ports");
    let switches = if cables::master(inside, switch::UPLINK2)?.is_some() {
        2
    } else if cables::master(inside, switch::UPLINK)?.is_some() {
        1
    } else {
        0
    };
    Ok(Layout { lan, switches, client2: client::running(lab) })
}

fn change(lab: &Lab, change: Change) -> Result<(), String> {
    let inside = lab.inside().ok_or("the lab isn't up; `cargo xtask lab up` starts it")?;
    let from = now(lab, inside)?;
    let to = target(from, change);
    for line in why(from, to, change) {
        say(&line);
    }
    if from.client2 && !to.client2 {
        say("shutting client 2 down");
        client::stop(lab, SHUTDOWN);
        say("client 2 is shut down; its disk stays as it was left");
    }
    let mut fresh = Vec::new();
    let mut booted = Vec::new();
    for switch in [&switch::ONE, &switch::TWO] {
        if to.switches >= switch.number && !switch::running(lab, switch) {
            switch::start(lab, switch, inside)?;
            fresh.extend(switch.taps());
            booted.push(switch);
        }
    }
    let client2_booted = to.client2 && !client::running(lab);
    if client2_booted {
        client::start(lab, inside)?;
        fresh.push(client::TWO.name.to_string());
    }
    cables::recable(lab, inside, &to.places(), &fresh)?;
    for switch in [&switch::TWO, &switch::ONE] {
        if to.switches < switch.number && switch::stop(lab, switch) {
            say(&format!(
                "{} is off; `cargo xtask lab switch {} in` boots it with its settings as it left them",
                switch.what(),
                switch.number
            ));
        }
    }
    for line in describe(to) {
        say(&line);
    }
    if to.switches >= 1 && cables::pulled(lab).contains(&to.lan) {
        say(&format!("port {0}'s cable is still pulled; `cargo xtask lab cable {0} up` plugs it in", to.lan));
    }
    for switch in booted {
        say(&switch.console(lab));
    }
    if client2_booted {
        match open_window(lab, &DESKTOP2) {
            Ok(()) => say("client 2's window is open; closing it leaves client 2 running"),
            Err(e) => say(&format!("client 2's window didn't open ({e}); `cargo xtask lab desktop 2` opens it")),
        }
    }
    Ok(())
}

/// What a command does beyond what it names, before it does it.
fn why(from: Layout, to: Layout, change: Change) -> Vec<String> {
    let mut lines = Vec::new();
    match change {
        Change::SwitchIn(2) if from.switches == 0 => {
            lines.push("switch 1 comes in first: switch 2 goes behind it".into())
        }
        Change::SwitchOut(n) if from.switches < n => lines.push(format!("switch {n} isn't in")),
        Change::SwitchOut(1) if from.switches == 2 => {
            lines.push("switch 2 is behind switch 1, so it goes out too".into());
        }
        Change::Client2In if from.switches == 0 => {
            lines.push("switch 1 comes in first: client 2 goes behind a switch, as the box has no port for it".into());
        }
        Change::Client2Out if !from.client2 => lines.push("client 2 isn't in".into()),
        _ => {}
    }
    if from.client2 && to.client2 && from.switches > 0 && to.switches == 0 {
        lines.push("client 2's cable comes out with the switches; it runs on".into());
    }
    lines
}

/// What is cabled behind the box's LAN port, a line each.
fn describe(layout: Layout) -> Vec<String> {
    let mut lines = Vec::new();
    if layout.switches == 0 {
        lines.push(format!("the client's cable is in the box's port {}", layout.lan));
    } else {
        lines.push(format!(
            "switch 1 is in: its lan4 in the box's port {}, and the client's cable in its lan1",
            layout.lan
        ));
    }
    if layout.switches >= 2 {
        lines.push("switch 2 is in: its lan4 in switch 1's lan2".into());
    }
    if layout.client2 {
        lines.push(match layout.switches {
            0 => "client 2's cable is in nothing; `cargo xtask lab client 2 in` cables it in behind switch 1".into(),
            1 => "client 2's cable is in switch 1's lan3".into(),
            _ => "client 2's cable is in switch 2's lan1".into(),
        });
    }
    lines
}

/// `lab switch <n> reset`: the switch at its first boot again, as after a factory reset: its layer
/// starts again from the image. A switch that runs is switched off for it and on again, its cables
/// as they were: what is cabled to it sees its carrier drop while it is off.
fn reset(lab: &Lab, switch: &Switch) -> Result<(), String> {
    let Some(inside) = lab.inside().filter(|_| switch::running(lab, switch)) else {
        fs::create_dir_all(&lab.state).map_err(|e| format!("{}: {e}", lab.state.display()))?;
        switch::wipe(lab, switch);
        say(&format!(
            "{}'s disk is as new: `cargo xtask lab switch {} in` boots it at its first boot",
            switch.what(),
            switch.number
        ));
        return Ok(());
    };
    let taps = switch.taps();
    let around = cables::neighbours(inside, &taps)?;
    cables::unplug(lab, &around)?;
    say(&format!("switching {} off", switch.what()));
    switch::stop(lab, switch);
    switch::wipe(lab, switch);
    switch::start(lab, switch, inside)?;
    cables::settle(lab, inside, &[taps, around].concat())?;
    say(&format!("{} is at its first boot again", switch.what()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BARE: Layout = Layout { lan: 2, switches: 0, client2: false };

    #[test]
    fn switch_2_brings_switch_1_in_first() {
        assert_eq!(target(BARE, Change::SwitchIn(2)), Layout { switches: 2, ..BARE });
        assert_eq!(target(BARE, Change::SwitchIn(1)), Layout { switches: 1, ..BARE });
        let both = Layout { switches: 2, ..BARE };
        assert_eq!(target(both, Change::SwitchIn(1)), both, "switch 1 in leaves switch 2 in");
    }

    #[test]
    fn a_switch_goes_out_with_the_ones_behind_it() {
        let both = Layout { switches: 2, client2: true, ..BARE };
        assert_eq!(target(both, Change::SwitchOut(2)), Layout { switches: 1, ..both });
        assert_eq!(target(both, Change::SwitchOut(1)), Layout { switches: 0, ..both }, "client 2 runs on");
        let one = Layout { switches: 1, ..BARE };
        assert_eq!(target(one, Change::SwitchOut(2)), one);
    }

    #[test]
    fn client_2_comes_in_behind_a_switch() {
        assert_eq!(target(BARE, Change::Client2In), Layout { switches: 1, client2: true, ..BARE });
        let both = Layout { switches: 2, ..BARE };
        assert_eq!(target(both, Change::Client2In), Layout { client2: true, ..both });
        assert_eq!(target(Layout { client2: true, ..both }, Change::Client2Out), both);
    }

    #[test]
    fn the_chain_is_everything_in_and_keeps_the_isp_where_it_is() {
        let moved = Layout { lan: 1, ..BARE };
        assert_eq!(target(moved, Change::Chain), Layout { lan: 1, switches: 2, client2: true });
    }

    #[test]
    fn it_says_what_goes_with_what_was_named() {
        let both = Layout { switches: 2, client2: true, ..BARE };
        let out = target(both, Change::SwitchOut(1));
        let said = why(both, out, Change::SwitchOut(1)).join("\n");
        assert!(said.contains("switch 2 is behind switch 1, so it goes out too"));
        assert!(said.contains("client 2's cable comes out"));
        assert!(describe(out).join("\n").contains("client 2's cable is in nothing"));
        assert!(
            why(BARE, target(BARE, Change::Client2In), Change::Client2In)[0].starts_with("switch 1 comes in first")
        );
        assert_eq!(
            describe(both),
            [
                "switch 1 is in: its lan4 in the box's port 2, and the client's cable in its lan1",
                "switch 2 is in: its lan4 in switch 1's lan2",
                "client 2's cable is in switch 2's lan1",
            ]
        );
    }
}
