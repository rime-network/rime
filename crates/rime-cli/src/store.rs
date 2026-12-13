//! `blocks.dat` stores main chain blocks prefixed by a 4-byte length. `pending.dat` holds pending transactions,
//! and `scheduled.dat` holds pre-signed puzzle reveals waiting for their reveal window.
//! `rpc.addr` records the running node's local RPC address.
use crate::Res;
use rime_chain::block::{Block, SignedTx};
use rime_chain::chain::Chain;
use rime_chain::pow::Pow;
use rime_chain::tree::Tree;
use rime_core::tx::Aux;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("RIME_DIR").unwrap_or(crate::NET.name.into()))
}

/// Returns the local RPC address if a node holds the data directory lock.
pub fn running_node() -> Option<SocketAddr> {
    let f = File::open(dir().join("blocks.dat")).ok()?;
    if f.try_lock().is_ok() {
        return None;
    }
    fs::read_to_string(dir().join("rpc.addr")).ok()?.trim().parse().ok()
}

pub struct Store {
    dir: PathBuf,
    /// Holds the exclusive lock on the data directory.
    file: File,
    /// `offsets[i]` is the file length after `i` blocks, excluding genesis.
    offsets: Vec<u64>,
    pub tree: Tree,
    pub pending: Vec<SignedTx>,
    pub scheduled: Vec<SignedTx>,
}

/// Returns the round of the transaction's first puzzle reveal.
pub fn reveal_round(t: &SignedTx) -> Option<u32> {
    t.tx.aux.iter().find_map(|a| match a {
        Aux::Reveal { round, .. } => Some(*round),
        _ => None,
    })
}

fn read_txs(path: PathBuf) -> Res<Vec<SignedTx>> {
    let raw = fs::read(&path).unwrap_or_default();
    let (mut b, mut out) = (&raw[..], vec![]);
    while !b.is_empty() {
        out.push(SignedTx::read(&mut b, false).map_err(|_| format!("corrupt {}; remove it to discard its transactions", path.display()))?);
    }
    Ok(out)
}

/// Replaces `name` atomically.
fn write_txs(dir: &std::path::Path, name: &str, txs: &[SignedTx]) -> Res {
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, txs.iter().flat_map(SignedTx::encode).collect::<Vec<u8>>())?;
    Ok(fs::rename(tmp, dir.join(name))?)
}

impl Store {
    /// Replays all stored blocks, rechecking PoW if `full` is set.
    pub fn open(full: bool) -> Res<Store> {
        let dir = dir();
        fs::create_dir_all(&dir)?;
        let mut file = OpenOptions::new().read(true).append(true).create(true).open(dir.join("blocks.dat"))?;
        if file.try_lock().is_err() {
            return Err(format!("another rime process is using {}", dir.display()).into());
        }
        let mut data = vec![];
        file.read_to_end(&mut data)?;
        let (mut chain, mut pow, mut b, mut offsets) = (Chain::new(crate::NET), Pow::default(), &data[..], vec![0]);
        while let Some((len, rest)) = b.split_first_chunk() {
            let Some((raw, rest)) = rest.split_at_checked(u32::from_le_bytes(*len) as usize) else { break };
            let h = chain.tip().height + 1;
            let block = Block::decode(raw).map_err(|e| format!("corrupt block {h}: {e:?}"))?;
            chain.connect(block, now(), full.then_some(&mut pow)).map_err(|e| format!("invalid block {h}: {e:?}"))?;
            b = rest;
            offsets.push((data.len() - b.len()) as u64);
        }
        // Discard a partial block left by an interrupted write.
        if !b.is_empty() {
            file.set_len((data.len() - b.len()) as u64)?;
            file.seek(std::io::SeekFrom::End(0))?;
        }
        chain.take_rewind();
        let (pending, scheduled) = (read_txs(dir.join("pending.dat"))?, read_txs(dir.join("scheduled.dat"))?);
        let mut s = Store { dir, file, offsets, tree: Tree::new(chain), pending, scheduled };
        s.prune();
        Ok(s)
    }

    pub fn dir(&self) -> &PathBuf {
        &self.dir
    }

    /// Drops confirmed and invalid transactions from the pending queue.
    pub fn prune(&mut self) {
        let mut keep: Vec<SignedTx> = vec![];
        for t in self.pending.drain(..) {
            if self.tree.chain.accepts(&keep, &t).is_ok() {
                keep.push(t);
            }
        }
        self.pending = keep;
    }

    /// Persists the chain and pending transactions, truncating disconnected blocks first after a reorg.
    pub fn save(&mut self) -> Res {
        if let Some(n) = self.tree.chain.take_rewind()
            && n < self.offsets.len()
        {
            self.file.set_len(self.offsets[n - 1])?;
            self.offsets.truncate(n);
        }
        for b in &self.tree.chain.blocks()[self.offsets.len()..] {
            let raw = b.encode();
            self.file.write_all(&[&(raw.len() as u32).to_le_bytes()[..], &raw].concat())?;
            self.offsets.push(self.offsets.last().expect("starts with 0") + 4 + raw.len() as u64);
        }
        self.file.sync_data()?;
        self.prune();
        write_txs(&self.dir, "pending.dat", &self.pending)?;
        write_txs(&self.dir, "scheduled.dat", &self.scheduled)
    }

    /// Drops scheduled reveals whose round has ended and returns those whose reveal window has opened.
    /// Due reveals stay scheduled until their round ends, so they are resubmitted after a reorg.
    pub fn due(&mut self) -> Vec<SignedTx> {
        let (k, next) = (self.tree.chain.params.puzzle.k, self.tree.chain.tip().height + 1);
        self.scheduled.retain(|t| reveal_round(t).is_some_and(|r| next < (r + 1) * k));
        self.scheduled.iter().filter(|t| t.tx.lock_height <= next).cloned().collect()
    }
}
