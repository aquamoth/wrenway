//! `lab deploy`: new router code onto the running debug box, without an image build. It builds the
//! core, the HAL and the web UI as `cargo xtask image` does (the same Debian 13 container and
//! target directory, so the programs are the image's), copies them into the client through its
//! guest agent, and the client hands them to the box over SSH with the lab's key, as `ssh
//! router.local` in its terminal does. On the box, `wrenway-deployed apply` (the debug profile's,
//! `image/mkosi.profiles/debug/`) keeps them in `/var/lib/wrenway-deployed`, binds them over the
//! image's own, and restarts the HAL and the core on them; on any step that fails it puts back what
//! the box ran. The box's state, the switches and the clients stay as they are.
//!
//! The plugins `cargo xtask plugin` left in `target/plugins/` go along, if there are any, and the box then
//! takes its plugins from there, and not from the project's releases.
//!
//! For the Raspberry Pi box it builds the programs for arm64, as `cargo xtask image --pi` does, and
//! gives the box's own steps longer, since it runs under emulation.
//!
//! A shipped image has no SSH and no `wrenway-deployed`, so it never runs deployed code; `lab
//! deploy` refuses it before building. `lab reset` and a new image drop what was deployed.
//!
//! `board deploy` (`board.rs`) builds and packs the deploy here too ([`build`]), and hands it to a
//! board on the physical lab over SSH from the dev host.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use wrenway_plugin_file::{EXTENSION, INDEX_FILE, Platform};

use super::{Lab, agent::Agent, agent::Exited, say, signal};
use crate::{image, plugin};

/// Where the deploy is put in the client, on its way to the box.
const IN_CLIENT: &str = "/tmp/wrenway-deploy.tar.gz";

/// The box's own part, in the debug image.
pub(crate) const ON_BOX: &str = "/usr/libexec/wrenway-debug/wrenway-deployed";

/// How long each step may take. A first build of the programs, with no build to start from, takes
/// minutes; one after a change, seconds.
const BUILD_PROGRAMS: Duration = Duration::from_secs(20 * 60);
const BUILD_WEB_UI: Duration = Duration::from_secs(5 * 60);
const PACK: Duration = Duration::from_secs(2 * 60);
pub(crate) const APPLY: Duration = Duration::from_secs(6 * 60);
pub(crate) const CHECK: Duration = Duration::from_secs(60);

/// The time limits that wait on the box, which the Raspberry Pi box, under emulation, needs longer.
#[derive(Debug, PartialEq, Eq)]
struct Limits {
    /// How many times as long each of the box's own steps may take (`wrenway-deployed apply`), and
    /// the client's check.
    patience: u32,
    /// The box's whole part, from the client's SSH.
    apply: Duration,
    /// The client's check, run through its guest agent.
    check: Duration,
}

impl Limits {
    fn of(pi: bool) -> Limits {
        let patience = if pi { PI_PATIENCE } else { 1 };
        Limits { patience, apply: APPLY * patience, check: CHECK * patience }
    }
}

/// How many times as long the Raspberry Pi box's steps may take as the x86 box's. Measured on it: the
/// restart takes about 15 s, and the client's check about as long, against limits of 30 and 60 s a
/// step; on a busy computer the emulated box slows down several times over.
const PI_PATIENCE: u32 = 5;

