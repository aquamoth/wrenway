//! Once per run, before the first test: the prerequisites, the HAL's build, the container's
//! image, and the containers a killed run left behind. A missing prerequisite fails every test and
//! says how to fix it: a skip would let a HAL change pass untested.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

use crate::{image::Recipe, plugin_files::Programs, podman::podman, testbed::Os};

/// What every test of this run uses.
#[derive(Debug)]
pub struct Prepared {
    /// The container image, by its tag.
    pub image: String,
    /// The OpenWrt box's image, by its tag; empty when this run's boxes are Debian's.
    pub openwrt_box: String,
    /// The lab's OpenWrt switch's image, by its tag (#209).
    pub openwrt: String,
    /// OpenWrt's router build's image, as an access point runs it, by its tag (#316).
    pub openwrt_router: String,
    /// The lab's OpenWrt switch's image with its forwarding-table reader installed, by its tag (#214).
    pub openwrt_reader: String,
    /// The HAL's program, built for this run.
    pub hal: PathBuf,
    /// The HAL's mDNS responder, built with it.
    pub mdns: PathBuf,
    /// The HAL's program for the plugins, built with it.
    pub unpacker: PathBuf,
    /// The plugins' own programs.
    pub plugins: Programs,
    /// `test-results/behaviour/`: where a failing test leaves its evidence.
    pub results: PathBuf,
    /// How many containers may run at once (see [`containers_at_once`]).
    pub containers: usize,
    /// While something else that runs meanwhile holds inotify instances of its own: how many may
    /// run at once once it is done.
    pub reserve: Option<Reserve>,
}

/// Inotify instances left for something else that runs meanwhile, such as the e2e tests' browsers
/// when `cargo xtask test --full` runs both suites at once: `WRENWAY_BEHAVIOUR_INOTIFY_RESERVE`
/// instances, while the file `WRENWAY_BEHAVIOUR_RESERVE_WHILE` names is there.
#[derive(Debug)]
pub struct Reserve {
    /// The file that is there while the other holds its instances.
    pub while_there: PathBuf,
    /// How many containers may run at once once it is gone.
    pub containers: usize,
}

/// The inotify instances one container takes at most on the host user's limit: `conmon` holds 1,
/// systemd (with its ask-password path units masked) holds 3, `dbus-daemon` holds 1, and
/// `journalctl -f` holds 1 (6 steady-state), leaving headroom for transient watches and OpenWrt
/// switch containers.
pub(crate) const INOTIFY_PER_CONTAINER: usize = 8;

/// Reads the host's `fs.inotify.max_user_instances` and counts instances held by our UID now.
pub(crate) fn inotify_budget() -> (usize, usize) {
    let max = std::fs::read_to_string("/proc/sys/fs/inotify/max_user_instances")
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(128);
    // Each process of the user's own that holds inotify instances, as far as /proc shows them.
    let in_use = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|process| std::fs::read_dir(process.path().join("fd")).ok())
        .flat_map(|fds| fds.flatten())
        .filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|to| to.as_os_str() == "anon_inode:inotify"))
        .count();
    (max, in_use)
}

/// How many containers may run at once, when the user may hold `max` inotify instances and holds
/// `in_use` now, on a computer with `cpus` CPUs. Every container's systemd counts against the
/// user's own limit (`fs.inotify.max_user_instances`, often 128), and a container that can't get
/// one stops at boot. A raised limit allows dozens, more than the computer runs well: never more
/// than one per CPU.
pub fn containers_at_once(max: usize, in_use: usize, cpus: usize) -> usize {
    (max.saturating_sub(in_use) / INOTIFY_PER_CONTAINER).min(cpus).max(1)
}

/// The computer's CPUs, as far as this process may use them.
fn cpus() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// The label on every container of the suite: the process id of the run that started it.
pub const RUN_LABEL: &str = "wrenway.behaviour.run";

/// The trixie release's glibc. The HAL is built on the host, so the host's may be no newer.
const TRIXIE_GLIBC: (u32, u32) = (2, 41);

