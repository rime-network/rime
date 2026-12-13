//! Bech32m addresses (BIP 350): a network prefix such as `rime1`, a version character, 77 data characters,
//! and 6 checksum characters.
use crate::hash::H48;
use alloc::{string::String, vec::Vec};

const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const BECH32M: u32 = 0x2bc8_30a3;

/// BIP 173 expansion of the human-readable part: high bits, a zero, then low bits.
fn hrp_expand(hrp: &str) -> impl Iterator<Item = u8> {
    hrp.bytes().map(|c| c >> 5).chain([0]).chain(hrp.bytes().map(|c| c & 31))
}

fn polymod(v: impl IntoIterator<Item = u8>) -> u32 {
    const G: [u32; 5] = [0x3b6a_57b2, 0x2650_8e6d, 0x1ea1_19fa, 0x3d42_33dd, 0x2a14_62b3];
    v.into_iter().fold(1, |c, x| {
        let top = c >> 25;
        (0..5).filter(|i| top >> i & 1 == 1).fold((c & 0x1ff_ffff) << 5 ^ x as u32, |c, i| c ^ G[i])
    })
}

/// Encodes an address for the network with human-readable part `hrp` (lowercase ASCII).
pub fn encode(hrp: &str, version: u8, root: &H48) -> String {
    assert!(version < 32, "address version must fit in 5 bits");
    let mut d = Vec::from([version]);
    // Pad 384 bits with one trailing zero to form 77 groups of 5 bits.
    d.extend((0..77).map(|i| (0..5).fold(0, |a, j| a << 1 | bit(root, i * 5 + j))));
    let c = polymod(hrp_expand(hrp).chain(d.iter().copied()).chain([0; 6])) ^ BECH32M;
    d.extend((0..6).map(|i| (c >> (5 * (5 - i)) & 31) as u8));
    let data = d.iter().map(|&x| CHARSET[x as usize] as char);
    hrp.chars().chain(['1']).chain(data).collect()
}

fn bit(root: &H48, i: usize) -> u8 {
    root.get(i / 8).map_or(0, |b| b >> (7 - i % 8) & 1)
}

/// Returns `(policy_version, policy_root)` for all-lowercase or all-uppercase addresses.
pub fn decode(hrp: &str, s: &str) -> Option<(u8, H48)> {
    let lower = s.to_ascii_lowercase();
    if s != lower && s != s.to_ascii_uppercase() {
        return None;
    }
    let d: Vec<u8> = lower.strip_prefix(hrp)?.strip_prefix('1')?.bytes()
        .map(|c| CHARSET.iter().position(|&x| x == c).map(|p| p as u8)).collect::<Option<_>>()?;
    if d.len() != 84 || polymod(hrp_expand(hrp).chain(d.iter().copied())) != BECH32M || d[77] & 1 != 0 {
        return None;
    }
    let mut root = [0; 48];
    for i in 0..384 {
        root[i / 8] |= (d[1 + i / 5] >> (4 - i % 5) & 1) << (7 - i % 8);
    }
    Some((d[0], root))
}
