//! Blocks, consensus, chain state, and fork choice. Section numbers refer to `docs/whitepaper.md`.
#![forbid(unsafe_code)]

pub mod activation;
pub mod block;
pub mod chain;
pub mod pow;
pub mod puzzle;
pub mod relay;
pub mod tree;
