//! Peer messages and local CLI requests.
//!
//! Frames contain `RIMd`, a 4-byte length (at most 8 MiB), a 1-byte type, and the body. Integers are little-endian.
//! Devnet uses plaintext TCP pending the hybrid Noise handshake (X25519 + ML-KEM-768, section 9).
//! Signatures and PoW still apply, but plaintext reduces privacy and makes eclipse attacks easier.
use crate::wallet::RootInfo;
use rime_chain::block::{Block, SignedTx};
use rime_core::hash::H48;
use rime_core::policy::take;
use rime_core::tx::Output;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr};

const MAGIC: [u8; 4] = *b"RIMd";
/// Version 2 encrypts connections (see `secure`); version 3 adds the block aux list.
pub const PROTOCOL: u32 = 3;
pub const MAX_MSG: usize = 8 << 20;
/// Limits on block count and bytes per `Blocks` response.
pub const BATCH_BLOCKS: usize = 64;
pub const BATCH_BYTES: usize = 4 << 20;
const MAX_LIST: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub height: u32,
    pub tip: H48,
    pub work: u128,
    pub next_work: u128,
    pub supply: u64,
    pub utxos: u32,
    pub pending: u32,
    pub peers: u32,
    pub mining: Mining,
    /// Hashes computed by local miners since the node started.
    pub hashes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mining {
    /// The node was started without `--mine`.
    Off,
    Paused,
    On,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    /// Both peers send this first. The nonce detects self-connections. Port 0 signals that the peer accepts no inbound connections.
    /// `chain_id` commits to every consensus parameter, so peers on other networks are refused.
    Hello { protocol: u32, chain_id: H48, height: u32, work: u128, port: u16, nonce: u64 },
    /// Requests blocks following a locator.
    GetBlocks(Vec<H48>),
    Blocks(Vec<Block>),
    /// Announces a new block.
    Block(Block),
    Tx(SignedTx),
    GetAddr,
    Addr(Vec<SocketAddr>),
    // Local RPC only.
    /// Looks up addresses, skipping the first `offset` coins across all of them.
    Scan { roots: Vec<H48>, offset: u32 },
    /// One page of results. `snapshot` identifies the tip and pending set; pages from different snapshots must not mix.
    Found { snapshot: H48, infos: Vec<RootInfo>, more: bool },
    Submit(SignedTx),
    /// An empty string indicates success.
    Done(String),
    GetStatus,
    Status(Status),
    /// Holds a pre-signed reveal until its reveal window opens, then submits it.
    Schedule(SignedTx),
    GetPuzzle(u32),
    Puzzle(PuzzleInfo),
    /// Pauses or resumes local mining.
    SetMining(bool),
    /// Fetches up to `count` main-chain blocks starting at `from` (local RPC only).
    GetBlockRange { from: u32, count: u16 },
    /// Looks up a transaction by ID in mempool or recent main-chain blocks (local RPC only).
    GetTx(H48),
    /// Response to `GetTx`. `height` is `None` for mempool transactions.
    TxFound { height: Option<u32>, tx: Option<SignedTx> },
    /// Builds an unsolved block template paying the coinbase to `H48` (local RPC only).
    GetTemplate(H48),
    /// Response to `GetTemplate`: unsolved block plus the RandomX PoW key for its height.
    Template { block: Block, pow_key: H48 },
    /// Submits a solved block to the local node for validation and relay (local RPC only).
    SubmitBlock(Block),
    /// Looks up a main-chain block by its 48-byte header ID (local RPC only).
    GetBlockByHash(H48),
    /// Response to `GetBlockByHash`: `confirmations == 0` and `block == None` if unknown or orphaned.
    BlockFound { confirmations: u32, block: Option<Block> },
}

/// One puzzle round as seen from the current tip.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PuzzleInfo {
    pub height: u32,
    pub round: u32,
    /// Known once the round's seed blocks exist.
    pub seed: Option<H48>,
    pub pool: u64,
    pub commits: u32,
    /// Scores and payout roots, best first, one entry per score.
    pub ranking: Vec<(u64, H48)>,
    /// Prizes paid by the settlement block, once it exists.
    pub paid: Option<Vec<(H48, u64)>>,
}

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend(v);
        self
    }
    fn blob(&mut self, v: &[u8]) -> &mut Self {
        self.u32(v.len() as u32).bytes(v)
    }
    fn len(&mut self, n: usize) -> &mut Self {
        self.u32(n as u32)
    }
}

