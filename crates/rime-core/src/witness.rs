//! Witness encoding and evaluation (6.5) and sunset rules (5.3).
use crate::alg::{info, pk_hash, verify};
use crate::hash::{H48, sha3_384};
use crate::policy::{Expr, MAX_LEAF_LEN, Policy, leaf_hash, root_from_proof, take};
use crate::Error;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Witness {
    Full(Reveal),
    /// Byte-for-byte copy of input `i`'s witness.
    SameAs(u16),
}

/// A revealed leaf and the items that satisfy it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reveal {
    pub leaf: Vec<u8>,
    pub index: u16,
    pub path: Vec<H48>,
    pub items: Vec<Vec<u8>>,
}

/// Chain state needed to verify one input.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub height: u32,
    /// Height at which the spent output was created.
    pub prev_height: u32,
    pub sunset: &'a [u16],
}

impl Reveal {
    pub fn new(policy: &Policy, index: usize, items: Vec<Vec<u8>>) -> Reveal {
        Reveal { leaf: policy.leaves()[index].encode(), index: index as u16, path: policy.proof(index), items }
    }

    /// Checks the Merkle proof, evaluates the leaf, and applies sunset rules.
    /// `digest` maps the leaf hash to the signed message. Returns the total cost of signatures checked.
    /// Only `SameAs` may set `check_sigs = false` because the referenced input already verified the signatures.
    pub fn check(&self, root: &H48, digest: impl Fn(&H48) -> H48, ctx: &Context, check_sigs: bool) -> Result<u32, Error> {
        match self.evaluate(root, digest, ctx, check_sigs)? {
            None => Ok(0), // Older nodes accept unknown algorithms for soft forks. Relay policy rejects them.
            Some(e) if e.sigs > 0 && e.trusted == 0 => Err(Error::Sunset),
            Some(e) => Ok(e.vcost),
        }
    }

    /// Authenticates an off-chain message. Unlike spending, the leaf must use only known algorithms
    /// and be satisfied by at least one valid signature from an algorithm that has not sunset.
    pub fn authenticate(&self, root: &H48, digest: impl Fn(&H48) -> H48, ctx: &Context) -> Result<(), Error> {
        match self.evaluate(root, digest, ctx, true)? {
            None => Err(Error::Encoding),
            Some(e) if e.trusted == 0 => Err(Error::Signature),
            Some(_) => Ok(()),
        }
    }

    /// Returns `None` if the leaf uses an unknown algorithm, otherwise the evaluation statistics.
    fn evaluate(&self, root: &H48, digest: impl Fn(&H48) -> H48, ctx: &Context, check_sigs: bool) -> Result<Option<Stats>, Error> {
        if self.path.len() > 8 || self.index >> self.path.len() != 0 {
            return Err(Error::Encoding);
        }
        let lh = leaf_hash(&self.leaf);
        if root_from_proof(lh, self.index, &self.path) != *root {
            return Err(Error::MerkleProof);
        }
        let leaf = Expr::decode(&self.leaf)?;
        if leaf.has_unknown_alg() {
            return Ok(None);
        }
        let mut e = Eval { items: self.items.iter(), msg: check_sigs.then(|| digest(&lh)), ctx, stats: Stats::default() };
        e.eval(&leaf)?;
        if e.items.next().is_some() {
            return Err(Error::Items);
        }
        Ok(Some(e.stats))
    }
}

#[derive(Default)]
struct Stats {
    sigs: u32,
    /// Signatures from algorithms that have not sunset.
    trusted: u32,
    vcost: u32,
}

struct Eval<'a> {
    items: core::slice::Iter<'a, Vec<u8>>,
    /// `None` skips signature verification.
    msg: Option<H48>,
    ctx: &'a Context<'a>,
    stats: Stats,
}

