use jiff::Zoned;

use crate::{
    resources::{ConfirmWindow, ConfirmWindowStatus, Moment, Revision, RevisionId},
    store::Window,
};

/// The confirm window as clients see it, from the window as the store keeps it and the latest
/// revisions, newest first, as the store lists them: the revisions in it are every one after the
/// revision it reverts to, oldest first, and its id is the first of them. Its deadline is told in
/// the time zone of `now`, the last reading of the HAL's clock (UTC while nobody can tell the time).
pub fn confirm_window(window: &Window, latest: Vec<Revision>, now: Option<&Zoned>) -> ConfirmWindow {
    let mut revisions = latest;
    revisions.retain(|revision| revision.id > window.reverts_to);
    revisions.reverse();
    // A window is saved together with its first revision, so there always is one; were it gone, the
    // window would still be named by the number that revision has.
    let id = revisions.first().map_or(RevisionId(window.reverts_to.0 + 1), |first| first.id);
    let zone = now.map_or(jiff::tz::TimeZone::UTC, |now| now.time_zone().clone());
    let deadline = Moment(window.deadline.to_zoned(zone));
    ConfirmWindow { id, status: ConfirmWindowStatus { revisions, reverts_to: window.reverts_to, deadline } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::RevisionStatus;

    fn revision(id: u64) -> Revision {
        let made_at = "2030-01-07T12:00:00Z".parse().unwrap();
        Revision { id: RevisionId(id), status: RevisionStatus { made_at, made_by: None, summary: format!("{id}") } }
    }

    #[test]
    fn it_holds_the_revisions_after_the_one_it_reverts_to_oldest_first_and_tells_its_deadline_at_home() {
        let window = Window { reverts_to: RevisionId(3), deadline: "2030-01-07T17:01:30Z".parse().unwrap() };
        let at_home = "2030-01-07T12:00:00-05:00[America/New_York]".parse().unwrap();

        let seen = confirm_window(&window, vec![revision(5), revision(4), revision(3), revision(2)], Some(&at_home));

        assert_eq!(seen.id, RevisionId(4));
        assert_eq!(seen.status.revisions, vec![revision(4), revision(5)]);
        assert_eq!(seen.status.reverts_to, RevisionId(3));
        assert_eq!(serde_json::to_value(&seen.status.deadline).unwrap(), "2030-01-07T12:01:30-05:00");
    }
}
