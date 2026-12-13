//! F0 integer Manhattan TSP puzzles (8.3), including generation, scoring, commitments, and payouts.
//! All rounds use F0 until F1 (polyomino packing) is implemented.
use crate::Error;
use crate::hash::{H48, h};
use crate::policy::take;
use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;
use sha3::Shake256;
use sha3::digest::{ExtendableOutput, Update, XofReader};

/// Percent of the pool paid to each of the top 5 places (8.3).
pub const WEIGHTS: [u64; 5] = [40, 25, 15, 12, 8];
/// F0, the only puzzle family so far.
pub const FAMILY_F0: u16 = 0;
/// Width of the strips in the baseline tour.
const STRIP: u16 = 512;

/// Derives a round's seed from consecutive block IDs in ascending height order.
pub fn seed(chain_id: &H48, round: u32, block_ids: &[H48]) -> H48 {
    let head = [chain_id.as_slice(), &round.to_le_bytes(), &FAMILY_F0.to_le_bytes()];
    let parts: Vec<&[u8]> = head.into_iter().chain(block_ids.iter().map(|b| b.as_slice())).collect();
    h("RIME/puzzle/seed", &parts)
}

/// Identifies a canonical solution within a round, independent of who submits it.
pub fn solution_id(chain_id: &H48, round: u32, seed: &H48, solution: &[u8]) -> H48 {
    h("RIME/puzzle/solution", &[chain_id, &round.to_le_bytes(), &FAMILY_F0.to_le_bytes(), seed, solution])
}

/// A set of `n` distinct points on a `2^16` by `2^16` grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub points: Vec<(u16, u16)>,
}

impl Instance {
    /// Draws one candidate per 4 bytes of `SHAKE256(seed)`, skipping duplicates.
    pub fn generate(seed: &H48, n: usize) -> Instance {
        let mut s = Shake256::default();
        s.update(seed);
        let mut xof = s.finalize_xof();
        let (mut seen, mut points) = (BTreeSet::new(), Vec::with_capacity(n));
        while points.len() < n {
            let mut b = [0; 4];
            xof.read(&mut b);
            if seen.insert(u32::from_le_bytes(b)) {
                points.push((u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]])));
            }
        }
        Instance { points }
    }

    pub fn dist(&self, a: usize, b: usize) -> u64 {
        let (p, q) = (self.points[a], self.points[b]);
        p.0.abs_diff(q.0) as u64 + p.1.abs_diff(q.1) as u64
    }

    /// Returns the tour length. `perm` must be a valid permutation.
    pub fn length(&self, perm: &[u16]) -> u64 {
        let n = perm.len();
        (0..n).map(|i| self.dist(perm[i] as usize, perm[(i + 1) % n] as usize)).sum()
    }

    /// Returns the length of the strip tour: 512-wide vertical strips left to right,
    /// alternately walked up and down. A qualifying solution must be shorter.
    pub fn baseline(&self) -> u64 {
        let mut order: Vec<u16> = (0..self.points.len() as u16).collect();
        order.sort_by_key(|&i| {
            let (x, y) = self.points[i as usize];
            let strip = x / STRIP;
            (strip, if strip.is_multiple_of(2) { y } else { u16::MAX - y }, x, i)
        });
        self.length(&order)
    }

    /// Scores a canonical tour with `perm[0] = 0` and `perm[1] < perm[n-1]`.
    pub fn score(&self, solution: &[u8]) -> Result<u64, Error> {
        let n = self.points.len();
        if n < 3 || solution.len() != 2 * n {
            return Err(Error::Puzzle);
        }
        let perm: Vec<u16> = solution.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let mut seen = vec![false; n];
        for &p in &perm {
            let s = seen.get_mut(p as usize).ok_or(Error::Puzzle)?;
            if *s {
                return Err(Error::Puzzle);
            }
            *s = true;
        }
        if perm[0] != 0 || perm[1] >= perm[n - 1] {
            return Err(Error::Puzzle);
        }
        Ok(self.length(&perm))
    }
}

/// Canonicalizes a tour by starting at 0 and choosing the direction with `perm[1] < perm[n-1]`.
pub fn normalize(tour: &[u16]) -> Vec<u16> {
    let n = tour.len();
    let start = tour.iter().position(|&x| x == 0).unwrap_or(0);
    let mut t: Vec<u16> = (0..n).map(|i| tour[(start + i) % n]).collect();
    if n >= 3 && t[1] > t[n - 1] {
        t[1..].reverse();
    }
    t
}

pub fn encode_solution(perm: &[u16]) -> Vec<u8> {
    perm.iter().flat_map(|p| p.to_le_bytes()).collect()
}

/// Witness data for a reveal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevealData {
    pub payout_root: H48,
    pub salt: [u8; 32],
    pub solution: Vec<u8>,
}

impl RevealData {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(82 + self.solution.len());
        o.extend(self.payout_root);
        o.extend(self.salt);
        o.extend((self.solution.len() as u16).to_le_bytes());
        o.extend(&self.solution);
        o
    }

    pub fn read(b: &mut &[u8]) -> Result<RevealData, Error> {
        let (payout_root, salt) = (take(b)?, take(b)?);
        let n = u16::from_le_bytes(take(b)?) as usize;
        let (sol, rest) = b.split_at_checked(n).ok_or(Error::Encoding)?;
        *b = rest;
        Ok(RevealData { payout_root, salt, solution: sol.to_vec() })
    }

    /// Commits to the payout, salt, and solution. Version 0 pays to a policy root.
    pub fn commitment(&self, chain_id: &H48, round: u32, seed: &H48) -> H48 {
        let sid = solution_id(chain_id, round, seed, &self.solution);
        h("RIME/puzzle/commit", &[chain_id, &round.to_le_bytes(), seed, &[0], &self.payout_root, &self.salt, &sid])
    }
}

/// Returns the prizes for the top `winners` places. Each place has a fixed share of the pool;
/// vacant places are not minted. First place takes the rounding remainder of the full five.
pub fn prizes(pool: u64, winners: usize) -> Vec<u64> {
    let mut out: Vec<u64> = WEIGHTS.iter().map(|w| (pool as u128 * *w as u128 / 100) as u64).collect();
    out[0] += pool - out.iter().sum::<u64>();
    out.truncate(winners);
    out
}
