//! PROTOTYPE. `wrenway-core`: the core with a tiny command prompt instead of a REST API.
//!
//!   wrenway-core                 talk to whatever HAL serves $XDG_RUNTIME_DIR/wrenway-proto/hal/hal.sock
//!   wrenway-core --hal mock      use the in-process mock HAL instead (add --mock-schedules to
//!                                make the mock take the schedules feature over)
//!   --fresh                      wipe the PROTOTYPE store first
//!   --confirm-secs N             confirm window (default 90)
//!
//! Type `help` at the prompt. Commands can be piped in; `wait N` lets time pass.

use std::{io::IsTerminal, sync::Arc, time::Duration};

use futures::StreamExt;
use hal_mock::Mock;
use jiff::{Timestamp, ToSpan, Zoned};
use tailscale_bundle::TailscaleState;
use tokio::io::{AsyncBufReadExt, BufReader};
use wrenway_core::*;
use wrenway_hal::{Block, Hal, InternetOff, Schedule};
use wrenway_hal_varlink::{VarlinkHal, base_dir, hal_dir, hal_socket};

const HELP: &str = "\
status                          the running revision, the HAL, groups, schedules
history                         every revision
allow <group> <other>           let <group> reach <other>            (normal change)
deny <group> <other>            stop <group> reaching <other>        (normal change)
management <group> on|off       management access for <group>        (RISKY: confirm window)
network <group> <vlan> <subnet> add or change a group's network      (RISKY)
off <group> [minutes]           internet off, until resumed or for N minutes
on <group>                      internet back on (removes a person's 'off')
schedule-now <group> <minutes>  add a schedule whose block runs from now for N minutes
schedule <name> <group> <days> <HH:MM> <HH:MM>   e.g. schedule nights tablets mon,tue 21:00 07:00
confirm                         confirm the pending revision
rollback <revision>             roll back to an earlier revision      (RISKY)
counters                        read traffic counters from the HAL
speedtest                       run the fake speed test; progress streams back
tailscale on|off|status         the Tailscale bundle (needs its HAL plugin running)
wait <seconds>                  let time pass (for piped scripts)
quit";

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let val = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();

    let store_path = base_dir().join("PROTOTYPE-wipe-me-store.json");
    if has("--fresh") {
        let _ = std::fs::remove_file(&store_path);
    }
    let cfg = Config {
        tz_name: std::env::var("WRENWAY_TZ").unwrap_or("America/New_York".into()),
        confirm_window: Duration::from_secs(val("--confirm-secs").and_then(|v| v.parse().ok()).unwrap_or(90)),
        store_path: Some(store_path),
        hal_dir: hal_dir(),
        requirements: requirements(),
    };
    let hal: Arc<dyn Hal> = if val("--hal").as_deref() == Some("mock") {
        let mut m = Mock::new().verbose();
        if has("--mock-schedules") {
            m = m.taking_over_schedules();
        }
        println!("core: HAL = in-process mock");
        Arc::new(m)
    } else {
        println!("core: HAL = whatever serves {}", hal_socket().display());
        Arc::new(VarlinkHal::new(hal_socket()))
    };
    println!("core: schedules are evaluated in {}", cfg.tz_name);
    let core = Arc::new(Core::new(hal, cfg));

    // Boot: wait for a HAL, refuse one that is too old, then converge from the running revision.
    let mut waiting = false;
    loop {
        match core.connect().await {
            Ok(info) => {
                println!("core: connected to {} ({}); every area converged", info.product, info.interfaces.join(", "));
                break;
            }
            Err(CoreError::Refused(r)) => {
                println!("core: REFUSED: {r}");
                std::process::exit(2);
            }
            Err(e) => {
                if !waiting {
                    println!("core: waiting for a HAL ({e})");
                    waiting = true;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
    tokio::spawn(core.clone().supervise());
    let ticker = core.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            ticker.tick_at(Timestamp::now()).await;
        }
    });

    let piped = !std::io::stdin().is_terminal();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    println!("core: ready. Type `help`.");
    while let Ok(Some(line)) = lines.next_line().await {
        let line = line.trim().to_string();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if piped {
            println!("\n> {line}");
        }
        let w: Vec<&str> = line.split_whitespace().collect();
        if w[0] == "quit" {
            break;
        }
        if let Err(e) = run(&core, &w).await {
            println!("core: {e}");
        }
    }
}

async fn run(core: &Arc<Core>, w: &[&str]) -> Result<(), CoreError> {
    let who = "owner (cli)";
    let arg = |i: usize| w.get(i).map(|s| s.to_string()).ok_or(CoreError::Invalid("missing argument; try `help`".into()));
    match w[0] {
        "help" => println!("{HELP}"),
        "status" => print!("{}", core.status().await),
        "history" => print!("{}", core.history().await),
        "allow" | "deny" => {
            let (g, other, allow) = (arg(1)?, arg(2)?, w[0] == "allow");
            core.apply(who, &line(w), false, |s| {
                let gr = s.group_mut(&g)?;
                gr.may_reach.retain(|x| x != &other);
                if allow {
                    gr.may_reach.push(other.clone());
                }
                Ok(())
            })
            .await?;
        }
        "management" => {
            let (g, on) = (arg(1)?, arg(2)? == "on");
            core.apply(who, &line(w), true, |s| {
                s.group_mut(&g)?.management = on;
                Ok(())
            })
            .await?;
        }
        "network" => {
            let (g, vlan, subnet) = (arg(1)?, arg(2)?, arg(3)?);
            let vlan: u16 = vlan.parse().map_err(|_| CoreError::Invalid("vlan is a number".into()))?;
            core.apply(who, &line(w), true, |s| {
                match s.group_mut(&g) {
                    Ok(gr) => {
                        gr.vlan = vlan;
                        gr.subnet = subnet.clone();
                    }
                    Err(_) => s.groups.push(Group {
                        name: g.clone(),
                        vlan,
                        subnet: subnet.clone(),
                        may_reach: vec![],
                        management: false,
                        filtering: false,
                    }),
                }
                Ok(())
            })
            .await?;
        }
        "off" => {
            let g = arg(1)?;
            let until = w.get(2).and_then(|m| m.parse::<i64>().ok()).map(|m| Timestamp::now() + m.minutes());
            core.apply(who, &line(w), false, |s| {
                s.group_mut(&g)?;
                s.internet_off.retain(|e| e.group != g);
                s.internet_off.push(InternetOff { group: g.clone(), until, why: "set by a person".into() });
                Ok(())
            })
            .await?;
        }
        "on" => {
            let g = arg(1)?;
            core.apply(who, &line(w), false, |s| {
                s.internet_off.retain(|e| e.group != g);
                Ok(())
            })
            .await?;
        }
        "schedule-now" => {
            let (g, mins) = (arg(1)?, arg(2)?.parse::<i64>().unwrap_or(2));
            let now = Zoned::now().with_time_zone(core.time_zone().clone());
            let end = now.checked_add(mins.minutes()).unwrap();
            let block = Block {
                days: vec![day_name(now.weekday()).into()],
                start: now.strftime("%H:%M").to_string(),
                end: end.strftime("%H:%M").to_string(),
            };
            add_schedule(core, w, "Demo", g, block).await?;
        }
        "schedule" => {
            let block = Block { days: arg(3)?.split(',').map(String::from).collect(), start: arg(4)?, end: arg(5)? };
            add_schedule(core, w, &arg(1)?, arg(2)?, block).await?;
        }
        "confirm" => {
            core.confirm().await?;
        }
        "rollback" => {
            let to = arg(1)?.parse().map_err(|_| CoreError::Invalid("a revision number".into()))?;
            core.rollback(who, to).await?;
        }
        "counters" => {
            let c = core.hal().counters().read().await?;
            for g in c.groups {
                println!("  {:<10} rx {:>10} B  tx {:>10} B", g.group, g.rx_bytes, g.tx_bytes);
            }
        }
        "speedtest" => {
            println!("core: started job speed-test");
            let mut s = core.hal().wan().speed_test();
            while let Some(p) = s.next().await {
                match p {
                    Ok(p) => println!(
                        "⇢ job speed-test to web UI: {}%{}{}",
                        p.percent,
                        p.down_mbps.map(|d| format!(", down {d} Mbit/s")).unwrap_or_default(),
                        p.up_mbps.map(|u| format!(", up {u} Mbit/s")).unwrap_or_default()
                    ),
                    Err(e) => println!("⇢ job speed-test failed: {e}"),
                }
            }
        }
        "tailscale" => match arg(1)?.as_str() {
            "status" => println!("  {}", core.plugin_status().await?),
            on_off => {
                let enabled = on_off == "on";
                core.apply(who, &line(w), false, |s| {
                    s.tailscale =
                        Some(TailscaleState { enabled, advertise_groups: vec!["trusted".into()], exit_node: false });
                    Ok(())
                })
                .await?;
            }
        },
        "wait" => tokio::time::sleep(Duration::from_secs(arg(1)?.parse().unwrap_or(1))).await,
        other => println!("core: unknown command {other:?}; try `help`"),
    }
    Ok(())
}

async fn add_schedule(core: &Arc<Core>, w: &[&str], name: &str, g: String, block: Block) -> Result<(), CoreError> {
    let name = name.to_string();
    core.apply("owner (cli)", &line(w), false, |s| {
        s.group_mut(&g)?;
        s.schedules.retain(|x| x.name != name);
        s.schedules.push(Schedule { name: name.clone(), groups: vec![g.clone()], blocks: vec![block], active: true });
        Ok(())
    })
    .await?;
    Ok(())
}

fn line(w: &[&str]) -> String {
    w.join(" ")
}
