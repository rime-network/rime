//! Rime consensus primitives for hashing, signatures, spending policies, transaction validation, and addresses.
//! Section numbers refer to `docs/whitepaper.md`.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

pub mod address;
pub mod alg;
pub mod hash;
pub mod keys;
pub mod policy;
pub mod puzzle;
pub mod tx;
pub mod witness;

/// Validation errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The encoding is invalid, noncanonical, or exceeds a limit.
    Encoding,
    /// The revealed leaf does not match the policy root.
    MerkleProof,
    /// The witness has an invalid item count, item length, or selector.
    Items,
    PublicKey,
    Signature,
    TimeLock,
    Preimage,
    /// Every signature uses a retired algorithm (5.3).
    Sunset,
    SameAs,
    /// Amounts overflow or inputs and outputs do not balance.
    Amount,
    DuplicateInput,
    /// Invalid puzzle commit or reveal (8.3).
    Puzzle,
}
