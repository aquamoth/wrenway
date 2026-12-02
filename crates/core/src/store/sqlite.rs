use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use wrenway_hal::Lease;

use super::{Store, StoreError, Window, WindowAfter};
use crate::{
    observations::{SeenDevice, SeenInfrastructure},
    resources::{Author, Revision, RevisionId, RevisionStatus, Via},
    scan::Found,
    state::{AccountId, DeviceId, InfrastructureId, InfrastructureKind, State, WizardPlace},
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
];

/// The version of the store's schema this core knows: how many migrations it has. A store made by a
/// newer core has more, and this core can't open it.
pub const SCHEMA_VERSION: usize = MIGRATIONS.len();

/// The store on SQLite. One connection; the engine serialises the calls.
pub struct SqliteStore {
    db: Connection,
}

impl SqliteStore {
    /// Opens the database file, creating it and its directory when missing, and brings its
    /// schema up to date.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError(format!("{}: {e}", dir.display())))?;
        }
        Self::migrated(Connection::open(path)?)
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
        Ok(SqliteStore { db })
    }

    /// The device the store keeps as `id`, as it recorded it: one whose hardware address is a switch's
    /// or an access point's too.
    fn recorded_device(&self, id: i64) -> Result<SeenDevice, StoreError> {
        let sql = "SELECT id, ip_address, hostname, first_seen, last_seen FROM seen_devices WHERE id = ?1";
        let row = self.db.query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        self.seen_device_from(row)
    }

    /// The seen devices whose rows match `filter` (an SQL condition), in the order they were first
    /// seen: devices only, so none of them has a hardware address a scan found as a switch's or an
    /// access point's (see [`Store::seen_devices`]).
    fn select_seen_devices(&self, filter: &str, params: impl rusqlite::Params) -> Result<Vec<SeenDevice>, StoreError> {
        let sql = format!(
            "SELECT id, ip_address, hostname, first_seen, last_seen FROM seen_devices
             WHERE id NOT IN (
                 SELECT device_id FROM seen_hardware_addresses
                 WHERE hardware_address IN (SELECT hardware_address FROM seen_infrastructure)
             )
             AND ({filter})
             ORDER BY id"
        );
        let mut statement = self.db.prepare_cached(&sql)?;
        let rows = statement
            .query_map(params, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<Result<Vec<_>, _>>()?;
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
            "SELECT id, kind, hardware_address, ip_address, name, model, first_seen, last_seen FROM seen_infrastructure {tail}"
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
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, kind, hardware_address, ip_address, name, model, first_seen, last_seen)| {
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
                })
            })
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
        (id, ip_address, hostname, first_seen, last_seen): (i64, Option<String>, Option<String>, String, String),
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
            last_seen: timestamp(&last_seen)?,
        })
    }
}

