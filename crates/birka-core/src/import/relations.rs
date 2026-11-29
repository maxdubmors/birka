use std::collections::BTreeMap;

use super::{Entry, ImportRun, invalid};
use crate::{
    ParentChange, RelationEdit, Result, event::last_position, issue::relations::record_position,
};

impl ImportRun<'_> {
    pub(super) fn record_relations(&self, entries: &[Entry<'_>]) -> Result<()> {
        let ids: BTreeMap<_, _> = entries
            .iter()
            .map(|e| (e.source.reference.as_str(), e.target.id))
            .collect();
        let resolve = |key: &str| {
            ids.get(key)
                .copied()
                .ok_or_else(|| invalid(format!("Unknown snapshot Issue ref {key:?}.")))
        };

        let mut pending = Vec::new();
        for entry in entries.iter().filter(|e| e.create) {
            let parent = entry.source.parent.as_deref().map(resolve).transpose()?;
            pending.push((parent, entry));
        }
        // Append unpositioned children in source order. Inserting the remaining
        // children in ascending slot order leaves each earlier slot in place.
        pending.sort_by_key(|(parent, entry)| (*parent, entry.source.position));
        let mut previous = None;
        for (parent, entry) in pending {
            let issue = entry.source;
            let id = entry.target.id;
            let writer = self.writer((&issue.author).into(), &issue.created_at.at);
            // The first reference is the source Issue; the rest only point at related objects.
            let (source, related) = issue.refs.split_at_checked(1).unwrap_or_default();
            let edit = RelationEdit {
                parent: issue
                    .parent
                    .clone()
                    .map_or(ParentChange::Keep, ParentChange::Set),
                add_blocked_by: issue.blocked_by.clone(),
                add_refs: source.to_vec(),
                add_related_refs: related.to_vec(),
                ..RelationEdit::default()
            };
            edit.record_with(writer, id, None, resolve)?;
            if let (Some(parent), Some(position)) = (parent, issue.position) {
                if previous == Some((parent, position)) {
                    return Err(invalid("Two children request the same sibling position."));
                }
                let current = last_position(&self.tx, parent)?;
                record_position(writer, id, parent, current, position)?;
                previous = Some((parent, position));
            }
        }
        Ok(())
    }
}
