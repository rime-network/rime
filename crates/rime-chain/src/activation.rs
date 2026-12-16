//! Height-based soft-fork activation engine (RFC 0002, item 5).
//!
//! A deployment is `(rule, bit, A)` with window `W = 5,040` blocks (seven days),
//! `A % W == 0`, and `A >= 4W`:
//! - before `A - 3W`: `Defined`
//! - `[A - 3W, A - 2W)`: `Started` (counting blocks that set `bit` in `header.version`)
//! - at `A - 2W`: `LockedIn` if at least `4,536` (90%) blocks signaled, otherwise `Failed` for good
//! - from `A`: `Active` if locked in, otherwise `Failed`

/// Default signaling window: 5,040 blocks (~7 days at 120s/block).
pub const WINDOW: u32 = 5_040;
/// Default lock-in threshold: 90% of `WINDOW`.
pub const THRESHOLD: u32 = 4_536;
/// Header version bits 8..=31 carry deployment signals (bits 0..=7 are the format version).
pub const MIN_BIT: u8 = 8;
pub const MAX_BIT: u8 = 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    /// Disables lattice (ML-DSA-65) signatures across the network (whitepaper 5.3).
    LatticeSunset,
    /// Requires periodic UTXO + puzzle state snapshot commitments as block aux type 1 (RFC 0002 item 6).
    StateSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Defined,
    Started,
    LockedIn,
    Active,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deployment {
    pub rule: Rule,
    pub bit: u8,
    pub activation_height: u32,
    pub window: u32,
    pub threshold: u32,
}

impl Deployment {
    /// Creates a deployment with standard RFC 0002 parameters (`W = 5,040`, threshold 90%).
    pub const fn standard(rule: Rule, bit: u8, activation_height: u32) -> Deployment {
        Deployment { rule, bit, activation_height, window: WINDOW, threshold: THRESHOLD }
    }

    /// Validates deployment invariants: bit in `8..=31`, `A % W == 0`, `A >= 4W`, `0 < threshold <= W`.
    pub const fn is_valid(&self) -> bool {
        self.bit >= MIN_BIT
            && self.bit <= MAX_BIT
            && self.window > 0
            && self.threshold > 0
            && self.threshold <= self.window
            && self.activation_height.is_multiple_of(self.window)
            && self.activation_height >= 4 * self.window
    }

    /// Start of the signaling window (`A - 3W`).
    pub const fn start_height(&self) -> u32 {
        self.activation_height - 3 * self.window
    }

    /// End of the signaling window / lock-in evaluation height (`A - 2W`).
    pub const fn lock_height(&self) -> u32 {
        self.activation_height - 2 * self.window
    }

    /// Evaluates the deployment state at `height` using ancestor header versions on the candidate branch.
    pub fn state_at(&self, height: u32, version_at: impl Fn(u32) -> Option<u32>) -> State {
        if !self.is_valid() {
            return State::Failed;
        }
        let start = self.start_height();
        let lock = self.lock_height();
        if height < start {
            return State::Defined;
        }
        if height < lock {
            return State::Started;
        }
        let mask = 1u32 << self.bit;
        let mut signaled = 0u32;
        for h in start..lock {
            if version_at(h).is_some_and(|v| v & mask != 0) {
                signaled += 1;
            }
        }
        if signaled < self.threshold {
            State::Failed
        } else if height < self.activation_height {
            State::LockedIn
        } else {
            State::Active
        }
    }
}

/// Returns the version signal bitmask to set on a block template mined at `next_height`.
pub fn signal_mask(deployments: &[Deployment], next_height: u32, version_at: impl Fn(u32) -> Option<u32>) -> u32 {
    let mut mask = 0u32;
    for d in deployments {
        if d.state_at(next_height, &version_at) == State::Started {
            mask |= 1u32 << d.bit;
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_deployment_parameters() {
        assert!(Deployment::standard(Rule::LatticeSunset, 8, 4 * WINDOW).is_valid());
        assert!(!Deployment::standard(Rule::LatticeSunset, 7, 4 * WINDOW).is_valid());
        assert!(!Deployment::standard(Rule::LatticeSunset, 32, 4 * WINDOW).is_valid());
        assert!(!Deployment::standard(Rule::LatticeSunset, 8, 3 * WINDOW).is_valid());
        assert!(!Deployment::standard(Rule::LatticeSunset, 8, 4 * WINDOW + 1).is_valid());
    }

    #[test]
    fn state_transitions_lock_in_and_activate() {
        let d = Deployment { rule: Rule::LatticeSunset, bit: 9, activation_height: 40, window: 10, threshold: 9 };
        // Signaling window is [10, 20); 9 of 10 blocks signal bit 9.
        let versions = |h: u32| -> Option<u32> {
            Some(if (10..19).contains(&h) { 1 | (1 << 9) } else { 1 })
        };
        assert_eq!(d.state_at(0, versions), State::Defined);
        assert_eq!(d.state_at(9, versions), State::Defined);
        assert_eq!(d.state_at(10, versions), State::Started);
        assert_eq!(d.state_at(19, versions), State::Started);
        assert_eq!(d.state_at(20, versions), State::LockedIn);
        assert_eq!(d.state_at(39, versions), State::LockedIn);
        assert_eq!(d.state_at(40, versions), State::Active);
        assert_eq!(signal_mask(&[d], 15, versions), 1 << 9);
        assert_eq!(signal_mask(&[d], 20, versions), 0);
    }

    #[test]
    fn insufficient_signaling_fails_permanently() {
        let d = Deployment { rule: Rule::StateSnapshot, bit: 10, activation_height: 40, window: 10, threshold: 9 };
        // Only 8 of 10 blocks signal.
        let versions = |h: u32| -> Option<u32> {
            Some(if (10..18).contains(&h) { 1 | (1 << 10) } else { 1 })
        };
        assert_eq!(d.state_at(19, versions), State::Started);
        assert_eq!(d.state_at(20, versions), State::Failed);
        assert_eq!(d.state_at(40, versions), State::Failed);
        assert_eq!(d.state_at(100, versions), State::Failed);
    }
}
