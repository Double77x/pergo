//! Pergo core library: configuration and storage, package-manager drivers,
//! update and installed sources, cleanup, and Windows system helpers. It has
//! no UI dependencies; the GUI (`pergo-gui`) and TUI (`pergo-tui`) crates
//! build on it, and the `pergo` binary wires them together.

pub mod agent;
pub mod base;
pub mod cleanup;
pub mod managers;
pub mod messages;
pub mod sources;
pub mod system;
