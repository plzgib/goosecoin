//! Safe wrappers over two C/C++ libraries, both built from pinned source in `node/vendor`:
//! RandomX (proof of work) and mldsa-native (ML-DSA-44 signatures).
//!
//! The public API has no `unsafe`. All `unsafe` lives in the `sys` modules and the
//! small blocks inside `randomx` and `mldsa44`, each with the invariant it relies on.

pub mod hw;
pub mod mldsa44;
pub mod randomx;
