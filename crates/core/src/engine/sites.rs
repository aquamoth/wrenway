//! Counting which sites the devices use, and telling it (#390).
//!
//! While an access group asks for it ([`crate::state::GroupSpec::count_sites`]), the HAL is asked once a
//! minute what its devices carried to and from each server ([`COUNT_SITES_EVERY`]), which goes in the
//! sites' own file ([`crate::sites`]). The root account alone reads and erases it.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use jiff::{ToSpan, civil::Date};

use super::{watching::WATCHED_READ_WITHIN, *};
use crate::{
    resources::{Amount, DomainUsed, SiteDevice, SiteUsed, SitesPeriod, SitesUsed},
    sites::{self, Kept, Used, Whose},
    usage::{self, Of},
};

/// How often the HAL is asked: what a site carries is judged by the minute.
pub const COUNT_SITES_EVERY: Duration = Duration::from_secs(60);

impl Engine {
    /// Keeps the sites in the file at `path` from now on.
    pub fn keeps_sites_in(&self, path: &Path) {
        *lock(&self.sites) = Kept::at(path);
    }

    /// Asks the HAL every `every` what the devices carried to and from each server, for as long as the core
    /// runs.
    pub async fn keep_counting_sites(self: Arc<Self>, every: Duration) {
        let mut failing = false;
        loop {
            let started = tokio::time::Instant::now();
            match self.count_sites().await {
                Ok(()) => failing = false,
                Err(e) if !failing => {
                    failing = true;
                    tracing::warn!("the sites couldn't be counted: {e}");
                }
                Err(_) => {}
            }
            tokio::time::sleep_until(started + every).await;
        }
    }

    async fn count_sites(&self) -> Result<(), Error> {
        let state = self.store().state()?;
        if !state.groups.values().any(|group| group.count_sites) {
            return Ok(());
        }
        let Some(hal) = self.connection.lock().await.hal.clone() else { return Ok(()) };
        let read = async { tokio::try_join!(hal.now(), hal.server_counters()) };
        let late = |_| HalError::Failed(format!("it wasn't answered within {} s", WATCHED_READ_WITHIN.as_secs()));
        let (clock, carried) = tokio::time::timeout(WATCHED_READ_WITHIN, read).await.map_err(late)??;
        lock(&self.sites).count(&clock.now.0.to_zoned(state.time_zone()), &carried);
        Ok(())
    }

    /// Writes the sites counted since the last write, and lets go of what is too old. What can't be done
    /// now waits for the next time.
    pub(super) fn write_sites(&self) {
        let today = self.time_now().ok().map(|now| now.date());
        let mut sites = lock(&self.sites);
        let let_go = |sites: &mut Kept| today.map_or(Ok(()), |today| sites.let_go(today, Instant::now()));
        if let Err(e) = sites.write().and_then(|()| let_go(&mut sites)) {
            tracing::warn!("the sites can't be kept now: {e}");
        }
    }

    /// Which sites `of`, a device or an access group, used in the `period` that `date` is in: today,
    /// unless given.
    pub fn sites(
        &self,
        of: &Of,
        period: SitesPeriod,
        date: Option<Date>,
        by: Option<Author>,
    ) -> Result<SitesUsed, Error> {
        the_root(by, "see which sites are used")?;
        let whose = self.whose_sites(of)?;
        let today = self.time_now()?.date();
        let (from, until) = days(period, date.unwrap_or(today));
        let told = lock(&self.sites).told(&whose, from, until)?;
        let devices = match whose {
            Whose::Group(_) => Some(self.whose_addresses()?),
            Whose::Addresses(_) => None,
        };
        let mut sites: Vec<SiteUsed> = told
            .sites
            .into_iter()
            .map(|(site, used)| SiteUsed {
                name: sites::name_of(&site).to_string(),
                site,
                minutes: used.used.minutes,
                received_bytes: used.used.amount.received_bytes,
                sent_bytes: used.used.amount.sent_bytes,
                domains: domains(used.domains),
                devices: devices.as_ref().map(|whose| devices_of(used.addresses, whose)).unwrap_or_default(),
            })
            .collect();
        // The sort is stable: sites used as much stay in the order of their ids.
        sites.sort_by_key(|site| std::cmp::Reverse((site.minutes, site.received_bytes + site.sent_bytes)));
        Ok(SitesUsed { period, from, until, today, kept_since: told.kept_since, sites, other: told.other })
    }

    /// Erases what is kept of the sites `of`, a device or an access group, used.
    pub fn erase_sites(&self, of: &Of, by: Option<Author>) -> Result<(), Error> {
        the_root(by, "erase which sites were used")?;
        let whose = self.whose_sites(of)?;
        Ok(lock(&self.sites).erase(&whose)?)
    }

    /// Erases what is kept of the sites the devices of `addresses` used, which were forgotten.
    pub(super) fn forget_sites(&self, addresses: Vec<String>) {
        if let Err(e) = lock(&self.sites).forget(addresses) {
            tracing::warn!("the sites a forgotten device used can't be erased now: {e}");
        }
    }

    fn whose_sites(&self, of: &Of) -> Result<Whose, Error> {
        Ok(match self.whose(of)? {
            usage::Whose::Device { addresses, .. } => Whose::Addresses(addresses.into_iter().collect()),
            usage::Whose::Group(id) => Whose::Group(id.0),
            whose => unreachable!("sites are told of a device or an access group, not of {whose:?}"),
        })
    }
}

/// The first day of the `period` that `date` is in, and the day after its last.
fn days(period: SitesPeriod, date: Date) -> (Date, Date) {
    // Every such day can be told, and so can the week and the month it is in.
    let date = date.clamp(jiff::civil::date(1970, 1, 5), jiff::civil::date(9000, 1, 1));
    match period {
        SitesPeriod::Day => (date, date.saturating_add(1.day())),
        SitesPeriod::Week => {
            let monday = date.saturating_sub(i64::from(date.weekday().to_monday_zero_offset()).days());
            (monday, monday.saturating_add(1.week()))
        }
        SitesPeriod::Month => (date.first_of_month(), date.first_of_month().saturating_add(1.month())),
    }
}

fn domains(carried: BTreeMap<String, Amount>) -> Vec<DomainUsed> {
    let told = |(domain, Amount { received_bytes, sent_bytes })| DomainUsed { domain, received_bytes, sent_bytes };
    let mut domains: Vec<DomainUsed> = carried.into_iter().map(told).collect();
    domains.sort_by_key(|domain| std::cmp::Reverse(domain.received_bytes + domain.sent_bytes));
    domains
}

/// What each device used, of what each of its hardware addresses did.
fn devices_of(used: BTreeMap<String, Used>, whose: &counting::Addresses) -> Vec<SiteDevice> {
    let mut devices: BTreeMap<DeviceId, Used> = BTreeMap::new();
    for (address, used) in used {
        if let Some(device) = whose.device_of(&address) {
            *devices.entry(device.clone()).or_default() += used;
        }
    }
    let mut devices: Vec<SiteDevice> = devices
        .into_iter()
        .map(|(device, Used { minutes, amount: Amount { received_bytes, sent_bytes } })| SiteDevice {
            device,
            minutes,
            received_bytes,
            sent_bytes,
        })
        .collect();
    devices.sort_by_key(|device| std::cmp::Reverse((device.minutes, device.received_bytes + device.sent_bytes)));
    devices
}