type R<T> = Result<T, rime_core::Error>;
const BAD: rime_core::Error = rime_core::Error::Encoding;

fn u16_(b: &mut &[u8]) -> R<u16> {
    Ok(u16::from_le_bytes(take(b)?))
}
fn bool_(b: &mut &[u8]) -> R<bool> {
    match take::<1>(b)?[0] {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(BAD),
    }
}

fn u32_(b: &mut &[u8]) -> R<u32> {
    Ok(u32::from_le_bytes(take(b)?))
}
fn u64_(b: &mut &[u8]) -> R<u64> {
    Ok(u64::from_le_bytes(take(b)?))
}
fn u128_(b: &mut &[u8]) -> R<u128> {
    Ok(u128::from_le_bytes(take(b)?))
}
fn blob<'a>(b: &mut &'a [u8]) -> R<&'a [u8]> {
    let n = u32_(b)? as usize;
    let (x, rest) = b.split_at_checked(n).ok_or(BAD)?;
    *b = rest;
    Ok(x)
}
fn list<T>(b: &mut &[u8], f: impl Fn(&mut &[u8]) -> R<T>) -> R<Vec<T>> {
    let n = u32_(b)?;
    if n > MAX_LIST {
        return Err(BAD);
    }
    (0..n).map(|_| f(b)).collect()
}

fn addr(w: &mut W, a: &SocketAddr) {
    match a.ip() {
        IpAddr::V4(ip) => w.u8(4).bytes(&ip.octets()),
        IpAddr::V6(ip) => w.u8(6).bytes(&ip.octets()),
    };
    w.u16(a.port());
}

