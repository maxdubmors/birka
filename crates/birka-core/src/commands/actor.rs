use rusqlite::TransactionBehavior;
use uuid::Uuid;

use crate::{
    ActorName, ActorResolution, Result, Store,
    actor::{DisplayName, StoredActorName},
    event::EventWriter,
};

impl Store {
    /// Reads the session prefixes and Display names available in an existing Store.
    ///
    /// # Errors
    /// Returns an error if the configured Store cannot be inspected.
    pub fn describe_existing_actors(resolution: &mut ActorResolution) -> Result<()> {
        let Some(dir) = crate::context::optional_data_dir()? else {
            return Ok(());
        };
        // whoami needs no Store. An existing one opens and upgrades like for any command.
        if crate::binding::metadata_if_present(&dir.join("birka.db"))?.is_none() {
            return Ok(());
        }
        Store::open(&dir)?.describe_actors(resolution)
    }

    /// Sets or clears an Actor's explicit Display name in the selected Project's journal.
    ///
    /// # Errors
    /// Returns an error for an invalid name or a Store failure.
    pub fn set_display_name(&self, project: Uuid, actor: ActorName<'_>, value: &str) -> Result<()> {
        let name = DisplayName::explicit(value)?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        EventWriter::live(&tx, project, actor).set_display_name(&name)?;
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
            actor.describe(StoredActorName::read(&tx, &actor.actor)?);
        }
        Ok(())
    }
}
