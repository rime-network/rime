//! Transaction format, transaction IDs, signature hashes, and spending authorization (section 7).
use crate::Error;
use crate::hash::{H48, h};
use crate::policy::take;
use crate::witness::{Context, Witness};
use alloc::vec::Vec;

pub const TX_VERSION: u16 = 1;
/// Older nodes let anyone spend unknown policy versions to allow soft forks.
pub const POLICY_V0: u8 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Input {
    pub prev_txid: H48,
    pub prev_index: u32,
    pub sequence: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output {
    pub value: u64,
    pub policy_version: u8,
    pub policy_root: H48,
}

pub const AUX_COMMIT: u8 = 1;
pub const AUX_REVEAL: u8 = 2;

/// Length-prefixed records (7.1). The first two types carry puzzle data.
/// Nodes skip unknown types by length and accept them for soft forks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aux {
    Commit { round: u32, commitment: H48 },
    /// The witness carries the reveal data ([`crate::puzzle::RevealData`]).
    Reveal { round: u32, commit_txid: H48, aux_index: u8 },
    Other { ty: u8, data: Vec<u8> },
}

impl Aux {
    pub fn encode(&self) -> Vec<u8> {
        let (ty, body) = match self {
            Aux::Commit { round, commitment } => (AUX_COMMIT, [&round.to_le_bytes()[..], commitment].concat()),
            Aux::Reveal { round, commit_txid, aux_index } => {
                (AUX_REVEAL, [&round.to_le_bytes()[..], commit_txid, &[*aux_index]].concat())
            }
            Aux::Other { ty, data } => (*ty, data.clone()),
        };
        [&[ty][..], &(body.len() as u16).to_le_bytes(), &body].concat()
    }

    fn read(b: &mut &[u8]) -> Result<Aux, Error> {
        let ([ty], len) = (take(b)?, u16::from_le_bytes(take(b)?) as usize);
        let (mut body, rest) = b.split_at_checked(len).ok_or(Error::Encoding)?;
        *b = rest;
        let fixed = |n| if len == n { Ok(()) } else { Err(Error::Encoding) };
        let body = &mut body;
        Ok(match ty {
            AUX_COMMIT => {
                fixed(52)?;
                Aux::Commit { round: u32::from_le_bytes(take(body)?), commitment: take(body)? }
            }
            AUX_REVEAL => {
                fixed(53)?;
                let (round, commit_txid, [aux_index]) = (u32::from_le_bytes(take(body)?), take(body)?, take(body)?);
                Aux::Reveal { round, commit_txid, aux_index }
            }
            _ => Aux::Other { ty, data: body.to_vec() },
        })
    }
}

/// A transaction without witnesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tx {
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
    pub aux: Vec<Aux>,
    pub lock_height: u32,
    pub fee: u64,
}

/// A spent output and its creation height from the UTXO set.
#[derive(Debug, Clone, Copy)]
pub struct Prevout {
    pub output: Output,
    pub height: u32,
}

impl Output {
    pub fn encode(&self) -> Vec<u8> {
        [&self.value.to_le_bytes()[..], &[self.policy_version], &self.policy_root].concat()
    }
}

