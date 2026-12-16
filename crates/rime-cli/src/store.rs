//! `blocks.dat` stores main chain blocks prefixed by a 4-byte length; memory keeps only their offsets. `pending.dat` holds pending transactions,
//! and `scheduled.dat` holds pre-signed puzzle reveals waiting for their reveal window.
//! `rpc.addr` records the running node's local RPC address, and `rpc.cookie` the secret its clients send first.
use crate::Res;
use rime_chain::block::{Block, SignedTx};
use rime_chain::chain::{BlockLog, Chain};
use rime_chain::pow::Pow;
use rime_chain::tree::Tree;
use rime_core::tx::Aux;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static OVERRIDE_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Overrides the default data directory when `RIME_DIR` is not set (used by the desktop app).
pub fn set_default_dir(path: PathBuf) {
    let _ = OVERRIDE_DIR.set(path);
}

pub fn dir() -> PathBuf {
    if let Some(env_dir) = std::env::var_os("RIME_DIR") {
        return PathBuf::from(env_dir);
    }
    if let Some(d) = OVERRIDE_DIR.get() {
        return d.clone();
    }
    PathBuf::from(crate::NET.name)
}

/// Returns the local RPC address if a node holds the data directory lock.
pub fn running_node() -> Option<SocketAddr> {
    let f = File::open(dir().join("blocks.dat")).ok()?;
    if f.try_lock().is_ok() {
        return None;
    }
    fs::read_to_string(dir().join("rpc.addr")).ok()?.trim().parse().ok()
}

/// Main chain blocks in `blocks.dat`. Genesis is not stored.
struct FileLog {
    file: Mutex<File>,
    genesis: Option<Block>,
    /// `ends[h]` is the file length after block `h`; `ends[0]` is 0.
    ends: Vec<u64>,
    /// Bytes already in the file when it was opened, which replayed blocks need not rewrite.
    stored: u64,
}

impl BlockLog for FileLog {
    fn push(&mut self, b: &Block) {
        let Some(&start) = self.ends.last() else {
            self.genesis = Some(b.clone());
            return self.ends.push(0);
        };
        let raw = b.encode();
        let end = start + 4 + raw.len() as u64;
        if end > self.stored {
            let mut f = self.file.lock().expect("no panics while locked");
            f.seek(SeekFrom::Start(start))
                .and_then(|_| f.write_all(&[&(raw.len() as u32).to_le_bytes()[..], &raw].concat()))
                .expect("failed to write blocks.dat");
            self.stored = end;
        }
        self.ends.push(end);
    }

    fn truncate(&mut self, height: u32) {
        self.ends.truncate(height as usize);
        let len = *self.ends.last().expect("genesis stays");
        self.file.lock().expect("no panics while locked").set_len(len).expect("failed to truncate blocks.dat");
        self.stored = len;
    }

    fn get(&self, height: u32) -> Option<Block> {
        if height == 0 {
            return self.genesis.clone();
        }
        let (start, end) = (*self.ends.get(height as usize - 1)?, *self.ends.get(height as usize)?);
        let mut raw = vec![0; (end - start) as usize];
        let mut f = self.file.lock().expect("no panics while locked");
        f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut raw)).expect("failed to read blocks.dat");
        Some(Block::decode(&raw[4..]).expect("stored blocks decode"))
    }
}

pub struct Store {
    dir: PathBuf,
    /// Holds the exclusive lock on the data directory.
    file: File,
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
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join("blocks.dat"))?;
        if file.try_lock().is_err() {
            return Err(format!("another rime process is using {}", dir.display()).into());
        }
        // Discard a partial block left by an interrupted write.
        let (total, mut valid) = (file.metadata()?.len(), 0u64);
        let mut r = BufReader::new(file.try_clone()?);
        let mut len = [0; 4];
        while valid + 4 <= total {
            r.read_exact(&mut len)?;
            let next = valid + 4 + u32::from_le_bytes(len) as u64;
            if next > total {
                break;
            }
            r.seek_relative(next as i64 - valid as i64 - 4)?;
            valid = next;
        }
        if valid < total {
            file.set_len(valid)?;
        }
        let log = FileLog { file: Mutex::new(file.try_clone()?), genesis: None, ends: vec![], stored: valid };
        let (mut chain, mut pow) = (Chain::with_log(crate::NET, Box::new(log)), Pow::default());
        let mut r = BufReader::new(file.try_clone()?);
        r.seek(SeekFrom::Start(0))?;
        let mut raw = vec![];
        for h in 1.. {
            if r.stream_position()? >= valid {
                break;
            }
            r.read_exact(&mut len)?;
            raw.resize(u32::from_le_bytes(len) as usize, 0);
            r.read_exact(&mut raw)?;
            let block = Block::decode(&raw).map_err(|e| format!("corrupt block {h}: {e:?}"))?;
            chain.connect(block, now(), full.then_some(&mut pow)).map_err(|e| format!("invalid block {h}: {e:?}"))?;
        }
        let (pending, scheduled) = (read_txs(dir.join("pending.dat"))?, read_txs(dir.join("scheduled.dat"))?);
        let mut s = Store { dir, file, tree: Tree::new(chain), pending, scheduled };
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

    /// Flushes blocks, which are written as they connect, and persists pending transactions.
    pub fn save(&mut self) -> Res {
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

#[cfg(test)]
mod tests {
    use super::*;
    use rime_chain::chain::DEVNET;

    #[test]
    fn file_log_reads_back_and_truncates() {
        let path = std::env::temp_dir().join(format!("rime-log-{}.dat", std::process::id()));
        let f = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let log = FileLog { file: Mutex::new(f.try_clone().unwrap()), genesis: None, ends: vec![], stored: 0 };
        let (mut c, mut pow, mut now) = (Chain::with_log(DEVNET, Box::new(log)), Pow::default(), DEVNET.genesis_time);
        let mut mined = vec![];
        for _ in 0..4 {
            now += 120;
            mined.push(c.mine([1; 48], &[], now, &mut pow).unwrap());
        }
        assert_eq!(c.blocks_from(1).collect::<Vec<_>>(), mined);
        let len = f.metadata().unwrap().len();
        assert_eq!(c.disconnect().as_ref(), mined.last());
        assert!(f.metadata().unwrap().len() < len);
        assert_eq!(c.block(4), None);
        // A log opened over stored blocks replays them without rewriting the file.
        let stored = f.metadata().unwrap().len();
        let log = FileLog { file: Mutex::new(f.try_clone().unwrap()), genesis: None, ends: vec![], stored };
        let mut d = Chain::with_log(DEVNET, Box::new(log));
        for b in &mined[..3] {
            d.connect(b.clone(), now, None).unwrap();
        }
        assert_eq!((f.metadata().unwrap().len(), d.state_digest()), (stored, c.state_digest()));
        fs::remove_file(path).unwrap();
    }
}
