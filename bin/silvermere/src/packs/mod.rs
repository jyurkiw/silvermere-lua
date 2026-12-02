//! Script packs from git hosts (design/script-packs.md): naming a source, the hosts'
//! archives and APIs, unpacking safely, and `scripts/packs.lock`. The `scripts install`,
//! `scripts list`, `scripts update` and `scripts remove` commands are built on these.

pub mod archive;
pub mod fetch;
pub mod forge;
pub mod install;
pub mod lock;
pub mod remove;
pub mod source;
pub mod update;
