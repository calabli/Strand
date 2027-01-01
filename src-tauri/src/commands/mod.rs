//! The Tauri commands by area: thin wrappers over `strand-core`. Shared state and helpers are in the crate root.

pub(crate) mod app;
pub(crate) mod branches;
pub(crate) mod changes;
pub(crate) mod conflicts;
pub(crate) mod history;
pub(crate) mod network;
pub(crate) mod project;
pub(crate) mod stash;
pub(crate) mod system;
