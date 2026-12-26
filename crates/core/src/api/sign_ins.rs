//! How fast anyone may try the admin password. Signing in is the one thing open to whoever reaches the
//! web UI, and a plugin may open that to devices outside the home (docs/plugins/tailscale.md).
//!
//! - **Wrong passwords** make the ones after them wait ([`SignIns`]): the first [`FREE`] from an address
//!   are looked at at once, then each waits longer, up to [`LONGEST`]. A try counts from when it begins,
//!   so many at once are no way around it; the right password starts the count again. Devices outside
//!   all come from the router's own address, so they wait together, and never keep one at home waiting.
//! - **What takes the admin password again** once signed in, such as a download of the configuration,
//!   counts with them ([`takes_the_password`]): a browser found signed in is no way to guess it faster.
//! - **The request itself** must be small and arrive soon ([`small_and_soon`]).

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use axum::{
    Extension,
    body::{Body, to_bytes},
    extract::Request,
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use tokio::time::Instant;

use super::{caller::Caller, error::Rejection};
use crate::refusal::Refusal;

/// How many wrong passwords an address may send before the next one waits.
const FREE: u32 = 5;

/// The longest a password waits.
const LONGEST: Duration = Duration::from_secs(60);

/// An address that has sent none for this long starts afresh.
const FORGOTTEN_AFTER: Duration = Duration::from_secs(15 * 60);

/// How many addresses are remembered: the ones that tried last.
const MOST_ADDRESSES: usize = 1024;

/// The passwords tried from each address since its last right one.
#[derive(Debug, Default)]
pub(super) struct SignIns(Mutex<HashMap<Option<IpAddr>, Tries>>);

#[derive(Debug, Clone, Copy)]
struct Tries {
    count: u32,
    last: Instant,
}

impl Tries {
    /// When the next one is looked at.
    fn next(self) -> Instant {
        let Some(over) = self.count.checked_sub(FREE) else { return self.last };
        self.last + Duration::from_secs(1 << over.min(6)).min(LONGEST)
    }
}

impl SignIns {
    /// A password comes from `address` `now`: counted, or refused unseen (429 `too_many_passwords`)
    /// while it must wait.
    pub(super) fn try_from(&self, address: Option<IpAddr>, now: Instant) -> Result<(), Refusal> {
        let mut addresses = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        addresses.retain(|_, tries| now.saturating_duration_since(tries.last) < FORGOTTEN_AFTER);
        if !addresses.contains_key(&address) && addresses.len() >= MOST_ADDRESSES {
            let oldest = addresses.iter().min_by_key(|(_, tries)| tries.last).map(|(address, _)| *address);
            oldest.map(|address| addresses.remove(&address));
        }
        let tries = addresses.entry(address).or_insert(Tries { count: 0, last: now });
        let wait = tries.next().saturating_duration_since(now);
        if !wait.is_zero() {
            return Err(Refusal::too_many_passwords(wait.as_secs_f64().ceil() as u64));
        }
        *tries = Tries { count: tries.count.saturating_add(1), last: now };
        if tries.count > FREE {
            tracing::warn!("{} passwords in a row from {address:?}: the next ones wait", tries.count);
        }
        Ok(())
    }

    /// The right password came from `address`.
    pub(super) fn right_from(&self, address: Option<IpAddr>) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(&address);
    }
}

/// Counts a request that takes the admin password as a try, before its body is read. Only one that did
/// what it asked had the right one.
pub(super) async fn takes_the_password(
    Extension(sign_ins): Extension<Arc<SignIns>>,
    Extension(caller): Extension<Caller>,
    request: Request,
    next: Next,
) -> Result<Response, Rejection> {
    sign_ins.try_from(caller.address, Instant::now())?;
    let response = next.run(request).await;
    if response.status().is_success() {
        sign_ins.right_from(caller.address);
    }
    Ok(response)
}

/// The most a sign-in's body may be, and how long it may take to arrive. It holds the longest password
/// there is, each of its characters written in JSON as two escapes of six bytes.
const MOST_BYTES: usize = 16 * 1024;
const ARRIVES_WITHIN: Duration = Duration::from_secs(10);

/// Lets a request on once its whole body is here, refused when it is large or slow.
pub(super) async fn small_and_soon(request: Request, next: Next) -> Result<Response, Rejection> {
    let (parts, body) = request.into_parts();
    let body = match tokio::time::timeout(ARRIVES_WITHIN, to_bytes(body, MOST_BYTES)).await {
        Ok(Ok(body)) => body,
        Ok(Err(_)) => {
            return Err(Rejection::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "That is too large for a sign-in."));
        }
        Err(_) => {
            return Err(Rejection::new(
                StatusCode::REQUEST_TIMEOUT,
                "too_slow",
                "The sign-in took too long to arrive.",
            ));
        }
    };
    Ok(next.run(Request::from_parts(parts, Body::from(body))).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(last: u8) -> Option<IpAddr> {
        Some([192, 0, 2, last].into())
    }

    #[test]
    fn after_five_wrong_passwords_each_waits_longer_up_to_a_minute() {
        let (sign_ins, mut now) = (SignIns::default(), Instant::now());
        for _ in 0..5 {
            assert_eq!(sign_ins.try_from(address(1), now), Ok(()), "even all at once");
        }
        for wait in [1, 2, 4, 8, 16, 32, 60, 60] {
            assert_eq!(sign_ins.try_from(address(1), now), Err(Refusal::too_many_passwords(wait)));
            now += Duration::from_secs(wait);
            assert_eq!(sign_ins.try_from(address(1), now), Ok(()), "after {wait} s");
        }
        assert_eq!(sign_ins.try_from(address(2), now), Ok(()), "another address doesn't wait");
    }

    #[test]
    fn the_right_password_or_a_quarter_of_an_hour_starts_it_afresh() {
        let (sign_ins, now) = (SignIns::default(), Instant::now());
        let five = |now| (0..5).for_each(|_| sign_ins.try_from(address(1), now).unwrap());

        five(now);
        sign_ins.right_from(address(1));
        five(now);
        assert!(sign_ins.try_from(address(1), now).is_err());
        five(now + FORGOTTEN_AFTER);
    }

    #[test]
    fn it_remembers_only_so_many_addresses() {
        let (sign_ins, now) = (SignIns::default(), Instant::now());
        for n in 0..5000_u32 {
            sign_ins.try_from(Some(IpAddr::from(n.to_be_bytes())), now + Duration::from_millis(n.into())).unwrap();
        }
        assert_eq!(sign_ins.0.lock().unwrap().len(), MOST_ADDRESSES);
    }

    #[test]
    fn a_refusal_says_how_long_to_wait() {
        assert_eq!(Refusal::too_many_passwords(1).message(), "Too many wrong passwords. Try again in 1 second.");
        assert_eq!(Refusal::too_many_passwords(8).message(), "Too many wrong passwords. Try again in 8 seconds.");
    }
}
