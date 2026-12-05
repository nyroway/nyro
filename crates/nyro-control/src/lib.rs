//! Durable gateway resources; each save is an atomic desired-state change.
pub mod personal;
#[cfg(windows)]
pub mod private_file;
pub mod resource;
pub use resource::{POSTGRES_SCHEMA, Store};
pub const MAX_CONFIG_BYTES: usize = 1_048_576;
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("configuration storage failed")]
    Storage,
    #[error("personal gateway database is in use. Stop the running gateway before retrying.")]
    Busy,
    #[error("configuration storage outcome is unknown; restart and reconcile durable state")]
    OutcomeUnknown,
    #[error("invalid configuration")]
    Invalid,
    #[error("{0}")]
    InvalidResource(&'static str),
    #[error("entity not found")]
    NotFound,
    #[error("entity already exists")]
    AlreadyExists,
    #[error("entity is referenced")]
    Referenced,
    #[error("unsupported or corrupt configuration database")]
    Schema,
}
