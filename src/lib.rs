//! Read-only RimWorld save profiler, conservative pruner, and drift analyzer.

pub mod cli;
pub mod discover;
pub mod drift;
pub mod errors;
pub mod fmt;
pub mod mods;
pub mod prune;
pub mod report;
pub mod rules;
pub mod scan;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
