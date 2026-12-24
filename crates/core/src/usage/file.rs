//! The usage's own SQLite file, `traffic.sqlite` beside the store (ADR 0018), or the same in memory.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use super::{
    room::{self, MONTH, WEEK, YEAR},
    slots::{DAY, HOUR, Slot, Speed},
};
use crate::resources::Amount;

/// The file's name, beside the store.
pub const FILE: &str = "traffic.sqlite";
/// What one that couldn't be read is renamed to.
pub const UNREADABLE: &str = "traffic.sqlite.unreadable";
/// What SQLite keeps beside a database file.
const BESIDE: [&str; 3] = ["-wal", "-shm", "-journal"];

/// The schema, one migration per file, applied in order, as the store's
/// ([`crate::store::SCHEMA_VERSION`]): `PRAGMA user_version` says how many the file has had.
const MIGRATIONS: &[&str] = &[include_str!("migrations/0001_usage.sql")];

/// Something counted: what a series of slots is of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Counted {
    /// Everything that went to and came from the internet.
    Home,
    /// What an access group's devices did.
    Group(String),
    /// What a hardware address did while it was in an access group.
    Address { address: String, group: String },
    /// What a port of the appliance carried.
    Port(u32),
}

impl Counted {
    /// Its columns: the group, the hardware address and the port.
    fn columns(&self) -> (&str, &str, u32) {
        match self {
            Counted::Home => ("", "", 0),
            Counted::Group(group) => (group, "", 0),
            Counted::Address { address, group } => (group, address, 0),
            Counted::Port(port) => ("", "", *port),
        }
    }

    fn from_columns(group: String, address: String, port: u32) -> Counted {
        match (group.is_empty(), address.is_empty(), port) {
            (true, true, 0) => Counted::Home,
            (true, true, port) => Counted::Port(port),
            (false, true, _) => Counted::Group(group),
            _ => Counted::Address { address, group },
        }
    }
}

/// When the HAL's counters were read: its clock, and how long ago the box booted then, both in
/// milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub now: i64,
    pub since_boot: i64,
}

impl Clock {
    /// When the box booted, by this clock.
    pub(super) fn booted(&self) -> i64 {
        self.now - self.since_boot
    }
}

/// How far apart two stretches of counting may lie and still be one, in milliseconds: a week.
const APART: i64 = 7 * DAY * 1000;

/// How long a box may run on a clock that isn't set, in milliseconds: a day.
const SHORT: i64 = DAY * 1000;

/// A stretch of time the counting went on in, by the HAL's clock, in milliseconds since 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) from: i64,
    pub(super) until: i64,
}

impl Span {
    /// Whether `next`, counted later, goes on from it. One that lies before it was counted by a clock
    /// that is behind. A short one long before `next` was counted by a clock that wasn't set yet, as at a
    /// box's first start; a longer one is real, however long the box was off after it.
    pub(super) fn goes_on_in(&self, next: &Span) -> bool {
        let real = next.from - self.until <= APART || self.until - self.from > SHORT;
        next.until >= self.from && real
    }

    /// Both as one when `next` goes on from it, otherwise the one that had the right clock: the later.
    pub(super) fn join(self, next: Span) -> Span {
        if self.goes_on_in(&next) {
            return Span { from: self.from.min(next.from), until: self.until.max(next.until) };
        }
        if next.until < self.from { self } else { next }
    }
}

/// The latest reading of the counters, and since when they were counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Last {
    pub(super) clock: Clock,
    /// Which boot of the box it was in.
    pub(super) boot: String,
    /// How long after that boot the counting began, in milliseconds.
    pub(super) began: i64,
    /// When it went on before that boot.
    pub(super) earlier: Option<Span>,
}

/// What a file holds besides its slots.
#[derive(Debug, Default)]
pub(super) struct Kept {
    pub(super) series: BTreeMap<Counted, u32>,
    pub(super) last: Option<Last>,
    pub(super) counters: BTreeMap<Counted, Amount>,
}

/// What waits to be written. It is written whole or not at all, so nothing is lost or counted twice.
#[derive(Debug, Default)]
pub(super) struct Pending {
    /// What was carried in each slot since the last write, by the slot's length in seconds, its series
    /// and its start.
    pub(super) slots: BTreeMap<(i64, u32, i64), Slot>,
    /// The series that aren't in the file yet.
    pub(super) series: BTreeMap<u32, Counted>,
    /// The series to delete, with their slots.
    pub(super) deleted: Vec<u32>,
}

