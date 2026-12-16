//! Chain state, consensus rules, the UTXO set, and block production.
use crate::activation::{self, Deployment, Rule};
use crate::block::{Block, Header, Mmr, SignedTx, aux_weight, merkle};
use crate::pow::{Pow, Target, asert, key_height, pow_key};
use crate::puzzle::{self, Entry, Phase, REVEAL_VCOST, RoundState, Rules};
use rime_core::alg::LATTICE;
use rime_core::hash::{H48, h};
use rime_core::puzzle::{Instance, prizes};
use rime_core::tx::{Aux, Input, Output, POLICY_V0, Prevout, Tx};
use std::collections::{HashMap, HashSet, VecDeque};

pub const COIN: u64 = 100_000_000;
pub const MAX_WEIGHT: usize = 2_000_000;
pub const MAX_VCOST: u32 = 300_000;
const HALVING: u32 = 1_051_200;
pub const MAX_FUTURE: u64 = 240;
/// Deepest reorganization a node performs: undo data is kept for this many blocks (about two weeks),
/// matching the recent-block window of a pruned node.
pub const MAX_REORG: u32 = 10_080;
/// Block aux entry type for state snapshot commitments (RFC 0002, item 6).
pub const SNAPSHOT_AUX_TYPE: u16 = 1;
/// Snapshot cadence in blocks (every 5,040 blocks, ~7 days).
pub const SNAPSHOT_PERIOD: u32 = 5_040;
/// Lag in blocks between snapshot height `s` and its publication block `s + 720`.
pub const SNAPSHOT_LAG: u32 = 720;
/// Chunk size (1 MiB) for hashing the sorted UTXO stream into root `U`.
pub const SNAPSHOT_CHUNK: usize = 1 << 20;

#[derive(Debug, Clone, Copy)]
pub struct Params {
    /// Network name, committed to by the chain ID.
    pub name: &'static str,
    /// Address prefix, such as `rime` for mainnet.
    pub hrp: &'static str,
    /// Target at genesis and at minimum difficulty.
    pub limit: Target,
    pub genesis_time: u64,
    pub maturity: u32,
    /// Height at which lattice signatures sunset (5.3).
    pub lattice_sunset: Option<u32>,
    pub puzzle: Rules,
}

/// Devnet averages 16 hashes per block. Coinbase outputs mature after 10 blocks instead of 100.
/// Each 60-block round uses 1,024 points and spans 36 commit, 6 quiet, and 18 reveal blocks. See [`puzzle::MAIN`].
pub const DEVNET: Params = Params {
    name: "devnet",
    hrp: "drime",
    limit: Target(0x20_100000),
    genesis_time: 1_796_706_000,
    maturity: 10,
    lattice_sunset: None,
    puzzle: Rules { k: 60, commit: 36, quiet: 6, lag: 6, confirm: 6, n: 1024 },
};

/// The T0 public testnet: production puzzle rules and coinbase maturity, with a minimum
/// difficulty of 256 hashes per block. It has no value and may be reset with a new genesis.
pub const TESTNET: Params = Params {
    name: "testnet-t0r1",
    hrp: "trime",
    limit: Target(0x20_010000),
    genesis_time: 1_797_224_400,
    maturity: 100,
    lattice_sunset: None,
    puzzle: puzzle::MAIN,
};

