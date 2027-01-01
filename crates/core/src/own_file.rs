//! What the SQLite files the core keeps beside the store have in common ([`crate::usage`],
//! [`crate::sites`], [`crate::floor_plans`]): their migrations, and setting one that can't be read aside, or
//! deleting it.
//! The core works without any of them.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, Error, ErrorCode};

/// What a file that couldn't be read has after its name once it is set aside.
pub const UNREADABLE: &str = ".unreadable";

/// What SQLite keeps beside a database file.
const BESIDE: [&str; 3] = ["-wal", "-shm", "-journal"];

/// The names of everything kept of the file `name`: it, one set aside, and what SQLite keeps beside
/// each. A factory reset erases them.
pub(crate) fn names(name: &str) -> impl Iterator<Item = String> {
    [name.to_string(), format!("{name}{UNREADABLE}")]
        .into_iter()
        .flat_map(|name| std::iter::once(name.clone()).chain(BESIDE.map(|suffix| format!("{name}{suffix}"))))
}

/// Why a file a newer core wrote isn't opened: how many migrations it has had.
#[derive(Debug)]
struct Newer(usize);

impl std::fmt::Display for Newer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a newer core wrote it ({} migrations)", self.0)
    }
}

impl std::error::Error for Newer {}

/// Whether `error` says that a newer core wrote the file.
pub(crate) fn newer(error: &Error) -> bool {
    matches!(error, Error::ToSqlConversionFailure(why) if why.is::<Newer>())
}

/// Whether `error` says that what the file holds can't be read, so that no later try helps: it is
/// damaged, or no database. Not a full disk, nor anything else that may pass.
pub(crate) fn damaged(error: &Error) -> bool {
    match error.sqlite_error_code() {
        Some(code) => matches!(code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase),
        None => matches!(
            error,
            Error::FromSqlConversionFailure(..) | Error::IntegralValueOutOfRange(..) | Error::InvalidColumnType(..)
        ),
    }
}

/// `db` with each of `migrations` it hasn't had, in order: `PRAGMA user_version` says how many it has had.
pub(crate) fn migrated(mut db: Connection, migrations: &[&str]) -> rusqlite::Result<Connection> {
    let applied: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let applied = usize::try_from(applied).unwrap_or(usize::MAX);
    if applied > migrations.len() {
        return Err(Error::ToSqlConversionFailure(Box::new(Newer(applied))));
    }
    for (i, migration) in migrations.iter().enumerate().skip(applied) {
        let tx = db.transaction()?;
        tx.execute_batch(migration)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(db)
}

/// Writes the database at `path` into the file `to`, which isn't there yet, as it is at this moment: SQLite
/// reads it whole while the core goes on writing it.
pub(crate) fn copy(path: &Path, to: &Path) -> std::io::Result<()> {
    let copied = Connection::open(path)
        .and_then(|db| db.execute("VACUUM INTO ?1", [to.to_string_lossy()]))
        .and_then(|_| Connection::open(to)?.pragma_update_and_check(None, "journal_mode", "DELETE", |_| Ok(())));
    copied.map_err(|e| match e.sqlite_error_code() {
        Some(ErrorCode::DiskFull) => std::io::Error::new(std::io::ErrorKind::StorageFull, e),
        _ => std::io::Error::other(format!("{}: {e}", path.display())),
    })
}

/// Deletes what SQLite keeps beside the database at `path`, which another is to replace.
pub(crate) fn sidecars_away(path: &Path) -> std::io::Result<()> {
    for suffix in BESIDE {
        match std::fs::remove_file(with(path, suffix)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Renames the file at `path`, which holds `what`, and what SQLite keeps beside it, to its name and
/// [`UNREADABLE`], replacing an earlier one, since `why`.
pub(crate) fn set_aside(path: &Path, what: &str, why: &Error) -> Result<(), String> {
    let aside = with(path, UNREADABLE);
    for suffix in std::iter::once("").chain(BESIDE) {
        let (from, to) = (with(path, suffix), with(&aside, suffix));
        let _ = std::fs::remove_file(&to);
        if let Err(e) = std::fs::rename(&from, &to)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("{} can't be read ({why}) nor set aside: {e}", from.display()));
        }
    }
    tracing::warn!("{what} can't be read, so the file is set aside as {} and starts over: {why}", aside.display());
    Ok(())
}

/// Deletes the file at `path`, which holds `what`, and what SQLite keeps beside it, since `why`: for what
/// must not lie about where nobody can erase it.
pub(crate) fn discard(path: &Path, what: &str, why: &Error) -> Result<(), String> {
    for file in std::iter::once("").chain(BESIDE).map(|suffix| with(path, suffix)) {
        if let Err(e) = std::fs::remove_file(&file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("{} can't be read ({why}) nor deleted: {e}", file.display()));
        }
    }
    tracing::warn!("{what} can't be read, so {} is deleted and starts over: {why}", path.display());
    Ok(())
}

/// `path` with `suffix` after its name.
fn with(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