fn read_addr(b: &mut &[u8]) -> R<SocketAddr> {
    let ip: IpAddr = match take::<1>(b)?[0] {
        4 => take::<4>(b)?.into(),
        6 => take::<16>(b)?.into(),
        _ => return Err(BAD),
    };
    Ok(SocketAddr::new(ip, u16_(b)?))
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W(vec![]);
        match self {
            Msg::Hello { protocol, chain_id, height, work, port, nonce } => {
                w.u8(0).u32(*protocol).bytes(chain_id).u32(*height).bytes(&work.to_le_bytes()).u16(*port).u64(*nonce)
            }
            Msg::GetBlocks(ids) => {
                w.u8(1).len(ids.len());
                ids.iter().for_each(|id| { w.bytes(id); });
                &mut w
            }
            Msg::Blocks(bs) => {
                w.u8(2).len(bs.len());
                bs.iter().for_each(|b| { w.blob(&b.encode()); });
                &mut w
            }
            Msg::Block(b) => w.u8(3).blob(&b.encode()),
            Msg::Tx(t) => w.u8(4).bytes(&t.encode()),
            Msg::GetAddr => w.u8(5),
            Msg::Addr(list) => {
                w.u8(6).len(list.len());
                list.iter().for_each(|a| addr(&mut w, a));
                &mut w
            }
            Msg::Scan { roots, offset } => {
                w.u8(7).len(roots.len());
                roots.iter().for_each(|r| { w.bytes(r); });
                w.u32(*offset)
            }
            Msg::Found { snapshot, infos, more } => {
                w.u8(8).bytes(snapshot).u8(*more as u8).len(infos.len());
                for i in infos {
                    w.u64(i.immature).u8(i.used as u8 | (i.exposed as u8) << 1).len(i.coins.len());
                    for ((txid, n), out, h) in &i.coins {
                        w.bytes(txid).u32(*n).bytes(&out.encode()).u32(*h);
                    }
                }
                &mut w
            }
            Msg::Submit(t) => w.u8(9).bytes(&t.encode()),
            Msg::Done(s) => w.u8(10).blob(s.as_bytes()),
            Msg::GetStatus => w.u8(11),
            Msg::Status(s) => w
                .u8(12).u32(s.height).bytes(&s.tip).bytes(&s.work.to_le_bytes()).bytes(&s.next_work.to_le_bytes())
                .u64(s.supply).u32(s.utxos).u32(s.pending).u32(s.peers).u8(s.mining as u8).u64(s.hashes),
            Msg::Schedule(t) => w.u8(13).bytes(&t.encode()),
            Msg::GetPuzzle(r) => w.u8(14).u32(*r),
            Msg::SetMining(on) => w.u8(16).u8(*on as u8),
            Msg::GetBlockRange { from, count } => w.u8(17).u32(*from).u16(*count),
            Msg::GetTx(id) => w.u8(18).bytes(id),
            Msg::TxFound { height, tx } => {
                w.u8(19);
                match height {
                    Some(h) => w.u8(1).u32(*h),
                    None => w.u8(0),
                };
                match tx {
                    Some(t) => w.u8(1).u8(t.witnesses.is_empty() as u8).bytes(&t.encode()),
                    None => w.u8(0),
                };
                &mut w
            }
            Msg::GetTemplate(payout) => w.u8(20).bytes(payout),
            Msg::Template { block, pow_key } => w.u8(21).blob(&block.encode()).bytes(pow_key),
            Msg::SubmitBlock(block) => w.u8(22).blob(&block.encode()),
            Msg::GetBlockByHash(id) => w.u8(23).bytes(id),
            Msg::BlockFound { confirmations, block } => {
                w.u8(24).u32(*confirmations);
                match block {
                    Some(b) => w.u8(1).blob(&b.encode()),
                    None => w.u8(0),
                }
            }
            Msg::Puzzle(p) => {
                w.u8(15).u32(p.height).u32(p.round).u64(p.pool).u32(p.commits);
                match &p.seed {
                    Some(s) => w.u8(1).bytes(s),
                    None => w.u8(0),
                };
                w.len(p.ranking.len());
                p.ranking.iter().for_each(|(s, r)| { w.u64(*s).bytes(r); });
                match &p.paid {
                    Some(v) => {
                        w.u8(1).len(v.len());
                        v.iter().for_each(|(r, x)| { w.bytes(r).u64(*x); });
                    }
                    None => { w.u8(0); }
                }
                &mut w
            }
        };
        w.0
    }

    pub fn decode(mut data: &[u8]) -> R<Msg> {
        let b = &mut data;
        let m = match take::<1>(b)?[0] {
            0 => Msg::Hello {
                protocol: u32_(b)?, chain_id: take(b)?, height: u32_(b)?, work: u128_(b)?, port: u16_(b)?, nonce: u64_(b)?,
            },
            1 => Msg::GetBlocks(list(b, take)?),
            2 => Msg::Blocks(list(b, |b| Block::decode(blob(b)?))?),
            3 => Msg::Block(Block::decode(blob(b)?)?),
            4 => Msg::Tx(SignedTx::read(b, false)?),
            5 => Msg::GetAddr,
            6 => Msg::Addr(list(b, read_addr)?),
            7 => Msg::Scan { roots: list(b, take)?, offset: u32_(b)? },
            8 => Msg::Found { snapshot: take(b)?, more: bool_(b)?, infos: list(b, |b| {
                let immature = u64_(b)?;
                let flags = take::<1>(b)?[0];
                if flags > 3 {
                    return Err(BAD);
                }
                let coins = list(b, |b| {
                    let o = (take(b)?, u32_(b)?);
                    let out = Output { value: u64_(b)?, policy_version: take::<1>(b)?[0], policy_root: take(b)? };
                    Ok((o, out, u32_(b)?))
                })?;
                Ok(RootInfo { coins, immature, used: flags & 1 != 0, exposed: flags & 2 != 0 })
            })? },
            9 => Msg::Submit(SignedTx::read(b, false)?),
            10 => Msg::Done(String::from_utf8(blob(b)?.to_vec()).map_err(|_| BAD)?),
            11 => Msg::GetStatus,
            12 => Msg::Status(Status {
                height: u32_(b)?, tip: take(b)?, work: u128_(b)?, next_work: u128_(b)?, supply: u64_(b)?,
                utxos: u32_(b)?, pending: u32_(b)?, peers: u32_(b)?,
                mining: match take::<1>(b)?[0] {
                    0 => Mining::Off,
                    1 => Mining::Paused,
                    2 => Mining::On,
                    _ => return Err(BAD),
                },
                hashes: u64_(b)?,
            }),
            13 => Msg::Schedule(SignedTx::read(b, false)?),
            14 => Msg::GetPuzzle(u32_(b)?),
            16 => Msg::SetMining(bool_(b)?),
            17 => Msg::GetBlockRange { from: u32_(b)?, count: u16_(b)? },
            18 => Msg::GetTx(take(b)?),
            19 => {
                let height = if bool_(b)? { Some(u32_(b)?) } else { None };
                let tx = if bool_(b)? {
                    let cb = bool_(b)?;
                    Some(SignedTx::read(b, cb)?)
                } else {
                    None
                };
                Msg::TxFound { height, tx }
            }
            20 => Msg::GetTemplate(take(b)?),
            21 => Msg::Template { block: Block::decode(blob(b)?)?, pow_key: take(b)? },
            22 => Msg::SubmitBlock(Block::decode(blob(b)?)?),
            23 => Msg::GetBlockByHash(take(b)?),
            24 => {
                let confirmations = u32_(b)?;
                let block = if bool_(b)? { Some(Block::decode(blob(b)?)?) } else { None };
                Msg::BlockFound { confirmations, block }
            }
            15 => Msg::Puzzle(PuzzleInfo {
                height: u32_(b)?, round: u32_(b)?, pool: u64_(b)?, commits: u32_(b)?,
                seed: if bool_(b)? { Some(take(b)?) } else { None },
                ranking: list(b, |b| Ok((u64_(b)?, take(b)?)))?,
                paid: if bool_(b)? { Some(list(b, |b| Ok((take(b)?, u64_(b)?)))?) } else { None },
            }),
            _ => return Err(BAD),
        };
        if b.is_empty() { Ok(m) } else { Err(BAD) }
    }
}