impl Params {
    /// Hashes every consensus parameter, so chains with different rules can never share signatures,
    /// puzzle entries, or PoW keys.
    pub fn chain_id(&self) -> H48 {
        let r = &self.puzzle;
        let mut o = vec![];
        o.extend((self.name.len() as u8).to_le_bytes());
        o.extend(self.name.as_bytes());
        o.extend((self.hrp.len() as u8).to_le_bytes());
        o.extend(self.hrp.as_bytes());
        o.extend(self.limit.0.to_le_bytes());
        o.extend(self.genesis_time.to_le_bytes());
        o.extend(self.maturity.to_le_bytes());
        o.extend(self.lattice_sunset.unwrap_or(u32::MAX).to_le_bytes());
        for v in [r.k, r.commit, r.quiet, r.lag, r.confirm, r.n as u32] {
            o.extend(v.to_le_bytes());
        }
        h("RIME/chain-id", &[&o])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockError {
    Header(&'static str),
    /// The timestamp is too far in the future. May succeed later.
    Future,
    /// The transactions do not match the header's commitments. Says nothing about the header itself.
    Body,
    Pow,
    Coinbase,
    /// Block weight or verification cost exceeds the limit.
    TooBig,
    /// An input references a missing, spent, or immature output.
    MissingCoin,
    Tx(rime_core::Error),
    RandomX(String),
}

impl BlockError {
    /// Whether the failure is a property of the block id, so the id can be cached as invalid.
    /// `Body` comes from a mismatched body that a peer can resend correctly; `Future` and
    /// `RandomX` may pass on retry.
    pub fn is_permanent(&self) -> bool {
        !matches!(self, BlockError::Future | BlockError::Body | BlockError::RandomX(_))
    }
}

impl From<rime_core::Error> for BlockError {
    fn from(e: rime_core::Error) -> Self {
        BlockError::Tx(e)
    }
}

pub type Outpoint = (H48, u32);

#[derive(Debug, Clone, Copy)]
pub struct Coin {
    pub prev: Prevout,
    pub coinbase: bool,
}

/// Puzzle records a block added to its round, kept as a delta rather than a copy of the round.
#[derive(Default)]
struct RoundDelta {
    commits: HashMap<(H48, u8), puzzle::Commit>,
    revealed: HashSet<(H48, u8)>,
    entries: Vec<Entry>,
}

/// Records a block added to round `round`: new commits, newly revealed commits, and appended entries.
struct RoundUndo {
    round: u32,
    added: Vec<(H48, u8)>,
    revealed: Vec<(H48, u8)>,
    entries: usize,
}

/// State needed to disconnect one block.
#[derive(Default)]
struct Undo {
    spent: Vec<(Outpoint, Coin)>,
    created: Vec<Outpoint>,
    mmr: Mmr,
    puzzle: Option<RoundUndo>,
    /// The round this block settled, removed from active state.
    settled: Option<(u32, RoundState)>,
    /// Address index changes: each output's root (`false`) and each spent coin's root (`true`).
    roots: Vec<(H48, bool)>,
    /// Snapshot height recorded when this block connected, removed on disconnect.
    snapshot: Option<u32>,
}

/// Storage for main chain block bodies, indexed by height. [`Chain::new`] keeps them in memory;
/// a node can keep them on disk so memory holds only headers and state.
pub trait BlockLog: Send {
    /// Stores the block at the next height.
    fn push(&mut self, b: &Block);
    /// Keeps only blocks below `height`.
    fn truncate(&mut self, height: u32);
    fn get(&self, height: u32) -> Option<Block>;
}

#[derive(Default)]
pub struct MemoryLog(Vec<Block>);

impl BlockLog for MemoryLog {
    fn push(&mut self, b: &Block) {
        self.0.push(b.clone());
    }

    fn truncate(&mut self, height: u32) {
        self.0.truncate(height as usize);
    }

    fn get(&self, height: u32) -> Option<Block> {
        self.0.get(height as usize).cloned()
    }
}

pub struct Chain {
    pub params: Params,
    chain_id: H48,
    headers: Vec<Header>,
    log: Box<dyn BlockLog>,
    ids: Vec<H48>,
    index: HashMap<H48, u32>,
    /// Cumulative work through each height.
    works: Vec<u128>,
    utxo: HashMap<Outpoint, Coin>,
    mmr: Mmr,
    /// Undo data for the latest [`MAX_REORG`] blocks, oldest first.
    undo: VecDeque<Undo>,
    /// Rounds with commits that have not settled yet.
    rounds: HashMap<u32, RoundState>,
    /// For each address: outputs it received and coins it spent, on the main chain.
    roots: HashMap<H48, (u32, u32)>,
    /// Active soft-fork deployments (RFC 0002, item 5).
    deployments: Vec<Deployment>,
    /// Snapshot cadence and publication lag (defaults to `SNAPSHOT_PERIOD` / `SNAPSHOT_LAG`).
    snapshot_period: u32,
    snapshot_lag: u32,
    /// Cached state snapshot commitments keyed by snapshot height `s`.
    snapshots: HashMap<u32, H48>,
}

/// Stages UTXO changes until the entire block passes validation.
struct View<'a> {
    chain: &'a Chain,
    height: u32,
    created: HashMap<Outpoint, Coin>,
    spent: HashSet<Outpoint>,
    weight: usize,
    vcost: u32,
    fees: u64,
    /// Index of the next transaction in the block, starting with 0 for the coinbase.
    pos: u32,
    /// Puzzle records added so far in this block.
    round: RoundDelta,
    instance: Option<(Instance, u64)>,
    /// Mempool views skip block weight and cost limits; block capacity is applied by the template.
    unbounded: bool,
    /// Off while replaying transactions whose signatures were verified on admission.
    check_sigs: bool,
}

enum Change {
    Commit((H48, u8), puzzle::Commit),
    Reveal((H48, u8), Entry),
}

impl View<'_> {
    /// Looks up a commit in this block or earlier ones, and whether it has been revealed.
    fn commit(&self, r: u32, key: &(H48, u8)) -> Option<(&puzzle::Commit, bool)> {
        let c = self.round.commits.get(key).or_else(|| self.chain.rounds.get(&r)?.commits.get(key))?;
        Some((c, c.revealed || self.round.revealed.contains(key)))
    }

    /// Validates puzzle records and returns the proposed changes and verification cost.
    fn puzzle(&mut self, t: &SignedTx) -> Result<(Vec<Change>, u32), BlockError> {
        let bad = BlockError::Tx(rime_core::Error::Puzzle);
        let rules = self.chain.params.puzzle;
        let (h, r, phase) = (self.height, rules.round(self.height), rules.phase(self.height));
        let (mut out, mut cost, mut k) = (vec![], 0, 0);
        let txid = t.tx.txid();
        for (a, aux) in t.tx.aux.iter().enumerate() {
            match aux {
                Aux::Commit { round, commitment } => {
                    if *round != r || phase != Phase::Commit {
                        return Err(bad);
                    }
                    let c = puzzle::Commit { commitment: *commitment, order: (h, self.pos, a as u8), revealed: false };
                    out.push(Change::Commit((txid, a as u8), c));
                }
                Aux::Reveal { round, commit_txid, aux_index } => {
                    if *round != r || phase != Phase::Reveal {
                        return Err(bad);
                    }
                    let key = (*commit_txid, *aux_index);
                    let (c, revealed) = self.commit(r, &key).ok_or(bad.clone())?;
                    let (commitment, order) = (c.commitment, c.order);
                    let twice = out.iter().any(|x| matches!(x, Change::Reveal(k2, _) if *k2 == key));
                    let d = t.reveals.get(k).ok_or(bad.clone())?;
                    k += 1;
                    let seed = self.chain.puzzle_seed(r).expect("an open round has its seed blocks");
                    if revealed || twice || d.commitment(&self.chain.chain_id, r, &seed) != commitment {
                        return Err(bad);
                    }
                    let n = rules.n;
                    let (inst, base) = self.instance.get_or_insert_with(|| {
                        let i = Instance::generate(&seed, n);
                        let b = i.baseline();
                        (i, b)
                    });
                    let score = inst.score(&d.solution)?;
                    if score >= *base {
                        return Err(bad); // The tour must beat the baseline.
                    }
                    out.push(Change::Reveal(key, Entry { score, order, payout: d.payout_root }));
                    cost += REVEAL_VCOST;
                }
                Aux::Other { .. } => {}
            }
        }
        if k != t.reveals.len() {
            return Err(bad);
        }
        Ok((out, cost))
    }

    fn add_outputs(&mut self, tx: &Tx, coinbase: bool) {
        let id = tx.txid();
        for (i, o) in tx.outputs.iter().enumerate() {
            self.created.insert((id, i as u32), Coin { prev: Prevout { output: *o, height: self.height }, coinbase });
        }
    }

    /// Leaves the view unchanged on failure.
    fn add(&mut self, t: &SignedTx) -> Result<(), BlockError> {
        let weight = self.weight + t.weight();
        if weight > MAX_WEIGHT && !self.unbounded {
            return Err(BlockError::TooBig);
        }
        let find = |i: &Input| {
            let o = (i.prev_txid, i.prev_index);
            let c = self.created.get(&o).or_else(|| self.chain.utxo.get(&o)).filter(|_| !self.spent.contains(&o))?;
            self.chain.mature(c, self.height).then_some(c.prev)
        };
        let prev: Vec<Prevout> = t.tx.inputs.iter().map(find).collect::<Option<_>>().ok_or(BlockError::MissingCoin)?;
        let (changes, pcost) = self.puzzle(t)?;
        let vcost = self.vcost + pcost + t.tx.verify_cost(
            &self.chain.chain_id, &prev, &t.witnesses, self.height, self.chain.sunset(self.height), self.check_sigs,
        )?;
        if vcost > MAX_VCOST && !self.unbounded {
            return Err(BlockError::TooBig);
        }
        for c in changes {
            match c {
                Change::Commit(key, c) => {
                    self.round.commits.insert(key, c);
                }
                Change::Reveal(key, e) => {
                    self.round.revealed.insert(key);
                    self.round.entries.push(e);
                }
            }
        }
        self.pos += 1;
        (self.weight, self.vcost) = (weight, vcost);
        self.fees += t.tx.fee; // Fees cannot exceed total inputs, which are bounded by the issued supply.
        self.spent.extend(t.tx.inputs.iter().map(|i| (i.prev_txid, i.prev_index)));
        self.add_outputs(&t.tx, false);
        Ok(())
    }
}

/// Returns the total subsidy at height `h` (7.6).
pub fn subsidy(h: u32) -> u64 {
    (50 * COIN).checked_shr(h / HALVING).unwrap_or(0).max(COIN / 2)
}

/// Returns the 2% of the subsidy that funds the puzzle pool.
pub fn puzzle_subsidy(h: u32) -> u64 {
    subsidy(h) / 50
}

/// Returns the miner's 98% share of the subsidy.
pub fn miner_subsidy(h: u32) -> u64 {
    subsidy(h) - puzzle_subsidy(h)
}

fn coinbase(height: u32, value: u64, policy_root: H48) -> SignedTx {
    let input = Input { prev_txid: [0; 48], prev_index: u32::MAX, sequence: height };
    let outputs = vec![Output { value, policy_version: POLICY_V0, policy_root }];
    SignedTx::new(Tx { inputs: vec![input], outputs, aux: vec![], lock_height: 0, fee: 0 }, vec![])
}

impl Chain {
    /// Creates a chain at genesis that keeps block bodies in memory.
    pub fn new(params: Params) -> Chain {
        Chain::with_log(params, Box::new(MemoryLog::default()))
    }