pub(super) struct File {
    db: Connection,
    /// Where it is, or is to be; `None` when it is meant for memory.
    path: Option<PathBuf>,
    /// Whether it is in memory.
    in_memory: bool,
    /// The most bytes it may hold, on a small disk ([`room::most`]).
    most: Option<u64>,
}

impl File {
    pub(super) fn in_memory() -> File {
        let db = Connection::open_in_memory().and_then(migrated).expect("a database in memory");
        File { db, path: None, in_memory: true, most: None }
    }

    /// The file at `path`, made when missing. One that can't be read, damaged or written by a newer
    /// core, is set aside ([`UNREADABLE`]) and a new one made. Where it can't be opened, such as on a
    /// full disk, it stays as it is and the usage is kept in memory until it can ([`File::again`]).
    /// Never an error: the appliance works without it.
    pub(super) fn open(path: &Path) -> (File, Kept) {
        opened(path).unwrap_or_else(|e| {
            tracing::warn!("the usage can't be kept in {} now, only in memory: {e}", path.display());
            (File { path: Some(path.to_path_buf()), ..File::in_memory() }, Kept::default())
        })
    }

    /// As on a disk of `bytes`.
    #[cfg(test)]
    pub(super) fn on_a_disk_of(&mut self, bytes: u64) {
        self.most = room::most(bytes);
    }

    /// Whether it is in memory only until the one on the disk can be opened.
    pub(super) fn waits(&self) -> bool {
        self.in_memory && self.path.is_some()
    }

    /// The file on the disk, once it can be opened, for one kept in memory because it couldn't.
    pub(super) fn again(&self) -> Option<(File, Kept)> {
        let path = self.path.as_ref().filter(|_| self.in_memory)?;
        let opened = opened(path).ok()?;
        tracing::info!("the usage is kept in {} again", path.display());
        Some(opened)
    }

    fn kept(&self) -> rusqlite::Result<Kept> {
        let mut kept = Kept::default();
        let mut series = self.db.prepare("SELECT id, grp, address, port FROM series")?;
        let rows = series.query_map([], |r| Ok((r.get(0)?, Counted::from_columns(r.get(1)?, r.get(2)?, r.get(3)?))))?;
        for row in rows {
            let (id, counted) = row?;
            kept.series.insert(counted, id);
        }
        let mut counters = self.db.prepare("SELECT grp, address, port, received, sent FROM last_counters")?;
        let rows = counters.query_map([], |r| {
            let counted = Counted::from_columns(r.get(0)?, r.get(1)?, r.get(2)?);
            Ok((counted, Amount { received_bytes: read(r.get(3)?), sent_bytes: read(r.get(4)?) }))
        })?;
        kept.counters = rows.collect::<Result<_, _>>()?;
        let last = "SELECT now, since_boot, boot, began, earlier_from, earlier_until FROM last_reading";
        let last = self.db.query_row(last, [], |r| {
            let earlier: Option<i64> = r.get(4)?;
            let earlier = earlier.zip(r.get(5)?).map(|(from, until)| Span { from, until });
            let clock = Clock { now: r.get(0)?, since_boot: r.get(1)? };
            Ok(Last { clock, boot: r.get(2)?, began: r.get(3)?, earlier })
        });
        kept.last = last.optional()?;
        Ok(kept)
    }

