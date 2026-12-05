use rusqlite::TransactionBehavior;
use uuid::Uuid;

use crate::{ActorName, ActorResolution, Result, Store, actor::DisplayName, event::EventWriter};

impl Store {
    /// Sets or clears an Actor's explicit Display name in the selected Project's journal.
    ///
    /// # Errors
    /// Returns an error for an invalid name or a Store failure.
    pub fn set_display_name(&self, project: Uuid, actor: ActorName<'_>, value: &str) -> Result<()> {
        let value = crate::actor::normalized(value, "explicit")?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        EventWriter::live(&tx, project, actor).set_display_name(&value, "explicit")?;
        tx.commit()?;
        Ok(())
    }

    /// Looks up the current names for whoami in one Store snapshot.
    ///
    /// # Errors
    /// Returns an error if the projection cannot be read.
    pub fn describe_actors(&self, resolution: &mut ActorResolution) -> Result<()> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        for actor in std::iter::once(&mut resolution.selected).chain(&mut resolution.candidates) {
            actor.display = DisplayName::read(&tx, &actor.actor)?;
        }
        Ok(())
    }
}