    /// Creates a chain at genesis that stores block bodies in `log`.
    pub fn with_log(params: Params, log: Box<dyn BlockLog>) -> Chain {
        let z = [0; 48];
        let header = Header {
            version: 1, height: 0, prev_id: z, time: params.genesis_time, target: params.limit.0, nonce: 0,
            tx_root: z, witness_root: z, hist_root: z, aux_root: z,
        };
        let mut c = Chain {
            params, chain_id: params.chain_id(), headers: vec![], log, ids: vec![], index: HashMap::new(), works: vec![],
            utxo: HashMap::new(), mmr: Mmr::default(), undo: VecDeque::new(), rounds: HashMap::new(), roots: HashMap::new(),
            deployments: vec![], snapshot_period: SNAPSHOT_PERIOD, snapshot_lag: SNAPSHOT_LAG, snapshots: HashMap::new(),
        };
        c.push(Block { header, txs: vec![], aux: vec![] }, None);
        c
    }

    /// Genesis has no undo record: it cannot be disconnected.
    fn push(&mut self, b: Block, undo: Option<Undo>) {
        let id = b.header.id();
        let work = Target(b.header.target).work();
        self.mmr.push(id, work);
        self.works.push(self.works.last().copied().unwrap_or(0).saturating_add(work));
        self.index.insert(id, b.header.height);
        self.ids.push(id);
        self.log.push(&b);
        self.headers.push(b.header);
        self.undo.extend(undo);
        if self.undo.len() > MAX_REORG as usize {
            self.undo.pop_front();
        }
    }

    /// Checks whether the chain can disconnect blocks down to `height`.
    pub fn can_rewind_to(&self, height: u32) -> bool {
        self.tip().height - height <= self.undo.len() as u32
    }

    /// Disconnects the tip and restores the UTXO set. Returns `None` at genesis or past [`MAX_REORG`].
    pub fn disconnect(&mut self) -> Option<Block> {
        let height = self.tip().height;
        if height == 0 || self.undo.is_empty() {
            return None;
        }
        let b = self.log.get(height).expect("the log holds every main chain block");
        let (id, u) = (self.ids.pop()?, self.undo.pop_back()?);
        self.headers.pop();
        self.log.truncate(height);
        self.index.remove(&id);
        for (r, spend) in &u.roots {
            let e = self.roots.get_mut(r).expect("indexed when connected");
            if *spend { e.1 -= 1 } else { e.0 -= 1 }
            if *e == (0, 0) {
                self.roots.remove(r);
            }
        }
        self.works.pop();
        for o in &u.created {
            self.utxo.remove(o);
        }
        self.utxo.extend(u.spent);
        self.mmr = u.mmr;
        if let Some((r, st)) = u.settled {
            self.rounds.insert(r, st);
        }
        if let Some(p) = u.puzzle {
            let st = self.rounds.get_mut(&p.round).expect("the round holds this block's records");
            for key in &p.added {
                st.commits.remove(key);
            }
            for key in &p.revealed {
                st.commits.get_mut(key).expect("revealed commits exist").revealed = false;
            }
            st.entries.truncate(st.entries.len() - p.entries);
            if st.commits.is_empty() {
                self.rounds.remove(&p.round);
            }
        }
        if let Some(s) = u.snapshot {
            self.snapshots.remove(&s);
        }
        Some(b)
    }

    /// Returns the block's height on the main chain.
    pub fn height_of(&self, id: &H48) -> Option<u32> {
        self.index.get(id).copied()
    }

    pub fn id_at(&self, height: u32) -> Option<H48> {
        self.ids.get(height as usize).copied()
    }

    /// Returns cumulative work through `height`.
    pub fn work_at(&self, height: u32) -> u128 {
        self.works[height as usize]
    }

    /// Lists the latest 10 blocks for sync, then doubles the step size until genesis.
    pub fn locator(&self) -> Vec<H48> {
        let (mut h, mut step, mut out) = (self.tip().height as i64, 1, vec![]);
        while h > 0 {
            out.push(self.ids[h as usize]);
            if out.len() >= 10 {
                step *= 2;
            }
            h -= step;
        }
        out.push(self.ids[0]);
        out
    }

