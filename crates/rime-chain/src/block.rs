//! Block format (7.5), transaction Merkle tree, and header MMR.
use rime_core::Error;
use rime_core::hash::{H48, h};
use rime_core::policy::take;
use rime_core::puzzle::RevealData;
use rime_core::tx::{Aux, Tx};
use rime_core::witness::Witness;

/// A transaction and its witnesses. The coinbase has no witnesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedTx {
    pub tx: Tx,
    pub witnesses: Vec<Witness>,
    /// One entry per `Reveal` auxiliary record, in the same order.
    pub reveals: Vec<RevealData>,
}

impl SignedTx {
    pub fn new(tx: Tx, witnesses: Vec<Witness>) -> SignedTx {
        SignedTx { tx, witnesses, reveals: vec![] }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut o = self.tx.encode();
        self.witnesses.iter().for_each(|w| o.extend(w.encode()));
        self.reveals.iter().for_each(|r| o.extend(r.encode()));
        o
    }

    pub fn read(b: &mut &[u8], coinbase: bool) -> Result<SignedTx, Error> {
        let tx = Tx::read(b)?;
        let n = if coinbase { 0 } else { tx.inputs.len() };
        let witnesses = (0..n).map(|_| Witness::read(b)).collect::<Result<_, _>>()?;
        let reveals = (0..n_reveals(&tx)).map(|_| RevealData::read(b)).collect::<Result<_, _>>()?;
        Ok(SignedTx { tx, witnesses, reveals })
    }

    pub fn weight(&self) -> usize {
        self.tx.weight(&self.witnesses) + self.reveals.iter().map(|r| r.encode().len()).sum::<usize>()
    }
}

pub fn n_reveals(tx: &Tx) -> usize {
    tx.aux.iter().filter(|a| matches!(a, Aux::Reveal { .. })).count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub version: u32,
    pub height: u32,
    pub prev_id: H48,
    pub time: u64,
    pub target: u32,
    pub nonce: u64,
    pub tx_root: H48,
    pub witness_root: H48,
    pub hist_root: H48,
    /// Reserved for snapshot, filter, and puzzle state commitments. Always zero for now.
    pub aux_root: H48,
}

impl Header {
    pub fn encode(&self) -> Vec<u8> {
        let o = [
            &self.version.to_le_bytes()[..], &self.height.to_le_bytes(), &self.prev_id, &self.time.to_le_bytes(),
            &self.target.to_le_bytes(), &self.nonce.to_le_bytes(),
            &self.tx_root, &self.witness_root, &self.hist_root, &self.aux_root,
        ].concat();
        debug_assert_eq!(o.len(), 268);
        o
    }

    pub(crate) fn read(b: &mut &[u8]) -> Result<Header, Error> {
        Ok(Header {
            version: u32::from_le_bytes(take(b)?),
            height: u32::from_le_bytes(take(b)?),
            prev_id: take(b)?,
            time: u64::from_le_bytes(take(b)?),
            target: u32::from_le_bytes(take(b)?),
            nonce: u64::from_le_bytes(take(b)?),
            tx_root: take(b)?,
            witness_root: take(b)?,
            hist_root: take(b)?,
            aux_root: take(b)?,
        })
    }

    pub fn id(&self) -> H48 {
        h("RIME/block", &[&self.encode()])
    }
}

/// Most commitments a block may carry in its aux list.
pub const MAX_AUX: usize = 16;

/// Weight of an aux list with `entries` commitments (a count byte, then 50 bytes each), charged against block capacity.
pub fn aux_weight(entries: usize) -> usize {
    4 * (1 + 50 * entries)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub header: Header,
    /// The first transaction must be the coinbase.
    pub txs: Vec<SignedTx>,
    /// Typed commitments behind `aux_root`, with nonzero types in strictly increasing order.
    /// Unknown types are valid, so a soft fork can later require and check new commitments.
    pub aux: Vec<(u16, H48)>,
}

