//! Which sites each device used, and for how long (#390): minutes and bytes by the day, kept for a year
//! in an SQLite file of their own beside the store, [`FILE`], so they are in no revision and in no
//! configuration file.
//!
//! The HAL tells what each device of the groups that ask for it carried to and from each server, about
//! once a minute. `names` tells which site a server belongs to: a well-known service, or the domain
//! someone registered. A site is used in a minute when it carried [`LEAST`] in it, and [`PART`] of
//! everything the device carried; a pause of [`PAUSE`] minutes at most between two such minutes counts too,
//! since video and music come in bursts. What a site carries is told of it from its first such minute of
//! the day on. All the rest is told together, without a name.
//!
//! Nothing finer is kept: neither the names that got no minute, nor any time of day.

mod names;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use jiff::{ToSpan, Zoned, civil::Date};
use rusqlite::{Connection, params};
use wrenway_hal::ServerCounters;

use crate::{own_file, resources::Amount, store::StoreError};

/// The file's name, beside the store.
pub const FILE: &str = "sites.sqlite";

const MIGRATIONS: &[&str] = &[include_str!("migrations/0001_sites.sql")];

/// How many migrations the file has had.
pub const SCHEMA_VERSION: usize = MIGRATIONS.len();

/// The bytes a site carries in a minute it is used in, at least.
const LEAST: u64 = 100_000;
/// And its part of everything the device carried in it: a tenth.
const PART: u64 = 10;
/// The longest pause within a visit, in minutes.
const PAUSE: i64 = 5;

/// How long the clock must have told a day before anything is let go by it: a box may start with a clock
/// that is years ahead, until it is set.
const SURE_AFTER: Duration = Duration::from_secs(60 * 60);

/// A row of the file: whose, and of what.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    day: Date,
    group: String,
    address: String,
    /// Empty for what got no site of its own.
    site: String,
    /// Empty for the whole site.
    domain: String,
}

/// A site as one device used it: the access group, the hardware address and the site.
type Its = (String, String, String);

/// How much something was used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Used {
    pub minutes: u32,
    pub amount: Amount,
}

impl std::ops::AddAssign for Used {
    fn add_assign(&mut self, more: Used) {
        self.minutes = self.minutes.saturating_add(more.minutes);
        self.amount += more.amount;
    }
}

/// Whose sites: what a group's devices used while they were in it, or a device's hardware addresses in
/// whichever group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whose {
    Group(String),
    Addresses(Vec<String>),
}

impl Whose {
    fn has(&self, group: &str, address: &str) -> bool {
        match self {
            Whose::Group(id) => id == group,
            Whose::Addresses(addresses) => addresses.iter().any(|its| its == address),
        }
    }
}

/// What was used of one site.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Site {
    pub used: Used,
    /// What each of a service's domains carried of it.
    pub domains: BTreeMap<String, Amount>,
    /// What each hardware address used of it.
    pub addresses: BTreeMap<String, Used>,
}

/// The sites used in some days, by their ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    pub sites: BTreeMap<String, Site>,
    /// Everything that got no site of its own.
    pub other: Amount,
    /// The first day anything is kept of.
    pub kept_since: Option<Date>,
}

/// What the sites called `id` is.
pub fn name_of(id: &str) -> &str {
    names::name_of(id)
}

/// The sites as they are kept.
#[derive(Default)]
pub struct Kept {
    /// Where the file is; `None` for one in memory, as a test's.
    path: Option<PathBuf>,
    db: Option<Connection>,
    /// What isn't written yet.
    pending: BTreeMap<Row, Used>,
    /// The day it is, and the sites each group's hardware address has used in it: they get what they carry.
    today: Option<(Date, BTreeSet<Its>)>,
    /// The latest minute each hardware address used a site in, in minutes since 1970.
    lately: BTreeMap<(String, String), i64>,
    /// The hardware addresses of forgotten devices whose rows couldn't be erased yet.
    forgotten: BTreeSet<String>,
    /// The day the clock tells, since when, and whether what is too old by it is let go.
    clock: Option<(Date, Instant, bool)>,
}

