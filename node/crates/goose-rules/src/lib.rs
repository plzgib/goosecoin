//! goose-rules: the goosecoin-3 chain rules in Rust.
//!
//! A port of the Python reference library `chain3/goose3`, module for module, written against the
//! rulebook in `spec/`. Both must give the same answer on every vector in `spec/vectors`
//! (`cargo run --release -p goose-vectors --bin goose-vectors -- ../spec/vectors`).
//!
//! ```ignore
//! let next = goose_rules::block::apply_block(&params, &state, &headers, &block_bytes)?;
//! ```
//!
//! `apply_block` checks the whole block (02), applies it (03) to a private copy, compares the state
//! root (02 §7.1), and only then hands back the new state. The state given is never changed.

#![allow(clippy::needless_range_loop, clippy::type_complexity, clippy::too_many_arguments)]

pub mod bigint;
pub mod block;
pub mod codec;
pub mod cowmap;
pub mod crypto;
pub mod difficulty;
pub mod errors;
pub mod hash;
pub mod invariants;
pub mod launch;
pub mod launch_main;
pub mod offer;
pub mod params;
pub mod pinned;
pub mod pow;
pub mod records;
pub mod science;
pub mod state;
pub mod statefile;

pub use block::{apply_block, apply_block_ex, ParentIs};
pub use errors::{ApplyError, BlockError, Code};
pub use params::{Params, Values};