impl Block {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = self.header.encode();
        o.extend((self.txs.len() as u32).to_le_bytes());
        self.txs.iter().for_each(|t| o.extend(t.encode()));
        o.push(self.aux.len() as u8);
        for (t, c) in &self.aux {
            o.extend(t.to_le_bytes());
            o.extend(c);
        }
        o
    }

    pub fn decode(mut b: &[u8]) -> Result<Block, Error> {
        let b = &mut b;
        let header = Header::read(b)?;
        let n = u32::from_le_bytes(take(b)?);
        let txs = (0..n).map(|i| SignedTx::read(b, i == 0)).collect::<Result<_, _>>()?;
        let [count] = take(b)?;
        let aux: Vec<(u16, H48)> = (0..count).map(|_| Ok((u16::from_le_bytes(take(b)?), take(b)?))).collect::<Result<_, Error>>()?;
        let ordered = aux.first().is_none_or(|a| a.0 > 0) && aux.windows(2).all(|w| w[0].0 < w[1].0);
        if b.is_empty() && aux.len() <= MAX_AUX && ordered { Ok(Block { header, txs, aux }) } else { Err(Error::Encoding) }
    }


    /// Commits to the aux list: zero when empty, otherwise a Merkle root of typed leaves.
    pub fn aux_root(&self) -> H48 {
        if self.aux.is_empty() {
            return [0; 48];
        }
        merkle(self.aux.iter().map(|(t, c)| h("RIME/aux/leaf", &[&t.to_le_bytes(), c])).collect())
    }

    /// (tx_root, witness_root)
    pub fn roots(&self) -> (H48, H48) {
        let wtxid = |t: &SignedTx| h("RIME/wtx", &[&t.encode()]);
        (merkle(self.txs.iter().map(|t| t.tx.txid()).collect()), merkle(self.txs.iter().map(wtxid).collect()))
    }
}

/// Pads to a power of two with `RIME/empty`. The root commits to the leaf count to disambiguate depth.
pub(crate) fn merkle(mut row: Vec<H48>) -> H48 {
    let n = row.len() as u32;
    row.resize(row.len().next_power_of_two(), h("RIME/empty", &[]));
    while row.len() > 1 {
        row = row.as_chunks::<2>().0.iter().map(|[l, r]| h("RIME/merkle", &[l, r])).collect();
    }
    h("RIME/merkle/root", &[&n.to_le_bytes(), &row[0]])
}

/// Header Merkle mountain range. Each node stores a hash and cumulative subtree work.
#[derive(Debug, Clone, Default)]
pub struct Mmr {
    count: u32,
    peaks: Vec<(H48, u128)>,
}

impl Mmr {
    fn join(l: &(H48, u128), r: &(H48, u128)) -> (H48, u128) {
        (h("RIME/mmr", &[&l.0, &l.1.to_le_bytes(), &r.0, &r.1.to_le_bytes()]), l.1.saturating_add(r.1))
    }

    pub fn push(&mut self, id: H48, work: u128) {
        let mut node = (id, work);
        for _ in 0..self.count.trailing_ones() {
            node = Mmr::join(&self.peaks.pop().expect("one peak per set bit"), &node);
        }
        self.peaks.push(node);
        self.count += 1;
    }

    /// Folds peaks from right to left. The root commits to the header count and total work.
    pub fn root(&self) -> H48 {
        let top = self.peaks.iter().rev().copied().reduce(|r, l| Mmr::join(&l, &r)).unwrap_or(([0; 48], 0));
        h("RIME/mmr/root", &[&self.count.to_le_bytes(), &top.0, &top.1.to_le_bytes()])
    }

    pub fn work(&self) -> u128 {
        self.peaks.iter().fold(0, |a, p| a.saturating_add(p.1))
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(8 + self.peaks.len() * 64);
        o.extend(self.count.to_le_bytes());
        o.extend((self.peaks.len() as u32).to_le_bytes());
        for (id, w) in &self.peaks {
            o.extend(id);
            o.extend(w.to_le_bytes());
        }
        o
    }

    pub(crate) fn read(b: &mut &[u8]) -> Result<Mmr, Error> {
        let count = u32::from_le_bytes(take(b)?);
        let n = u32::from_le_bytes(take(b)?) as usize;
        if n > 32 {
            return Err(Error::Encoding);
        }
        let peaks = (0..n)
            .map(|_| Ok((take(b)?, u128::from_le_bytes(take(b)?))))
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Mmr { count, peaks })
    }

    pub(crate) fn len(&self) -> u32 {
        self.count
    }
}