impl Tx {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::new();
        for n in [TX_VERSION, self.inputs.len() as u16, self.outputs.len() as u16] {
            o.extend(n.to_le_bytes());
        }
        o.push(self.aux.len() as u8);
        o.extend(self.lock_height.to_le_bytes());
        o.extend(self.fee.to_le_bytes());
        for i in &self.inputs {
            o.extend(i.prev_txid);
            o.extend(i.prev_index.to_le_bytes());
            o.extend(i.sequence.to_le_bytes());
        }
        self.outputs.iter().for_each(|x| o.extend(x.encode()));
        self.aux.iter().for_each(|x| o.extend(x.encode()));
        o
    }

    pub fn txid(&self) -> H48 {
        h("RIME/tx", &[&self.encode()])
    }

    /// Covers the chain, the full transaction, all spent outputs, and the selected leaf. Excludes the input index.
    pub fn sighash(&self, chain_id: &H48, prevouts: &[Prevout], leaf_hash: &H48) -> H48 {
        sighash(chain_id, &self.commitments(prevouts), leaf_hash)
    }

    /// Computes `(txid, prevouts_hash)` once per transaction to avoid quadratic hashing across inputs.
    fn commitments(&self, prevouts: &[Prevout]) -> (H48, H48) {
        let spent: Vec<u8> = prevouts.iter().flat_map(|p| p.output.encode()).collect();
        (self.txid(), h("RIME/prevouts", &[&spent]))
    }

    /// Decodes one transaction strictly from the start of `b`.
    pub fn read(b: &mut &[u8]) -> Result<Tx, Error> {
        let version = u16::from_le_bytes(take(b)?);
        let (n_in, n_out) = (u16::from_le_bytes(take(b)?), u16::from_le_bytes(take(b)?));
        let [n_aux] = take(b)?;
        if version != TX_VERSION {
            return Err(Error::Encoding);
        }
        let (lock_height, fee) = (u32::from_le_bytes(take(b)?), u64::from_le_bytes(take(b)?));
        let input = |b: &mut &[u8]| {
            Ok(Input { prev_txid: take(b)?, prev_index: u32::from_le_bytes(take(b)?), sequence: u32::from_le_bytes(take(b)?) })
        };
        let output = |b: &mut &[u8]| {
            let (value, [policy_version]) = (u64::from_le_bytes(take(b)?), take(b)?);
            Ok(Output { value, policy_version, policy_root: take(b)? })
        };
        let inputs = (0..n_in).map(|_| input(b)).collect::<Result<_, Error>>()?;
        let outputs = (0..n_out).map(|_| output(b)).collect::<Result<_, Error>>()?;
        let aux = (0..n_aux).map(|_| Aux::read(b)).collect::<Result<_, Error>>()?;
        Ok(Tx { inputs, outputs, aux, lock_height, fee })
    }

    pub fn weight(&self, witnesses: &[Witness]) -> usize {
        4 * self.encode().len() + witnesses.iter().map(|w| w.encode().len()).sum::<usize>()
    }

    /// Like [`Tx::verify_cost`], but discards the verification cost.
    pub fn verify(
        &self, chain_id: &H48, prevouts: &[Prevout], witnesses: &[Witness], height: u32, sunset: &[u16],
    ) -> Result<(), Error> {
        self.verify_cost(chain_id, prevouts, witnesses, height, sunset, true).map(drop)
    }

    /// Checks amounts, duplicate inputs, `lock_height`, and spending authorization for each input.
    /// Returns the verification cost. Supply `prevouts` and `witnesses` in input order.
    /// `check_sigs = false` skips signature verification for transactions already verified against the same chain.
    pub fn verify_cost(
        &self, chain_id: &H48, prevouts: &[Prevout], witnesses: &[Witness], height: u32, sunset: &[u16], check_sigs: bool,
    ) -> Result<u32, Error> {
        let n = self.inputs.len();
        if n == 0 || self.outputs.is_empty() || n > u16::MAX as usize || self.outputs.len() > u16::MAX as usize
            || self.aux.len() > u8::MAX as usize
        {
            return Err(Error::Encoding);
        }
        if prevouts.len() != n || witnesses.len() != n {
            return Err(Error::Items);
        }
        if height < self.lock_height {
            return Err(Error::TimeLock);
        }
        let mut seen: Vec<_> = self.inputs.iter().map(|i| (i.prev_txid, i.prev_index)).collect();
        seen.sort_unstable();
        if seen.windows(2).any(|w| w[0] == w[1]) {
            return Err(Error::DuplicateInput);
        }
        let sum = |mut it: &mut dyn Iterator<Item = u64>| Iterator::try_fold(&mut it, 0u64, u64::checked_add).ok_or(Error::Amount);
        let spent = sum(&mut prevouts.iter().map(|p| p.output.value))?;
        if spent != sum(&mut self.outputs.iter().map(|o| o.value).chain([self.fee]))? {
            return Err(Error::Amount);
        }
        let (commitments, mut vcost) = (self.commitments(prevouts), 0);
        for (i, p) in prevouts.iter().enumerate() {
            if p.output.policy_version != POLICY_V0 {
                continue;
            }
            let (reveal, fresh) = match &witnesses[i] {
                Witness::Full(r) => (r, true),
                Witness::SameAs(j) => {
                    let j = *j as usize;
                    let same = |q: &Prevout| {
                        (q.output.policy_version, q.output.policy_root) == (p.output.policy_version, p.output.policy_root)
                    };
                    match witnesses.get(j) {
                        Some(Witness::Full(r)) if j < i && same(&prevouts[j]) => (r, false),
                        _ => return Err(Error::SameAs),
                    }
                }
            };
            let ctx = Context { height, prev_height: p.height, sunset };
            vcost += reveal.check(&p.output.policy_root, |lh| sighash(chain_id, &commitments, lh), &ctx, fresh && check_sigs)?;
        }
        Ok(vcost)
    }
}

fn sighash(chain_id: &H48, (txid, prevouts): &(H48, H48), leaf_hash: &H48) -> H48 {
    h("RIME/sighash", &[chain_id, txid, prevouts, leaf_hash])
}
