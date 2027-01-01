use std::{collections::BTreeMap, path::Path};

use rusqlite::{Connection, OptionalExtension, params};
use wrenway_hal::Lease;

use super::{HeardItem, KeptPlugin, Store, StoreError, Window, WindowAfter};
use crate::{
    observations::{LikelyKind, SeenDevice, SeenInfrastructure, Told},
    resources::{Author, Revision, RevisionId, RevisionStatus, SpeedResult, Via},
    snmp::Found,
    state::{
        AccountId, DeviceId, GroupId, InfrastructureId, InfrastructureKind, PluginId, PluginVersion, State, WizardPlace,
    },
};

/// The schema, one migration per file, applied in order. `PRAGMA user_version` says how many a
/// database has had. Add a file and a line at the end; never edit one that has shipped.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_state_and_devices.sql"),
    include_str!("migrations/0002_setup_and_sessions.sql"),
    include_str!("migrations/0003_revisions.sql"),
    include_str!("migrations/0004_confirm_window.sql"),
    include_str!("migrations/0005_session_device.sql"),
    include_str!("migrations/0006_seen_infrastructure.sql"),
    include_str!("migrations/0007_radius_asked.sql"),
    include_str!("migrations/0008_no_owner_set_links.sql"),
    include_str!("migrations/0009_connected_unasked.sql"),
    include_str!("migrations/0010_heard_again_after_forget.sql"),
    include_str!("migrations/0011_infrastructure_in_no_group.sql"),
    include_str!("migrations/0012_over_wifi.sql"),
    include_str!("migrations/0013_heard_with_no_address.sql"),
    include_str!("migrations/0014_own_groups.sql"),
    include_str!("migrations/0015_uploaded_icons.sql"),
    include_str!("migrations/0016_what_a_device_told.sql"),
    include_str!("migrations/0017_held_links.sql"),
    include_str!("migrations/0018_plugins.sql"),
    include_str!("migrations/0019_speed_results.sql"),
    include_str!("migrations/0020_plugin_filters.sql"),
    include_str!("migrations/0021_first_leased.sql"),
    include_str!("migrations/0022_waits_for_trust.sql"),
    include_str!("migrations/0023_announced.sql"),
];

/// The version of the store's schema this core knows: how many migrations it has. A store made by a
/// newer core has more, and this core can't open it.
pub const SCHEMA_VERSION: usize = MIGRATIONS.len();

/// The store on SQLite. One connection; the engine serialises the calls.
///
/// **What the owner did is on the disk before it is answered; what the box heard by itself costs no
/// sync of its own** (#280). A file is kept with a write-ahead log (WAL), and every write syncs it
/// as it commits (`synchronous = FULL`), as before, but for the observations: leases, devices and
/// switches heard or found, and what they did ([`SqliteStore::unsynced`]). Those commit without a
/// sync (`NORMAL`), so a lease renewed every minute or two doesn't cost a synced write each on a
/// box that runs from a card. A power cut may lose the last of them, which the box hears again;
/// never one that came before a synced write, which syncs the log up to itself, nor the database,
/// which the log keeps whole.
///
/// **What the box hears over and over isn't written each time** (#373), since a router's own flash
/// takes only so many writes: a lease renewed with nothing new in it only moves when its device was last
/// seen, which waits in memory until it is [`SEEN_EVERY`] past what the file says.
pub struct SqliteStore {
    db: Connection,
    /// When devices were last seen, by their rows, where the file has an earlier time.
    seen: BTreeMap<i64, jiff::Timestamp>,
}

/// How far behind the file may be with when a device was last seen: after a restart it is told as then.
const SEEN_EVERY: jiff::SignedDuration = jiff::SignedDuration::from_hours(1);

