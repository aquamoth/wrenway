//! The engine's tests: what the appliance hears and does by itself, and sign-ins, go to the
//! platform's log (#186). Every change people make is a revision in History instead.

use super::*;

/// The one line of `log` that contains `what`, which must be at info level.
fn info<'a>(log: &'a str, what: &str) -> &'a str {
    let line = log.lines().find(|l| l.contains(what)).unwrap_or_else(|| panic!("{what:?} isn't logged:\n{log}"));
    assert!(line.trim_start().starts_with("INFO"), "{line}");
    line
}

#[tokio::test]
pub(super) async fn a_new_device_that_asks_for_an_address_is_logged_once() {
    let (engine, _mock) = connected_engine().await;

    let (handled, log) = logged(engine.observed(lease("02:00:00:00:00:01", "tablet"))).await;
    handled.unwrap();
    info(&log, "02:00:00:00:00:01 got a lease of 192.0.2.10: it is new, device 1");

    let (handled, log) = logged(engine.observed(lease("02:00:00:00:00:01", "tablet"))).await;
    handled.unwrap();
    assert!(!log.contains("it is new"), "a renewal is no new device:\n{log}");
}

#[tokio::test]
pub(super) async fn an_inferred_switch_drawn_and_its_link_are_logged_and_so_is_their_going() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(heard(&[("02:00:00:00:00:01", 3)])).await.unwrap();

    let both = heard(&[("02:00:00:00:00:01", 3), ("02:00:00:00:00:02", 3)]);
    let (handled, log) = logged(engine.observed(both.clone())).await;
    handled.unwrap();
    info(&log, "drew an inferred switch, \"Inferred switch on port 3\" (item inferred-appliance-3)");
    let link = info(&log, "worked out a link");
    assert!(link.contains("port 3 to \"Inferred switch on port 3\""), "{link}");

    let (handled, log) = logged(engine.observed(both)).await;
    handled.unwrap();
    assert!(!log.contains("inferred") && !log.contains("link"), "the same again is nothing new:\n{log}");

    let (handled, log) = logged(engine.observed(heard(&[("02:00:00:00:00:01", 3)]))).await;
    handled.unwrap();
    info(&log, "the inferred switch \"Inferred switch on port 3\" (item inferred-appliance-3) is gone");
    info(&log, "the link");
}

#[tokio::test]
pub(super) async fn a_schedules_block_starting_and_ending_by_the_hals_clock_is_logged() {
    let (engine, mock) = activated_at("2030-01-07T20:00:00Z").await;
    let bedtime = every_day("Bedtime", &[GroupId::home(), GroupId::visitors()], "21:00", "07:00");
    engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();

    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T21:00:00Z")).await;
    info(
        &log,
        "the block of schedule \"Bedtime\" from 21:00 to 07:00 started: it turns off the internet of access groups \
         \"Home\" and \"Visitors\"",
    );

    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T22:00:00Z")).await;
    assert!(!log.contains("Bedtime"), "a block that runs on says nothing:\n{log}");

    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-08T07:00:00Z")).await;
    info(&log, "the block of schedule \"Bedtime\" from 21:00 to 07:00 ended");
}

#[tokio::test]
pub(super) async fn a_change_nobody_confirmed_reverted_is_logged() {
    let (engine, mock, _tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T12:01:30Z")).await;

    info(&log, "Reverted revision 4: nobody confirmed it (Rolled back to revision 1); the revert is revision 5");
}

#[tokio::test]
pub(super) async fn a_sign_in_and_a_refused_one_are_logged_never_with_the_password_or_the_token() {
    let (engine, _mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = DeviceId("1".into());

    let (token, log) = logged(engine.sign_in(&AccountId::root(), PASSWORD, Some(&tablet))).await;
    let token = token.unwrap();
    info(&log, "account root signed in on device 1");
    assert!(!log.contains(PASSWORD) && !log.contains(&token), "{log}");

    let wrong = "not-the-password-at-all";
    let (refused, log) = logged(engine.sign_in(&AccountId::root(), wrong, None)).await;
    assert!(refused.is_err());
    info(&log, "a sign-in to account root on a device the router can't tell was refused: wrong password");
    assert!(!log.contains(wrong), "{log}");

    let (refused, log) = logged(engine.sign_in(&AccountId("nobody".into()), PASSWORD, None)).await;
    assert!(refused.is_err());
    info(
        &log,
        "a sign-in to account \"nobody\" on a device the router can't tell was refused: there is no such account",
    );
    assert!(!log.contains(PASSWORD), "{log}");
}

#[tokio::test]
pub(super) async fn a_takeover_of_setup_signs_the_device_that_drove_it_out_and_says_so() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
    let (tablet, laptop) = (DeviceId("1".into()), DeviceId("2".into()));
    let (saved, log) = logged(engine.save_password(PASSWORD, None, Some(&tablet))).await;
    saved.unwrap();
    info(&log, "the admin password is saved: account root signed in on device 1");

    let (taken, log) = logged(engine.take_over(Some(&laptop))).await;

    taken.unwrap();
    info(&log, "device 1 no longer drives setup: its sessions ended, so it is signed out");
}