    /// Writes `pending`, with the counters as last read and when, in one transaction. A deletion is on
    /// the disk before it answers: no power cut brings back what a forgotten device used.
    pub(super) fn write(
        &mut self,
        pending: &Pending,
        counters: &BTreeMap<Counted, Amount>,
        last: &Last,
    ) -> rusqlite::Result<()> {
        self.db.pragma_update(None, "synchronous", if pending.deleted.is_empty() { "NORMAL" } else { "FULL" })?;
        let tx = self.db.transaction()?;
        {
            let mut slots = tx.prepare_cached("DELETE FROM slots WHERE seconds IN (300, 3600) AND series = ?1")?;
            let mut series = tx.prepare_cached("DELETE FROM series WHERE id = ?1")?;
            for id in &pending.deleted {
                slots.execute([id])?;
                series.execute([id])?;
            }
            let mut series =
                tx.prepare_cached("INSERT INTO series (id, grp, address, port) VALUES (?1, ?2, ?3, ?4)")?;
            for (id, counted) in &pending.series {
                let (group, address, port) = counted.columns();
                series.execute(params![id, group, address, port])?;
            }
            let mut slots = tx.prepare_cached(
                "INSERT INTO slots (seconds, series, start, received, sent, peak_received_bps, peak_sent_bps)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (seconds, series, start) DO UPDATE SET
                     received = received + excluded.received,
                     sent = sent + excluded.sent,
                     peak_received_bps = max(peak_received_bps, excluded.peak_received_bps),
                     peak_sent_bps = max(peak_sent_bps, excluded.peak_sent_bps)",
            )?;
            for ((seconds, id, start), Slot { amount, peak }) in &pending.slots {
                let (received, sent) = (written(amount.received_bytes), written(amount.sent_bytes));
                let (peak_received, peak_sent) = (written(peak.received_bps), written(peak.sent_bps));
                slots.execute(params![seconds, id, start, received, sent, peak_received, peak_sent])?;
            }
            tx.execute("DELETE FROM last_counters", [])?;
            let mut each = tx.prepare_cached(
                "INSERT INTO last_counters (grp, address, port, received, sent) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (counted, amount) in counters {
                let (group, address, port) = counted.columns();
                let (received, sent) = (written(amount.received_bytes), written(amount.sent_bytes));
                each.execute(params![group, address, port, received, sent])?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO last_reading (id, now, since_boot, boot, began, earlier_from, earlier_until)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    last.clock.now,
                    last.clock.since_boot,
                    last.boot,
                    last.began,
                    last.earlier.map(|earlier| earlier.from),
                    last.earlier.map(|earlier| earlier.until)
                ],
            )?;
        }
        tx.commit()
    }

    /// Deletes the slots of `seconds` that started before `before`.
    pub(super) fn delete_before(&self, seconds: i64, before: i64) -> rusqlite::Result<()> {
        self.db.execute("DELETE FROM slots WHERE seconds = ?1 AND start < ?2", [seconds, before]).map(|_| ())
    }

    /// On a small disk, deletes the hours older than a year at `now`, and then the oldest until the rest
    /// fits. When the oldest hour left started; `None` on a disk that keeps them all.
    pub(super) fn thin(&self, now: i64) -> rusqlite::Result<Option<i64>> {
        let Some(most) = self.most else { return Ok(None) };
        self.delete_before(HOUR, now - YEAR)?;
        loop {
            let oldest: Option<i64> =
                self.db.query_row("SELECT min(start) FROM slots WHERE seconds = ?1", [HOUR], |r| r.get(0))?;
            match oldest.filter(|oldest| *oldest < now - WEEK) {
                Some(oldest) if self.holds()? > most => self.delete_before(HOUR, (oldest + MONTH).min(now - WEEK))?,
                _ => return Ok(oldest),
            }
        }
    }

    /// How many bytes of the file are in use. The rest of it is filled before it grows.
    fn holds(&self) -> rusqlite::Result<u64> {
        let pragma = |name: &str| self.db.pragma_query_value(None, name, |r| r.get::<_, i64>(0));
        Ok(read((pragma("page_count")? - pragma("freelist_count")?) * pragma("page_size")?))
    }

    /// The slots of `seconds` of `series` that start from `from` until `until`, in order.
    pub(super) fn slots(&self, seconds: i64, series: u32, from: i64, until: i64) -> rusqlite::Result<Vec<(i64, Slot)>> {
        let mut slots = self.db.prepare_cached(
            "SELECT start, received, sent, peak_received_bps, peak_sent_bps FROM slots
             WHERE seconds = ?1 AND series = ?2 AND start >= ?3 AND start < ?4 ORDER BY start",
        )?;
        let rows = slots.query_map(params![seconds, series, from, until], |r| {
            let amount = Amount { received_bytes: read(r.get(1)?), sent_bytes: read(r.get(2)?) };
            let peak = Speed { received_bps: read(r.get(3)?), sent_bps: read(r.get(4)?) };
            Ok((r.get(0)?, Slot { amount, peak }))
        })?;
        rows.collect()
    }

    /// When the first slot of `seconds` of `series` starts.
    pub(super) fn first_slot(&self, seconds: i64, series: u32) -> rusqlite::Result<Option<i64>> {
        let first = "SELECT min(start) FROM slots WHERE seconds = ?1 AND series = ?2";
        self.db.query_row(first, params![seconds, series], |r| r.get(0))
    }

    /// Whether `error` says that what the file holds can't be read, so that no later try helps: it is
    /// damaged, or no database. Not a full disk, nor anything else that may pass.
    pub(super) fn damaged(error: &rusqlite::Error) -> bool {
        use rusqlite::Error;
        match error.sqlite_error_code() {
            Some(code) => matches!(code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase),
            None => matches!(
                error,
                Error::FromSqlConversionFailure(..) | Error::IntegralValueOutOfRange(..) | Error::InvalidColumnType(..)
            ),
        }
    }

    /// Sets the file aside, which `why` says is damaged, and starts a new one.
    pub(super) fn start_over(&mut self, why: &rusqlite::Error) {
        let path = self.path.clone();
        // Closed first, so its files can be renamed.
        *self = File::in_memory();
        if let Some(path) = path {
            match set_aside(&path, why) {
                Ok(()) => *self = File::open(&path).0,
                Err(e) => {
                    tracing::warn!("the usage is kept in memory: {e}");
                    self.path = Some(path);
                }
            }
        }
    }
}