impl Kept {
    /// Kept in the file at `path`. It is opened when it is first needed, and made with the first minute.
    pub fn at(path: &Path) -> Kept {
        Kept { path: Some(path.to_path_buf()), ..Kept::default() }
    }

    /// Counts what the devices carried to and from each server in the minute that ended `now`, by the
    /// clock in the appliance's time zone.
    pub fn count(&mut self, now: &Zoned, carried: &[ServerCounters]) {
        let (day, minute) = (now.date(), now.timestamp().as_second().div_euclid(60));
        self.lately.retain(|_, last| (minute - PAUSE - 1..=minute).contains(last));
        let mut devices: BTreeMap<(&str, &str), Vec<&ServerCounters>> = BTreeMap::new();
        for one in carried {
            devices.entry((&one.group, &one.hardware_address)).or_default().push(one);
        }
        for ((group, address), carried) in devices {
            self.count_one(day, minute, group, &address.to_ascii_lowercase(), &carried);
        }
    }

    fn count_one(&mut self, day: Date, minute: i64, group: &str, address: &str, carried: &[&ServerCounters]) {
        let mut all = 0u64;
        let mut other = Amount::default();
        let mut sites: BTreeMap<String, (Amount, BTreeMap<String, Amount>)> = BTreeMap::new();
        for ServerCounters { server, sent_bytes, received_bytes, .. } in carried {
            let amount = Amount { received_bytes: *received_bytes, sent_bytes: *sent_bytes };
            all = all.saturating_add(total(amount));
            match names::site_of(server) {
                None => other += amount,
                Some(names::Site { id, domain }) => {
                    let (whole, domains) = sites.entry(id).or_default();
                    *whole += amount;
                    if let Some(domain) = domain {
                        *domains.entry(domain).or_default() += amount;
                    }
                }
            }
        }
        for (site, (amount, domains)) in sites {
            let used = total(amount) >= LEAST && total(amount).saturating_mul(PART) >= all;
            let minutes = if used { self.minutes(address, &site, minute) } else { 0 };
            let whose = (group.to_string(), address.to_string(), site);
            if used {
                self.used_on(day).insert(whose.clone());
            } else if !self.used_on(day).contains(&whose) {
                other += amount;
                continue;
            }
            self.add(day, &whose, "", Used { minutes, amount });
            for (domain, amount) in domains {
                self.add(day, &whose, &domain, Used { minutes: 0, amount });
            }
        }
        if !other.is_zero() {
            let whose = (group.to_string(), address.to_string(), String::new());
            self.add(day, &whose, "", Used { minutes: 0, amount: other });
        }
    }

    /// How many minutes `address` used `site` more, using it in `minute`: that one, with a pause before it.
    fn minutes(&mut self, address: &str, site: &str, minute: i64) -> u32 {
        // Those longer ago are gone ([`Kept::count`]).
        let last = self.lately.insert((address.to_string(), site.to_string()), minute);
        last.map_or(1, |last| u32::try_from(minute - last).unwrap_or(0))
    }

    /// The sites used on `day`, those from before the core started too.
    fn used_on(&mut self, day: Date) -> &mut BTreeSet<Its> {
        if self.today.as_ref().is_none_or(|(today, _)| *today != day) {
            let used = self.used_before(day).unwrap_or_else(|e| {
                tracing::warn!("the sites used today can't be read now: {e}");
                BTreeSet::new()
            });
            self.today = Some((day, used));
        }
        &mut self.today.as_mut().expect("it was just set").1
    }