/// Makes `document` the current state.
fn write_state(db: &Connection, document: &str) -> Result<(), StoreError> {
    db.execute(
        "INSERT INTO state (id, document) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET document = excluded.document",
        [document],
    )?;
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
    ip_address: &str,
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
        write_state(&self.db, &serde_json::to_string(state)?)
    }

    fn image(&mut self) -> Result<Vec<u8>, StoreError> {
        Ok(self.db.serialize(rusqlite::MAIN_DB)?.to_vec())
    }

    fn save_revision(
        &mut self,
        state: &State,
        made: &RevisionStatus,
        window: WindowAfter,
    ) -> Result<Revision, StoreError> {
        let document = serde_json::to_string(state)?;
        let tx = self.db.transaction()?;
        // The newest revision so far: the one a window that opens now reverts to.
        let before: Option<i64> = tx.query_row("SELECT max(id) FROM revisions", [], |r| r.get(0))?;
        write_state(&tx, &document)?;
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
        match window {
            WindowAfter::Unchanged => {}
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
        self.select_revisions("ORDER BY id", [])
    }

    fn latest_revisions(&self, before: Option<RevisionId>, limit: usize) -> Result<Vec<Revision>, StoreError> {
        // Past the largest number SQLite has, "before" means every revision.
        let before = before.and_then(|id| i64::try_from(id.0).ok()).unwrap_or(i64::MAX);
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.select_revisions("WHERE id < ?1 ORDER BY id DESC LIMIT ?2", params![before, limit])
    }

    fn revisions_after(&self, id: RevisionId) -> Result<Vec<Revision>, StoreError> {
        // Past the largest number SQLite has, there is none after it.
        let Ok(id) = i64::try_from(id.0) else { return Ok(vec![]) };
        self.select_revisions("WHERE id > ?1 ORDER BY id", [id])
    }

    fn revision_state(&self, id: RevisionId) -> Result<Option<State>, StoreError> {
        let Ok(id) = i64::try_from(id.0) else { return Ok(None) };
        let document: Option<String> =
            self.db.query_row("SELECT document FROM revisions WHERE id = ?1", [id], |r| r.get(0)).optional()?;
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
        self.db.execute("DELETE FROM confirm_window", [])?;
        Ok(())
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

    fn end_sessions_on(&mut self, device: &DeviceId) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM sessions WHERE device = ?1", [&device.0])?;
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

    fn seen_devices(&self) -> Result<Vec<SeenDevice>, StoreError> {
        self.select_seen_devices("TRUE", [])
    }

    fn seen_device(&self, id: &DeviceId) -> Result<Option<SeenDevice>, StoreError> {
        match id.0.parse::<i64>() {
            Ok(rowid) => Ok(self.select_seen_devices("id = ?1", [rowid])?.into_iter().next()),
            Err(_) => Ok(None),
        }
    }

    fn seen_device_at(&self, ip_address: &str) -> Result<Option<SeenDevice>, StoreError> {
        // Compared as times, not as text: RFC 3339 text with and without fractions of a second
        // doesn't sort in time order.
        let holders = self.select_seen_devices("ip_address = ?1", [ip_address])?;
        Ok(holders.into_iter().max_by_key(|d| d.last_seen))
    }

    fn record_lease(&mut self, lease: &Lease, at: jiff::Timestamp) -> Result<SeenDevice, StoreError> {
        let address = lease.hardware_address.to_ascii_lowercase();
        let at = at.to_string();
        let tx = self.db.transaction()?;
        let id = match device_with(&tx, &address)? {
            Some(id) => {
                tx.execute(
                    "UPDATE seen_devices
                     SET ip_address = ?2, hostname = coalesce(?3, hostname), last_seen = ?4
                     WHERE id = ?1",
                    params![id, lease.ip_address, lease.hostname, at],
                )?;
                id
            }
            None => insert_device(&tx, &address, &lease.ip_address, lease.hostname.as_deref(), &at)?,
        };
        // A switch or an access point that asks for an address is where its lease is now.
        tx.execute(
            "UPDATE seen_infrastructure SET ip_address = ?2 WHERE hardware_address = ?1",
            params![address, lease.ip_address],
        )?;
        tx.commit()?;
        self.recorded_device(id)
    }

    fn record_found_device(&mut self, found: &Found, at: jiff::Timestamp) -> Result<(SeenDevice, bool), StoreError> {
        let address = found.hardware_address.to_ascii_lowercase();
        let tx = self.db.transaction()?;
        let (id, new) = match device_with(&tx, &address)? {
            Some(id) => (id, false),
            None => {
                let ip_address = found.ip_address.to_string();
                (insert_device(&tx, &address, &ip_address, found.name.as_deref(), &at.to_string())?, true)
            }
        };
        tx.commit()?;
        let seen = self.recorded_device(id)?;
        Ok((seen, new))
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
        let address = found.hardware_address.to_ascii_lowercase();
        self.db.execute(
            "INSERT INTO seen_infrastructure (hardware_address, kind, ip_address, name, model, first_seen, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT (hardware_address) DO UPDATE SET
                 kind = excluded.kind,
                 ip_address = excluded.ip_address,
                 name = coalesce(excluded.name, name),
                 model = coalesce(excluded.model, model),
                 last_seen = excluded.last_seen",
            params![address, kind.as_str(), found.ip_address.to_string(), found.name, found.model, at.to_string()],
        )?;
        self.select_infrastructure("WHERE hardware_address = ?1", [&address])?
            .into_iter()
            .next()
            .ok_or_else(|| StoreError(format!("infrastructure {address} vanished")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        resources::{RevisionStatus, Via},
        state::{DeviceSpec, GroupId, Step},
    };

    fn lease(mac: &str, ip: &str, hostname: Option<&str>) -> Lease {
        Lease { hardware_address: mac.into(), ip_address: ip.into(), hostname: hostname.map(Into::into) }
    }

    fn at(text: &str) -> jiff::Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn a_fresh_store_has_the_empty_state_and_no_devices() {
        let store = SqliteStore::open_in_memory().unwrap();

        assert_eq!(store.state().unwrap(), State::default());
        assert_eq!(store.seen_devices().unwrap(), vec![]);
    }

    #[test]
    fn the_state_reads_back_as_it_was_saved() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let mut state = State::default();
        state.devices.insert(
            DeviceId("1".into()),
            DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted(), paused: false },
        );

        store.save_state(&state).unwrap();
        store.save_state(&state).unwrap();

        assert_eq!(store.state().unwrap(), state);
    }

    #[test]
    fn a_store_opens_from_its_image_as_it_was_and_an_older_one_is_brought_up_to_date() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let mut state = State::default();
        state.devices.insert(
            DeviceId("1".into()),
            DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted(), paused: false },
        );
        store.save_state(&state).unwrap();
        let mut older = Connection::open_in_memory().unwrap();
        older.execute_batch(MIGRATIONS[0]).unwrap();
        older.pragma_update(None, "user_version", 1).unwrap();
        let older = older.serialize(rusqlite::MAIN_DB).unwrap().to_vec();

        let opened = SqliteStore::from_image(&store.image().unwrap()).unwrap();
        let brought = SqliteStore::from_image(&older).unwrap();

        assert_eq!(opened.state().unwrap(), state);
        assert_eq!(brought.state().unwrap(), State::default());
        assert_eq!(brought.revisions().unwrap(), vec![], "its migrations ran: History's table is there");
        assert!(SqliteStore::from_image(b"a photo of the cat").and_then(|s| s.state()).is_err());
    }

    #[test]
    fn a_lease_for_a_new_hardware_address_is_a_new_device_first_seen_then() {
        let mut store = SqliteStore::open_in_memory().unwrap();

        let seen = store
            .record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
            .unwrap();

        assert_eq!(
            seen,
            SeenDevice {
                id: seen.id.clone(),
                hardware_addresses: vec!["02:00:00:00:00:01".into()],
                ip_address: Some("192.0.2.10".into()),
                hostname: Some("tablet".into()),
                first_seen: at("2030-01-01T10:00:00Z"),
                last_seen: at("2030-01-01T10:00:00Z"),
            }
        );
        assert_eq!(store.seen_devices().unwrap(), vec![seen.clone()]);
        assert_eq!(store.seen_device(&seen.id).unwrap(), Some(seen));
    }

    #[test]
    fn a_lease_for_a_known_hardware_address_is_the_same_device_seen_again() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let first = store
            .record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
            .unwrap();

        // Upper case is the same address; a lease without a hostname keeps the one it gave before.
        let again = store
            .record_lease(
                &lease("02:00:00:00:00:01".to_uppercase().as_str(), "192.0.2.11", None),
                at("2030-01-02T10:00:00Z"),
            )
            .unwrap();

        assert_eq!(again.id, first.id);
        assert_eq!(again.first_seen, at("2030-01-01T10:00:00Z"));
        assert_eq!(again.last_seen, at("2030-01-02T10:00:00Z"));
        assert_eq!(again.ip_address.as_deref(), Some("192.0.2.11"));
        assert_eq!(again.hostname.as_deref(), Some("tablet"));
        assert_eq!(store.seen_devices().unwrap().len(), 1);
    }

    #[test]
    fn devices_are_listed_in_the_order_they_were_first_seen_each_with_an_id_of_its_own() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let a =
            store.record_lease(&lease("02:00:00:00:00:02", "192.0.2.10", None), at("2030-01-01T10:00:00Z")).unwrap();
        let b =
            store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.11", None), at("2030-01-01T11:00:00Z")).unwrap();

        assert_ne!(a.id, b.id);
        let ids: Vec<_> = store.seen_devices().unwrap().into_iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![a.id, b.id]);
    }

    #[test]
    fn an_address_belongs_to_the_device_whose_latest_lease_has_it() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let tablet =
            store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", None), at("2030-01-01T10:00:00Z")).unwrap();
        let laptop =
            store.record_lease(&lease("02:00:00:00:00:02", "192.0.2.11", None), at("2030-01-01T10:00:00Z")).unwrap();

        assert_eq!(store.seen_device_at("192.0.2.10").unwrap().map(|d| d.id), Some(tablet.id.clone()));
        assert_eq!(store.seen_device_at("192.0.2.11").unwrap().map(|d| d.id), Some(laptop.id.clone()));
        assert_eq!(store.seen_device_at("192.0.2.12").unwrap(), None);

        // The tablet left and its address went to a phone. The tablet's latest lease still has it,
        // but the phone's is newer: the address is the phone's now.
        let phone =
            store.record_lease(&lease("02:00:00:00:00:03", "192.0.2.10", None), at("2030-01-02T10:00:00.5Z")).unwrap();
        assert_eq!(store.seen_device_at("192.0.2.10").unwrap().map(|d| d.id), Some(phone.id));
        // And back to the tablet, a second later, but a shorter time to write.
        store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", None), at("2030-01-02T10:00:01Z")).unwrap();
        assert_eq!(store.seen_device_at("192.0.2.10").unwrap().map(|d| d.id), Some(tablet.id));
    }

    #[test]
    fn an_id_the_store_never_gave_is_no_device() {
        let store = SqliteStore::open_in_memory().unwrap();

        assert_eq!(store.seen_device(&DeviceId("42".into())).unwrap(), None);
        assert_eq!(store.seen_device(&DeviceId("not-a-number".into())).unwrap(), None);
    }

    fn found(mac: &str, ip: &str, name: Option<&str>, model: Option<&str>) -> Found {
        Found {
            ip_address: ip.parse().unwrap(),
            hardware_address: mac.into(),
            kind: None,
            name: name.map(Into::into),
            model: model.map(Into::into),
        }
    }

    #[test]
    fn a_device_a_scan_found_is_a_new_device_at_the_address_it_was_found_at() {
        let mut store = SqliteStore::open_in_memory().unwrap();

        let (seen, new) = store
            .record_found_device(
                &found("02:00:00:00:00:31", "192.0.2.31", Some("printer"), None),
                at("2030-01-01T10:00:00Z"),
            )
            .unwrap();

        assert!(new);
        assert_eq!(
            seen,
            SeenDevice {
                id: seen.id.clone(),
                hardware_addresses: vec!["02:00:00:00:00:31".into()],
                ip_address: Some("192.0.2.31".into()),
                hostname: Some("printer".into()),
                first_seen: at("2030-01-01T10:00:00Z"),
                last_seen: at("2030-01-01T10:00:00Z"),
            }
        );
        assert_eq!(store.seen_devices().unwrap(), vec![seen]);
    }

    #[test]
    fn a_device_a_scan_finds_that_had_a_lease_is_left_as_it_is() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let leased = store
            .record_lease(&lease("02:00:00:00:00:31", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
            .unwrap();

        let (seen, new) = store
            .record_found_device(
                &found("02:00:00:00:00:31", "192.0.2.31", Some("other"), None),
                at("2030-01-02T10:00:00Z"),
            )
            .unwrap();

        assert!(!new);
        assert_eq!(seen, leased);
        assert_eq!(store.seen_devices().unwrap(), vec![leased]);
    }

    #[test]
    fn a_switch_a_scan_found_is_kept_and_found_again_with_what_it_answered_now() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        assert_eq!(store.seen_infrastructure().unwrap(), vec![]);

        let first = store
            .record_infrastructure(
                &found("02:00:00:00:00:21", "192.0.2.21", Some("hall-switch"), Some("Example GS-8")),
                InfrastructureKind::Switch,
                at("2030-01-01T10:00:00Z"),
            )
            .unwrap();
        assert_eq!(
            first,
            SeenInfrastructure {
                id: first.id.clone(),
                kind: InfrastructureKind::Switch,
                hardware_address: "02:00:00:00:00:21".into(),
                ip_address: "192.0.2.21".into(),
                name: Some("hall-switch".into()),
                model: Some("Example GS-8".into()),
                first_seen: at("2030-01-01T10:00:00Z"),
                last_seen: at("2030-01-01T10:00:00Z"),
            }
        );

        // Found again at another address, with no name this time: the name it gave is kept.
        let again = store
            .record_infrastructure(
                &found("02:00:00:00:00:21", "192.0.2.22", None, Some("Example GS-8 v2")),
                InfrastructureKind::Switch,
                at("2030-01-02T10:00:00Z"),
            )
            .unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.ip_address, "192.0.2.22");
        assert_eq!(again.name.as_deref(), Some("hall-switch"));
        assert_eq!(again.model.as_deref(), Some("Example GS-8 v2"));
        assert_eq!((again.first_seen, again.last_seen), (at("2030-01-01T10:00:00Z"), at("2030-01-02T10:00:00Z")));

        let access_point = store
            .record_infrastructure(
                &found("02:00:00:00:00:22", "192.0.2.23", None, None),
                InfrastructureKind::AccessPoint,
                at("2030-01-02T10:00:00Z"),
            )
            .unwrap();
        assert_eq!(store.seen_infrastructure().unwrap(), vec![again.clone(), access_point.clone()]);
        assert_eq!(store.seen_infrastructure_item(&access_point.id).unwrap(), Some(access_point));
        assert_eq!(store.seen_infrastructure_item(&InfrastructureId("42".into())).unwrap(), None);
        assert_eq!(store.seen_devices().unwrap(), vec![], "a switch is no device");
    }

    #[test]
    fn an_access_point_that_asked_for_an_address_is_no_device_once_a_scan_found_it_as_one() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let tablet = store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", None), at("2030-01-01T10:00:00Z"));
        let tablet = tablet.unwrap();
        let leased = store
            .record_lease(&lease("02:00:00:00:00:22", "192.0.2.22", Some("attic-ap")), at("2030-01-01T10:00:00Z"))
            .unwrap();
        assert_eq!(store.seen_devices().unwrap(), vec![tablet.clone(), leased.clone()]);

        store
            .record_infrastructure(
                &found("02:00:00:00:00:22", "192.0.2.22", Some("attic-ap"), None),
                InfrastructureKind::AccessPoint,
                at("2030-01-01T11:00:00Z"),
            )
            .unwrap();

        assert_eq!(store.seen_devices().unwrap(), vec![tablet], "only the tablet is a device");
        assert_eq!(store.seen_device(&leased.id).unwrap(), None);
        assert_eq!(store.seen_device_at("192.0.2.22").unwrap(), None);
        // Its next lease is still recorded, as the access point's.
        let again = store
            .record_lease(&lease("02:00:00:00:00:22", "192.0.2.23", Some("attic-ap")), at("2030-01-01T12:00:00Z"))
            .unwrap();
        assert_eq!((again.id, again.ip_address.as_deref()), (leased.id, Some("192.0.2.23")));
        assert_eq!(store.seen_devices().unwrap().len(), 1);
        assert_eq!(store.seen_infrastructure().unwrap()[0].ip_address, "192.0.2.23", "where its lease is now");
    }

    #[test]
    fn the_wizard_starts_at_its_first_step_and_its_place_reads_back_as_saved() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        assert_eq!(store.wizard_place().unwrap(), WizardPlace::default());
        let place = WizardPlace { step: Step::Password, furthest_step: Step::Ready };

        store.save_wizard_place(&place).unwrap();
        store.save_wizard_place(&place).unwrap();

        assert_eq!(store.wizard_place().unwrap(), place);
    }

    fn root_on_the_web() -> Author {
        Author { account: AccountId::root(), via: Via::Web }
    }

    /// A revision's when, who and summary: made at `at` by root through the web UI.
    fn made(at_text: &str, summary: &str) -> RevisionStatus {
        RevisionStatus {
            made_at: at(at_text),
            made_by: Some(root_on_the_web()),
            summary: summary.into(),
            same_as_now: true,
        }
    }

    fn activated() -> State {
        let mut state = State { activated: true, wan_port: Some(2), ..State::default() };
        state.devices.insert(
            DeviceId("1".into()),
            DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false },
        );
        state
    }

    #[test]
    fn a_fresh_store_has_no_revisions() {
        let store = SqliteStore::open_in_memory().unwrap();

        assert_eq!(store.revisions().unwrap(), vec![]);
        assert_eq!(store.revision_state(RevisionId(1)).unwrap(), None);
    }

    #[test]
    fn a_saved_revision_is_numbered_from_1_and_its_state_becomes_the_current_state() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let first = activated();
        let mut second = first.clone();
        second.wan_port = Some(4);

        let one =
            store.save_revision(&first, &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
        assert_eq!(store.state().unwrap(), first);
        let two = store
            .save_revision(&second, &made("2030-01-01T11:00:00Z", "WAN on port 4"), WindowAfter::Unchanged)
            .unwrap();

        assert_eq!(
            one,
            Revision {
                id: RevisionId(1),
                status: RevisionStatus {
                    made_at: at("2030-01-01T10:00:00Z"),
                    made_by: Some(root_on_the_web()),
                    summary: "Activated".into(),
                    same_as_now: true,
                },
            }
        );
        assert_eq!(two.id, RevisionId(2));
        let one_now = Revision { status: RevisionStatus { same_as_now: false, ..one.status.clone() }, ..one };
        assert_eq!(store.revisions().unwrap(), vec![one_now, two], "the appliance is no longer as at revision 1");
        assert_eq!(store.state().unwrap(), second);
        assert_eq!(store.revision_state(RevisionId(1)).unwrap(), Some(first), "each revision holds the whole state");
        assert_eq!(store.revision_state(RevisionId(2)).unwrap(), Some(second));
    }

    #[test]
    fn the_latest_revisions_come_newest_first_a_page_at_a_time() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        for summary in ["Activated", "WAN on port 4", "WAN on port 1"] {
            store.save_revision(&activated(), &made("2030-01-01T10:00:00Z", summary), WindowAfter::Unchanged).unwrap();
        }
        let ids = |page: Vec<Revision>| page.into_iter().map(|r| r.id.0).collect::<Vec<_>>();

        assert_eq!(ids(store.latest_revisions(None, 2).unwrap()), [3, 2]);
        assert_eq!(ids(store.latest_revisions(Some(RevisionId(2)), 2).unwrap()), [1], "the page before revision 2");
        assert_eq!(ids(store.latest_revisions(Some(RevisionId(1)), 2).unwrap()), Vec::<u64>::new());
        assert_eq!(ids(store.latest_revisions(None, 10).unwrap()), [3, 2, 1]);
        let newest = &store.latest_revisions(None, 1).unwrap()[0];
        assert_eq!(newest.status, made("2030-01-01T10:00:00Z", "WAN on port 1"), "with when, who and the summary");
    }

    #[test]
    fn a_listed_revision_says_whether_the_appliance_is_as_at_it_now() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let first = activated();
        let mut moved = first.clone();
        moved.wan_port = Some(4);
        store.save_revision(&first, &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
        store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "WAN on port 4"), WindowAfter::Unchanged).unwrap();
        let same = |store: &SqliteStore| {
            store
                .latest_revisions(None, 10)
                .unwrap()
                .into_iter()
                .map(|r| (r.id.0, r.status.same_as_now))
                .collect::<Vec<_>>()
        };
        assert_eq!(same(&store), [(2, true), (1, false)]);

        // Moved back by hand: a new revision, whose state is revision 1's again, as read back from it.
        let back = store.revision_state(RevisionId(1)).unwrap().unwrap();
        store.save_revision(&back, &made("2030-01-01T12:00:00Z", "WAN on port 2"), WindowAfter::Unchanged).unwrap();

        assert_eq!(same(&store), [(3, true), (2, false), (1, true)]);
        assert_eq!(store.revisions_after(RevisionId(1)).unwrap()[0].status.same_as_now, false, "every list says it");
    }

    #[test]
    fn the_revisions_after_one_come_oldest_first_however_many_there_are() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        for n in 1..=150 {
            store
                .save_revision(&activated(), &made("2030-01-01T10:00:00Z", &n.to_string()), WindowAfter::Unchanged)
                .unwrap();
        }
        let ids = |list: Vec<Revision>| list.into_iter().map(|r| r.id.0).collect::<Vec<_>>();

        assert_eq!(ids(store.revisions_after(RevisionId(1)).unwrap()), (2..=150).collect::<Vec<_>>());
        assert_eq!(store.revisions_after(RevisionId(149)).unwrap()[0].status.summary, "150");
        assert_eq!(ids(store.revisions_after(RevisionId(150)).unwrap()), Vec::<u64>::new());
    }

    #[test]
    fn a_revision_is_one_row_with_the_whole_state_and_no_session_or_anything_observed() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let seen = store
            .record_lease(&lease("02:00:00:00:4f:21", "192.0.2.77", Some("android-7f3a")), at("2030-01-01T09:30:00Z"))
            .unwrap();
        store.add_session("session-hash-5e1d", &AccountId::root(), None).unwrap();
        let mut state = activated();
        state
            .devices
            .insert(seen.id, DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false });

        store
            .save_revision(
                &state,
                &made("2030-01-01T10:00:00Z", "Moved device \"Kitchen tablet\" to Home"),
                WindowAfter::Unchanged,
            )
            .unwrap();

        // The stored row itself, every column of it, read past the store's own methods: they give a
        // revision back as a `State`, which has no place for a session or an observation, so only
        // the row can show that none was kept beside it.
        let stored = stored_rows(&store, "SELECT made_at, account, via, summary, document FROM revisions");
        assert_eq!(stored.len(), 1, "one row");
        let document = stored[0].rsplit('|').next().unwrap();
        assert_eq!(serde_json::from_str::<State>(document).unwrap(), state, "the whole state, as it was saved");
        for observed_or_signed_in in
            ["02:00:00:00:4f:21", "192.0.2.77", "android-7f3a", "2030-01-01T09:30:00Z", "session-hash-5e1d"]
        {
            assert!(
                !stored[0].contains(observed_or_signed_in),
                "{observed_or_signed_in} is in the revision: {}",
                stored[0]
            );
        }
    }

    /// Each row of `sql`'s answer, its columns joined by `|`.
    fn stored_rows(store: &SqliteStore, sql: &str) -> Vec<String> {
        let mut statement = store.db.prepare(sql).unwrap();
        let columns = statement.column_count();
        statement
            .query_map([], |r| (0..columns).map(|i| r.get::<_, String>(i)).collect::<Result<Vec<_>, _>>())
            .unwrap()
            .map(|row| row.unwrap().join("|"))
            .collect()
    }

    #[test]
    fn saving_the_state_alone_is_no_revision() {
        let mut store = SqliteStore::open_in_memory().unwrap();

        store.save_state(&activated()).unwrap();

        assert_eq!(store.revisions().unwrap(), vec![]);
    }

    #[test]
    fn revisions_are_still_there_when_the_file_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let saved = {
            let mut store = SqliteStore::open(&path).unwrap();
            store
                .save_revision(&activated(), &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged)
                .unwrap()
        };

        let store = SqliteStore::open(&path).unwrap();

        assert_eq!(store.revisions().unwrap(), vec![saved]);
        assert_eq!(store.state().unwrap(), activated());
    }

    // ---- the confirm window ----

    /// An activated store with revision 1, and a second state that differs from it: the WAN on port 4.
    fn with_revision_1() -> (SqliteStore, State) {
        let mut store = SqliteStore::open_in_memory().unwrap();
        store.save_revision(&activated(), &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
        let mut moved = activated();
        moved.wan_port = Some(4);
        (store, moved)
    }

    #[test]
    fn a_pending_revision_is_applied_at_once_and_opens_the_window_which_reverts_to_the_revision_before_it() {
        let (mut store, moved) = with_revision_1();
        assert_eq!(store.window().unwrap(), None, "no window until a revision is pending");

        let pending = store
            .save_revision(
                &moved,
                &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"),
                WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") },
            )
            .unwrap();

        assert_eq!(pending.id, RevisionId(2));
        assert_eq!(store.state().unwrap(), moved);
        assert_eq!(
            store.window().unwrap(),
            Some(Window { reverts_to: RevisionId(1), deadline: at("2030-01-01T11:01:30Z") })
        );
    }

    #[test]
    fn a_confirmed_window_is_gone_and_its_revision_stays_the_current_state() {
        let (mut store, moved) = with_revision_1();
        let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
        store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();

        store.close_window().unwrap();

        assert_eq!(store.window().unwrap(), None);
        assert_eq!(store.state().unwrap(), moved);
        assert_eq!(store.revisions().unwrap().len(), 2);
    }

    #[test]
    fn a_revert_by_the_appliance_is_a_revision_of_its_own_with_no_author_and_it_closes_the_window() {
        let (mut store, moved) = with_revision_1();
        let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
        store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();
        let by_itself = RevisionStatus {
            made_at: at("2030-01-01T11:01:30Z"),
            made_by: None,
            summary: "Reverted revision 2: nobody confirmed it".into(),
            same_as_now: true,
        };

        let revert = store.save_revision(&activated(), &by_itself, WindowAfter::Closed).unwrap();

        assert_eq!(revert, Revision { id: RevisionId(3), status: by_itself });
        assert_eq!(store.revisions().unwrap()[2], revert, "it reads back with no author");
        assert_eq!(store.state().unwrap(), activated());
        assert_eq!(store.window().unwrap(), None);
    }

    #[test]
    fn a_pending_revision_saved_while_the_window_is_open_joins_it_and_restarts_its_deadline() {
        let (mut store, moved) = with_revision_1();
        let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
        store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();
        let mut moved_again = moved.clone();
        moved_again.wan_port = Some(3);

        let joined = store
            .save_revision(
                &moved_again,
                &made("2030-01-01T11:01:00Z", "Set the WAN to port 3"),
                WindowAfter::Pending { deadline: at("2030-01-01T11:02:30Z") },
            )
            .unwrap();

        assert_eq!(joined.id, RevisionId(3));
        assert_eq!(store.state().unwrap(), moved_again);
        assert_eq!(
            store.window().unwrap(),
            Some(Window { reverts_to: RevisionId(1), deadline: at("2030-01-01T11:02:30Z") }),
            "it still reverts to the last confirmed revision"
        );
    }

    #[test]
    fn the_windows_deadline_can_move() {
        let (mut store, moved) = with_revision_1();
        let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
        store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();

        store.move_deadline(at("2030-01-01T09:01:30Z")).unwrap();

        assert_eq!(store.window().unwrap().map(|w| w.deadline), Some(at("2030-01-01T09:01:30Z")));
    }

    #[test]
    fn an_open_window_is_still_there_when_the_file_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        {
            let mut store = SqliteStore::open(&path).unwrap();
            store
                .save_revision(&activated(), &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged)
                .unwrap();
            let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
            store
                .save_revision(&activated(), &made("2030-01-01T11:00:00Z", "Rolled back to revision 1"), pending)
                .unwrap();
        }

        let store = SqliteStore::open(&path).unwrap();

        assert_eq!(
            store.window().unwrap(),
            Some(Window { reverts_to: RevisionId(1), deadline: at("2030-01-01T11:01:30Z") })
        );
    }

    #[test]
    fn revisions_saved_before_reverts_existed_keep_their_numbers_and_the_next_follows_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        {
            // A store as the core before this one left it: three migrations, and two revisions.
            let db = Connection::open(&path).unwrap();
            for migration in &MIGRATIONS[..3] {
                db.execute_batch(migration).unwrap();
            }
            db.pragma_update(None, "user_version", 3).unwrap();
            for summary in ["Activated", "Set the WAN to port 4"] {
                db.execute(
                    "INSERT INTO revisions (made_at, account, via, summary, document) VALUES (?1, 'root', 'web', ?2, ?3)",
                    params!["2030-01-01T10:00:00Z", summary, serde_json::to_string(&activated()).unwrap()],
                )
                .unwrap();
            }
        }

        let mut store = SqliteStore::open(&path).unwrap();
        let next = store
            .save_revision(
                &activated(),
                &made("2030-01-01T11:00:00Z", "Rolled back to revision 1"),
                WindowAfter::Unchanged,
            )
            .unwrap();

        let summaries: Vec<_> = store.revisions().unwrap().into_iter().map(|r| (r.id, r.status.summary)).collect();
        assert_eq!(
            summaries,
            [
                (RevisionId(1), "Activated".to_string()),
                (RevisionId(2), "Set the WAN to port 4".to_string()),
                (RevisionId(3), "Rolled back to revision 1".to_string())
            ]
        );
        assert_eq!(next.id, RevisionId(3));
        assert_eq!(store.revisions().unwrap()[0].status.made_by, Some(root_on_the_web()));
    }

    #[test]
    fn a_session_is_found_by_its_token_hash_and_only_by_it() {
        let mut store = SqliteStore::open_in_memory().unwrap();

        store.add_session("hash-1", &AccountId::root(), None).unwrap();

        assert_eq!(store.session_account("hash-1").unwrap(), Some(AccountId::root()));
        assert_eq!(store.session_account("hash-2").unwrap(), None);
    }

    #[test]
    fn ending_the_sessions_started_on_a_device_ends_those_alone() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let (tablet, laptop) = (DeviceId("1".into()), DeviceId("2".into()));
        store.add_session("on-the-tablet", &AccountId::root(), Some(&tablet)).unwrap();
        store.add_session("on-the-tablet-too", &AccountId::root(), Some(&tablet)).unwrap();
        store.add_session("on-the-laptop", &AccountId::root(), Some(&laptop)).unwrap();
        store.add_session("on-no-device", &AccountId::root(), None).unwrap();

        store.end_sessions_on(&tablet).unwrap();

        let signed_in = |hash| store.session_account(hash).unwrap().is_some();
        assert!(!signed_in("on-the-tablet") && !signed_in("on-the-tablet-too"));
        assert!(signed_in("on-the-laptop") && signed_in("on-no-device"));
    }

    #[test]
    fn everything_is_still_there_when_the_file_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deeper/store.sqlite");
        let mut state = State::default();
        let seen = {
            let mut store = SqliteStore::open(&path).unwrap();
            let seen = store
                .record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
                .unwrap();
            state.devices.insert(
                seen.id.clone(),
                DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted(), paused: false },
            );
            store.save_state(&state).unwrap();
            store.save_wizard_place(&WizardPlace { step: Step::Ready, furthest_step: Step::Ready }).unwrap();
            store.add_session("hash-1", &AccountId::root(), None).unwrap();
            let switch = found("02:00:00:00:00:21", "192.0.2.21", Some("hall-switch"), None);
            store.record_infrastructure(&switch, InfrastructureKind::Switch, at("2030-01-01T10:00:00Z")).unwrap();
            seen
        };

        let store = SqliteStore::open(&path).unwrap();

        assert_eq!(store.state().unwrap(), state);
        assert_eq!(store.seen_devices().unwrap(), vec![seen]);
        assert_eq!(store.wizard_place().unwrap().step, Step::Ready);
        assert_eq!(store.session_account("hash-1").unwrap(), Some(AccountId::root()));
        assert_eq!(store.seen_infrastructure().unwrap().len(), 1);
    }
}