/// What the HAL is built for when the box is OpenWrt, whose C library is musl. Its C parts are
/// compiled with `musl-gcc`, or whatever `CC_x86_64_unknown_linux_musl` names.
const OPENWRT_TARGET: &str = "x86_64-unknown-linux-musl";

/// Runs the preflight once per run, and gives every test what it made. Panics, saying why and how
/// to fix it, when it failed.
pub fn prepared() -> &'static Prepared {
    static PREPARED: OnceLock<Result<Prepared, String>> = OnceLock::new();
    match PREPARED.get_or_init(prepare) {
        Ok(prepared) => prepared,
        Err(why) => panic!("the behaviour suite can't run: {why}"),
    }
}

/// The repository's root.
pub fn root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.canonicalize().unwrap_or(root)
}

fn prepare() -> Result<Prepared, String> {
    let root = root();
    prerequisites()?;
    remove_left_behind();
    // Before the builds, which take a while: what runs meanwhile, such as the e2e tests, waits for
    // the count (`WRENWAY_BEHAVIOUR_COUNTED`), so its own instances aren't counted as well as left to it.
    let (containers, reserve) = container_limits();
    if let Some(counted) = std::env::var_os("WRENWAY_BEHAVIOUR_COUNTED") {
        std::fs::write(&counted, "").map_err(|e| format!("{}: {e}", Path::new(&counted).display()))?;
    }
    let [hal, mdns, unpacker] = build_hal(&root)?;
    let plugins = build_plugins(&root)?;
    let recipe = Recipe::read(&root)?;
    let image = recipe.tag();
    recipe.build(&image)?;
    log_versions(&image, &recipe.packages);
    let openwrt_box = match Os::of_this_run() {
        Os::Debian => String::new(),
        Os::OpenWrt => crate::image::openwrt_box(&root)?,
    };
    let openwrt = crate::image::openwrt(&root, "switch")?;
    let openwrt_router = crate::image::openwrt(&root, "router")?;
    let openwrt_reader = crate::image::openwrt(&root, "switch-reader")?;

    let results = root.join("test-results/behaviour");
    let _ = std::fs::remove_dir_all(&results);
    std::fs::create_dir_all(&results).map_err(|e| format!("{}: {e}", results.display()))?;
    Ok(Prepared {
        image,
        openwrt_box,
        openwrt,
        openwrt_router,
        openwrt_reader,
        hal,
        mdns,
        unpacker,
        plugins,
        results,
        containers,
        reserve,
    })
}

/// How many containers may run at once on this host now, and once a reserve is given back,
/// written to the run's output.
fn container_limits() -> (usize, Option<Reserve>) {
    let (max, in_use) = inotify_budget();
    let cpus = cpus();
    let mut out = std::io::stderr().lock();
    let reserved = std::env::var("WRENWAY_BEHAVIOUR_INOTIFY_RESERVE").ok().and_then(|n| n.parse::<usize>().ok());
    let while_there = std::env::var_os("WRENWAY_BEHAVIOUR_RESERVE_WHILE").map(PathBuf::from);
    if let (Some(reserved), Some(while_there)) = (reserved, while_there) {
        let containers = containers_at_once(max, in_use + reserved, cpus);
        let after = containers_at_once(max, in_use, cpus);
        let _ = writeln!(
            out,
            "behaviour: {containers} containers at a time ({in_use} of {max} inotify instances in use, {cpus} CPUs, {reserved} left to others while {} is there), {after} once it is gone",
            while_there.display()
        );
        return (containers, Some(Reserve { while_there, containers: after }));
    }
    let containers = containers_at_once(max, in_use, cpus);
    let _ = writeln!(
        out,
        "behaviour: {containers} containers at a time ({in_use} of {max} inotify instances in use, {cpus} CPUs)"
    );
    (containers, None)
}

