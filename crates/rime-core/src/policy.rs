//! Policy syntax, canonical encoding, Merkle commitments, and static analysis (section 6).
use crate::Error;
use crate::alg::{LATTICE, info};
use crate::hash::{H48, h};
use alloc::{boxed::Box, vec, vec::Vec};

pub const MAX_LEAVES: usize = 256;
pub const MAX_LEAF_LEN: usize = 1024;
pub const MAX_NODES: usize = 64;
pub const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Sig(u16, H48),
    Thresh(u8, Vec<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    /// Requires a block height of at least `height`.
    After(u32),
    /// Requires at least `blocks` confirmations for the spent output.
    Older(u32),
    HashLock(H48),
}

pub fn take<const N: usize>(b: &mut &[u8]) -> Result<[u8; N], Error> {
    let (x, rest) = b.split_first_chunk().ok_or(Error::Encoding)?;
    *b = rest;
    Ok(*x)
}

impl Expr {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::new();
        self.write(&mut o);
        o
    }

    fn write(&self, o: &mut Vec<u8>) {
        match self {
            Expr::Sig(a, p) => {
                o.push(1);
                o.extend(a.to_le_bytes());
                o.extend(p);
            }
            Expr::Thresh(k, xs) => {
                o.extend([2, *k, xs.len() as u8]);
                xs.iter().for_each(|x| x.write(o));
            }
            Expr::And(x, y) | Expr::Or(x, y) => {
                o.push(if matches!(self, Expr::And(..)) { 3 } else { 4 });
                x.write(o);
                y.write(o);
            }
            Expr::After(n) | Expr::Older(n) => {
                o.push(if matches!(self, Expr::After(_)) { 5 } else { 6 });
                o.extend(n.to_le_bytes());
            }
            Expr::HashLock(p) => {
                o.push(7);
                o.extend(p);
            }
        }
    }

    /// Rejects unknown tags, out-of-range parameters, trailing bytes, and limit violations.
    pub fn decode(mut b: &[u8]) -> Result<Expr, Error> {
        if b.len() > MAX_LEAF_LEN {
            return Err(Error::Encoding);
        }
        let e = Expr::read(&mut b, &mut 0, 1)?;
        if b.is_empty() { Ok(e) } else { Err(Error::Encoding) }
    }

    /// The root has depth 1.
    fn read(b: &mut &[u8], nodes: &mut usize, depth: usize) -> Result<Expr, Error> {
        *nodes += 1;
        if *nodes > MAX_NODES || depth > MAX_DEPTH {
            return Err(Error::Encoding);
        }
        let [tag] = take(b)?;
        let mut child = |b: &mut &[u8]| Expr::read(b, nodes, depth + 1);
        Ok(match tag {
            1 => Expr::Sig(u16::from_le_bytes(take(b)?), take(b)?),
            2 => {
                let [k, n] = take(b)?;
                if !(2..=16).contains(&n) || !(1..=n).contains(&k) {
                    return Err(Error::Encoding);
                }
                Expr::Thresh(k, (0..n).map(|_| child(b)).collect::<Result<_, _>>()?)
            }
            3 => Expr::And(Box::new(child(b)?), Box::new(child(b)?)),
            4 => Expr::Or(Box::new(child(b)?), Box::new(child(b)?)),
            5 => Expr::After(u32::from_le_bytes(take(b)?)),
            6 => Expr::Older(u32::from_le_bytes(take(b)?)),
            7 => Expr::HashLock(take(b)?),
            _ => return Err(Error::Encoding),
        })
    }

    /// Checks for reserved or unassigned algorithms, a soft fork extension point (12.2).
    pub fn has_unknown_alg(&self) -> bool {
        match self {
            Expr::Sig(a, _) => info(*a).is_none(),
            Expr::Thresh(_, xs) => xs.iter().any(Expr::has_unknown_alg),
            Expr::And(x, y) | Expr::Or(x, y) => x.has_unknown_alg() || y.has_unknown_alg(),
            _ => false,
        }
    }

    /// Checks whether any signature node uses one of `algs`.
    pub fn uses_any(&self, algs: &[u16]) -> bool {
        match self {
            Expr::Sig(a, _) => algs.contains(a),
            Expr::Thresh(_, xs) => xs.iter().any(|x| x.uses_any(algs)),
            Expr::And(x, y) | Expr::Or(x, y) => x.uses_any(algs) || y.uses_any(algs),
            _ => false,
        }
    }

    /// Returns the witness item size limit `W` in bytes and the verification cost limit `V`.
    fn bounds(&self) -> (usize, u32) {
        match self {
            Expr::Sig(a, _) => info(*a).map_or((0, 0), |i| (4 + i.pk_len + i.sig_len, i.vcost)),
            Expr::And(x, y) => {
                let (x, y) = (x.bounds(), y.bounds());
                (x.0 + y.0, x.1 + y.1)
            }
            Expr::Or(x, y) => {
                let (x, y) = (x.bounds(), y.bounds());
                (3 + x.0.max(y.0), x.1.max(y.1))
            }
            Expr::Thresh(k, xs) => {
                let (mut w, mut v): (Vec<_>, Vec<_>) = xs.iter().map(Expr::bounds).unzip();
                w.sort_unstable_by(|a, b| b.cmp(a));
                v.sort_unstable_by(|a, b| b.cmp(a));
                let k = *k as usize;
                (4 + w[..k].iter().sum::<usize>(), v[..k].iter().sum())
            }
            Expr::HashLock(_) => (34, 0),
            Expr::After(_) | Expr::Older(_) => (0, 0),
        }
    }

    /// Returns a bitset of possible satisfactions. `NONE` uses no signatures, `WEAK` uses only
    /// sunset algorithms, and `TRUSTED` uses at least one algorithm still trusted.
    fn plans(&self, sunset: &[u16]) -> u8 {
        match self {
            Expr::Sig(a, _) if sunset.contains(a) => WEAK,
            Expr::Sig(..) => TRUSTED,
            Expr::And(x, y) => both(x.plans(sunset), y.plans(sunset)),
            Expr::Or(x, y) => x.plans(sunset) | y.plans(sunset),
            Expr::Thresh(k, xs) => {
                // dp[j] tracks the possibilities after selecting j children.
                let mut dp = [0u8; 17];
                dp[0] = NONE;
                for x in xs {
                    let p = x.plans(sunset);
                    for j in (1..=*k as usize).rev() {
                        dp[j] |= both(dp[j - 1], p);
                    }
                }
                dp[*k as usize]
            }
            _ => NONE,
        }
    }
}

