//! Puzzle round parameters and state (8.3). See `rime_core::puzzle` for generation, scoring, and commitments.
use rime_core::hash::H48;
use std::collections::HashMap;
use std::ops::RangeInclusive;

/// One hash plus O(n) scoring costs about as much as one ML-DSA-65 verification.
pub const REVEAL_VCOST: u32 = 100;
/// Consecutive block IDs mixed into each round's seed.
pub const SEED_BLOCKS: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// Blocks per round (`K`).
    pub k: u32,
    /// Length of the commit window in blocks.
    pub commit: u32,
    /// Quiet period in blocks. The reveal window takes the rest of the round.
    pub quiet: u32,
    /// The newest seed block is at height `rK - lag`.
    pub lag: u32,
    /// Blocks between the end of the reveal window and settlement, to ride out shallow reorgs.
    pub confirm: u32,
    /// Number of F0 points.
    pub n: usize,
}

/// Each 180-block round has 120 commit, 20 quiet, and 40 reveal blocks, with 16,384 points,
/// and settles 20 blocks after it ends.
pub const MAIN: Rules = Rules { k: 180, commit: 120, quiet: 20, lag: 20, confirm: 20, n: 16_384 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Round 0 has no seed block and is closed.
    Closed,
    Commit,
    Quiet,
    Reveal,
}

impl Rules {
    pub fn round(&self, h: u32) -> u32 {
        h / self.k
    }

    pub fn phase(&self, h: u32) -> Phase {
        let o = h % self.k;
        match () {
            _ if h < self.k => Phase::Closed,
            _ if o < self.commit => Phase::Commit,
            _ if o < self.commit + self.quiet => Phase::Quiet,
            _ => Phase::Reveal,
        }
    }

    /// Returns the heights of the seed blocks for round `r`, or `None` for round 0.
    pub fn seed_heights(&self, r: u32) -> Option<RangeInclusive<u32>> {
        let last = (r * self.k).checked_sub(self.lag).filter(|_| r >= 1)?;
        Some(last.saturating_sub(SEED_BLOCKS - 1)..=last)
    }

    /// Returns the round settled by the block at height `h`, if any. Round `r` settles at `(r + 1)K + confirm`.
    pub fn settles(&self, h: u32) -> Option<u32> {
        let o = h.checked_sub(self.confirm)?;
        (o.is_multiple_of(self.k) && o / self.k >= 2).then(|| o / self.k - 1)
    }

    /// Returns the phase's starting height in round `r`.
    pub fn start(&self, r: u32, p: Phase) -> u32 {
        r * self.k
            + match p {
                Phase::Closed | Phase::Commit => 0,
                Phase::Quiet => self.commit,
                Phase::Reveal => self.commit + self.quiet,
            }
    }
}

/// Commit position `(height, transaction index, auxiliary record index)`. Earlier commits win ties.
pub type Order = (u32, u32, u8);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub commitment: H48,
    pub order: Order,
    pub revealed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub score: u64,
    /// Position of the corresponding commit.
    pub order: Order,
    pub payout: H48,
}

/// Commits and valid reveals for one round.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoundState {
    /// Keyed by commit transaction ID and auxiliary record index.
    pub commits: HashMap<(H48, u8), Commit>,
    pub entries: Vec<Entry>,
}

impl RoundState {
    /// Ranks entries by score. Each score holds one place, taken by the earliest commit;
    /// later reveals with the same score stay valid but win nothing.
    pub fn ranking(&self) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self.entries.iter().collect();
        v.sort_by_key(|e| (e.score, e.order));
        v.dedup_by_key(|e| e.score);
        v
    }
}