/// Rootless podman, with `newuidmap`, a subordinate ID range and cgroup v2 delegated to the user.
fn prerequisites() -> Result<(), String> {
    const INSTALL: &str = "install podman and uidmap once (on Debian and Ubuntu: sudo apt install podman uidmap)";
    if crate::podman::command().arg("--version").stdout(Stdio::null()).status().is_err() {
        return Err(format!("podman isn't installed: {INSTALL}"));
    }
    for tool in ["newuidmap", "newgidmap"] {
        if !on_path(tool) {
            return Err(format!("{tool} isn't installed, which rootless podman needs: {INSTALL}"));
        }
    }
    let user = output("id", &["-un"])?;
    let uid = output("id", &["-u"])?;
    for file in ["/etc/subuid", "/etc/subgid"] {
        let ranges = std::fs::read_to_string(file).unwrap_or_default();
        let has = ranges.lines().any(|l| matches!(l.split(':').next(), Some(who) if who == user || who == uid));
        if !has {
            return Err(format!(
                "{user} has no range in {file}, which rootless podman maps the container's users to: \
                 sudo usermod --add-subuids 100000-165535 --add-subgids 100000-165535 {user}, \
                 then podman system migrate"
            ));
        }
    }
    let info: serde_json::Value = serde_json::from_str(&podman(&["info", "--format", "json"])?)
        .map_err(|e| format!("podman info said something that isn't JSON: {e}"))?;
    if info["host"]["security"]["rootless"] != true {
        return Err("podman runs as root here: run the suite as your own user, never with sudo".into());
    }
    if info["host"]["cgroupVersion"] != "v2" {
        return Err("the host doesn't run cgroup v2, which systemd in a rootless container needs: \
                    boot with systemd.unified_cgroup_hierarchy=1"
            .into());
    }
    let delegated = info["host"]["cgroupControllers"].as_array().cloned().unwrap_or_default();
    for controller in ["memory", "pids"] {
        if !delegated.iter().any(|c| c == controller) {
            return Err(format!(
                "systemd doesn't delegate the {controller} cgroup controller to your user: \
                 sudo mkdir -p /etc/systemd/system/user@.service.d && \
                 printf '[Service]\\nDelegate=cpu cpuset io memory pids\\n' | \
                 sudo tee /etc/systemd/system/user@.service.d/delegate.conf, then log out and in again"
            ));
        }
    }
    let glibc = output("getconf", &["GNU_LIBC_VERSION"]).unwrap_or_default();
    if let Some(version) = glibc_version(&glibc)
        && version > TRIXIE_GLIBC
    {
        return Err(format!(
            "this host's {glibc} is newer than trixie's glibc {}.{}, and the HAL is built on the host: \
             it wouldn't start in the container. Run the suite on a host with glibc {}.{} or older",
            TRIXIE_GLIBC.0, TRIXIE_GLIBC.1, TRIXIE_GLIBC.0, TRIXIE_GLIBC.1
        ));
    }
    Ok(())
}

/// The containers of runs that are gone (killed, or kept for a look), and their socket
/// directories. Those of a run still going, such as another checkout's, are left alone.
fn remove_left_behind() {
    let format = format!("{{{{.Names}}}} {{{{index .Labels \"{RUN_LABEL}\"}}}}");
    let Ok(listed) = podman(&["ps", "--all", "--filter", &format!("label={RUN_LABEL}"), "--format", &format]) else {
        return;
    };
    for line in listed.lines() {
        let Some((name, pid)) = line.split_once(' ') else { continue };
        if !Path::new("/proc").join(pid).exists() {
            let _ = podman(&["rm", "--force", "--time", "0", name]);
            crate::testbed::remove_sockets(name);
        }
    }
}

/// Builds the HAL's programs for this run, the HAL, its mDNS responder and its program for the
/// plugins, and gives their paths.
fn build_hal(root: &Path) -> Result<[PathBuf; 3], String> {
    let programs = ["wrenway-debian-hal", "wrenway-mdns", "wrenway-plugins"];
    match Os::of_this_run() {
        Os::Debian => build(root, &["-p", "wrenway-debian-hal"], programs),
        Os::OpenWrt => build(root, &["-p", "wrenway-debian-hal", "--target", OPENWRT_TARGET], programs),
    }
}

