use std::collections::BTreeMap;

use uuid::Uuid;

use crate::{
    CloseReason, ExternalRef, Label, LabelChanges, Result,
    event::{Event, IssueEdited},
};

/// The same list builds the examples and exhaustively names their variants.
/// Adding a variant to Event requires adding an example here.
macro_rules! event_cases {
    ($($kind:ident => [$($fields:tt => $target:expr),+ $(,)?]),+ $(,)?) => {{
        let kind = |event: &Event| match event {
            $(Event::$kind { .. } => stringify!($kind),)+
        };
        [$( $( (Event::$kind $fields, $target), )+ )+].map(|(event, target)| {
            (kind(&event), event, target)
        })
    }};
}

enum Updated<'a> {
    Issue(Uuid),
    LabelMembers(&'a [Uuid]),
    None,
}

#[test]
fn every_issue_event_sets_updated_at_to_its_own_time() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut store = crate::Store::open(dir.path())?;
    let tx = store.conn.transaction()?;
    let project = Uuid::now_v7();
    let parent = Uuid::now_v7();
    let id = Uuid::now_v7();
    let sibling = Uuid::now_v7();
    let members = [id, sibling];
    let reference: ExternalRef = "tracker:123".parse()?;
    let label = |name: &str| Label {
        name: name.into(),
        color: None,
        description: None,
    };
    let edit = IssueEdited {
        title: None,
        body: Some("Details".into()),
        labels: LabelChanges::default(),
    };
    let recolored = Label {
        color: Some("red".into()),
        ..label("Bug")
    };
    let events = event_cases! {
        ProjectCreated => [{ name: "Demo".into() } => Updated::None],
        ActorDisplayNameSet => [{ actor: "actor".into(), display_name: Some("Session".into()), source: "explicit".into() } => Updated::None],
        LabelCreated => [{ label: label("Bug") } => Updated::None],
        IssueCreated => [
            { id: parent, number: 1, title: "Map".into(), body: String::new(), labels: vec![] } => Updated::Issue(parent),
            { id, number: 2, title: "Child".into(), body: String::new(), labels: vec!["Bug".into()] } => Updated::Issue(id),
            { id: sibling, number: 3, title: "Sibling".into(), body: String::new(), labels: vec!["Bug".into()] } => Updated::Issue(sibling),
        ],
        ProjectRenamed => [{ old_name: "Demo".into(), name: "Renamed".into() } => Updated::None],
        ProjectArchived => [{} => Updated::None],
        ProjectUnarchived => [{} => Updated::None],
        LabelEdited => [
            { old_name: "Bug".into(), label: recolored } => Updated::None,
            { old_name: "Bug".into(), label: label("BUG") } => Updated::LabelMembers(&members),
        ],
        LabelDeleted => [{ name: "BUG".into() } => Updated::LabelMembers(&members)],
        IssueEdited => [{ id, edit } => Updated::Issue(id)],
        ParentChanged => [
            { id, parent: Some(parent) } => Updated::Issue(id),
            { id: sibling, parent: Some(parent) } => Updated::Issue(sibling),
            { id, parent: Some(parent) } => Updated::Issue(id),
        ],
        IssueMoved => [{ id, parent, position: 2 } => Updated::Issue(id)],
        BlockerAdded => [{ id, blocker: parent } => Updated::Issue(id)],
        BlockerRemoved => [{ id, blocker: parent } => Updated::Issue(id)],
        IssueClaimed => [{ id } => Updated::Issue(id)],
        AssigneeChanged => [{ id, assignee: Some("owner".into()) } => Updated::Issue(id)],
        ExternalRefAdded => [{ id, reference: reference.clone(), related_only: false } => Updated::Issue(id)],
        ExternalRefRemoved => [{ id, reference } => Updated::Issue(id)],
        IssueClosed => [{ id, reason: CloseReason::Completed } => Updated::Issue(id)],
        IssueReopened => [{ id } => Updated::Issue(id)],
        CommentAdded => [{ issue_id: id, id: Uuid::now_v7(), body: "Hi".into(), standalone: true } => Updated::Issue(id)],
        Imported => [{ source: "scratch".into(), created: 3, skipped: 0 } => Updated::None],
    };
    let mut expected = BTreeMap::new();
    let mut timestamps = tx.prepare("SELECT id, updated_at FROM issues")?;
    for (step, (kind, event, updated)) in events.into_iter().enumerate() {
        let at = format!("2026-01-01T00:00:{step:02}.000Z");
        event.apply(&tx, project, "actor".into(), &at)?;
        let subject = match updated {
            Updated::Issue(id) => {
                expected.insert(id, at);
                Some(id)
            }
            Updated::LabelMembers(ids) => {
                for id in ids {
                    expected.insert(*id, at.clone());
                }
                None
            }
            Updated::None => None,
        };
        assert_eq!(event.issue_id(), subject, "{kind}");
        let actual = timestamps
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<Uuid, String>>>()?;
        assert_eq!(actual, expected, "{kind}");
    }
    Ok(())
}
