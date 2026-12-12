//! `lab deploy`: new router code onto the running debug box, without an image build. It builds the
//! core, the HAL and the web UI as `cargo xtask image` does (the same Debian 13 container and
//! target directory, so the programs are the image's), copies them into the client through its
//! guest agent, and the client hands them to the box over SSH with the lab's key, as `ssh
//! router.local` in its terminal does. On the box, `wrenway-deployed apply` (the debug profile's,
//! `image/mkosi.profiles/debug/`) keeps them in `/var/lib/wrenway-deployed`, binds them over the
//! image's own, and restarts the HAL and the core on them; on any step that fails it puts back what
//! the box ran. The box's state, the switches and the clients stay as they are.
//!
//! A shipped image has no SSH and no `wrenway-deployed`, so it never runs deployed code; `lab
//! deploy` refuses it before building. `lab reset` and a new image drop what was deployed.

use std::{
    fs,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{Lab, agent::Agent, agent::Exited, say, signal};
use crate::image;

/// Where the deploy is put in the client, on its way to the box.
const IN_CLIENT: &str = "/tmp/wrenway-deploy.tar.gz";

/// The box's own part, in the debug image.
const ON_BOX: &str = "/usr/libexec/wrenway-debug/wrenway-deployed";

/// How long each step may take. A first build of the programs, with no build to start from, takes
/// minutes; one after a change, seconds.
const BUILD_PROGRAMS: Duration = Duration::from_secs(20 * 60);
const BUILD_WEB_UI: Duration = Duration::from_secs(5 * 60);
const PACK: Duration = Duration::from_secs(2 * 60);
const APPLY: Duration = Duration::from_secs(6 * 60);
const CHECK: Duration = Duration::from_secs(60);

pub fn deploy(lab: &Lab) -> Result<(), String> {
    let began = Instant::now();
    if lab.running().is_none() {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    }
    match fs::read_to_string(lab.run.join("profile")).unwrap_or_default().as_str() {
        super::DEBUG => {}
        super::SHIPPED => {
            return Err(
                "the box runs the shipped image, which takes no deployed code; `cargo xtask lab down`, then `cargo xtask lab up`, boots the debug one".into(),
            );
        }
        _ => return Err("can't tell which image the box runs; `cargo xtask lab down` first".into()),
    }
    let agent_socket = lab.socket("client.agent");
    Agent::connect(&agent_socket).map_err(|e| format!("the client's guest agent doesn't answer ({e})"))?;

    say("building the core and the HAL in the image's Debian 13 container");
    let cache = image::cache_dir()?;
    within("the build of the programs", &mut image::programs_build(&lab.root, &cache)?, BUILD_PROGRAMS)?;
    say("building the web UI");
    for mut command in image::web_ui_build(&lab.root) {
        within("the build of the web UI", &mut command, BUILD_WEB_UI)?;
    }
    let deploy = pack(lab)?;
    let built = began.elapsed();

    let bytes = fs::read(&deploy).map_err(|e| format!("{}: {e}", deploy.display()))?;
    say(&format!("copying them into the client ({} MB)", bytes.len() >> 20));
    let mut agent = Agent::connect(&agent_socket).map_err(|e| format!("the client's guest agent: {e}"))?;
    agent.write_file(IN_CLIENT, &bytes).map_err(|e| format!("copying into the client: {e}"))?;
    let copied = began.elapsed();

    say("the client hands them to the box, which restarts the HAL and the core on them");
    let ran = agent.exec(&apply_script(), APPLY).map_err(|e| format!("the deploy on the box: {e}"))?;
    if ran.code != Some(255) {
        for line in ran.out.lines().chain(ran.err.lines()) {
            say(&format!("the box: {line}"));
        }
    }
    applied(&ran)?;
    let restarted = began.elapsed();

    let ran = agent.exec(&check_script(), CHECK).map_err(|e| format!("the check from the client: {e}"))?;
    if ran.code != Some(0) {
        return Err("the core runs on the box, but doesn't answer the client at https://router.local/".into());
    }
    let answered = began.elapsed();
    say(&format!(
        "the core answers the client at https://router.local/, {} after `lab deploy` began (building {}, copying {}, restarting {}, the client's check {})",
        seconds(answered),
        seconds(built),
        seconds(copied - built),
        seconds(restarted - copied),
        seconds(answered - restarted),
    ));
    Ok(())
}

/// The programs and the web UI, as one gzipped tar: `libexec/<program>` and `web/`. Gives its file.
fn pack(lab: &Lab) -> Result<std::path::PathBuf, String> {
    let staging = lab.root.join("target/lab-deploy");
    image::remove(&staging)?;
    let libexec = staging.join("libexec");
    fs::create_dir_all(&libexec).map_err(|e| format!("{}: {e}", libexec.display()))?;
    for program in image::PROGRAMS {
        let from = image::programs_dir(&lab.root).join(program);
        fs::copy(&from, libexec.join(program)).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    image::copy_dir(&lab.root.join("web/dist"), &staging.join("web"))?;
    let tar = lab.root.join("target/lab-deploy.tar.gz");
    within(
        "packing the deploy",
        Command::new("tar")
            .args(["--create", "--gzip", "--owner=0", "--group=0", "--numeric-owner", "--file"])
            .arg(&tar)
            .arg("--directory")
            .arg(&staging)
            .args(["libexec", "web"]),
        PACK,
    )?;
    Ok(tar)
}

/// What the client runs: SSH to the box as the household member, whose account has the lab's key,
/// with the deploy on its input.
fn apply_script() -> String {
    format!(
        "runuser -u user -- ssh -o BatchMode=yes -o ConnectTimeout=10 router.local {ON_BOX} apply < {IN_CLIENT}
status=$?
rm -f {IN_CLIENT}
exit $status"
    )
}

/// What the client runs once the box is done: whether the core answers it, within 30 seconds.
fn check_script() -> String {
    "until=$(($(date +%s) + 30))
while [ \"$(date +%s)\" -lt \"$until\" ]; do
    code=$(curl --silent --insecure --output /dev/null --write-out '%{http_code}' --max-time 3 https://router.local/api/v1/system/recovery)
    [ \"$code\" != 000 ] && exit 0
    sleep 0.5
done
exit 1"
        .into()
}

/// Whether the box took the deploy, from how SSH in the client ended.
fn applied(ran: &Exited) -> Result<(), String> {
    match ran.code {
        Some(0) => Ok(()),
        Some(255) => Err(format!("the client can't SSH to the box at router.local: {}", ran.err.trim())),
        Some(127) => Err(format!(
            "the box has no {ON_BOX}, which images from before `lab deploy` lack; `cargo xtask image --debug`, then `cargo xtask lab reset`, boots one that has it"
        )),
        Some(_) => Err("the deploy failed on the box (it says why above)".into()),
        None => Err("SSH in the client was stopped by a signal".into()),
    }
}

/// Runs a command with its output on the terminal, and stops it if it runs longer than `limit`.
fn within(what: &str, command: &mut Command, limit: Duration) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command.stdin(Stdio::null()).spawn().map_err(|e| format!("can't run {program}: {e}"))?;
    let since = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("{program}: {e}"))? {
            return if status.success() { Ok(()) } else { Err(format!("{what} failed ({status})")) };
        }
        if since.elapsed() > limit {
            signal(child.id(), rustix::process::Signal::TERM);
            let stopping = Instant::now();
            while child.try_wait().ok().flatten().is_none() && stopping.elapsed() < Duration::from_secs(10) {
                thread::sleep(Duration::from_millis(200));
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{what} took longer than {}; stopped it", seconds(limit)));
        }
        thread::sleep(Duration::from_millis(200));
    }
}

/// A duration as a person reads it: "48 s", or "1 min 5 s" from a minute.
fn seconds(duration: Duration) -> String {
    let whole = duration.as_secs_f64().round() as u64;
    match whole {
        0..60 => format!("{whole} s"),
        _ if whole.is_multiple_of(60) => format!("{} min", whole / 60),
        _ => format!("{} min {} s", whole / 60, whole % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(code: Option<i32>, err: &str) -> Exited {
        Exited { code, out: String::new(), err: err.into() }
    }

    #[test]
    fn a_deploy_the_box_took_is_applied() {
        assert_eq!(applied(&ended(Some(0), "")), Ok(()));
    }

    #[test]
    fn ssh_that_couldnt_connect_says_what_it_said() {
        let refused = applied(&ended(Some(255), "ssh: connect to host router.local port 22: Connection refused\n"));

        assert_eq!(
            refused,
            Err("the client can't SSH to the box at router.local: ssh: connect to host router.local port 22: Connection refused".into())
        );
    }

    #[test]
    fn a_box_without_the_deploy_script_needs_a_new_debug_image() {
        let missing = applied(&ended(Some(127), "")).unwrap_err();

        assert!(missing.contains("cargo xtask image --debug"), "{missing}");
        assert!(missing.contains("cargo xtask lab reset"), "{missing}");
    }

    #[test]
    fn a_deploy_the_box_put_back_is_a_failure() {
        assert!(applied(&ended(Some(1), "")).is_err());
        assert!(applied(&ended(None, "")).is_err());
    }

    #[test]
    fn the_client_hands_the_deploy_to_the_box_and_removes_it() {
        let script = apply_script();

        assert!(
            script.starts_with(
                "runuser -u user -- ssh -o BatchMode=yes -o ConnectTimeout=10 router.local /usr/libexec/wrenway-debug/wrenway-deployed apply < /tmp/wrenway-deploy.tar.gz\n"
            ),
            "{script}"
        );
        assert!(script.contains("rm -f /tmp/wrenway-deploy.tar.gz"));
        assert!(script.ends_with("exit $status"));
    }

    #[test]
    fn durations_read_in_seconds_then_minutes() {
        assert_eq!(seconds(Duration::from_millis(400)), "0 s");
        assert_eq!(seconds(Duration::from_millis(47_600)), "48 s");
        assert_eq!(seconds(Duration::from_secs(60)), "1 min");
        assert_eq!(seconds(Duration::from_secs(65)), "1 min 5 s");
        assert_eq!(seconds(BUILD_PROGRAMS), "20 min");
    }

    #[test]
    fn a_command_past_its_limit_is_stopped() {
        let since = Instant::now();

        let late = within("sleeping", Command::new("sleep").arg("30"), Duration::from_millis(300));

        assert_eq!(late, Err("sleeping took longer than 0 s; stopped it".into()));
        assert!(since.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_command_that_fails_says_so() {
        assert_eq!(
            within("failing", &mut Command::new("false"), Duration::from_secs(5)),
            Err("failing failed (exit status: 1)".into())
        );
        assert_eq!(within("succeeding", &mut Command::new("true"), Duration::from_secs(5)), Ok(()));
    }
}
