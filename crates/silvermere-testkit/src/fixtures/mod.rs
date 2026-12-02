//! Fixture worlds for tests that drive the engine: the fight and casting worlds the engine's
//! own tests use, shared so that scripts kept outside this repository (script packs) can be
//! tested against the same records.
//!
//! The engine may not depend on this crate, so its tests include these files by path
//! (`crates/silvermere-engine/tests/all.rs`): the modules refer to each other through
//! `super::`, never `crate::`.

pub mod base;
pub mod casting;
pub mod combat;