    /// Returns the main chain block at `height`.
    pub fn block(&self, height: u32) -> Option<Block> {
        (height <= self.tip().height).then(|| self.log.get(height)).flatten()
    }

    /// Iterates main chain blocks from `height` to the tip.
    pub fn blocks_from(&self, height: u32) -> impl Iterator<Item = Block> + '_ {
        (height..=self.tip().height).map_while(|h| self.log.get(h))
    }

    pub fn header(&self, height: u32) -> Option<&Header> {
        self.headers.get(height as usize)
    }

    pub fn tip(&self) -> &Header {
        self.headers.last().expect("genesis exists")
    }

    /// Returns how many outputs `root` has received and how many of its coins were spent on the main chain.
    pub fn root_history(&self, root: &H48) -> (u32, u32) {
        self.roots.get(root).copied().unwrap_or_default()
    }

    pub fn tip_id(&self) -> H48 {
        *self.ids.last().expect("genesis exists")
    }

    pub fn work(&self) -> u128 {
        self.mmr.work()
    }

    pub fn utxo(&self) -> &HashMap<Outpoint, Coin> {
        &self.utxo
    }

    /// Checks whether this coin can be spent at `height`.
    pub fn mature(&self, c: &Coin, height: u32) -> bool {
        !c.coinbase || height - c.prev.height >= self.params.maturity
    }

    /// Configures soft-fork deployments for this chain instance. Panics if any deployment is invalid.
    pub fn set_deployments(&mut self, deployments: Vec<Deployment>) {
        assert!(deployments.iter().all(Deployment::is_valid), "invalid deployment parameters");
        self.deployments = deployments;
    }

    /// Overrides the snapshot period and publication lag (for tests).
    pub fn set_snapshot_schedule(&mut self, period: u32, lag: u32) {
        assert!(period > 0 && lag > 0, "snapshot period and lag must be positive");
        self.snapshot_period = period;
        self.snapshot_lag = lag;
    }

    /// Evaluates a deployment's state at `height` along this chain's ancestors.
    pub fn deployment_state(&self, d: &Deployment, height: u32) -> activation::State {
        d.state_at(height, |h| self.headers.get(h as usize).map(|hd| hd.version))
    }

    /// Returns whether `rule` is active at `height` via any configured deployment.
    pub fn is_rule_active(&self, rule: Rule, height: u32) -> bool {
        self.deployments.iter().any(|d| d.rule == rule && self.deployment_state(d, height) == activation::State::Active)
    }

    /// Returns the snapshot height published at block `height`, if `height` is a publication height.
    pub fn snapshot_for_publication(&self, height: u32) -> Option<u32> {
        let s = height.checked_sub(self.snapshot_lag)?;
        (s > 0 && s.is_multiple_of(self.snapshot_period)).then_some(s)
    }

    /// Computes the RFC 0002 item 6 state snapshot commitment for the current tip state:
    /// `H("RIME/snapshot/v1", chain_id || s || block_id[s] || U || P)`.
    pub fn snapshot_commitment(&self) -> H48 {
        let mut utxo: Vec<_> = self.utxo.iter().collect();
        utxo.sort_unstable_by_key(|(k, _)| **k);
        let mut stream = Vec::with_capacity(utxo.len() * 114);
        for ((txid, idx), c) in utxo {
            let out = &c.prev.output;
            stream.extend(txid);
            stream.extend(idx.to_le_bytes());
            stream.extend(out.value.to_le_bytes());
            stream.push(out.policy_version);
            stream.extend(out.policy_root);
            stream.extend(c.prev.height.to_le_bytes());
            stream.push(c.coinbase as u8);
        }
        let u_root = if stream.is_empty() {
            h("RIME/snapshot/empty", &[])
        } else {
            let leaves = stream.chunks(SNAPSHOT_CHUNK).map(|c| h("RIME/snapshot/chunk", &[c])).collect();
            merkle(leaves)
        };

        let mut p_buf = Vec::new();
        let mut rounds: Vec<_> = self.rounds.iter().collect();
        rounds.sort_unstable_by_key(|(r, _)| **r);
        p_buf.extend((rounds.len() as u32).to_le_bytes());
        for (r, st) in rounds {
            p_buf.extend(r.to_le_bytes());
            let mut commits: Vec<_> = st.commits.iter().collect();
            commits.sort_unstable_by_key(|(k, _)| **k);
            p_buf.extend((commits.len() as u32).to_le_bytes());
            for ((txid, a), c) in commits {
                p_buf.extend(txid);
                p_buf.push(*a);
                p_buf.extend(c.commitment);
                p_buf.extend(c.order.0.to_le_bytes());
                p_buf.extend(c.order.1.to_le_bytes());
                p_buf.push(c.order.2);
                p_buf.push(c.revealed as u8);
            }
            p_buf.extend((st.entries.len() as u32).to_le_bytes());
            for e in &st.entries {
                p_buf.extend(e.score.to_le_bytes());
                p_buf.extend(e.order.0.to_le_bytes());
                p_buf.extend(e.order.1.to_le_bytes());
                p_buf.push(e.order.2);
                p_buf.extend(e.payout);
            }
        }
        let p_root = h("RIME/snapshot/puzzle", &[&p_buf]);

        let s = self.tip().height;
        h("RIME/snapshot/v1", &[&self.chain_id, &s.to_le_bytes(), &self.tip_id(), &u_root, &p_root])
    }

