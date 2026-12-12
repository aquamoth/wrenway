//! Development only: the admin password kept readable, for an owner who forgets it in the hands-on
//! lab, and a channel on the box itself that fetches it or resets it (ADR 0008).
//!
//! The core keeps the admin password only as a hash ([`crate::credentials`]). A core that is told to
//! keep it readable also keeps it as it is, in [`FILE`] beside the store: a debug image's, whose
//! read-only `/usr`, checked by verity, carries [`MARKER`], or one started with
//! `--keep-admin-password` in development. The shipped image carries no marker, and its core's unit,
//! in that same `/usr`, passes no such flag, so its core never keeps it.
//!
//! - **The copy** is written each time the admin password is saved, changed or reset, in a
//!   directory only the core's user can enter (and root), the file readable by that user alone. A
//!   factory reset erases it with the store ([`crate::factory_reset::Files`]). A rollback or a
//!   restore may bring back an older password: the copy is then no longer the admin password, which
//!   a fetch checks against the hash before it answers.
//! - **The channel** is a Unix socket, [`SOCKET`], in that same directory, so only the core's user
//!   and root reach it: on the debug image, root on its console or over SSH. It takes one line,
//!   [`Request`], and answers one, [`Answer`]. `wrenway-core debug-admin-password` asks it, and
//!   `cargo xtask lab password` runs that on the lab's box.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

/// The file in a debug image's `/usr` that tells the core to keep the admin password readable.
pub const MARKER: &str = "/usr/lib/wrenway/debug/keep-admin-password";

/// The directory beside the store that holds the copy and the channel.
pub const DIR: &str = "debug";
/// The copy of the admin password, beside the store.
pub const FILE: &str = "debug/admin-password";
/// The channel, beside the store.
pub const SOCKET: &str = "debug/admin-password.sock";

/// What a client asks on the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// The admin password, as it was kept.
    Fetch,
    /// A new random admin password, set as the owner would change it, and answered.
    Reset,
}

impl Request {
    fn as_str(self) -> &'static str {
        match self {
            Request::Fetch => "fetch",
            Request::Reset => "reset",
        }
    }

    fn parse(line: &str) -> Option<Request> {
        [Request::Fetch, Request::Reset].into_iter().find(|request| request.as_str() == line.trim_end())
    }
}

/// What the channel answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The admin password.
    Password(String),
    /// Nothing kept is the admin password now: it was saved before the core kept it, or a rollback
    /// or a restore brought back another. A reset sets one that is.
    NotKept(String),
    /// It can't be done: why.
    Refused(String),
}

impl Answer {
    /// The answer as one line on the channel.
    fn line(&self) -> String {
        let (word, text) = match self {
            Answer::Password(password) => ("password", password),
            Answer::NotKept(why) => ("not-kept", why),
            Answer::Refused(why) => ("refused", why),
        };
        format!("{word} {}\n", text.replace('\n', " "))
    }

    fn parse(line: &str) -> Answer {
        let line = line.trim_end_matches(['\r', '\n']);
        match line.split_once(' ') {
            Some(("password", password)) => Answer::Password(password.to_owned()),
            Some(("not-kept", why)) => Answer::NotKept(why.to_owned()),
            Some(("refused", why)) => Answer::Refused(why.to_owned()),
            _ => Answer::Refused(format!("the core answered what isn't an answer: {:?}", line)),
        }
    }
}

/// Where the core keeps the admin password readable: the directory beside its store.
#[derive(Debug, Clone)]
pub struct KeptPassword {
    store_dir: PathBuf,
}

impl KeptPassword {
    /// The copy kept beside the store `store`.
    pub fn beside(store: &Path) -> Self {
        let dir = store.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
        KeptPassword { store_dir: dir.to_path_buf() }
    }

    /// The file the copy is in.
    pub fn file(&self) -> PathBuf {
        self.store_dir.join(FILE)
    }

    /// The channel's socket.
    pub fn socket(&self) -> PathBuf {
        self.store_dir.join(SOCKET)
    }

    /// Makes the directory, which only the core's user enters.
    pub fn make_dir(&self) -> io::Result<PathBuf> {
        let dir = self.store_dir.join(DIR);
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(dir)
    }

