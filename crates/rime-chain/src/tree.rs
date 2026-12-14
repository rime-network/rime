//! Fork choice (8.1) retains side chains and selects the chain with the most cumulative work.
use crate::block::Block;
use crate::chain::{BlockError, Chain, MAX_FUTURE};
use crate::pow::{Pow, Target, key_height, pow_key};
use rime_core::hash::H48;
use std::collections::{HashMap, HashSet};

/// Side chain block limit. Prune blocks far behind the tip first.
const MAX_SIDE: usize = 4096;
/// Depth below the tip at which side chain blocks are unlikely to win.
const STALE: u32 = 1000;
const MAX_BAD: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum Accepted {
    Known,
    /// The block became the tip. `disconnected` lists displaced blocks from the old tip backwards.
    Tip { disconnected: Vec<Block> },
    /// Stored on a side chain with insufficient work to take over.
    Side,
    /// The parent is unknown. Request earlier blocks from the peer.
    Orphan,
}

struct Side {
    block: Block,
    /// Cumulative work through this block.
    work: u128,
}

pub struct Tree {
    pub chain: Chain,
    side: HashMap<H48, Side>,
    /// Permanently invalid blocks cached to avoid repeated validation.
    bad: HashSet<H48>,
}

impl Tree {
    pub fn new(chain: Chain) -> Tree {
        Tree { chain, side: HashMap::new(), bad: HashSet::new() }
    }

    pub fn knows(&self, id: &H48) -> bool {
        self.chain.height_of(id).is_some() || self.side.contains_key(id)
    }

    /// Validates a block from the network, including its proof of work.
    pub fn accept(&mut self, b: Block, now: u64, pow: &mut Pow) -> Result<Accepted, BlockError> {
        self.insert(b, now, Some(pow))
    }

    /// Like [`Tree::accept`] but skips proof of work, for blocks the caller has already verified.
    pub fn accept_trusted(&mut self, b: Block, now: u64) -> Result<Accepted, BlockError> {
        self.insert(b, now, None)
    }

    fn insert(&mut self, b: Block, now: u64, mut pow: Option<&mut Pow>) -> Result<Accepted, BlockError> {
        let id = b.header.id();
        if self.knows(&id) {
            return Ok(Accepted::Known);
        }
        if self.bad.contains(&id) || self.bad.contains(&b.header.prev_id) {
            self.bad.insert(id);
            return Err(BlockError::Header("known invalid"));
        }
        let prev = b.header.prev_id;
        if prev == self.chain.tip_id() {
            return match self.chain.connect(b, now, pow) {
                Ok(()) => Ok(Accepted::Tip { disconnected: vec![] }),
                Err(e) => {
                    self.note(id, &e);
                    Err(e)
                }
            };
        }
        let (ph, pwork) = match (self.chain.height_of(&prev), self.side.get(&prev)) {
            (Some(h), _) => (h, self.chain.work_at(h)),
            (_, Some(s)) => (s.block.header.height, s.work),
            _ => return Ok(Accepted::Orphan),
        };
        // Contextual checks must wait until the side chain becomes active.
        // Verify PoW now so fabricated work cannot trigger a reorg.
        let hd = &b.header;
        let rules = [(hd.height == ph + 1, "height"), (hd.target <= self.chain.params.limit.0, "target"), (hd.version & 0xff == 1, "version")];
        if let Some((_, name)) = rules.iter().find(|r| !r.0) {
            self.mark_bad(id);
            return Err(BlockError::Header(name));
        }
        if hd.time > now.saturating_add(MAX_FUTURE) {
            return Err(BlockError::Future);
        }
        if let Some(pow) = pow.as_deref_mut() {
            let key = self.key_on_branch(prev, key_height(hd.height));
            let hash = pow.hash(&key, &hd.encode()).map_err(|e| BlockError::RandomX(e.to_string()))?;
            if !Target(hd.target).met_by(&hash) {
                self.mark_bad(id);
                return Err(BlockError::Pow);
            }
        }
        // Stored blocks must match their commitments, so a later failure condemns the id itself.
        if b.roots() != (hd.tx_root, hd.witness_root) || b.aux_root() != hd.aux_root {
            return Err(BlockError::Body);
        }
        if b.txs.is_empty() {
            self.mark_bad(id);
            return Err(BlockError::Coinbase);
        }
        let work = pwork.saturating_add(Target(hd.target).work());
        if self.side.len() >= MAX_SIDE {
            let floor = self.chain.tip().height.saturating_sub(STALE);
            self.side.retain(|_, s| s.block.header.height >= floor);
            self.drop_detached();
            if self.side.len() >= MAX_SIDE {
                return Err(BlockError::Header("side pool full"));
            }
        }
        self.side.insert(id, Side { block: b, work });
        if work <= self.chain.work() {
            return Ok(Accepted::Side); // Keep the first chain on ties.
        }
        self.reorg(id, now, pow)
    }

