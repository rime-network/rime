//! `blocks.dat` stores main chain blocks prefixed by a 4-byte length; memory keeps only their offsets. `pending.dat` holds pending transactions,
//! and `scheduled.dat` holds pre-signed puzzle reveals waiting for their reveal window.
//! `rpc.addr` records the running node's local RPC address, and `rpc.cookie` the secret its clients send first.
use crate::Res;
use rime_chain::block::{Block, SignedTx};
use rime_chain::chain::{BlockLog, Chain, MemoryLog, Params};
use rime_chain::pow::Pow;
use rime_chain::tree::Tree;
use rime_core::hash::H48;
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

/// Refresh `chainstate.dat` every this many new blocks on `save()`.
const SNAPSHOT_INTERVAL: u32 = 100;
const SNAPSHOT_FILE: &str = "chainstate.dat";

pub struct Store {
    dir: PathBuf,
    /// Holds the exclusive lock on the data directory.
    file: File,
    pub tree: Tree,
    pub pending: Vec<SignedTx>,
    pub scheduled: Vec<SignedTx>,
    snapshot_height: u32,
    snapshot_tip: Option<H48>,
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

fn write_atomic(dir: &std::path::Path, name: &str, data: &[u8]) -> Res {
    let tmp = dir.join(format!("{name}.tmp"));
    let mut f = File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(fs::rename(tmp, dir.join(name))?)
}

/// Reads the block stored at 1-based height `h` using pre-scanned byte offsets.
fn read_block_at(file: &File, offsets: &[u64], h: usize) -> Res<Block> {
    let (start, end) = (*offsets.get(h - 1).ok_or("missing offset")?, *offsets.get(h).ok_or("missing offset")?);
    let mut raw = vec![0; (end - start) as usize];
    let mut f = file.try_clone()?;
    f.seek(SeekFrom::Start(start))?;
    f.read_exact(&mut raw)?;
    Block::decode(&raw[4..]).map_err(|e| format!("corrupt block {h}: {e:?}").into())
}

/// Attempts to restore `chainstate.dat`, verify it against `blocks.dat`, and replay any blocks after it.
fn try_load_snapshot(dir: &std::path::Path, params: Params, file: &File, offsets: &[u64]) -> Option<(Chain, u32, H48)> {
    let data = fs::read(dir.join(SNAPSHOT_FILE)).ok()?;
    let mut chain = Chain::from_snapshot(params, Box::new(MemoryLog::default()), &data).ok()?;
    let snap_h = chain.tip().height as usize;
    if snap_h >= offsets.len() {
        return None;
    }
    if snap_h > 0 {
        let b = read_block_at(file, offsets, snap_h).ok()?;
        if b.header.id() != chain.tip_id() {
            return None;
        }
    }
    let valid = *offsets.last()?;
    let genesis = Block { header: chain.header(0)?.clone(), txs: vec![], aux: vec![] };
    let log = FileLog {
        file: Mutex::new(file.try_clone().ok()?),
        genesis: Some(genesis),
        ends: offsets[..=snap_h].to_vec(),
        stored: valid,
    };
    chain.set_log(Box::new(log));
    let snap_tip = chain.tip_id();
    for h in snap_h + 1..offsets.len() {
        let block = read_block_at(file, offsets, h).ok()?;
        chain.connect(block, now(), None).ok()?;
    }
    Some((chain, snap_h as u32, snap_tip))
}

impl Store {
    /// Opens the configured data directory, using `chainstate.dat` when `full` is false
    /// and replaying every block (including PoW) when `full` is true.
    pub fn open(full: bool) -> Res<Store> {
        Store::open_at(dir(), crate::NET, full)
    }

    pub fn open_at(dir: PathBuf, params: Params, full: bool) -> Res<Store> {
        fs::create_dir_all(&dir)?;
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join("blocks.dat"))?;
        if file.try_lock().is_err() {
            return Err(format!("another rime process is using {}", dir.display()).into());
        }
        // Scan block offsets and discard any partial block left by an interrupted write.
        let (total, mut valid) = (file.metadata()?.len(), 0u64);
        let mut offsets = vec![0u64];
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
            offsets.push(valid);
        }
        if valid < total {
            file.set_len(valid)?;
        }

        let (chain, snapshot_height, snapshot_tip) = if !full {
            if let Some((chain, h, tip)) = try_load_snapshot(&dir, params, &file, &offsets) {
                (chain, h, Some(tip))
            } else {
                // Discard any corrupt or mismatched snapshot so it is rebuilt cleanly.
                let _ = fs::remove_file(dir.join(SNAPSHOT_FILE));
                (replay_all(&file, params, valid, false)?, 0, None)
            }
        } else {
            (replay_all(&file, params, valid, true)?, 0, None)
        };

        let (pending, scheduled) = (read_txs(dir.join("pending.dat"))?, read_txs(dir.join("scheduled.dat"))?);
        let mut s = Store { dir, file, tree: Tree::new(chain), pending, scheduled, snapshot_height, snapshot_tip };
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