/// The names of every file the usage keeps beside the store, which a factory reset erases.
pub fn files() -> impl Iterator<Item = String> {
    [FILE, UNREADABLE]
        .into_iter()
        .flat_map(|name| std::iter::once(name.to_string()).chain(BESIDE.map(|suffix| format!("{name}{suffix}"))))
}

/// The database file at `path`, with a write-ahead log, its schema up to date. A commit costs no sync
/// of its own: a power cut may lose the last few minutes, never what was there before.
/// On a `small` disk the log stays short too: SQLite's own takes 4 MB.
fn on_disk(path: &Path, small: bool) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    if small {
        db.pragma_update_and_check(None, "wal_autocheckpoint", 128, |_| Ok(()))?;
        db.pragma_update_and_check(None, "journal_size_limit", 512 * 1024, |_| Ok(()))?;
    }
    migrated(db)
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

fn newer(error: &rusqlite::Error) -> bool {
    matches!(error, rusqlite::Error::ToSqlConversionFailure(why) if why.is::<Newer>())
}

fn migrated(mut db: Connection) -> rusqlite::Result<Connection> {
    let applied: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let applied = usize::try_from(applied).unwrap_or(usize::MAX);
    if applied > MIGRATIONS.len() {
        return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(Newer(applied))));
    }
    for (i, migration) in MIGRATIONS.iter().enumerate().skip(applied) {
        let tx = db.transaction()?;
        tx.execute_batch(migration)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(db)
}

/// The file at `path` and what it holds. One that can't be read is set aside and a new one made; any other
/// failure leaves it as it is.
fn opened(path: &Path) -> Result<(File, Kept), String> {
    let open = || -> rusqlite::Result<(File, Kept)> {
        let most = disk_size(path).and_then(room::most);
        let db = on_disk(path, most.is_some())?;
        let file = File { db, path: Some(path.to_path_buf()), in_memory: false, most };
        let kept = file.kept()?;
        Ok((file, kept))
    };
    match open() {
        Err(e) if File::damaged(&e) || newer(&e) => {
            set_aside(path, &e)?;
            open().map_err(|e| e.to_string())
        }
        opened => opened.map_err(|e| e.to_string()),
    }
}

/// The size of the disk that `path` is on, in bytes, as far as anyone can tell.
#[cfg(unix)]
fn disk_size(path: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(path.parent()?).ok()?;
    disk.f_blocks.checked_mul(disk.f_frsize)
}

#[cfg(not(unix))]
fn disk_size(_: &Path) -> Option<u64> {
    None
}

/// Renames the file at `path`, and what SQLite keeps beside it, to [`UNREADABLE`], replacing an earlier
/// one, since `why`.
fn set_aside(path: &Path, why: &rusqlite::Error) -> Result<(), String> {
    let aside = path.with_file_name(UNREADABLE);
    let beside = |path: &Path, suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    for suffix in std::iter::once("").chain(BESIDE) {
        let (from, to) = (beside(path, suffix), beside(&aside, suffix));
        let _ = std::fs::remove_file(&to);
        if let Err(e) = std::fs::rename(&from, &to)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("{} can't be read ({why}) nor set aside: {e}", from.display()));
        }
    }
    tracing::warn!("the usage can't be read, so it is set aside as {UNREADABLE} and starts over: {why}");
    Ok(())
}

/// SQLite's integers are signed: more than 8 EB is told as that.
fn written(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

fn read(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
}