    pub fn sunset(&self, height: u32) -> &'static [u16] {
        if self.params.lattice_sunset.is_some_and(|s| height >= s) || self.is_rule_active(Rule::LatticeSunset, height) {
            LATTICE
        } else {
            &[]
        }
    }

    pub fn next_target(&self) -> Target {
        let (t, l) = (self.tip(), self.params.limit);
        asert(l, l, t.time as i64 - self.params.genesis_time as i64, t.height as i64)
    }

    fn median_time(&self) -> u64 {
        let mut t: Vec<u64> = self.headers.iter().rev().take(11).map(|h| h.time).collect();
        t.sort_unstable();
        t[t.len() / 2]
    }

    fn view(&self) -> View<'_> {
        let height = self.tip().height + 1;
        View {
            chain: self, height, created: HashMap::new(), spent: HashSet::new(), weight: 0, vcost: 0, fees: 0, pos: 1,
            round: RoundDelta::default(), instance: None, unbounded: false, check_sigs: true,
        }
    }

    /// Validates and connects a block without changing state on failure.
    /// Pass `None` for `pow` only when replaying locally verified blocks.
    pub fn connect(&mut self, b: Block, now: u64, pow: Option<&mut Pow>) -> Result<(), BlockError> {
        let hd = &b.header;
        let rules = [
            // The low byte is the header format; the other bits signal soft-fork readiness.
            (hd.version & 0xff == 1, "version"),
            (hd.height == self.tip().height + 1, "height"),
            (hd.prev_id == self.tip_id(), "prev_id"),
            (hd.time > self.median_time(), "time"),
            (hd.target == self.next_target().0, "target"),
            (hd.hist_root == self.mmr.root(), "hist_root"),
        ];
        if let Some((_, name)) = rules.iter().find(|r| !r.0) {
            return Err(BlockError::Header(name));
        }
        if hd.time > now.saturating_add(MAX_FUTURE) {
            return Err(BlockError::Future);
        }
        if let Some(pow) = pow {
            let hash = pow.hash(&self.pow_key(hd.height), &hd.encode()).map_err(|e| BlockError::RandomX(e.to_string()))?;
            if !Target(hd.target).met_by(&hash) {
                return Err(BlockError::Pow);
            }
        }
        // Check the commitments first: every later failure is then a property of the block id.
        if b.roots() != (hd.tx_root, hd.witness_root) || b.aux_root() != hd.aux_root {
            return Err(BlockError::Body);
        }
        if self.is_rule_active(Rule::StateSnapshot, hd.height) {
            let entry = b.aux.iter().find(|(t, _)| *t == SNAPSHOT_AUX_TYPE).map(|(_, c)| *c);
            match self.snapshot_for_publication(hd.height) {
                Some(s) => {
                    let expected = self.snapshots.get(&s).copied();
                    if entry.is_none() || entry != expected {
                        return Err(BlockError::Header("snapshot"));
                    }
                }
                None => {
                    if entry.is_some() {
                        return Err(BlockError::Header("snapshot"));
                    }
                }
            }
        }
        let (cb, txs) = b.txs.split_first().ok_or(BlockError::Coinbase)?;
        let mut v = self.view();
        v.weight = cb.weight() + aux_weight(b.aux.len());
        if v.weight > MAX_WEIGHT {
            return Err(BlockError::TooBig);
        }
        txs.iter().try_for_each(|t| v.add(t))?;
        // The coinbase must contain exactly the miner output followed by puzzle payouts in rank order.
        let settle = self.settlement(hd.height);
        let prizes = settle.as_ref().map_or(&[][..], |s| &s.1[..]);
        let outs = &cb.tx.outputs;
        let (mine, tail) = outs.split_at(outs.len().saturating_sub(prizes.len()));
        let paid = mine.iter().try_fold(0u64, |a, o| a.checked_add(o.value));
        let shape = coinbase(hd.height, 0, [0; 48]).tx;
        if mine.is_empty()
            || tail != prizes
            || paid != Some(miner_subsidy(hd.height) + v.fees)
            || (&cb.tx.inputs, &cb.tx.aux, cb.tx.lock_height, cb.tx.fee) != (&shape.inputs, &shape.aux, 0, 0)
            || !cb.witnesses.is_empty()
            || !cb.reveals.is_empty()
        {
            return Err(BlockError::Coinbase);
        }
        v.add_outputs(&cb.tx, true);
        let View { created, spent, round, .. } = v;
        let mut undo = Undo { mmr: self.mmr.clone(), ..Undo::default() };
        if let Some((r, _)) = settle {
            undo.settled = self.rounds.remove(&r).map(|st| (r, st));
        }
        if !round.commits.is_empty() || !round.revealed.is_empty() {
            let r = self.params.puzzle.round(hd.height);
            let st = self.rounds.entry(r).or_default();
            let added: Vec<_> = round.commits.keys().copied().collect();
            st.commits.extend(round.commits);
            for key in &round.revealed {
                st.commits.get_mut(key).expect("validated").revealed = true;
            }
            let entries = round.entries.len();
            st.entries.extend(round.entries);
            undo.puzzle = Some(RoundUndo { round: r, added, revealed: round.revealed.into_iter().collect(), entries });
        }
        // Index every output and spend, including outputs created and spent within this block.
        let mut fresh: HashMap<Outpoint, H48> = HashMap::new();
        for (k, t) in b.txs.iter().enumerate() {
            if k > 0 {
                for i in &t.tx.inputs {
                    let o = (i.prev_txid, i.prev_index);
                    let r = fresh.get(&o).copied().or_else(|| self.utxo.get(&o).map(|c| c.prev.output.policy_root));
                    undo.roots.push((r.expect("validated inputs exist"), true));
                }
            }
            let id = t.tx.txid();
            for (i, out) in t.tx.outputs.iter().enumerate() {
                fresh.insert((id, i as u32), out.policy_root);
                undo.roots.push((out.policy_root, false));
            }
        }
        for (r, spend) in &undo.roots {
            let e = self.roots.entry(*r).or_default();
            if *spend { e.1 += 1 } else { e.0 += 1 }
        }
        for o in &spent {
            // Outputs created and spent in the same block never enter the UTXO set.
            if let Some(c) = self.utxo.remove(o) {
                undo.spent.push((*o, c));
            }
        }
        for (o, c) in created {
            if !spent.contains(&o) {
                undo.created.push(o);
                self.utxo.insert(o, c);
            }
        }
        let height = b.header.height;
        let is_snap = height > 0 && height.is_multiple_of(self.snapshot_period);
        if is_snap {
            undo.snapshot = Some(height);
        }
        self.push(b, Some(undo));
        if is_snap {
            let c = self.snapshot_commitment();
            self.snapshots.insert(height, c);
        }
        Ok(())
    }

    pub fn chain_id(&self) -> H48 {
        self.chain_id
    }

    /// Replaces the backing block log (used when attaching disk storage to a restored snapshot).
    pub fn set_log(&mut self, log: Box<dyn BlockLog>) {
        self.log = log;
    }

    /// Hashes the complete consensus state: tip, MMR, UTXO set, and active puzzle rounds.
    /// Two nodes on the same tip must agree; a rolled-back chain must match a replay.
    pub fn state_digest(&self) -> H48 {
        let mut o = vec![];
        o.extend(self.tip_id());
        o.extend(self.mmr.root());
        let mut utxo: Vec<_> = self.utxo.iter().collect();
        utxo.sort_unstable_by_key(|(k, _)| **k);
        for ((txid, i), c) in utxo {
            let out = &c.prev.output;
            o.extend(txid);
            o.extend(i.to_le_bytes());
            o.extend(out.value.to_le_bytes());
            o.push(out.policy_version);
            o.extend(out.policy_root);
            o.extend(c.prev.height.to_le_bytes());
            o.push(c.coinbase as u8);
        }
        let mut rounds: Vec<_> = self.rounds.iter().collect();
        rounds.sort_unstable_by_key(|(r, _)| **r);
        for (r, st) in rounds {
            o.extend(r.to_le_bytes());
            let mut commits: Vec<_> = st.commits.iter().collect();
            commits.sort_unstable_by_key(|(k, _)| **k);
            for ((txid, a), c) in commits {
                o.extend(txid);
                o.push(*a);
                o.extend(c.commitment);
                o.extend(c.order.0.to_le_bytes());
                o.extend(c.order.1.to_le_bytes());
                o.push(c.order.2);
                o.push(c.revealed as u8);
            }
            for e in &st.entries {
                o.extend(e.score.to_le_bytes());
                o.extend(e.order.0.to_le_bytes());
                o.extend(e.order.1.to_le_bytes());
                o.push(e.order.2);
                o.extend(e.payout);
            }
        }
        h("RIME/state", &[&o])
    }

    /// Returns the seed for round `r`, or `None` until all its seed blocks exist.
    pub fn puzzle_seed(&self, r: u32) -> Option<H48> {
        let ids: Vec<H48> = self.params.puzzle.seed_heights(r)?.map(|h| self.id_at(h)).collect::<Option<_>>()?;
        Some(rime_core::puzzle::seed(&self.chain_id, r, &ids))
    }

    pub fn round_state(&self, r: u32) -> Option<&RoundState> {
        self.rounds.get(&r)
    }

    /// Returns the puzzle share of the subsidies at heights `[rK, rK + K)`. There is no rollover.
    pub fn pool(&self, r: u32) -> u64 {
        let k = self.params.puzzle.k;
        if r == 0 { 0 } else { (r * k..(r + 1) * k).map(puzzle_subsidy).sum() }
    }

    /// Returns the round and payouts due at height `h`, or `None` outside settlement blocks.
    pub fn settlement(&self, h: u32) -> Option<(u32, Vec<Output>)> {
        let r = self.params.puzzle.settles(h)?;
        let ranking = self.rounds.get(&r).map(RoundState::ranking).unwrap_or_default();
        let top = &ranking[..ranking.len().min(5)];
        let outs = top.iter().zip(prizes(self.pool(r), top.len())).filter(|(_, v)| *v > 0)
            .map(|(e, value)| Output { value, policy_version: POLICY_V0, policy_root: e.payout }).collect();
        Some((r, outs))
    }

    /// Returns the PoW key for `height` on this chain.
    pub fn pow_key(&self, height: u32) -> H48 {
        pow_key(&self.chain_id, &self.ids[key_height(height) as usize])
    }

    /// Builds an unsolved block template, skipping candidates that are currently invalid.
    pub fn template(&self, payout: H48, pending: &[SignedTx], now: u64) -> Block {
        let mut v = self.view();
        let height = v.height;
        let prizes = self.settlement(height).map(|s| s.1).unwrap_or_default();
        let mut aux = vec![];
        if self.is_rule_active(Rule::StateSnapshot, height)
            && let Some(s) = self.snapshot_for_publication(height)
            && let Some(&c) = self.snapshots.get(&s)
        {
            aux.push((SNAPSHOT_AUX_TYPE, c));
        }
        let mut cb = coinbase(height, 0, payout);
        cb.tx.outputs.extend(&prizes);
        v.weight = cb.weight() + aux_weight(aux.len());
        // Retry skipped transactions until nothing more fits, so a child listed before its parent is kept.
        let (mut txs, mut rest): (Vec<SignedTx>, Vec<&SignedTx>) = (vec![], pending.iter().collect());
        loop {
            let before = rest.len();
            rest.retain(|t| v.add(t).map(|_| txs.push((*t).clone())).is_err());
            if rest.len() == before {
                break;
            }
        }
        cb.tx.outputs[0].value = miner_subsidy(height) + v.fees;
        txs.insert(0, cb);
        let version = 1 | activation::signal_mask(&self.deployments, height, |h| self.headers.get(h as usize).map(|hd| hd.version));
        let header = Header {
            version, height, prev_id: self.tip_id(), time: now.max(self.median_time() + 1), target: self.next_target().0,
            nonce: 0, tx_root: [0; 48], witness_root: [0; 48], hist_root: self.mmr.root(), aux_root: [0; 48],
        };
        let mut b = Block { header, txs, aux };
        (b.header.tx_root, b.header.witness_root) = b.roots();
        b.header.aux_root = b.aux_root();
        b
    }

    /// Checks whether a transaction can follow `pending`, whose signatures were already verified.
    /// The mempool may hold more than one block; the template takes what fits.
    pub fn accepts(&self, pending: &[SignedTx], t: &SignedTx) -> Result<(), BlockError> {
        if t.weight() > MAX_WEIGHT {
            return Err(BlockError::TooBig);
        }
        let mut v = View { unbounded: true, check_sigs: false, ..self.view() };
        pending.iter().for_each(|p| drop(v.add(p)));
        v.check_sigs = true;
        v.add(t)
    }

    /// Mines and connects a block on a single thread.
    pub fn mine(&mut self, payout: H48, pending: &[SignedTx], now: u64, pow: &mut Pow) -> Result<Block, BlockError> {
        let mut b = self.template(payout, pending, now);
        let key = self.pow_key(b.header.height);
        loop {
            let hash = pow.hash(&key, &b.header.encode()).map_err(|e| BlockError::RandomX(e.to_string()))?;
            if Target(b.header.target).met_by(&hash) {
                break;
            }
            b.header.nonce += 1;
        }
        self.connect(b.clone(), now, None)?; // PoW was just verified locally.
        Ok(b)
    }

    /// Serializes the full local chain state (headers, MMR, UTXO set, active puzzle rounds,
    /// address counters, and bounded undo records) with a trailing SHA3-384 integrity digest.
    pub fn encode_snapshot(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend(SNAPSHOT_MAGIC);
        o.extend(self.chain_id);

        o.extend((self.headers.len() as u32).to_le_bytes());
        for hd in &self.headers {
            o.extend(hd.encode());
        }
        o.extend(self.mmr.encode());

        o.extend((self.utxo.len() as u32).to_le_bytes());
        for (op, c) in &self.utxo {
            write_coin(&mut o, *op, *c);
        }

        o.extend((self.rounds.len() as u32).to_le_bytes());
        for (&r, st) in &self.rounds {
            o.extend(r.to_le_bytes());
            write_round(&mut o, st);
        }

        o.extend((self.roots.len() as u32).to_le_bytes());
        for (root, &(recv, spent)) in &self.roots {
            o.extend(root);
            o.extend(recv.to_le_bytes());
            o.extend(spent.to_le_bytes());
        }

        o.extend((self.undo.len() as u32).to_le_bytes());
        for u in &self.undo {
            write_undo(&mut o, u);
        }

        o.extend((self.snapshots.len() as u32).to_le_bytes());
        for (&s, c) in &self.snapshots {
            o.extend(s.to_le_bytes());
            o.extend(c);
        }

        let digest = h("RIME/chainstate-v1", &[&o]);
        o.extend(digest);
        o
    }

    /// Restores a [`Chain`] from a snapshot previously written by [`Chain::encode_snapshot`],
    /// validating the checksum, chain ID, genesis header, and internal invariants.
    pub fn from_snapshot(params: Params, log: Box<dyn BlockLog>, data: &[u8]) -> Result<Chain, rime_core::Error> {
        use rime_core::policy::take;
        if data.len() < SNAPSHOT_MAGIC.len() + 48 {
            return Err(rime_core::Error::Encoding);
        }
        let (body, tag) = data.split_at(data.len() - 48);
        if h("RIME/chainstate-v1", &[body]) != tag {
            return Err(rime_core::Error::Encoding);
        }
        let b = &mut &body[..];
        let magic: [u8; 12] = take(b)?;
        if &magic != SNAPSHOT_MAGIC {
            return Err(rime_core::Error::Encoding);
        }
        let chain_id: H48 = take(b)?;
        if chain_id != params.chain_id() {
            return Err(rime_core::Error::Encoding);
        }

        let n_headers = u32::from_le_bytes(take(b)?) as usize;
        if n_headers == 0 {
            return Err(rime_core::Error::Encoding);
        }
        let mut headers = Vec::with_capacity(n_headers);
        let mut ids = Vec::with_capacity(n_headers);
        let mut index = HashMap::with_capacity(n_headers);
        let mut works = Vec::with_capacity(n_headers);
        let mut total_work = 0u128;
        for h_idx in 0..n_headers {
            let hd = Header::read(b)?;
            if hd.height != h_idx as u32 {
                return Err(rime_core::Error::Encoding);
            }
            if h_idx > 0 && hd.prev_id != ids[h_idx - 1] {
                return Err(rime_core::Error::Encoding);
            }
            let id = hd.id();
            total_work = total_work.saturating_add(Target(hd.target).work());
            index.insert(id, hd.height);
            ids.push(id);
            works.push(total_work);
            headers.push(hd);
        }

        let z = [0; 48];
        let expected_genesis = Header {
            version: 1, height: 0, prev_id: z, time: params.genesis_time, target: params.limit.0, nonce: 0,
            tx_root: z, witness_root: z, hist_root: z, aux_root: z,
        };
        if headers[0] != expected_genesis {
            return Err(rime_core::Error::Encoding);
        }

        let mmr = Mmr::read(b)?;
        if mmr.len() != n_headers as u32 || mmr.work() != total_work {
            return Err(rime_core::Error::Encoding);
        }

        let n_utxo = u32::from_le_bytes(take(b)?) as usize;
        let mut utxo = HashMap::with_capacity(n_utxo);
        for _ in 0..n_utxo {
            let (op, c) = read_coin(b)?;
            utxo.insert(op, c);
        }

        let n_rounds = u32::from_le_bytes(take(b)?) as usize;
        let mut rounds = HashMap::with_capacity(n_rounds);
        for _ in 0..n_rounds {
            let r = u32::from_le_bytes(take(b)?);
            rounds.insert(r, read_round(b)?);
        }

        let n_roots = u32::from_le_bytes(take(b)?) as usize;
        let mut roots = HashMap::with_capacity(n_roots);
        for _ in 0..n_roots {
            let root: H48 = take(b)?;
            let recv = u32::from_le_bytes(take(b)?);
            let spent = u32::from_le_bytes(take(b)?);
            roots.insert(root, (recv, spent));
        }

        let n_undo = u32::from_le_bytes(take(b)?) as usize;
        if n_undo > MAX_REORG as usize || n_undo > n_headers - 1 {
            return Err(rime_core::Error::Encoding);
        }
        let mut undo = VecDeque::with_capacity(n_undo);
        for _ in 0..n_undo {
            undo.push_back(read_undo(b)?);
        }

        let n_snaps = u32::from_le_bytes(take(b)?) as usize;
        let mut snapshots = HashMap::with_capacity(n_snaps);
        for _ in 0..n_snaps {
            let s = u32::from_le_bytes(take(b)?);
            snapshots.insert(s, take(b)?);
        }

        if !b.is_empty() {
            return Err(rime_core::Error::Encoding);
        }

        Ok(Chain {
            params, chain_id, headers, log, ids, index, works, utxo, mmr, undo, rounds, roots,
            deployments: vec![], snapshot_period: SNAPSHOT_PERIOD, snapshot_lag: SNAPSHOT_LAG, snapshots,
        })
    }
}