impl SqliteStore {
    /// Opens the database file, creating it and its directory when missing, and brings its
    /// schema up to date.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError(format!("{}: {e}", dir.display())))?;
        }
        Self::logged(Connection::open(path)?)
    }

    /// The database file `path` on the test disk `disk`, whose power can be cut, opened as
    /// [`SqliteStore::open`] opens one.
    #[cfg(test)]
    pub(crate) fn open_on(disk: &super::power_cut::Disk, path: &str) -> Result<Self, StoreError> {
        let flags = rusqlite::OpenFlags::default();
        Self::logged(Connection::open_with_flags_and_vfs(path, flags, disk.vfs())?)
    }

    /// A file's database, kept with a write-ahead log, each commit synced unless
    /// [`SqliteStore::unsynced`], and brought up to date.
    fn logged(db: Connection) -> Result<Self, StoreError> {
        let mode: String = db.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StoreError(format!("the database keeps no write-ahead log (journal mode {mode})")));
        }
        db.pragma_update(None, "synchronous", "FULL")?;
        Self::migrated(db)
    }

    /// Does `write`, what the box heard by itself, without a sync of its own: it reaches the disk
    /// with the next synced write, or when the log is next moved into the database.
    fn unsynced<T>(&mut self, write: impl FnOnce(&mut Self) -> Result<T, StoreError>) -> Result<T, StoreError> {
        self.db.pragma_update(None, "synchronous", "NORMAL")?;
        let written = write(self);
        self.db.pragma_update(None, "synchronous", "FULL")?;
        written
    }

    /// A database in memory, gone when dropped. For tests.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::migrated(Connection::open_in_memory()?)
    }

    /// The store a database image holds ([`Store::image`]), as a configuration file has it, in memory
    /// and brought up to date as [`SqliteStore::open`] brings a file: a restore reads the state out
    /// of it. Changing it changes nothing but this copy.
    pub fn from_image(image: &[u8]) -> Result<Self, StoreError> {
        let mut db = Connection::open_in_memory()?;
        db.deserialize_read_exact(rusqlite::MAIN_DB, image, image.len(), false)?;
        Self::migrated(db)
    }

    fn migrated(mut db: Connection) -> Result<Self, StoreError> {
        db.pragma_update(None, "foreign_keys", true)?;
        let applied: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let applied = usize::try_from(applied).unwrap_or(usize::MAX);
        if applied > MIGRATIONS.len() {
            return Err(StoreError(format!(
                "the database has {applied} migrations, and this core knows only {}; it was written by a newer core",
                MIGRATIONS.len()
            )));
        }
        for (i, migration) in MIGRATIONS.iter().enumerate().skip(applied) {
            let tx = db.transaction()?;
            tx.execute_batch(migration)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        Ok(SqliteStore { db, seen: BTreeMap::new() })
    }

    /// The device the store keeps as `id`, as it recorded it: one whose hardware address is a switch's
    /// or an access point's too.
    fn recorded_device(&self, id: i64) -> Result<SeenDevice, StoreError> {
        let sql = "SELECT id, ip_address, hostname, first_seen, last_seen, generation, vendor_class,
                   parameter_request_list, user_agent, first_leased, announced_name,
                    announced_kind FROM seen_devices WHERE id = ?1";
        let row = self.db.query_row(sql, [id], seen_device_row)?;
        self.seen_device_from(row)
    }

    /// The seen devices whose rows match `filter` (an SQL condition), in the order they were first
    /// seen: devices only, so none of them has a hardware address found as a switch's or an
    /// access point's (see [`Store::seen_devices`]).
    fn select_seen_devices(&self, filter: &str, params: impl rusqlite::Params) -> Result<Vec<SeenDevice>, StoreError> {
        let sql = format!(
            "SELECT id, ip_address, hostname, first_seen, last_seen, generation, vendor_class, parameter_request_list,
                    user_agent, first_leased, announced_name,
                    announced_kind FROM seen_devices
             WHERE id NOT IN (
                 SELECT device_id FROM seen_hardware_addresses
                 WHERE hardware_address IN (SELECT hardware_address FROM seen_infrastructure)
             )
             AND ({filter})
             ORDER BY id"
        );
        let mut statement = self.db.prepare_cached(&sql)?;
        let rows = statement.query_map(params, seen_device_row)?.collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        rows.into_iter().map(|row| self.seen_device_from(row)).collect()
    }

    /// The switches and access points whose rows match `tail`, the end of the query.
    fn select_infrastructure(
        &self,
        tail: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<SeenInfrastructure>, StoreError> {
        let sql = format!(
            "SELECT id, kind, hardware_address, ip_address, name, model, first_seen, last_seen, radius_asked, connected_unasked, generation, over_wifi, found_after_activate FROM seen_infrastructure {tail}"
        );
        let mut statement = self.db.prepare_cached(&sql)?;
        let rows = statement
            .query_map(params, |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, u32>(10)?,
                    r.get::<_, bool>(11)?,
                    r.get::<_, bool>(12)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(
                |(
                    id,
                    kind,
                    hardware_address,
                    ip_address,
                    name,
                    model,
                    first_seen,
                    last_seen,
                    radius_asked,
                    connected_unasked,
                    generation,
                    over_wifi,
                    found_after_activate,
                )| {
                    Ok(SeenInfrastructure {
                        id: InfrastructureId(id.to_string()),
                        kind: InfrastructureKind::parse(&kind)
                            .ok_or_else(|| StoreError(format!("infrastructure {id} is a {kind:?}")))?,
                        hardware_address,
                        ip_address,
                        name,
                        model,
                        first_seen: timestamp(&first_seen)?,
                        last_seen: timestamp(&last_seen)?,
                        radius_asked: radius_asked.as_deref().map(timestamp).transpose()?,
                        connected_unasked: connected_unasked.as_deref().map(timestamp).transpose()?,
                        generation,
                        over_wifi,
                        found_after_activate,
                    })
                },
            )
            .collect()
    }

    /// The revisions whose rows match `tail`, the end of the query (`WHERE …`, `ORDER BY …`), with
    /// when, who and the summary, and whether the appliance is as at each now: never the state they
    /// hold, which only a rollback needs.
    ///
    /// Whether it is as at a revision now is told by the saved state's text, which is the same as the
    /// revision's exactly when the states are: `serde_json` writes a `State` the same way every time,
    /// and `save_revision` saves the one text as both. SQLite compares them where they lie, row by row
    /// of those listed (a page at most), reading the current state's text once; no state is parsed.
    fn select_revisions(&self, tail: &str, params: impl rusqlite::Params) -> Result<Vec<Revision>, StoreError> {
        let sql = format!(
            "SELECT id, made_at, account, via, summary, document = (SELECT document FROM state WHERE id = 1)
             FROM revisions {tail}"
        );
        let mut statement = self.db.prepare_cached(&sql)?;
        let rows = statement
            .query_map(params, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect::<Result<Vec<(i64, String, Option<String>, Option<String>, String, Option<bool>)>, _>>()?;
        rows.into_iter()
            .map(|(id, made_at, account, via, summary, same_as_now)| {
                // Both are null for a revision the appliance made by itself.
                let made_by = match (account, via) {
                    (Some(account), Some(via)) => {
                        let via =
                            Via::parse(&via).ok_or_else(|| StoreError(format!("revision {id} came via {via:?}")))?;
                        Some(Author { account: AccountId(account), via })
                    }
                    _ => None,
                };
                // Null with no state saved, which a store with revisions always has.
                let same_as_now = same_as_now.unwrap_or(false);
                let status = RevisionStatus { made_at: timestamp(&made_at)?, made_by, summary, same_as_now };
                Ok(Revision { id: revision_id(id)?, status })
            })
            .collect()
    }

    fn seen_device_from(
        &self,
        (id, ip_address, hostname, first_seen, last_seen, generation, told, first_leased): SeenDeviceRow,
    ) -> Result<SeenDevice, StoreError> {
        let mut addresses = self.db.prepare_cached(
            "SELECT hardware_address FROM seen_hardware_addresses WHERE device_id = ?1 ORDER BY rowid",
        )?;
        let hardware_addresses = addresses.query_map([id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(SeenDevice {
            id: DeviceId(id.to_string()),
            hardware_addresses,
            ip_address,
            hostname,
            first_seen: timestamp(&first_seen)?,
            first_leased: first_leased.as_deref().map(timestamp).transpose()?,
            last_seen: self.seen.get(&id).map_or_else(|| timestamp(&last_seen), |at| Ok(*at))?,
            generation,
            told,
        })
    }

    /// Whether `lease`, renewed at `at` by the device in the row `id` with the hardware address `address`
    /// (lowercase), says nothing the file doesn't have but the time, which may wait ([`SEEN_EVERY`]).
    fn only_seen_again(&self, id: i64, address: &str, lease: &Lease, at: jiff::Timestamp) -> Result<bool, StoreError> {
        let client = lease.client.as_ref();
        let written: Option<String> = self
            .db
            .prepare_cached(
                "SELECT last_seen FROM seen_devices
                 WHERE id = ?1 AND ip_address IS ?2 AND (?3 IS NULL OR hostname IS ?3)
                 AND (NOT ?4 OR (vendor_class IS ?5 AND parameter_request_list IS ?6))
                 AND (NOT ?8 OR first_leased IS NOT NULL)
                 AND NOT EXISTS (
                     SELECT 1 FROM seen_infrastructure WHERE hardware_address = ?7 AND ip_address IS NOT ?2
                 )",
            )?
            .query_row(
                params![
                    id,
                    lease.ip_address,
                    lease.hostname,
                    client.is_some(),
                    client.and_then(|c| c.vendor_class.as_ref()),
                    client.map(|c| requested(&c.parameter_request_list)),
                    address,
                    lease.granted.is_some()
                ],
                |r| r.get(0),
            )
            .optional()?;
        let Some(written) = written else { return Ok(false) };
        let behind = at.duration_since(timestamp(&written)?);
        Ok(!behind.is_negative() && behind < SEEN_EVERY)
    }
}

/// The options a DHCP client asked for, as the store keeps them.
fn requested(options: &[u8]) -> String {
    options.iter().map(u8::to_string).collect::<Vec<_>>().join(",")
}

/// A row of `seen_devices`, as [`seen_device_row`] reads it.
type SeenDeviceRow = (i64, Option<String>, Option<String>, String, String, u32, Told, Option<String>);

/// A row of `seen_devices`, selected as its id, `ip_address`, `hostname`, `first_seen`, `last_seen`,
/// `generation`, `vendor_class`, `parameter_request_list`, `user_agent`, `first_leased`,
/// `announced_name` and `announced_kind`.
fn seen_device_row(r: &rusqlite::Row) -> rusqlite::Result<SeenDeviceRow> {
    let list: Option<String> = r.get(7)?;
    let kind: Option<String> = r.get(11)?;
    let told = Told {
        vendor_class: r.get(6)?,
        parameter_request_list: list.iter().flat_map(|l| l.split(',')).filter_map(|code| code.parse().ok()).collect(),
        user_agent: r.get(8)?,
        announced_name: r.get(10)?,
        announced_kind: kind.as_deref().and_then(LikelyKind::parse),
    };
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, told, r.get(9)?))
}

/// Makes `document` the current state.
fn write_state(db: &Connection, state: &State, document: &str) -> Result<(), StoreError> {
    db.execute(
        "INSERT INTO state (id, document) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET document = excluded.document",
        [document],
    )?;
    // The highest number an access group an owner created has had: raised, never lowered.
    if let Some(last) = state.groups.keys().filter_map(GroupId::own_number).max() {
        db.execute(
            "INSERT INTO own_groups (id, last) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET last = max(last, excluded.last)",
            [last],
        )?;
    }
    Ok(())
}

/// A revision's number as SQLite gave it: 1 and up.
fn revision_id(rowid: i64) -> Result<RevisionId, StoreError> {
    u64::try_from(rowid).map(RevisionId).map_err(|_| StoreError(format!("a revision numbered {rowid}")))
}

/// The device that has used the hardware address `address` (lowercase), if any has.
fn device_with(db: &Connection, address: &str) -> Result<Option<i64>, StoreError> {
    let id = db
        .query_row("SELECT device_id FROM seen_hardware_addresses WHERE hardware_address = ?1", [address], |r| r.get(0))
        .optional()?;
    Ok(id)
}

/// Adds a device first seen `at`, with the hardware address `address` (lowercase), and answers its id.
fn insert_device(
    db: &Connection,
    address: &str,
    ip_address: Option<&str>,
    hostname: Option<&str>,
    at: &str,
) -> Result<i64, StoreError> {
    db.execute(
        "INSERT INTO seen_devices (ip_address, hostname, first_seen, last_seen) VALUES (?1, ?2, ?3, ?3)",
        params![ip_address, hostname, at],
    )?;
    let id = db.last_insert_rowid();
    db.execute(
        "INSERT INTO seen_hardware_addresses (hardware_address, device_id) VALUES (?1, ?2)",
        params![address, id],
    )?;
    Ok(id)
}

fn timestamp(text: &str) -> Result<jiff::Timestamp, StoreError> {
    text.parse().map_err(|e| StoreError(format!("a saved time {text:?} doesn't read: {e}")))
}

impl Store for SqliteStore {
    fn state(&self) -> Result<State, StoreError> {
        let document: Option<String> =
            self.db.query_row("SELECT document FROM state WHERE id = 1", [], |r| r.get(0)).optional()?;
        match document {
            Some(document) => Ok(serde_json::from_str(&document)?),
            None => Ok(State::default()),
        }
    }

    fn save_state(&mut self, state: &State) -> Result<(), StoreError> {
        let tx = self.db.transaction()?;
        write_state(&tx, state, &serde_json::to_string(state)?)?;
        Ok(tx.commit()?)
    }

    fn last_own_group(&self) -> Result<u32, StoreError> {
        let last: Option<u32> =
            self.db.query_row("SELECT last FROM own_groups WHERE id = 1", [], |r| r.get(0)).optional()?;
        Ok(last.unwrap_or(0))
    }

    fn image(&mut self) -> Result<Vec<u8>, StoreError> {
        let mut image = self.db.serialize(rusqlite::MAIN_DB)?.to_vec();
        // As a database with a rollback journal, as a configuration file always held: one with a
        // write-ahead log can't be opened in memory (sqlite3_deserialize). The file versions are
        // bytes 18 and 19 of its header; opened as a file, it takes the log again.
        if let Some(versions) = image.get_mut(18..20) {
            versions.fill(1);
        }
        Ok(image)
    }

    fn save_revision_removing(
        &mut self,
        state: &State,
        made: &RevisionStatus,
        window: WindowAfter,
        removed: &[PluginId],
    ) -> Result<Revision, StoreError> {
        let document = serde_json::to_string(state)?;
        let tx = self.db.transaction()?;
        // The newest revision so far: the one a window that opens now reverts to.
        let before: Option<i64> = tx.query_row("SELECT max(id) FROM revisions", [], |r| r.get(0))?;
        // Zero is a private snapshot, never offered as a History rollback target.
        if matches!(window, WindowAfter::Activation { .. }) {
            if before.is_some() {
                return Err(StoreError("activation with existing history".into()));
            }
            tx.execute("INSERT INTO revisions (id,made_at,summary,document) SELECT 0,?1,'Setup',document FROM state WHERE id=1",[made.made_at.to_string()])?;
        }
        write_state(&tx, state, &document)?;
        tx.execute(
            "INSERT INTO revisions (made_at, account, via, summary, document) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                made.made_at.to_string(),
                made.made_by.as_ref().map(|by| &by.account.0),
                made.made_by.as_ref().map(|by| by.via.as_str()),
                made.summary,
                document
            ],
        )?;
        let id = tx.last_insert_rowid();
        for plugin in removed {
            tx.execute(
                "INSERT INTO plugins (id, erase) VALUES (?1, 1) ON CONFLICT (id) DO UPDATE SET erase = 1",
                [plugin.as_str()],
            )?;
        }
        match window {
            WindowAfter::Unchanged => {}
            WindowAfter::Activation { deadline } => {
                tx.execute(
                    "INSERT INTO confirm_window(id,reverts_to,deadline) VALUES(1,0,?1)",
                    [deadline.to_string()],
                )?;
            }
            WindowAfter::Pending { deadline } => {
                let reverts_to = before.ok_or_else(|| StoreError("a pending revision with none before it".into()))?;
                // A window that is open already keeps the revision it reverts to, so every change
                // in it reverts together; only its deadline moves.
                tx.execute(
                    "INSERT INTO confirm_window (id, reverts_to, deadline) VALUES (1, ?1, ?2)
                     ON CONFLICT (id) DO UPDATE SET deadline = excluded.deadline",
                    params![reverts_to, deadline.to_string()],
                )?;
            }
            WindowAfter::Closed => {
                tx.execute("DELETE FROM confirm_window", [])?;
            }
        }
        tx.commit()?;
        // Its state is the current one now, whatever `made` says.
        Ok(Revision { id: revision_id(id)?, status: RevisionStatus { same_as_now: true, ..made.clone() } })
    }

    fn revisions(&self) -> Result<Vec<Revision>, StoreError> {
        self.select_revisions("WHERE id > 0 ORDER BY id", [])
    }

    fn latest_revisions(&self, before: Option<RevisionId>, limit: usize) -> Result<Vec<Revision>, StoreError> {
        // Past the largest number SQLite has, "before" means every revision.
        let before = before.and_then(|id| i64::try_from(id.0).ok()).unwrap_or(i64::MAX);
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.select_revisions("WHERE id > 0 AND id < ?1 ORDER BY id DESC LIMIT ?2", params![before, limit])
    }

    fn revisions_after(&self, id: RevisionId) -> Result<Vec<Revision>, StoreError> {
        // Past the largest number SQLite has, there is none after it.
        let Ok(id) = i64::try_from(id.0) else { return Ok(vec![]) };
        self.select_revisions("WHERE id > ?1 ORDER BY id", [id])
    }

    fn revision_state(&self, id: RevisionId) -> Result<Option<State>, StoreError> {
        let Ok(id) = i64::try_from(id.0) else { return Ok(None) };
        let document: Option<String> = self
            .db
            .query_row("SELECT document FROM revisions WHERE id > 0 AND id = ?1", [id], |r| r.get(0))
            .optional()?;
        Ok(document.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    fn window(&self) -> Result<Option<Window>, StoreError> {
        let row: Option<(i64, String)> = self
            .db
            .query_row("SELECT reverts_to, deadline FROM confirm_window WHERE id = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        row.map(|(reverts_to, deadline)| {
            Ok(Window { reverts_to: revision_id(reverts_to)?, deadline: timestamp(&deadline)? })
        })
        .transpose()
    }

    fn close_window(&mut self) -> Result<(), StoreError> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM confirm_window", [])?;
        tx.execute("DELETE FROM revisions WHERE id=0", [])?;
        Ok(tx.commit()?)
    }

    fn undo_activation(&mut self) -> Result<State, StoreError> {
        let current = self.state()?;
        let tx = self.db.transaction()?;
        let document: String = tx.query_row(
            "SELECT document FROM revisions JOIN confirm_window ON revisions.id=confirm_window.reverts_to WHERE revisions.id=0",
            [], |row| row.get(0))?;
        let mut state: State = serde_json::from_str(&document)?;
        // An adoption changes the AP itself and cannot be undone by restoring the wizard.
        state.retries = current.retries.clone();
        state.failed_upgrades = current.failed_upgrades.clone();
        state.adopted.extend(current.adopted);
        let document = serde_json::to_string(&state)?;
        if state.activated {
            return Err(StoreError("invalid setup snapshot".into()));
        }
        write_state(&tx, &state, &document)?;
        tx.execute("DELETE FROM confirm_window", [])?;
        tx.execute("DELETE FROM revisions", [])?;
        tx.commit()?;
        Ok(state)
    }

    fn setup_snapshot(&self) -> Result<Option<State>, StoreError> {
        let document: Option<String> = self
            .db
            .query_row(
                "SELECT document FROM revisions JOIN confirm_window ON revisions.id = confirm_window.reverts_to WHERE revisions.id = 0",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(document.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    fn move_deadline(&mut self, deadline: jiff::Timestamp) -> Result<(), StoreError> {
        self.db.execute("UPDATE confirm_window SET deadline = ?1", [deadline.to_string()])?;
        Ok(())
    }

    fn wizard_place(&self) -> Result<WizardPlace, StoreError> {
        let document: Option<String> =
            self.db.query_row("SELECT document FROM setup WHERE id = 1", [], |r| r.get(0)).optional()?;
        match document {
            Some(document) => Ok(serde_json::from_str(&document)?),
            None => Ok(WizardPlace::default()),
        }
    }

    fn save_wizard_place(&mut self, place: &WizardPlace) -> Result<(), StoreError> {
        let document = serde_json::to_string(place)?;
        self.db.execute(
            "INSERT INTO setup (id, document) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET document = excluded.document",
            [document],
        )?;
        Ok(())
    }

    fn add_session(
        &mut self,
        token_hash: &str,
        account: &AccountId,
        device: Option<&DeviceId>,
    ) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO sessions (token_hash, account, device) VALUES (?1, ?2, ?3)",
            params![token_hash, account.0, device.map(|d| &d.0)],
        )?;
        Ok(())
    }

    fn record_browser(&mut self, device: &DeviceId, user_agent: &str) -> Result<bool, StoreError> {
        self.unsynced(|store| {
            let changed = store.db.execute(
                "UPDATE seen_devices SET user_agent = ?2 WHERE id = ?1 AND user_agent IS NOT ?2",
                params![device.0, user_agent],
            )?;
            Ok(changed > 0)
        })
    }

    fn record_announced(
        &mut self,
        hardware_address: &str,
        name: &str,
        kind: Option<LikelyKind>,
    ) -> Result<bool, StoreError> {
        self.unsynced(|store| {
            let changed = store.db.execute(
                "UPDATE seen_devices SET announced_name = ?2, announced_kind = coalesce(?3, announced_kind)
                 WHERE id IN (SELECT device_id FROM seen_hardware_addresses WHERE hardware_address = ?1)
                 AND (announced_name IS NOT ?2 OR announced_kind IS NOT coalesce(?3, announced_kind))",
                params![hardware_address.to_ascii_lowercase(), name, kind.map(LikelyKind::as_str)],
            )?;
            Ok(changed > 0)
        })
    }

    fn end_sessions_on(&mut self, device: &DeviceId) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM sessions WHERE device = ?1", [&device.0])?;
        Ok(())
    }

    fn end_sessions_of(&mut self, account: &AccountId) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM sessions WHERE account = ?1", [&account.0])?;
        Ok(())
    }

    fn end_other_sessions_of(&mut self, account: &AccountId, token_hash: &str) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM sessions WHERE account = ?1 AND token_hash != ?2", [&account.0, token_hash])?;
        Ok(())
    }

    fn session_account(&self, token_hash: &str) -> Result<Option<AccountId>, StoreError> {
        let account = self
            .db
            .prepare_cached("SELECT account FROM sessions WHERE token_hash = ?1")?
            .query_row([token_hash], |r| r.get(0))
            .optional()?;
        Ok(account.map(AccountId))
    }

    fn session_device(&self, token_hash: &str) -> Result<Option<DeviceId>, StoreError> {
        let device: Option<Option<String>> = self
            .db
            .prepare_cached("SELECT device FROM sessions WHERE token_hash = ?1")?
            .query_row([token_hash], |r| r.get(0))
            .optional()?;
        Ok(device.flatten().map(DeviceId))
    }

    fn seen_devices(&self) -> Result<Vec<SeenDevice>, StoreError> {
        self.select_seen_devices("TRUE", [])
    }

    fn seen_device(&self, id: &DeviceId) -> Result<Option<SeenDevice>, StoreError> {
        match id.0.parse::<i64>() {
            Ok(rowid) => Ok(self.select_seen_devices("id = ?1", [rowid])?.into_iter().next()),
            Err(_) => Ok(None),
        }
    }

    fn leased_hostname(&self, hardware_address: &str) -> Result<Option<String>, StoreError> {
        let Some(id) = device_with(&self.db, &hardware_address.to_ascii_lowercase())? else { return Ok(None) };
        Ok(self.recorded_device(id)?.hostname)
    }

    fn seen_device_at(&self, ip_address: &str) -> Result<Option<SeenDevice>, StoreError> {
        // Compared as times, not as text: RFC 3339 text with and without fractions of a second
        // doesn't sort in time order.
        let holders = self.select_seen_devices("ip_address = ?1", [ip_address])?;
        Ok(holders.into_iter().max_by_key(|d| d.last_seen))
    }

    fn record_lease(&mut self, lease: &Lease, at: jiff::Timestamp) -> Result<SeenDevice, StoreError> {
        let address = lease.hardware_address.to_ascii_lowercase();
        if let Some(id) = device_with(&self.db, &address)?
            && self.only_seen_again(id, &address, lease, at)?
        {
            self.seen.insert(id, at);
            return self.recorded_device(id);
        }
        self.unsynced(|store| {
            let at = at.to_string();
            let tx = store.db.transaction()?;
            let known = device_with(&tx, &address)?;
            let new = known.is_none();
            let id = match known {
                Some(id) => {
                    tx.execute(
                        "UPDATE seen_devices
                         SET ip_address = ?2, hostname = coalesce(?3, hostname), last_seen = ?4
                         WHERE id = ?1",
                        params![id, lease.ip_address, lease.hostname, at],
                    )?;
                    id
                }
                None => insert_device(&tx, &address, Some(&lease.ip_address), lease.hostname.as_deref(), &at)?,
            };
            // What its DHCP client sent, when the HAL heard it ask (#224); a lease without it keeps what
            // was heard before.
            if let Some(client) = &lease.client {
                tx.execute(
                    "UPDATE seen_devices SET vendor_class = ?2, parameter_request_list = ?3 WHERE id = ?1",
                    params![id, client.vendor_class, requested(&client.parameter_request_list)],
                )?;
            }
            // One only told again may be from before a device was forgotten; of a device nobody had seen, it says
            // that it has an address.
            if lease.granted.is_some() || new {
                tx.execute(
                    "UPDATE seen_devices SET first_leased = coalesce(first_leased, ?2) WHERE id = ?1",
                    params![id, at],
                )?;
            }
            // A switch or an access point that asks for an address is where its lease is now.
            tx.execute(
                "UPDATE seen_infrastructure SET ip_address = ?2 WHERE hardware_address = ?1",
                params![address, lease.ip_address],
            )?;
            tx.commit()?;
            store.seen.remove(&id);
            store.recorded_device(id)
        })
    }

    fn record_heard_device(
        &mut self,
        hardware_address: &str,
        ip_address: Option<&str>,
        at: jiff::Timestamp,
    ) -> Result<Option<SeenDevice>, StoreError> {
        self.unsynced(|store| {
            let address = hardware_address.to_ascii_lowercase();
            let tx = store.db.transaction()?;
            let infrastructure: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM seen_infrastructure WHERE hardware_address = ?1)",
                [&address],
                |r| r.get(0),
            )?;
            if infrastructure || device_with(&tx, &address)?.is_some() {
                return Ok(None);
            }
            let id = insert_device(&tx, &address, ip_address, None, &at.to_string())?;
            tx.commit()?;
            store.recorded_device(id).map(Some)
        })
    }

    fn record_found_device(&mut self, found: &Found, at: jiff::Timestamp) -> Result<(SeenDevice, bool), StoreError> {
        self.unsynced(|store| {
            let address = found.hardware_address.to_ascii_lowercase();
            let tx = store.db.transaction()?;
            let (id, new) = match device_with(&tx, &address)? {
                Some(id) => {
                    tx.execute(
                        "UPDATE seen_devices SET hostname = coalesce(hostname, ?2) WHERE id = ?1",
                        params![id, found.name],
                    )?;
                    (id, false)
                }
                None => {
                    let ip_address = found.ip_address.to_string();
                    (insert_device(&tx, &address, Some(&ip_address), found.name.as_deref(), &at.to_string())?, true)
                }
            };
            tx.commit()?;
            let seen = store.recorded_device(id)?;
            Ok((seen, new))
        })
    }

    fn record_device_anew(&mut self, id: &DeviceId, at: jiff::Timestamp) -> Result<SeenDevice, StoreError> {
        let row = id.0.parse::<i64>().map_err(|_| StoreError(format!("no device {id} to record anew")))?;
        let changed = self.db.execute(
            "UPDATE seen_devices SET generation = generation + 1, first_seen = ?2, last_seen = ?2, first_leased = NULL
             WHERE id = ?1",
            params![row, at.to_string()],
        )?;
        if changed == 0 {
            return Err(StoreError(format!("no device {id} to record anew")));
        }
        self.seen.remove(&row);
        self.recorded_device(row)
    }

    fn remove_infrastructure(&mut self, id: &InfrastructureId) -> Result<(), StoreError> {
        let Ok(row) = id.0.parse::<i64>() else { return Ok(()) };
        self.db.execute("DELETE FROM seen_infrastructure WHERE id = ?1", [row])?;
        Ok(())
    }

    fn record_infrastructure_anew(
        &mut self,
        id: &InfrastructureId,
        at: jiff::Timestamp,
    ) -> Result<SeenInfrastructure, StoreError> {
        let row = id.0.parse::<i64>().map_err(|_| StoreError(format!("no item {id} to record anew")))?;
        let activated = self.state()?.activated;
        self.db.execute(
            "UPDATE seen_infrastructure SET generation = generation + 1, first_seen = ?2, last_seen = ?2,
                 found_after_activate = ?3
             WHERE id = ?1",
            params![row, at.to_string(), activated],
        )?;
        self.select_infrastructure("WHERE id = ?1", [row])?
            .into_iter()
            .next()
            .ok_or_else(|| StoreError(format!("no item {id} to record anew")))
    }

    fn seen_infrastructure(&self) -> Result<Vec<SeenInfrastructure>, StoreError> {
        self.select_infrastructure("ORDER BY id", [])
    }

    fn seen_infrastructure_item(&self, id: &InfrastructureId) -> Result<Option<SeenInfrastructure>, StoreError> {
        match id.0.parse::<i64>() {
            Ok(rowid) => Ok(self.select_infrastructure("WHERE id = ?1", [rowid])?.into_iter().next()),
            Err(_) => Ok(None),
        }
    }

    fn record_infrastructure(
        &mut self,
        found: &Found,
        kind: InfrastructureKind,
        at: jiff::Timestamp,
    ) -> Result<SeenInfrastructure, StoreError> {
        self.unsynced(|store| {
            let address = found.hardware_address.to_ascii_lowercase();
            let activated = store.state()?.activated;
            store.db.execute(
                "INSERT INTO seen_infrastructure (hardware_address, kind, ip_address, name, model, first_seen, last_seen,
                     found_after_activate)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)
                 ON CONFLICT (hardware_address) DO UPDATE SET
                     kind = excluded.kind,
                     ip_address = excluded.ip_address,
                     name = coalesce(excluded.name, name),
                     model = coalesce(excluded.model, model),
                     last_seen = excluded.last_seen",
                params![
                    address,
                    kind.as_str(),
                    found.ip_address.to_string(),
                    found.name,
                    found.model,
                    at.to_string(),
                    activated
                ],
            )?;
            store.select_infrastructure("WHERE hardware_address = ?1", [&address])?
                .into_iter()
                .next()
                .ok_or_else(|| StoreError(format!("infrastructure {address} vanished")))
        })
    }

    fn record_heard_infrastructure(
        &mut self,
        hardware_address: &str,
        kind: InfrastructureKind,
        heard: &HeardItem<'_>,
        at: jiff::Timestamp,
    ) -> Result<Option<SeenInfrastructure>, StoreError> {
        self.unsynced(|store| {
            let address = hardware_address.to_ascii_lowercase();
            // Asked first: an insert that comes to nothing is a write all the same.
            let known: bool = store.db.query_row(
                "SELECT EXISTS (SELECT 1 FROM seen_infrastructure WHERE hardware_address = ?1)",
                [&address],
                |r| r.get(0),
            )?;
            if known {
                store.db.execute(
                    "UPDATE seen_infrastructure SET name = coalesce(name, ?2), model = coalesce(model, ?3)
                     WHERE hardware_address = ?1
                     AND ((name IS NULL AND ?2 IS NOT NULL) OR (model IS NULL AND ?3 IS NOT NULL))",
                    params![address, heard.name, heard.model],
                )?;
                return Ok(None);
            }
            let activated = store.state()?.activated;
            store.db.execute(
                "INSERT INTO seen_infrastructure (hardware_address, kind, ip_address, name, model, first_seen, last_seen,
                     found_after_activate)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
                params![address, kind.as_str(), heard.ip_address, heard.name, heard.model, at.to_string(), activated],
            )?;
            Ok(store.select_infrastructure("WHERE hardware_address = ?1", [&address])?.into_iter().next())
        })
    }

    fn take_infrastructure_for(
        &mut self,
        hardware_address: &str,
        kind: InfrastructureKind,
        model: &str,
        name: Option<&str>,
    ) -> Result<bool, StoreError> {
        self.unsynced(|store| {
            let changed = store.db.execute(
                "UPDATE seen_infrastructure SET kind = ?2, model = ?3, name = coalesce(?4, name)
                 WHERE hardware_address = ?1 AND model IS NOT ?3",
                params![hardware_address.to_ascii_lowercase(), kind.as_str(), model, name],
            )?;
            Ok(changed > 0)
        })
    }

    fn record_radius_request(
        &mut self,
        ip_address: &str,
        at: jiff::Timestamp,
    ) -> Result<Vec<SeenInfrastructure>, StoreError> {
        self.unsynced(|store| {
            store.db.execute(
                "UPDATE seen_infrastructure SET radius_asked = ?2 WHERE ip_address = ?1 AND radius_asked IS NULL",
                params![ip_address, at.to_string()],
            )?;
            store.select_infrastructure("WHERE ip_address = ?1 ORDER BY id", [ip_address])
        })
    }

    fn record_connected_unasked(&mut self, id: &InfrastructureId, at: jiff::Timestamp) -> Result<(), StoreError> {
        self.unsynced(|store| {
            let Ok(rowid) = id.0.parse::<i64>() else { return Ok(()) };
            store.db.execute(
                "UPDATE seen_infrastructure SET connected_unasked = ?2 WHERE id = ?1 AND connected_unasked IS NULL",
                params![rowid, at.to_string()],
            )?;
            Ok(())
        })
    }

    fn record_over_wifi(&mut self, id: &InfrastructureId) -> Result<(), StoreError> {
        self.unsynced(|store| {
            let Ok(rowid) = id.0.parse::<i64>() else { return Ok(()) };
            store
                .db
                .execute("UPDATE seen_infrastructure SET over_wifi = 1 WHERE id = ?1 AND NOT over_wifi", [rowid])?;
            Ok(())
        })
    }

    fn held_links(&self) -> Result<BTreeMap<InfrastructureId, crate::wiring::Link>, StoreError> {
        let mut statement = self.db.prepare_cached("SELECT item, link FROM held_links")?;
        let rows = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut held = BTreeMap::new();
        for row in rows {
            let (item, link) = row?;
            held.insert(InfrastructureId(item), serde_json::from_str(&link)?);
        }
        Ok(held)
    }

    fn save_held_links(&mut self, held: &BTreeMap<InfrastructureId, crate::wiring::Link>) -> Result<(), StoreError> {
        self.unsynced(|store| {
            let tx = store.db.transaction()?;
            tx.execute("DELETE FROM held_links", [])?;
            for (item, link) in held {
                tx.execute(
                    "INSERT INTO held_links (item, link) VALUES (?1, ?2)",
                    params![item.0, serde_json::to_string(link)?],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    fn speed_results(&self) -> Result<BTreeMap<String, SpeedResult>, StoreError> {
        let mut statement = self.db.prepare_cached("SELECT target, result FROM speed_results")?;
        let rows = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut results = BTreeMap::new();
        for row in rows {
            let (target, result) = row?;
            results.insert(target, serde_json::from_str(&result)?);
        }
        Ok(results)
    }

    fn save_speed_result(&mut self, target: &str, result: &SpeedResult) -> Result<(), StoreError> {
        self.unsynced(|store| {
            store.db.execute(
                "INSERT INTO speed_results (target, result) VALUES (?1, ?2)
                 ON CONFLICT (target) DO UPDATE SET result = excluded.result",
                params![target, serde_json::to_string(result)?],
            )?;
            Ok(())
        })
    }

    fn kept_plugins(&self) -> Result<BTreeMap<PluginId, KeptPlugin>, StoreError> {
        let mut statement = self.db.prepare_cached("SELECT id, version, failed, erase, filter FROM plugins")?;
        let rows = statement.query_map([], |r| {
            let version =
                |column| Ok::<_, rusqlite::Error>(r.get::<_, Option<String>>(column)?.and_then(|v| v.parse().ok()));
            // One that a later Wrenway wrote and this one can't read is said again by the plugin.
            let filter = r.get::<_, Option<String>>(4)?.and_then(|filter| serde_json::from_str(&filter).ok());
            let kept = KeptPlugin { version: version(1)?, failed: version(2)?, erase: r.get(3)?, filter };
            Ok((r.get::<_, String>(0)?, kept))
        })?;
        let rows: Vec<(String, KeptPlugin)> = rows.collect::<Result<_, _>>()?;
        // Every id was one when it was kept.
        Ok(rows.into_iter().filter_map(|(id, kept)| Some((id.parse().ok()?, kept))).collect())
    }

    fn keep_plugin(&mut self, id: &PluginId, kept: &KeptPlugin) -> Result<(), StoreError> {
        let version = |version: &Option<PluginVersion>| version.as_ref().map(|v| v.as_str().to_owned());
        let filter = kept.filter.as_ref().map(serde_json::to_string).transpose()?;
        self.db.execute(
            "INSERT INTO plugins (id, version, failed, erase, filter) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET version = excluded.version, failed = excluded.failed,
                 erase = excluded.erase, filter = excluded.filter",
            params![id.as_str(), version(&kept.version), version(&kept.failed), kept.erase, filter],
        )?;
        Ok(())
    }

    fn forget_plugin(&mut self, id: &PluginId) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM plugins WHERE id = ?1", [id.as_str()])?;
        Ok(())
    }

    fn plugin_index_serial(&self) -> Result<u64, StoreError> {
        let serial: i64 = self.db.query_row("SELECT plugin_index FROM plugin_serials", [], |r| r.get(0))?;
        Ok(u64::try_from(serial).unwrap_or(0))
    }

    fn save_plugin_index_serial(&mut self, serial: u64) -> Result<(), StoreError> {
        let serial = i64::try_from(serial).map_err(|_| StoreError(format!("no serial for an index: {serial}")))?;
        self.db.execute("UPDATE plugin_serials SET plugin_index = ?1", [serial])?;
        Ok(())
    }

    fn next_plugin_area(&mut self, told: u64) -> Result<u64, StoreError> {
        let told = i64::try_from(told).unwrap_or(0);
        let sql = "UPDATE plugin_serials SET area = max(area, ?1) + 1 RETURNING area";
        let next: i64 = self.db.query_row(sql, [told], |r| r.get(0))?;
        Ok(next.unsigned_abs())
    }

    fn keep_icon(&mut self, hash: &str, png: &[u8], at: Option<jiff::Timestamp>) -> Result<bool, StoreError> {
        let at = at.map(|at| at.to_string());
        let tx = self.db.transaction()?;
        let kept: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM icons WHERE hash = ?1)", [hash], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO icons (hash, png, kept_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (hash) DO UPDATE SET kept_at = excluded.kept_at",
            params![hash, png, at],
        )?;
        tx.commit()?;
        Ok(!kept)
    }

    fn icon(&self, hash: &str) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.db.query_row("SELECT png FROM icons WHERE hash = ?1", [hash], |r| r.get(0)).optional()?)
    }

    fn icons(&self) -> Result<std::collections::BTreeSet<String>, StoreError> {
        let mut statement = self.db.prepare_cached("SELECT hash FROM icons")?;
        let hashes = statement.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(hashes)
    }

    fn remove_unnamed_icons(&mut self, uploaded_before: Option<jiff::Timestamp>) -> Result<Vec<String>, StoreError> {
        let tx = self.db.transaction()?;
        let candidates: Vec<String> = {
            let mut statement = tx.prepare("SELECT hash, kept_at FROM icons ORDER BY hash")?;
            let rows = statement
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            rows.into_iter()
                .filter(|(_, at)| match uploaded_before {
                    None => true,
                    Some(before) => {
                        at.as_deref().and_then(|at| at.parse::<jiff::Timestamp>().ok()).is_some_and(|at| at < before)
                    }
                })
                .map(|(hash, _)| hash)
                .collect()
        };
        if candidates.is_empty() {
            return Ok(vec![]);
        }
        // What the current state and every revision name, read from their saved text: a name found in
        // it anywhere keeps its image, so an image is never removed while anything may name it.
        let mut named = std::collections::BTreeSet::new();
        {
            let mut statement = tx.prepare("SELECT document FROM state UNION ALL SELECT document FROM revisions")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                named_uploads(&row.get::<_, String>(0)?, &mut named);
            }
        }
        let unnamed: Vec<String> = candidates.into_iter().filter(|hash| !named.contains(hash)).collect();
        for hash in &unnamed {
            tx.execute("DELETE FROM icons WHERE hash = ?1", [hash])?;
        }
        tx.commit()?;
        Ok(unnamed)
    }
}

/// Adds to `named` the hash of every uploaded icon the saved text `document` names (`upload:` and
/// a hash), wherever it is.
fn named_uploads(document: &str, named: &mut std::collections::BTreeSet<String>) {
    let prefix = crate::state::icons::UPLOAD;
    for (at, _) in document.match_indices(prefix) {
        let start = at + prefix.len();
        if let Some(hash) = document.get(start..start + 64).filter(|hash| crate::uploads::is_hash(hash)) {
            named.insert(hash.to_owned());
        }
    }
}

#[cfg(test)]
mod tests;