    /// Keeps `password`, in place of the one kept before: written beside the file and renamed over
    /// it, so a power cut leaves one or the other whole.
    pub fn keep(&self, password: &str) -> io::Result<()> {
        let dir = self.make_dir()?;
        let new = dir.join("admin-password.new");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&new)?;
        file.write_all(password.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&new, self.file())
    }

    /// The password kept, if there is one.
    pub fn read(&self) -> io::Result<Option<String>> {
        match std::fs::read_to_string(self.file()) {
            Ok(password) => Ok(Some(password)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Serves the channel for `engine` until the core stops: each connection asks one [`Request`] and
/// gets one [`Answer`]. A socket left by a core that stopped is replaced.
#[cfg(unix)]
pub async fn serve(engine: std::sync::Arc<crate::engine::Engine>, kept: KeptPassword) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    kept.make_dir()?;
    let socket = kept.socket();
    match std::fs::remove_file(&socket) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = tokio::net::UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(answer(engine.clone(), stream));
    }
}

/// How long a client has to send its request.
#[cfg(unix)]
const ASK_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(unix)]
async fn answer(engine: std::sync::Arc<crate::engine::Engine>, stream: tokio::net::UnixStream) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    let mut reader = tokio::io::BufReader::new(read.take(64));
    let asked = tokio::time::timeout(ASK_WITHIN, reader.read_line(&mut line)).await;
    let answer = match (asked, Request::parse(&line)) {
        (Ok(Ok(_)), Some(request)) => engine.kept_password(request).await,
        _ => Answer::Refused("ask `fetch` or `reset`, on one line".into()),
    };
    let _ = write.write_all(answer.line().as_bytes()).await;
}

/// Asks the channel of the core whose store is `store`, as `wrenway-core debug-admin-password` does,
/// waiting at most `within` for the answer.
#[cfg(unix)]
pub fn ask(store: &Path, request: Request, within: std::time::Duration) -> Answer {
    use std::io::{BufRead, BufReader};
    let socket = KeptPassword::beside(store).socket();
    if !socket.exists() {
        return Answer::Refused(
            "This core keeps no admin password: only a debug image's does, or one started with --keep-admin-password."
                .into(),
        );
    }
    let asked = || -> io::Result<String> {
        let mut stream = std::os::unix::net::UnixStream::connect(&socket)?;
        stream.set_read_timeout(Some(within))?;
        stream.set_write_timeout(Some(within))?;
        writeln!(stream, "{}", request.as_str())?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line)?;
        Ok(line)
    };
    match asked() {
        Ok(line) => Answer::parse(&line),
        Err(e) => Answer::Refused(format!("The core didn't answer on {}: {e}", socket.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_answer_reads_back_as_itself_on_one_line() {
        for answer in [
            Answer::Password("harbor-violet-quartz-meadow-208".into()),
            Answer::NotKept("Reset it.".into()),
            Answer::Refused("No admin password is saved yet.".into()),
        ] {
            let line = answer.line();
            assert_eq!(line.matches('\n').count(), 1, "{line:?}");
            assert_eq!(Answer::parse(&line), answer);
        }
        assert!(matches!(Answer::parse("hello\n"), Answer::Refused(_)));
        assert!(matches!(Answer::parse(""), Answer::Refused(_)));
    }

    #[test]
    fn a_request_is_one_of_two_words() {
        assert_eq!(Request::parse("fetch\n"), Some(Request::Fetch));
        assert_eq!(Request::parse("reset\n"), Some(Request::Reset));
        assert_eq!(Request::parse("reset everything\n"), None);
        assert_eq!(Request::parse(""), None);
    }

    #[test]
    fn the_copy_is_beside_the_store_and_only_its_user_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let kept = KeptPassword::beside(&dir.path().join("store.sqlite"));
        assert_eq!(kept.read().unwrap(), None);

        kept.keep("harbor-violet-quartz-meadow-208").unwrap();
        kept.keep("otter-maple-canyon-ember-417").unwrap();

        assert_eq!(kept.file(), dir.path().join("debug").join("admin-password"));
        assert_eq!(kept.read().unwrap().as_deref(), Some("otter-maple-canyon-ember-417"), "the newest");
        assert_eq!(std::fs::read_dir(dir.path().join("debug")).unwrap().count(), 1, "nothing left beside it");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&kept.file()), 0o600);
            assert_eq!(mode(&dir.path().join("debug")), 0o700);
        }
    }

    /// The marker is in the debug profile's `/usr` and nowhere in what the shipped image is built
    /// from, so only a debug image carries it.
    #[test]
    fn only_the_debug_profile_carries_the_marker() {
        let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image");
        let at = |tree: &str| image.join(tree).join(MARKER.trim_start_matches('/'));

        assert!(
            at("mkosi.profiles/debug/mkosi.extra").is_file(),
            "{}",
            at("mkosi.profiles/debug/mkosi.extra").display()
        );
        for shipped in ["image.extra", "mkosi.extra"] {
            assert!(!at(shipped).exists(), "{}", at(shipped).display());
        }
    }
}