const SNAPSHOT_MAGIC: &[u8; 12] = b"RIME-STATE\x00\x02";

fn read_bool(b: &mut &[u8]) -> Result<bool, rime_core::Error> {
    let [v] = rime_core::policy::take(b)?;
    match v {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(rime_core::Error::Encoding),
    }
}

fn write_coin(o: &mut Vec<u8>, op: Outpoint, c: Coin) {
    o.extend(op.0);
    o.extend(op.1.to_le_bytes());
    o.extend(c.prev.output.value.to_le_bytes());
    o.push(c.prev.output.policy_version);
    o.extend(c.prev.output.policy_root);
    o.extend(c.prev.height.to_le_bytes());
    o.push(c.coinbase as u8);
}

fn read_coin(b: &mut &[u8]) -> Result<(Outpoint, Coin), rime_core::Error> {
    use rime_core::policy::take;
    let txid: H48 = take(b)?;
    let vout = u32::from_le_bytes(take(b)?);
    let value = u64::from_le_bytes(take(b)?);
    let [policy_version] = take(b)?;
    let policy_root: H48 = take(b)?;
    let height = u32::from_le_bytes(take(b)?);
    let coinbase = read_bool(b)?;
    Ok(((txid, vout), Coin { prev: Prevout { output: Output { value, policy_version, policy_root }, height }, coinbase }))
}