pub fn deploy(lab: &Lab) -> Result<(), String> {
    let began = Instant::now();
    if lab.running().is_none() {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    }
    let the_box = super::running_box(lab).ok_or("can't tell which image the box runs; `cargo xtask lab down` first")?;
    if !the_box.debug() {
        return Err(format!(
            "the box runs the shipped image, which takes no deployed code; `cargo xtask lab down`, then `cargo xtask lab up{}`, boots the debug one",
            if the_box.pi { " --pi" } else { "" }
        ));
    }
    let limits = Limits::of(the_box.pi);
    let agent_socket = lab.socket("client.agent");
    Agent::connect(&agent_socket).map_err(|e| format!("the client's guest agent doesn't answer ({e})"))?;

    let deploy = build(&lab.root, the_box.pi)?;
    let built = began.elapsed();

    let bytes = fs::read(&deploy).map_err(|e| format!("{}: {e}", deploy.display()))?;
    say(&format!("copying them into the client ({} MB)", bytes.len() >> 20));
    let mut agent = Agent::connect(&agent_socket).map_err(|e| format!("the client's guest agent: {e}"))?;
    agent.write_file(IN_CLIENT, &bytes).map_err(|e| format!("copying into the client: {e}"))?;
    let copied = began.elapsed();

    say("the client hands them to the box, which restarts the HAL and the core on them");
    let ran =
        agent.exec(&apply_script(limits.patience), limits.apply).map_err(|e| format!("the deploy on the box: {e}"))?;
    if ran.code != Some(255) {
        for line in ran.out.lines().chain(ran.err.lines()) {
            say(&format!("the box: {line}"));
        }
    }
    applied(&ran)?;
    let restarted = began.elapsed();

    let ran = agent
        .exec(&check_script(limits.patience), limits.check)
        .map_err(|e| format!("the check from the client: {e}"))?;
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

/// Builds the core, the HAL and the web UI as the image does, for arm64 (`cargo xtask image --pi`)
/// or for the first platform, and packs them, with the plugins in `target/plugins/`, as one deploy: a gzipped
/// tar of `libexec/<program>`, `web/` and `plugins/`, which `wrenway-deployed apply` takes. Gives its file.
pub(crate) fn build(root: &Path, arm64: bool) -> Result<PathBuf, String> {
    let cache = image::cache_dir()?;
    let (mut build, programs) = if arm64 {
        say("building the core and the HAL for arm64 in the image's Debian 13 container");
        (image::programs_build_arm64(root, &cache)?, image::programs_dir_arm64(root))
    } else {
        say("building the core and the HAL in the image's Debian 13 container");
        (image::programs_build(root, &cache)?, image::programs_dir(root))
    };
    within("the build of the programs", &mut build, BUILD_PROGRAMS)?;
    say("building the web UI");
    for mut command in image::web_ui_build(root) {
        within("the build of the web UI", &mut command, BUILD_WEB_UI)?;
    }
    pack(root, &programs, arm64)
}

/// The programs, the web UI and the plugins, as one gzipped tar: `libexec/<program>`, `web/` and, when
/// there are plugins, `plugins/`. Gives its file.
fn pack(root: &Path, programs: &Path, arm64: bool) -> Result<PathBuf, String> {
    let staging = root.join("target/lab-deploy");
    image::remove(&staging)?;
    let libexec = staging.join("libexec");
    fs::create_dir_all(&libexec).map_err(|e| format!("{}: {e}", libexec.display()))?;
    for program in image::PROGRAMS {
        let from = programs.join(program);
        fs::copy(&from, libexec.join(program)).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    image::copy_dir(&root.join("web/dist"), &staging.join("web"))?;
    crate::notices::add_to(root, &staging.join("web"), crate::notices::target(arm64))?;
    let mut parts = vec!["libexec", "web"];
    let platform = if arm64 { Platform::Arm64 } else { Platform::X86_64 };
    if plugins(&plugin::folder(root), platform, &staging.join("plugins"))? {
        parts.push("plugins");
    }
    let tar = root.join("target/lab-deploy.tar.gz");
    within(
        "packing the deploy",
        Command::new("tar")
            .args(["--create", "--gzip", "--owner=0", "--group=0", "--numeric-owner", "--file"])
            .arg(&tar)
            .arg("--directory")
            .arg(&staging)
            .args(parts),
        PACK,
    )?;
    Ok(tar)
}

/// Copies the plugins `cargo xtask plugin` left in `from` to `to`: the index, and the files for the box's
/// `platform`. Gives whether there are any.
fn plugins(from: &Path, platform: Platform, to: &Path) -> Result<bool, String> {
    let index = from.join(INDEX_FILE);
    if !index.exists() {
        say("no plugins in target/plugins/: the box takes them from the project's releases");
        return Ok(false);
    }
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let copy = |name: &str| fs::copy(from.join(name), to.join(name)).map_err(|e| format!("{name}: {e}"));
    copy(INDEX_FILE)?;
    let mut files = Vec::new();
    for entry in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let name = entry.map_err(|e| e.to_string())?.file_name().to_string_lossy().into_owned();
        if name.ends_with(&format!("-{platform}.{EXTENSION}")) {
            copy(&name)?;
            files.push(name);
        }
    }
    if files.is_empty() {
        return Err(format!("target/plugins/ has no plugin for {platform}; `cargo xtask plugin` packs for both"));
    }
    files.sort();
    say(&format!("with the plugins of target/plugins/, which the box takes them from: {}", files.join(", ")));
    Ok(true)
}

/// What the client runs: SSH to the box as the household member, whose account has the lab's key,
/// with the deploy on its input. `patience` is how many times as long the box's own steps may take
/// as on a box with KVM: 1 there, and the debug image's `wrenway-deployed` takes no more.
fn apply_script(patience: u32) -> String {
    let patience = if patience > 1 { format!(" {patience}") } else { String::new() };
    format!(
        "runuser -u user -- ssh -o BatchMode=yes -o ConnectTimeout=10 router.local {ON_BOX} apply{patience} < {IN_CLIENT}
status=$?
rm -f {IN_CLIENT}
exit $status"
    )
}

/// What the client runs once the box is done: whether the core answers it, within 30 seconds, times
/// `patience`.
fn check_script(patience: u32) -> String {
    let within = 30 * patience;
    format!(
        "until=$(($(date +%s) + {within}))
while [ \"$(date +%s)\" -lt \"$until\" ]; do
    code=$(curl --silent --insecure --output /dev/null --write-out '%{{http_code}}' --max-time 3 https://router.local/api/v1/system/recovery)
    [ \"$code\" != 000 ] && exit 0
    sleep 0.5
done
exit 1"
    )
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
pub(crate) fn within(what: &str, command: &mut Command, limit: Duration) -> Result<(), String> {
    let status = limited(what, command.stdin(Stdio::null()), limit)?;
    if status.success() { Ok(()) } else { Err(format!("{what} failed ({status})")) }
}

/// Runs a command as it is set up, and stops it if it runs longer than `limit`: gives how it ended.
pub(crate) fn limited(what: &str, command: &mut Command, limit: Duration) -> Result<ExitStatus, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command.spawn().map_err(|e| format!("can't run {program}: {e}"))?;
    let since = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("{program}: {e}"))? {
            return Ok(status);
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
pub(crate) fn seconds(duration: Duration) -> String {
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
        let script = apply_script(1);

        assert!(
            script.starts_with(
                "runuser -u user -- ssh -o BatchMode=yes -o ConnectTimeout=10 router.local /usr/libexec/wrenway-debug/wrenway-deployed apply < /tmp/wrenway-deploy.tar.gz\n"
            ),
            "{script}"
        );
        assert!(
            apply_script(5).contains(" router.local /usr/libexec/wrenway-debug/wrenway-deployed apply 5 < "),
            "the Pi box's steps get longer"
        );
        assert!(script.contains("rm -f /tmp/wrenway-deploy.tar.gz"));
        assert!(script.ends_with("exit $status"));
    }

    #[test]
    fn the_pi_box_gets_longer_than_the_x86_box_for_what_waits_on_it() {
        assert_eq!(Limits::of(false), Limits { patience: 1, apply: APPLY, check: CHECK });
        let pi = Limits::of(true);
        assert_eq!((pi.patience, pi.apply, pi.check), (PI_PATIENCE, APPLY * PI_PATIENCE, CHECK * PI_PATIENCE));
        assert!(check_script(1).starts_with("until=$(($(date +%s) + 30))\n"), "{}", check_script(1));
        assert!(check_script(PI_PATIENCE).starts_with("until=$(($(date +%s) + 150))\n"));
    }

    #[test]
    fn the_index_and_the_boxs_own_plugin_files_go_along() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        assert_eq!(plugins(&from, Platform::Arm64, &to), Ok(false), "none were packed");
        assert!(!to.exists());

        fs::create_dir(&from).unwrap();
        for name in ["index.tar", "words-1.0.0-x86-64.wrenway-plugin"] {
            fs::write(from.join(name), name).unwrap();
        }
        assert!(plugins(&from, Platform::Arm64, &to).is_err(), "none for the box");
        fs::write(from.join("words-1.0.0-arm64.wrenway-plugin"), "").unwrap();
        assert_eq!(plugins(&from, Platform::Arm64, &to), Ok(true));
        let mut names: Vec<_> = fs::read_dir(&to).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["index.tar", "words-1.0.0-arm64.wrenway-plugin"]);
    }

    /// The debug image's core runs as the shipped one's, but for where it takes its plugins from.
    #[test]
    fn the_debug_images_core_has_the_shipped_ones_command_line() {
        let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("../image");
        let command = |unit: &str| {
            let text = fs::read_to_string(image.join(unit)).unwrap().replace("\\\n", " ");
            let last = text.lines().rfind(|line| line.starts_with("ExecStart=")).unwrap();
            last.split_whitespace().map(String::from).collect::<Vec<_>>()
        };
        let mut shipped = command("image.extra/usr/lib/systemd/system/wrenway-core.service");
        shipped.push("$WRENWAY_PLUGINS_FROM".into());
        let debug = "mkosi.profiles/debug/mkosi.extra/usr/lib/systemd/system/wrenway-core.service.d/wrenway-debug.conf";
        assert_eq!(command(debug), shipped);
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