const NONE: u8 = 1;
const WEAK: u8 = 2;
const TRUSTED: u8 = 4;

/// Combines two satisfactions by taking the stronger class (`TRUSTED > WEAK > NONE`).
fn both(a: u8, b: u8) -> u8 {
    let mut r = 0;
    for x in [NONE, WEAK, TRUSTED] {
        for y in [NONE, WEAK, TRUSTED] {
            if a & x != 0 && b & y != 0 {
                r |= x.max(y);
            }
        }
    }
    r
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeafReport {
    /// Whether sunset rules allow spending once timelocks expire and all keys and preimages are known.
    pub spendable: bool,
    pub max_witness: usize,
    pub max_vcost: u32,
    /// An inactive algorithm lets anyone spend this output. Never send funds here.
    pub unknown_alg: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub leaves: Vec<LeafReport>,
    /// Whether a signature-protected path survives the sunset of all lattice algorithms.
    pub survives_lattice_break: bool,
}

/// An ordered set of leaves. Spending reveals only one leaf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy(Vec<Expr>);

impl Policy {
    pub fn new(leaves: Vec<Expr>) -> Result<Policy, Error> {
        if leaves.is_empty() || leaves.len() > MAX_LEAVES {
            return Err(Error::Encoding);
        }
        // Round-trip to enforce decoding limits on hand-built trees too.
        for l in &leaves {
            if Expr::decode(&l.encode())? != *l {
                return Err(Error::Encoding);
            }
        }
        Ok(Policy(leaves))
    }

    pub fn leaves(&self) -> &[Expr] {
        &self.0
    }

    pub fn root(&self) -> H48 {
        self.walk(0).0
    }

    /// Returns sibling hashes for leaf `index` from bottom to top.
    pub fn proof(&self, index: usize) -> Vec<H48> {
        assert!(index < self.0.len(), "leaf index out of range");
        self.walk(index).1
    }

    fn walk(&self, mut i: usize) -> (H48, Vec<H48>) {
        let mut row: Vec<H48> = self.0.iter().map(|l| leaf_hash(&l.encode())).collect();
        row.resize(row.len().next_power_of_two(), h("RIME/empty", &[]));
        let mut path = vec![];
        while row.len() > 1 {
            path.push(row[i ^ 1]);
            row = row.as_chunks::<2>().0.iter().map(|[l, r]| h("RIME/node", &[l, r])).collect();
            i /= 2;
        }
        (row[0], path)
    }

    /// Analyzes the policy without executing it or reading chain state (6.6).
    pub fn analyze(&self, sunset: &[u16]) -> Report {
        let d = self.0.len().next_power_of_two().ilog2() as usize;
        let leaves = self.0.iter().map(|l| {
            let (w, v) = l.bounds();
            LeafReport {
                spendable: l.plans(sunset) & (NONE | TRUSTED) != 0,
                max_witness: 7 + l.encode().len() + 48 * d + w,
                max_vcost: v,
                unknown_alg: l.has_unknown_alg(),
            }
        });
        let survives = |l: &Expr| !l.has_unknown_alg() && l.plans(LATTICE) & TRUSTED != 0;
        Report { leaves: leaves.collect(), survives_lattice_break: self.0.iter().any(survives) }
    }
}

pub fn leaf_hash(leaf: &[u8]) -> H48 {
    h("RIME/leaf", &[leaf])
}

/// Reconstructs the policy root from a leaf hash and proof.
pub fn root_from_proof(leaf: H48, index: u16, path: &[H48]) -> H48 {
    path.iter().enumerate().fold(leaf, |x, (j, sib)| {
        if index >> j & 1 == 0 { h("RIME/node", &[&x, sib]) } else { h("RIME/node", &[sib, &x]) }
    })
}