/// Builds the plugins' programs, static as every plugin's is: a plugin's root folder has no libraries.
fn build_plugins(root: &Path) -> Result<Programs, String> {
    let target = format!("{}-unknown-linux-musl", std::env::consts::ARCH);
    let std = output("rustc", &["--print", "target-libdir", "--target", &target]).unwrap_or_default();
    if !Path::new(&std).is_dir() {
        return Err(format!(
            "Rust can't build the plugins the suite installs, which are static: add the target once, \
             rustup target add {target}"
        ));
    }
    let args = ["-p", "wrenway-plugin-example", "-p", "wrenway-plugin-probe", "--target", &target];
    let [example, probe] = build(root, &args, ["wrenway-plugin-example", "wrenway-plugin-probe"])?;
    Ok(Programs { example, probe })
}

/// Builds `programs` with `cargo build ARGS`, and gives their paths.
fn build<const N: usize>(root: &Path, args: &[&str], programs: [&str; N]) -> Result<[PathBuf; N], String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    // Strip per-package env vars inherited from `cargo test -p wrenway-behaviour` so child `cargo`
    // builds keep the same build-script fingerprints as top-level `cargo` commands.
    for (key, _) in std::env::vars_os() {
        let key_str = key.to_string_lossy();
        if key_str.starts_with("CARGO_MANIFEST_")
            || key_str.starts_with("CARGO_PKG_")
            || matches!(
                key_str.as_ref(),
                "CARGO_BIN_NAME" | "CARGO_CRATE_NAME" | "CARGO_PRIMARY_PACKAGE" | "CARGO_TARGET_TMPDIR"
            )
        {
            cmd.env_remove(&key);
        }
    }
    let out = cmd
        .arg("build")
        .args(args)
        .args(programs.iter().flat_map(|program| ["--bin", program]))
        .args(["--message-format", "json-render-diagnostics"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("can't run cargo: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo build {} failed", args.join(" ")));
    }
    let built: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    let program = |name: &str| {
        built
            .iter()
            .find(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == name)
            .and_then(|m| m["executable"].as_str().map(PathBuf::from))
            .ok_or_else(|| format!("cargo built no {name} program"))
    };
    let paths = programs.into_iter().map(program).collect::<Result<Vec<_>, _>>()?;
    Ok(paths.try_into().expect("a path for each program"))
}

/// Writes the versions of the shipped packages in the image, and the host's kernel, straight to
/// the run's output (not captured by the test harness), so the suite's log has them.
fn log_versions(image: &str, packages: &[String]) {
    let mut args = vec!["run", "--rm", "--network", "none", image, "dpkg-query", "-W", "-f", "${Package} ${Version}\n"];
    args.extend(packages.iter().map(String::as_str));
    let versions = podman(&args).unwrap_or_else(|e| format!("(can't list them: {e})\n"));
    let kernel = output("uname", &["-r"]).unwrap_or_default();
    let mut log = format!("behaviour: image {image}, on the host's kernel {kernel}, with these packages:\n");
    for line in versions.lines() {
        log.push_str(&format!("behaviour:   {line}\n"));
    }
    let _ = std::io::stderr().lock().write_all(log.as_bytes());
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(tool).exists()))
}

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).output().map_err(|e| format!("can't run {program}: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `glibc 2.39` as `(2, 39)`.
fn glibc_version(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.strip_prefix("glibc ")?.split_once('.')?;
    let minor = minor.split(|c: char| !c.is_ascii_digit()).next()?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glibcs_version_reads_as_major_and_minor() {
        assert_eq!(glibc_version("glibc 2.39"), Some((2, 39)));
        assert_eq!(glibc_version("glibc 2.41.9000"), Some((2, 41)));
        assert_eq!(glibc_version(""), None);
        assert!(glibc_version("glibc 2.42").unwrap() > TRIXIE_GLIBC);
    }

    #[test]
    fn containers_run_at_once_as_far_as_the_free_inotify_instances_and_the_cpus_go_and_one_always_does() {
        assert_eq!(containers_at_once(128, 68, 32), 7);
        assert_eq!(containers_at_once(512, 68, 32), 32);
        assert_eq!(containers_at_once(8192, 68, 1024), 1015);
        assert_eq!(containers_at_once(128, 128, 32), 1);
        assert_eq!(containers_at_once(128, 200, 32), 1);
        assert_eq!(containers_at_once(512, 68, 0), 1);
    }
}