pub fn frame(m: &Msg) -> Vec<u8> {
    let body = m.encode();
    [&MAGIC[..], &(body.len() as u32).to_le_bytes(), &body].concat()
}

pub fn read(r: &mut impl Read) -> io::Result<Msg> {
    let mut head = [0; 8];
    r.read_exact(&mut head)?;
    let len = u32::from_le_bytes(head[4..].try_into().expect("4 bytes")) as usize;
    if head[..4] != MAGIC || len > MAX_MSG {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad frame"));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Msg::decode(&body).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad message"))
}

pub fn write(w: &mut impl Write, m: &Msg) -> io::Result<()> {
    w.write_all(&frame(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rime_core::tx::Tx;

    #[test]
    fn roundtrip() {
        let tx = SignedTx::new(Tx { inputs: vec![], outputs: vec![], aux: vec![], lock_height: 3, fee: 9 }, vec![]);
        let out = Output { value: 5, policy_version: 0, policy_root: [7; 48] };
        let info = RootInfo { coins: vec![(([1; 48], 2), out, 9)], immature: 4, used: true, exposed: false };
        for m in [
            Msg::Hello { protocol: 1, chain_id: [3; 48], height: 7, work: 1 << 100, port: 9333, nonce: 42 },
            Msg::GetBlocks(vec![[1; 48], [2; 48]]),
            Msg::Blocks(vec![]),
            Msg::Tx(tx.clone()),
            Msg::GetAddr,
            Msg::Addr(vec!["1.2.3.4:5".parse().unwrap(), "[::1]:9".parse().unwrap()]),
            Msg::Scan { roots: vec![[0; 48]], offset: 7 },
            Msg::Found { snapshot: [5; 48], infos: vec![info, RootInfo::default()], more: true },
            Msg::Submit(tx.clone()),
            Msg::Schedule(tx),
            Msg::GetPuzzle(3),
            Msg::SetMining(true),
            Msg::Puzzle(PuzzleInfo::default()),
            Msg::Puzzle(PuzzleInfo {
                height: 9, round: 1, seed: Some([4; 48]), pool: 5, commits: 2, ranking: vec![(7, [1; 48])], paid: Some(vec![([2; 48], 3)]),
            }),
            Msg::Done("error".into()),
            Msg::GetStatus,
        ] {
            let f = frame(&m);
            assert_eq!(read(&mut &f[..]).unwrap(), m);
            assert!(Msg::decode(&[&m.encode()[..], &[0]].concat()).is_err());
        }
    }
}