    /// Looks up the PoW key on the side chain, falling back to the main chain at the fork.
    fn key_on_branch(&self, mut cur: H48, kh: u32) -> H48 {
        let cid = self.chain.chain_id();
        while let Some(s) = self.side.get(&cur) {
            if s.block.header.height == kh {
                return pow_key(&cid, &cur);
            }
            cur = s.block.header.prev_id;
        }
        pow_key(&cid, &self.chain.id_at(kh).expect("key height is below the fork point"))
    }

    /// Switches to the branch ending at `id`. On failure, restores the original chain and drops the invalid suffix.
    fn reorg(&mut self, id: H48, now: u64, mut pow: Option<&mut Pow>) -> Result<Accepted, BlockError> {
        let (mut branch, mut cur) = (vec![], id);
        while let Some(s) = self.side.get(&cur) {
            branch.push(cur);
            cur = s.block.header.prev_id;
        }
        branch.reverse();
        // `drop_detached` keeps every side block rooted in the main chain.
        let fork = self.chain.height_of(&cur).expect("side branches root in the main chain");
        if !self.chain.can_rewind_to(fork) {
            return Err(BlockError::Header("reorganization deeper than MAX_REORG"));
        }
        let mut old = vec![];
        while self.chain.tip().height > fork {
            let w = self.chain.work();
            old.push((self.chain.disconnect().expect("above genesis"), w));
        }
        for (k, bid) in branch.iter().enumerate() {
            let b = self.side[bid].block.clone();
            if let Err(e) = self.chain.connect(b, now, pow.as_deref_mut()) {
                if e.is_permanent() {
                    self.mark_bad(branch[k]);
                }
                while self.chain.tip().height > fork {
                    self.chain.disconnect();
                }
                for (b, _) in old.into_iter().rev() {
                    self.chain.connect(b, now, None).expect("previously valid");
                }
                return Err(e);
            }
        }
        for bid in &branch {
            self.side.remove(bid);
        }
        let mut disconnected = vec![];
        for (b, work) in old {
            disconnected.push(b.clone());
            self.side.insert(b.header.id(), Side { block: b, work });
        }
        Ok(Accepted::Tip { disconnected })
    }

    fn note(&mut self, id: H48, e: &BlockError) {
        if e.is_permanent() {
            self.mark_bad(id);
        }
    }

    /// Caches `id` as invalid and evicts it with all side descendants.
    fn mark_bad(&mut self, id: H48) {
        if self.bad.len() >= MAX_BAD {
            self.bad.clear();
        }
        self.bad.insert(id);
        if self.side.remove(&id).is_some() {
            for gone in self.drop_detached() {
                self.bad.insert(gone);
            }
        }
    }

    /// Evicts side blocks whose parent is in neither the main chain nor the side pool,
    /// restoring the invariant that every side branch roots in the main chain.
    fn drop_detached(&mut self) -> Vec<H48> {
        let mut gone = vec![];
        loop {
            let detached: Vec<H48> = self
                .side
                .iter()
                .filter(|(_, s)| {
                    let p = &s.block.header.prev_id;
                    !self.side.contains_key(p) && self.chain.height_of(p).is_none()
                })
                .map(|(id, _)| *id)
                .collect();
            if detached.is_empty() {
                return gone;
            }
            for id in detached {
                self.side.remove(&id);
                gone.push(id);
            }
        }
    }
}
