//! Development only (ADR 0008): the admin password kept readable, and what the channel on the box
//! answers when asked to fetch it or reset it.

use super::*;
use crate::kept_password::{Answer, KeptPassword, Request};

/// An engine told to keep the admin password readable beside a store in `dir`.
async fn keeping(dir: &std::path::Path) -> (Arc<Engine>, Arc<MockHal>, KeptPassword) {
    let (engine, mock) = connected_engine().await;
    let kept = KeptPassword::beside(&dir.join("store.sqlite"));
    engine.keeps_admin_password(kept.clone());
    (engine, mock, kept)
}

fn password(answer: Answer) -> String {
    match answer {
        Answer::Password(password) => password,
        other => panic!("no password: {other:?}"),
    }
}

#[tokio::test]
async fn an_engine_told_nothing_keeps_no_password_and_its_channel_refuses() {
    let (engine, _mock) = engine_with_password().await;

    assert!(matches!(engine.kept_password(Request::Fetch).await, Answer::Refused(_)));
    assert!(matches!(engine.kept_password(Request::Reset).await, Answer::Refused(_)));
    assert!(engine.sign_in(&AccountId::root(), PASSWORD, None).await.is_ok(), "nothing changed");
}

#[tokio::test]
async fn the_admin_password_is_kept_readable_as_it_is_saved_and_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, _mock, kept) = keeping(dir.path()).await;
    assert!(matches!(engine.kept_password(Request::Fetch).await, Answer::Refused(_)), "nothing is saved yet");
    assert_eq!(kept.read().unwrap(), None);

    engine.save_password(PASSWORD, None, None).await.unwrap();
    assert_eq!(kept.read().unwrap().as_deref(), Some(PASSWORD));
    assert_eq!(password(engine.kept_password(Request::Fetch).await), PASSWORD);

    engine.change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", None, None, None).await.unwrap();
    assert_eq!(password(engine.kept_password(Request::Fetch).await), "harbor-violet-quartz-meadow-208");
}

#[tokio::test]
async fn a_password_saved_before_it_was_kept_isnt_kept_and_a_reset_helps() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, _mock) = engine_with_password().await;
    let kept = KeptPassword::beside(&dir.path().join("store.sqlite"));
    engine.keeps_admin_password(kept.clone());

    assert!(matches!(engine.kept_password(Request::Fetch).await, Answer::NotKept(_)));

    let new = password(engine.kept_password(Request::Reset).await);
    assert_eq!(password(engine.kept_password(Request::Fetch).await), new);
}

#[tokio::test]
async fn a_kept_password_that_isnt_the_admin_password_any_more_isnt_answered() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, _mock, kept) = keeping(dir.path()).await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();
    engine
        .change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", Some(PASSWORD), root_on_the_web(), None)
        .await
        .unwrap();

    // A rollback brings back the password of revision 1, which the copy no longer is.
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();

    assert_eq!(kept.read().unwrap().as_deref(), Some("harbor-violet-quartz-meadow-208"));
    assert!(matches!(engine.kept_password(Request::Fetch).await, Answer::NotKept(_)));
}

#[tokio::test]
async fn a_reset_sets_a_new_random_password_ends_every_session_and_is_a_revision_by_root_on_the_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, _mock, kept) = keeping(dir.path()).await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();
    let token = engine.sign_in(&AccountId::root(), PASSWORD, None).await.unwrap();
    assert_eq!(engine.session_account(&token).unwrap(), Some(AccountId::root()));

    let new = password(engine.kept_password(Request::Reset).await);

    assert_eq!(new.chars().count(), 16, "{new:?}");
    assert!(new.chars().all(|c| c.is_ascii_alphanumeric()), "{new:?}");
    assert_ne!(new, PASSWORD);
    assert_eq!(kept.read().unwrap(), Some(new.clone()));
    assert_eq!(engine.session_account(&token).unwrap(), None, "the session ended");
    assert!(engine.sign_in(&AccountId::root(), PASSWORD, None).await.is_err(), "the old password is no more");
    assert!(engine.sign_in(&AccountId::root(), &new, None).await.is_ok());
    let last = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(last.status.summary, "Reset the password of root on the box itself, for development");
    assert_eq!(last.status.made_by, Some(Author { account: AccountId::root(), via: Via::Cli }));

    let again = password(engine.kept_password(Request::Reset).await);
    assert_ne!(again, new, "each reset is a new password");
}

#[tokio::test]
async fn a_reset_before_the_admin_password_is_saved_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, _mock, kept) = keeping(dir.path()).await;

    assert!(matches!(engine.kept_password(Request::Reset).await, Answer::Refused(_)));
    assert!(engine.accounts().unwrap().is_empty());
    assert_eq!(kept.read().unwrap(), None);
}
