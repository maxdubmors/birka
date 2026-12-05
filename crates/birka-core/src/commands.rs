//! Store entry points for managing Projects and their Labels.
//! Issue operations use the lookups in `project` and `label` inside their own transaction.
//! Defining these Store methods in either lookup module would restore a deslop-please `module-cycle`.

mod actor;
mod label;
mod project;

pub use label::LabelEdit;
