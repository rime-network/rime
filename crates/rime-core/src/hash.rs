//! Hashing and domain separation (section 4).
use sha3::digest::{ExtendableOutput, Update, XofReader};
use sha3::{CShake256, CShake256Core, Digest, Sha3_384, Shake256};

pub type H48 = [u8; 48];

/// Computes `H(tag, m)` with cSHAKE256 over concatenated `parts`, yielding 384 bits.
pub fn h(tag: &str, parts: &[&[u8]]) -> H48 {
    let mut s = CShake256::from_core(CShake256Core::new(tag.as_bytes()));
    parts.iter().for_each(|p| s.update(p));
    let mut out = [0; 48];
    s.finalize_xof().read(&mut out);
    out
}

pub(crate) fn shake256(parts: &[&[u8]], out: &mut [u8]) {
    let mut s = Shake256::default();
    parts.iter().for_each(|p| s.update(p));
    s.finalize_xof().read(out);
}

/// Computes untagged SHA3-384 for `HashLock`.
pub fn sha3_384(m: &[u8]) -> H48 {
    Sha3_384::digest(m).into()
}