    fn used_before(&mut self, day: Date) -> Result<BTreeSet<Its>, StoreError> {
        let kept = self.reading(|db| {
            let mut rows = db.prepare("SELECT grp, address, site FROM used WHERE day = ?1 AND minutes > 0")?;
            let rows = rows.query_map([day.to_string()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<Result<BTreeSet<_>, _>>()
        })?;
        let pending = self.pending.iter().filter(|(row, used)| row.day == day && used.minutes > 0);
        let pending = pending.map(|(row, _)| (row.group.clone(), row.address.clone(), row.site.clone()));
        Ok(kept.unwrap_or_default().into_iter().chain(pending).collect())
    }

    fn add(&mut self, day: Date, (group, address, site): &Its, domain: &str, used: Used) {
        let (group, address, site) = (group.clone(), address.clone(), site.clone());
        *self.pending.entry(Row { day, group, address, site, domain: domain.to_string() }).or_default() += used;
    }

    /// Writes what was counted since the last write. What can't be written now waits for the next time.
    pub fn write(&mut self) -> Result<(), StoreError> {
        self.erase_forgotten()?;
        if self.pending.is_empty() {
            return Ok(());
        }
        let pending = std::mem::take(&mut self.pending);
        let written = self.on_the_file(|db| {
            let tx = db.transaction()?;
            let mut each = tx.prepare(
                "INSERT INTO used (day, grp, address, site, domain, minutes, received, sent)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (day, grp, address, site, domain) DO UPDATE SET
                     minutes = minutes + excluded.minutes,
                     received = received + excluded.received,
                     sent = sent + excluded.sent",
            )?;
            for (Row { day, group, address, site, domain }, Used { minutes, amount }) in &pending {
                let (received, sent) = (signed(amount.received_bytes), signed(amount.sent_bytes));
                each.execute(params![day.to_string(), group, address, site, domain, minutes, received, sent])?;
            }
            drop(each);
            tx.commit()
        });
        if written.is_err() {
            self.pending = pending;
        }
        written
    }

    /// Lets go of what is older than a year, `today` by the clock, `now` by one that never jumps; and of what
    /// was counted on a day to come, while the clock was ahead. It does so once a day, when it is sure of it.
    pub fn let_go(&mut self, today: Date, now: Instant) -> Result<(), StoreError> {
        match self.clock {
            Some((day, since, done)) if day == today => {
                if done || now.duration_since(since) < SURE_AFTER {
                    return Ok(());
                }
                let kept = [today.saturating_sub(1.year()), today.saturating_add(1.day())].map(|day| day.to_string());
                self.reading(|db| db.execute("DELETE FROM used WHERE day < ?1 OR day > ?2", kept.each_ref()))?;
                self.clock = Some((day, since, true));
            }
            _ => self.clock = Some((today, now, false)),
        }
        Ok(())
    }

    /// What `whose` devices used from the day `from` until the day `until`.
    pub fn told(&mut self, whose: &Whose, from: Date, until: Date) -> Result<Told, StoreError> {
        // What waits is told too, so it is written first.
        self.write()?;
        let read = |db: &Connection| {
            let mut told = Told::default();
            let mut since = db.prepare("SELECT DISTINCT day, grp, address FROM used ORDER BY day")?;
            let mut since = since.query([])?;
            while let Some(row) = since.next()? {
                if whose.has(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?) {
                    told.kept_since = row.get::<_, String>(0)?.parse().ok();
                    break;
                }
            }
            let mut rows = db.prepare(
                "SELECT grp, address, site, domain, minutes, received, sent FROM used WHERE day >= ?1 AND day < ?2",
            )?;
            let mut rows = rows.query([from.to_string(), until.to_string()])?;
            while let Some(row) = rows.next()? {
                let (group, address): (String, String) = (row.get(0)?, row.get(1)?);
                if !whose.has(&group, &address) {
                    continue;
                }
                let (site, domain): (String, String) = (row.get(2)?, row.get(3)?);
                let amount = Amount { received_bytes: unsigned(row.get(5)?), sent_bytes: unsigned(row.get(6)?) };
                let used = Used { minutes: row.get(4)?, amount };
                if site.is_empty() {
                    told.other += amount;
                    continue;
                }
                let site = told.sites.entry(site).or_default();
                if domain.is_empty() {
                    site.used += used;
                    *site.addresses.entry(address).or_default() += used;
                } else {
                    *site.domains.entry(domain).or_default() += amount;
                }
            }
            Ok(told)
        };
        Ok(self.reading(read)?.unwrap_or_default())
    }

    /// Erases everything kept of `whose` devices, on the disk before it answers.
    pub fn erase(&mut self, whose: &Whose) -> Result<(), StoreError> {
        self.pending.retain(|row, _| !whose.has(&row.group, &row.address));
        self.today = None;
        self.lately.clear();
        let Some(rows) = self.reading(|db| {
            let mut rows = db.prepare("SELECT DISTINCT grp, address FROM used")?;
            let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<(String, String)>, _>>()
        })?
        else {
            return Ok(());
        };
        self.on_the_file(|db| {
            let tx = db.transaction()?;
            for (group, address) in rows.iter().filter(|(group, address)| whose.has(group, address)) {
                tx.execute("DELETE FROM used WHERE grp = ?1 AND address = ?2", [group, address])?;
            }
            tx.commit()?;
            // The log beside the file still has them until it is emptied.
            db.pragma_update_and_check(None, "wal_checkpoint", "TRUNCATE", |_| Ok(()))
        })
    }

    /// Erases everything kept of the forgotten devices of `addresses`. What can't be erased now is with the
    /// next write.
    pub fn forget(&mut self, addresses: Vec<String>) -> Result<(), StoreError> {
        self.forgotten.extend(addresses);
        self.erase_forgotten()
    }

    fn erase_forgotten(&mut self) -> Result<(), StoreError> {
        if !self.forgotten.is_empty() {
            self.erase(&Whose::Addresses(self.forgotten.iter().cloned().collect()))?;
            self.forgotten.clear();
        }
        Ok(())
    }

    /// What `read` finds in the file; `None` while there is none.
    fn reading<T>(&mut self, read: impl Fn(&Connection) -> rusqlite::Result<T>) -> Result<Option<T>, StoreError> {
        if self.db.is_none() && self.path.as_ref().is_none_or(|path| !path.exists()) {
            return Ok(None);
        }
        self.on_the_file(|db| read(db)).map(Some)
    }

    /// `work` done on the file, which is made when missing. One that is damaged, or that a newer core
    /// wrote, is deleted, since nobody could erase what it holds, and the work done on a new one.
    fn on_the_file<T>(&mut self, work: impl Fn(&mut Connection) -> rusqlite::Result<T>) -> Result<T, StoreError> {
        let path = self.path.clone();
        let once = |kept: &mut Kept| {
            if kept.db.is_none() {
                kept.db = Some(opened(path.as_deref())?);
            }
            work(kept.db.as_mut().expect("it is open"))
        };
        match once(self) {
            Err(e) if own_file::damaged(&e) || own_file::newer(&e) => {
                self.db = None;
                if let Some(path) = &path {
                    own_file::discard(path, "the sites", &e).map_err(StoreError::new)?;
                }
                Ok(once(self)?)
            }
            done => Ok(done?),
        }
    }
}

fn total(amount: Amount) -> u64 {
    amount.received_bytes.saturating_add(amount.sent_bytes)
}

fn opened(path: Option<&Path>) -> rusqlite::Result<Connection> {
    let Some(path) = path else { return own_file::migrated(Connection::open_in_memory()?, MIGRATIONS) };
    let db = Connection::open(path)?;
    db.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
    db.pragma_update(None, "synchronous", "FULL")?;
    // What is erased is overwritten, not only unlinked.
    db.pragma_update_and_check(None, "secure_delete", "ON", |_| Ok(()))?;
    own_file::migrated(db, MIGRATIONS)
}

/// The names of every file the sites keep beside the store, which a factory reset erases.
pub fn files() -> impl Iterator<Item = String> {
    own_file::names(FILE)
}

/// SQLite's integers are signed: more than 8 EB is told as that.
fn signed(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

fn unsigned(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
}
