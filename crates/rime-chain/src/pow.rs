//! Proof of work (8.2) with RandomX light mode, compact targets, and ASERT.
//! Uses standard RandomX v1 parameters on purpose (RFC 0002): a variant would not stop rented hashrate
//! and would forfeit existing audits. The chain-specific key already separates Rime from other chains.
use rime_core::hash::H48;
use randomx_rs::{RandomXCache, RandomXError, RandomXFlag, RandomXVM};

pub const SPACING: i64 = 120;
/// ASERT half-life in seconds: 30 blocks, fast enough for a small testnet with volatile hashrate.
pub const TAU: i64 = 3_600;
const KEY_EPOCH: u32 = 16_384;
const KEY_LAG: u32 = 64;
/// Per-block work cap, far above any feasible hash rate. Keeps cumulative sums from overflowing.
pub const MAX_WORK: u128 = 1 << 96;

/// Derives the RandomX key from the key block's ID, separated by chain.
pub fn pow_key(chain_id: &H48, key_block: &H48) -> H48 {
    rime_core::hash::h("RIME/pow-key", &[chain_id, key_block])
}

/// Returns the height of the block whose ID supplies the PoW key at `h`.
pub fn key_height(h: u32) -> u32 {
    h.saturating_sub(KEY_LAG) / KEY_EPOCH * KEY_EPOCH
}

/// Lazily caches a light VM (256 MiB) for the current key.
#[derive(Default)]
pub struct Pow(Option<(H48, RandomXVM)>);

impl Pow {
    pub fn hash(&mut self, key: &H48, header: &[u8]) -> Result<[u8; 32], RandomXError> {
        if self.0.as_ref().is_none_or(|(k, _)| k != key) {
            let flags = RandomXFlag::get_recommended_flags();
            self.0 = None; // Release the old cache before allocating another.
            self.0 = Some((*key, RandomXVM::new(flags, Some(RandomXCache::new(flags, key)?), None)?));
        }
        let out = self.0.as_ref().expect("just set").1.calculate_hash(header)?;
        Ok(out.try_into().expect("RandomX output is 32 bytes"))
    }
}

/// Compact target `m * 256^(e-3)` with `e` in the high 8 bits and `m` in the low 24 bits.
/// Canonical encodings require `m >= 2^16` and `3 <= e <= 32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target(pub u32);

impl Target {
    fn parts(self) -> (u32, u32) {
        (self.0 >> 24, self.0 & 0xff_ffff)
    }

    /// Checks that the little-endian 256-bit PoW hash is at most the target.
    pub fn met_by(self, hash: &[u8; 32]) -> bool {
        let (e, m) = self.parts();
        if !(3..=32).contains(&e) || m < 1 << 16 {
            return false;
        }
        let mut t = [0; 32];
        t[e as usize - 3..e as usize].copy_from_slice(&m.to_le_bytes()[..3]);
        hash.iter().rev().le(t.iter().rev())
    }

    /// Returns the expected hashes per block, `floor(2^256 / target)`, capped at [`MAX_WORK`].
    /// Exact below the cap; non-canonical targets count as minimum work.
    pub fn work(self) -> u128 {
        let (e, m) = self.parts();
        if !(3..=32).contains(&e) || m < 1 << 16 {
            return 1;
        }
        let shift = 256 - 8 * (e - 3);
        if shift >= 128 {
            return MAX_WORK; // 2^shift / m > 2^(128 - 24) > MAX_WORK
        }
        ((1u128 << shift) / m as u128).min(MAX_WORK)
    }

    /// Truncates `v * 2^b` to compact form and caps it at `limit`.
    fn from_scaled(v: u64, b: i64, limit: Target) -> Target {
        let e = (64 - v.leading_zeros() as i64 + b + 7).div_euclid(8);
        if e > 32 {
            return limit;
        }
        if e < 3 {
            return Target(3 << 24 | 1 << 16);
        }
        let s = b - 8 * (e - 3);
        let m = if s >= 0 { v << s } else { v >> -s };
        let t = Target((e as u32) << 24 | m as u32);
        if t.0 > limit.0 { limit } else { t }
    }
}

/// Computes the ASERT target `anchor * 2^((elapsed - 120 * blocks) / tau)`.
/// Uses the integer aserti3-2d cubic for the fractional exponent.
pub fn asert(anchor: Target, limit: Target, elapsed: i64, blocks: i64) -> Target {
    let x = ((elapsed - SPACING * blocks) as i128 * 65_536).div_euclid(TAU as i128);
    let (shift, f) = ((x >> 16).clamp(-1000, 1000) as i64, (x & 0xffff) as u64);
    let factor = 65_536 + ((195_766_423_245_049 * f + 971_821_376 * f * f + 5_127 * f * f * f + (1 << 47)) >> 48);
    let (e, m) = anchor.parts();
    Target::from_scaled(m as u64 * factor, 8 * (e as i64 - 3) + shift - 16, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_exact_below_the_cap() {
        assert_eq!(Target(0x15_800000).work(), 1 << 89); // 2^23 * 2^144 = 2^167
        assert_eq!(Target(0x15_010000).work(), MAX_WORK); // exactly 2^96
        assert_eq!(Target(0x03_010000).work(), MAX_WORK);
        assert_eq!(Target(0x20_000001).work(), 1); // non-canonical
        // Lower targets never carry less work.
        let ts = [0x03_010000, 0x10_ffffff, 0x14_123456, 0x15_800000, 0x1f_ffffff, 0x20_ffffff];
        assert!(ts.windows(2).all(|w| Target(w[0]).work() >= Target(w[1]).work()));
    }

    #[test]
    fn target_and_asert() {
        let t = Target(0x20_080000); // 2^251
        assert_eq!(t.work(), 32);
        let mut h = [0; 32];
        h[31] = 8;
        assert!(t.met_by(&h));
        h[0] = 1;
        assert!(!t.met_by(&h));
        assert_eq!(asert(t, t, 1200, 10), t);
        assert_eq!(asert(t, t, i64::MAX / 2, 0), t); // Difficulty cannot fall below the minimum.
        assert_eq!(asert(t, t, 0, 30).work(), 64); // One tau ahead of schedule doubles the difficulty.
        assert_eq!(asert(t, t, 0, 30 * 20).work(), 32 << 20);
        let half = asert(t, t, 0, 15).work() as f64; // √2
        assert!((half / 45.25 - 1.0).abs() < 0.02, "{half}");
        // Targets must stay monotonic and canonical.
        let mut last = u32::MAX;
        for n in 0..20_000 {
            let x = asert(t, t, 0, n * 7);
            assert!(x.0 <= last && x.parts().1 >= 1 << 16 && x.parts().0 >= 3, "{n} {:x}", x.0);
            last = x.0;
        }
        assert_eq!([0, 63, 16_447, 16_448, 32_832].map(key_height), [0, 0, 0, 16_384, 32_768]);
    }
}
