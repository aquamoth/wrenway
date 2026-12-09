//! The engine's tests: access groups.

use super::*;

pub(super) fn rename_group(name: &str) -> GroupSpecPatch {
    GroupSpecPatch { name: Some(name.into()), ..Default::default() }
}

#[tokio::test]
pub(super) async fn the_built_in_groups_are_listed_and_each_is_read_by_its_id() {
    let (engine, _mock) = connected_engine().await;

    let names: Vec<_> = engine.groups().unwrap().into_iter().map(|g| g.spec.name).collect();

    assert_eq!(names, ["Home", "Visitors", "Untrusted", "Black hole"]);
    assert_eq!(engine.group(&GroupId::untrusted()).unwrap().spec.name, "Untrusted");
    let Err(Error::Refused(refusal)) = engine.group(&GroupId("garage".into())) else { panic!("garage was found") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
    assert_eq!(refusal.message(), "There is no access group garage.");
}

#[tokio::test]
pub(super) async fn home_renamed_keeps_its_new_name_and_it_is_announced() {
    let (engine, mock) = connected_engine().await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let renamed = engine.update_group(&GroupId::home(), &rename_group("Family"), None, None).await.unwrap();

    assert_eq!(renamed.spec.name, "Family");
    assert_eq!(engine.group(&GroupId::home()).unwrap(), renamed);
    assert_eq!(live.try_recv().unwrap(), Changed::Group(renamed));
    assert_eq!(mock.calls(), vec![], "a name changes nothing at the HAL");
}

#[tokio::test]
pub(super) async fn a_fixed_group_keeps_its_name_and_nothing_is_announced() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    let err = engine.update_group(&GroupId::visitors(), &rename_group("Guests"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "fixed_group"));
    assert_eq!(engine.group(&GroupId::visitors()).unwrap().spec.name, "Visitors");
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
pub(super) async fn renaming_a_group_that_does_not_exist_is_refused() {
    let (engine, _mock) = connected_engine().await;

    let err = engine.update_group(&GroupId("garage".into()), &rename_group("Garage"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
}

#[tokio::test]
pub(super) async fn a_group_name_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), None, None).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());

    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
}

#[tokio::test]
pub(super) async fn a_built_in_group_can_not_be_deleted() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    for id in GroupId::built_in() {
        let name = engine.group(&id).unwrap().spec.name;
        let Err(Error::Refused(refusal)) = engine.delete_group(&id) else { panic!("{id} was deleted") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "built_in"), "for {id}");
        assert_eq!(refusal.message(), format!("{name} is built in: it can't be deleted."));
    }
    let Err(Error::Refused(refusal)) = engine.delete_group(&GroupId("garage".into())) else {
        panic!("garage was deleted")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
    assert_eq!(engine.groups().unwrap().len(), 4);
    assert!(live.try_recv().is_err(), "nothing was announced");
}