fn write_round(o: &mut Vec<u8>, st: &RoundState) {
    o.extend((st.commits.len() as u32).to_le_bytes());
    for ((txid, a), c) in &st.commits {
        o.extend(txid);
        o.push(*a);
        o.extend(c.commitment);
        o.extend(c.order.0.to_le_bytes());
        o.extend(c.order.1.to_le_bytes());
        o.push(c.order.2);
        o.push(c.revealed as u8);
    }
    o.extend((st.entries.len() as u32).to_le_bytes());
    for e in &st.entries {
        o.extend(e.score.to_le_bytes());
        o.extend(e.order.0.to_le_bytes());
        o.extend(e.order.1.to_le_bytes());
        o.push(e.order.2);
        o.extend(e.payout);
    }
}

fn read_round(b: &mut &[u8]) -> Result<RoundState, rime_core::Error> {
    use rime_core::policy::take;
    let n_commits = u32::from_le_bytes(take(b)?) as usize;
    let mut commits = HashMap::with_capacity(n_commits);
    for _ in 0..n_commits {
        let txid: H48 = take(b)?;
        let [a] = take(b)?;
        let commitment: H48 = take(b)?;
        let oh = u32::from_le_bytes(take(b)?);
        let op = u32::from_le_bytes(take(b)?);
        let [oa] = take(b)?;
        let revealed = read_bool(b)?;
        commits.insert((txid, a), puzzle::Commit { commitment, order: (oh, op, oa), revealed });
    }
    let n_entries = u32::from_le_bytes(take(b)?) as usize;
    let mut entries = Vec::with_capacity(n_entries);
    for _ in 0..n_entries {
        let score = u64::from_le_bytes(take(b)?);
        let oh = u32::from_le_bytes(take(b)?);
        let op = u32::from_le_bytes(take(b)?);
        let [oa] = take(b)?;
        let payout: H48 = take(b)?;
        entries.push(Entry { score, order: (oh, op, oa), payout });
    }
    Ok(RoundState { commits, entries })
}

