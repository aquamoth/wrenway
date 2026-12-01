//! Once per run, before the first test: the prerequisites, the HAL's build, the container's
//! image, and the containers a killed run left behind. A missing prerequisite fails every test and
//! says how to fix it: a skip would let a HAL change pass untested.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

use crate::{image::Recipe, podman::podman};

/// What every test of this run uses.
#[derive(Debug)]
pub struct Prepared {
    /// The container image, by its tag.
    pub image: String,
    /// The HAL's program, built for this run.
    pub hal: PathBuf,
    /// `test-results/behaviour/`: where a failing test leaves its evidence.
    pub results: PathBuf,
}

/// The label on every container of the suite: the process id of the run that started it.
pub const RUN_LABEL: &str = "wrenway.behaviour.run";

/// The trixie release's glibc. The HAL is built on the host, so the host's may be no newer.
const TRIXIE_GLIBC: (u32, u32) = (2, 41);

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
    let hal = build_hal(&root)?;
    let recipe = Recipe::read(&root)?;
    let image = recipe.tag();
    recipe.build(&image)?;
    log_versions(&image, &recipe.packages);

    let results = root.join("test-results/behaviour");
    let _ = std::fs::remove_dir_all(&results);
    std::fs::create_dir_all(&results).map_err(|e| format!("{}: {e}", results.display()))?;
    Ok(Prepared { image, hal, results })
}

/// Rootless podman, with `newuidmap`, a subordinate ID range and cgroup v2 delegated to the user.
fn prerequisites() -> Result<(), String> {
    const INSTALL: &str = "install podman and uidmap once (on Debian and Ubuntu: sudo apt install podman uidmap)";
    if Command::new("podman").arg("--version").stdout(Stdio::null()).status().is_err() {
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
        let has = ranges.lines().any(|l| l.split(':').next().is_some_and(|who| who == user || who == uid));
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
            let _ = std::fs::remove_dir_all(crate::testbed::socket_dir(name));
        }
    }
}

/// Builds the HAL's program for this run, and gives its path.
fn build_hal(root: &Path) -> Result<PathBuf, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["build", "-p", "wrenway-debian-hal", "--bin", "wrenway-debian-hal"])
        .args(["--message-format", "json-render-diagnostics"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("can't run cargo: {e}"))?;
    if !out.status.success() {
        return Err("building the HAL failed (cargo build -p wrenway-debian-hal)".into());
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == "wrenway-debian-hal")
        .and_then(|m| m["executable"].as_str().map(PathBuf::from))
        .ok_or_else(|| "cargo built no wrenway-debian-hal program".into())
}

/// Writes the versions of the shipped packages in the image, and the host's kernel, straight to
/// the run's output (not captured by the test harness), so the suite's log has them.
fn log_versions(image: &str, packages: &[String]) {
    let mut args =
        vec!["run", "--rm", "--network", "none", image, "dpkg-query", "-W", "-f", "${Package} ${Version}\\n"];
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
}