    /// Atomically persists the current chainstate to `chainstate.dat`.
    pub fn save_snapshot(&mut self) -> Res {
        let data = self.tree.chain.encode_snapshot();
        write_atomic(&self.dir, SNAPSHOT_FILE, &data)?;
        self.snapshot_height = self.tree.chain.tip().height;
        self.snapshot_tip = Some(self.tree.chain.tip_id());
        Ok(())
    }

    /// Flushes blocks, persists pending transactions, and periodically updates `chainstate.dat`.
    pub fn save(&mut self) -> Res {
        self.file.sync_data()?;
        self.prune();
        write_txs(&self.dir, "pending.dat", &self.pending)?;
        write_txs(&self.dir, "scheduled.dat", &self.scheduled)?;
        let h = self.tree.chain.tip().height;
        let tip = self.tree.chain.tip_id();
        let reorged = h < self.snapshot_height || (h == self.snapshot_height && self.snapshot_tip.is_some_and(|t| t != tip));
        let due = h.saturating_sub(self.snapshot_height) >= SNAPSHOT_INTERVAL;
        if reorged || due {
            self.save_snapshot()?;
        }
        Ok(())
    }

    /// Drops scheduled reveals whose round has ended and returns those whose reveal window has opened.
    /// Due reveals stay scheduled until their round ends, so they are resubmitted after a reorg.
    pub fn due(&mut self) -> Vec<SignedTx> {
        let (k, next) = (self.tree.chain.params.puzzle.k, self.tree.chain.tip().height + 1);
        self.scheduled.retain(|t| reveal_round(t).is_some_and(|r| next < (r + 1) * k));
        self.scheduled.iter().filter(|t| t.tx.lock_height <= next).cloned().collect()
    }
}

fn replay_all(file: &File, params: Params, valid: u64, full: bool) -> Res<Chain> {
    let log = FileLog { file: Mutex::new(file.try_clone()?), genesis: None, ends: vec![], stored: valid };
    let (mut chain, mut pow) = (Chain::with_log(params, Box::new(log)), Pow::default());
    let mut r = BufReader::new(file.try_clone()?);
    r.seek(SeekFrom::Start(0))?;
    let mut len = [0; 4];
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
    Ok(chain)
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

    #[test]
    fn snapshot_restores_replays_tail_and_rewinds() {
        let dir = std::env::temp_dir().join(format!("rime-snap-ok-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mut pow, mut now) = (Pow::default(), DEVNET.genesis_time);
        let mut mined = vec![];
        let digest_at_6;
        {
            let mut s = Store::open_at(dir.clone(), DEVNET, false).unwrap();
            for _ in 0..4 {
                now += 120;
                mined.push(s.tree.chain.mine([2; 48], &[], now, &mut pow).unwrap());
            }
            s.save_snapshot().unwrap();
            for _ in 0..2 {
                now += 120;
                mined.push(s.tree.chain.mine([3; 48], &[], now, &mut pow).unwrap());
            }
            s.save().unwrap();
            digest_at_6 = s.tree.chain.state_digest();
        }
        // Reopen using the snapshot at height 4 and replay blocks 5..=6.
        let mut s = Store::open_at(dir.clone(), DEVNET, false).unwrap();
        assert_eq!(s.snapshot_height, 4);
        assert_eq!(s.tree.chain.tip().height, 6);
        assert_eq!(s.tree.chain.state_digest(), digest_at_6);
        assert_eq!(s.tree.chain.blocks_from(1).collect::<Vec<_>>(), mined);
        // Rewinding across the snapshot boundary must work using restored undo records.
        for expected in mined.iter().rev() {
            assert_eq!(s.tree.chain.disconnect().as_ref(), Some(expected));
        }
        assert_eq!(s.tree.chain.tip().height, 0);
        drop(s);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn corrupt_snapshot_is_discarded_and_rebuilt() {
        let dir = std::env::temp_dir().join(format!("rime-snap-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mut pow, mut now) = (Pow::default(), DEVNET.genesis_time);
        let expected_digest;
        {
            let mut s = Store::open_at(dir.clone(), DEVNET, false).unwrap();
            for _ in 0..3 {
                now += 120;
                s.tree.chain.mine([4; 48], &[], now, &mut pow).unwrap();
            }
            s.save_snapshot().unwrap();
            s.save().unwrap();
            expected_digest = s.tree.chain.state_digest();
        }
        // Flip a byte in chainstate.dat; open must discard it and replay blocks.dat cleanly.
        let snap_path = dir.join(SNAPSHOT_FILE);
        let mut bytes = fs::read(&snap_path).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xff;
        fs::write(&snap_path, bytes).unwrap();

        let s = Store::open_at(dir.clone(), DEVNET, false).unwrap();
        assert!(!snap_path.exists());
        assert_eq!(s.tree.chain.tip().height, 3);
        assert_eq!(s.tree.chain.state_digest(), expected_digest);
        drop(s);

        // Full check also validates every block with PoW.
        let s = Store::open_at(dir.clone(), DEVNET, true).unwrap();
        assert_eq!(s.tree.chain.state_digest(), expected_digest);
        drop(s);
        fs::remove_dir_all(&dir).unwrap();
    }
}