fn write_undo(o: &mut Vec<u8>, u: &Undo) {
    o.extend((u.spent.len() as u32).to_le_bytes());
    for (op, c) in &u.spent {
        write_coin(o, *op, *c);
    }
    o.extend((u.created.len() as u32).to_le_bytes());
    for (txid, vout) in &u.created {
        o.extend(txid);
        o.extend(vout.to_le_bytes());
    }
    o.extend(u.mmr.encode());
    match &u.puzzle {
        Some(p) => {
            o.push(1);
            o.extend(p.round.to_le_bytes());
            o.extend((p.added.len() as u32).to_le_bytes());
            for (txid, a) in &p.added {
                o.extend(txid);
                o.push(*a);
            }
            o.extend((p.revealed.len() as u32).to_le_bytes());
            for (txid, a) in &p.revealed {
                o.extend(txid);
                o.push(*a);
            }
            o.extend((p.entries as u32).to_le_bytes());
        }
        None => o.push(0),
    }
    match &u.settled {
        Some((r, st)) => {
            o.push(1);
            o.extend(r.to_le_bytes());
            write_round(o, st);
        }
        None => o.push(0),
    }
    o.extend((u.roots.len() as u32).to_le_bytes());
    for (root, spend) in &u.roots {
        o.extend(root);
        o.push(*spend as u8);
    }
    match u.snapshot {
        Some(s) => {
            o.push(1);
            o.extend(s.to_le_bytes());
        }
        None => o.push(0),
    }
}

fn read_undo(b: &mut &[u8]) -> Result<Undo, rime_core::Error> {
    use rime_core::policy::take;
    let n_spent = u32::from_le_bytes(take(b)?) as usize;
    let mut spent = Vec::with_capacity(n_spent);
    for _ in 0..n_spent {
        spent.push(read_coin(b)?);
    }
    let n_created = u32::from_le_bytes(take(b)?) as usize;
    let mut created = Vec::with_capacity(n_created);
    for _ in 0..n_created {
        created.push((take(b)?, u32::from_le_bytes(take(b)?)));
    }
    let mmr = Mmr::read(b)?;
    let puzzle = if read_bool(b)? {
        let round = u32::from_le_bytes(take(b)?);
        let n_added = u32::from_le_bytes(take(b)?) as usize;
        let mut added = Vec::with_capacity(n_added);
        for _ in 0..n_added {
            let txid: H48 = take(b)?;
            let [a] = take(b)?;
            added.push((txid, a));
        }
        let n_rev = u32::from_le_bytes(take(b)?) as usize;
        let mut revealed = Vec::with_capacity(n_rev);
        for _ in 0..n_rev {
            let txid: H48 = take(b)?;
            let [a] = take(b)?;
            revealed.push((txid, a));
        }
        let entries = u32::from_le_bytes(take(b)?) as usize;
        Some(RoundUndo { round, added, revealed, entries })
    } else {
        None
    };
    let settled = if read_bool(b)? {
        let r = u32::from_le_bytes(take(b)?);
        Some((r, read_round(b)?))
    } else {
        None
    };
    let n_roots = u32::from_le_bytes(take(b)?) as usize;
    let mut roots = Vec::with_capacity(n_roots);
    for _ in 0..n_roots {
        roots.push((take(b)?, read_bool(b)?));
    }
    let snapshot = if read_bool(b)? { Some(u32::from_le_bytes(take(b)?)) } else { None };
    Ok(Undo { spent, created, mmr, puzzle, settled, roots, snapshot })
}