impl<'a> Eval<'a> {
    fn item(&mut self) -> Result<&'a [u8], Error> {
        self.items.next().map(Vec::as_slice).ok_or(Error::Items)
    }

    fn eval(&mut self, e: &Expr) -> Result<(), Error> {
        let need = |ok: bool, err| if ok { Ok(()) } else { Err(err) };
        match e {
            Expr::Sig(alg, pkh) => {
                let (pk, sig) = (self.item()?, self.item()?);
                let a = info(*alg).ok_or(Error::Encoding)?;
                need(pk.len() == a.pk_len && sig.len() == a.sig_len, Error::Items)?;
                need(pk_hash(*alg, pk) == *pkh, Error::PublicKey)?;
                need(self.msg.is_none_or(|m| verify(*alg, pk, &m, sig)), Error::Signature)?;
                self.stats.sigs += 1;
                self.stats.vcost += if self.msg.is_some() { a.vcost } else { 0 };
                self.stats.trusted += !self.ctx.sunset.contains(alg) as u32;
                Ok(())
            }
            Expr::And(x, y) => {
                self.eval(x)?;
                self.eval(y)
            }
            Expr::Or(x, y) => match self.item()? {
                [0] => self.eval(x),
                [1] => self.eval(y),
                _ => Err(Error::Items),
            },
            Expr::Thresh(k, xs) => {
                let map = u16::from_le_bytes(self.item()?.try_into().map_err(|_| Error::Items)?);
                need(map.count_ones() == *k as u32 && (map as u32) >> xs.len() == 0, Error::Items)?;
                xs.iter().enumerate().filter(|(i, _)| map >> i & 1 == 1).try_for_each(|(_, x)| self.eval(x))
            }
            Expr::After(t) => need(self.ctx.height >= *t, Error::TimeLock),
            Expr::Older(n) => {
                need(self.ctx.height.checked_sub(self.ctx.prev_height).is_some_and(|d| d >= *n), Error::TimeLock)
            }
            Expr::HashLock(p) => {
                let x = self.item()?;
                need(x.len() == 32, Error::Items)?;
                need(sha3_384(x) == *p, Error::Preimage)
            }
        }
    }
}

impl Witness {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::new();
        match self {
            Witness::Full(r) => {
                o.push(0);
                o.extend((r.leaf.len() as u16).to_le_bytes());
                o.extend(&r.leaf);
                o.extend(r.index.to_le_bytes());
                o.push(r.path.len() as u8);
                r.path.iter().for_each(|s| o.extend(s));
                o.push(r.items.len() as u8);
                for i in &r.items {
                    o.extend((i.len() as u16).to_le_bytes());
                    o.extend(i);
                }
            }
            Witness::SameAs(i) => {
                o.push(1);
                o.extend(i.to_le_bytes());
            }
        }
        o
    }

    /// Reads one witness from the start of `b`.
    pub fn read(b: &mut &[u8]) -> Result<Witness, Error> {
        fn bytes(b: &mut &[u8]) -> Result<Vec<u8>, Error> {
            let n = u16::from_le_bytes(take(b)?) as usize;
            let (x, rest) = b.split_at_checked(n).ok_or(Error::Encoding)?;
            *b = rest;
            Ok(x.to_vec())
        }
        match take(b)? {
            [0] => {
                let leaf = bytes(b)?;
                let index = u16::from_le_bytes(take(b)?);
                let [d] = take(b)?;
                if leaf.len() > MAX_LEAF_LEN || d > 8 {
                    return Err(Error::Encoding);
                }
                let path = (0..d).map(|_| take(b)).collect::<Result<_, _>>()?;
                let [n] = take(b)?;
                let items = (0..n).map(|_| bytes(b)).collect::<Result<_, _>>()?;
                Ok(Witness::Full(Reveal { leaf, index, path, items }))
            }
            [1] => Ok(Witness::SameAs(u16::from_le_bytes(take(b)?))),
            _ => Err(Error::Encoding),
        }
    }
}
