//! A single thread owns chain state because the RandomX VM cannot move between threads.
//! Network, RPC, and mining threads send events over channels.
use crate::net::{self, BATCH_BLOCKS, BATCH_BYTES, Mining, Msg, PROTOCOL, Status};
use crate::fast::{Datasets, Vm};
use crate::{mempool, secure};
use crate::store::{Store, now, reveal_round};
use crate::wallet::{Exposure, RootInfo, lookup};
use rime_chain::chain::Chain;
use rime_core::keys::Account;
use crate::{Res, coins};
use rime_chain::block::{Block, SignedTx};
use rime_chain::chain::BlockError;
use rime_chain::pow::{Pow, Target};
use rime_chain::relay;
use rime_chain::tree::Accepted;
use rime_core::hash::{H48, h};
use rand_core::{OsRng, RngCore};
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const OUTBOUND: usize = 8;
const INBOUND: usize = 32;
const MAX_ADDRS: usize = 1000;
/// Most scheduled puzzle reveals held for later release.
const MAX_SCHEDULED: usize = 1000;
const QUEUE: usize = 256;
/// Bound on the node's event queue. Reader threads block when it is full, which slows peers down.
const EVENTS: usize = 1024;
/// Concurrent local RPC connections.
const RPC_CONNS: usize = 8;
/// Peers that send nothing for this long are disconnected; they can reconnect.
const IDLE: Duration = Duration::from_secs(600);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Time allowed for the encrypted handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);
const MAX_SCAN: usize = 64;
/// A peer that advertises more work but delivers no new blocks for this long is dropped.
const SYNC_TIMEOUT: Duration = Duration::from_secs(60);

/// Payout addresses derived before the node starts, so no thread holds the wallet seed while mining.
pub struct Payouts {
    wallet: String,
    vault: bool,
    queue: Vec<(u32, H48)>,
    exhausted: bool,
}

impl Payouts {
    const LEN: u32 = 32;

    /// Derives `LEN` addresses following every exposure recorded for `wallet`.
    pub fn derive(wallet: &str, seed: &[u8; 32], vault: bool) -> Res<Payouts> {
        let start = Exposure::open(wallet)?.next_fresh(vault);
        let queue = thread::scope(|s| {
            let h: Vec<_> = (start..start + Self::LEN)
                .map(|i| s.spawn(move || (i, Account::derive(seed, i, vault).policy.root())))
                .collect();
            h.into_iter().map(|h| h.join().expect("key derivation")).collect()
        });
        Ok(Payouts { wallet: wallet.into(), vault, queue, exhausted: false })
    }

    /// Picks the first address not exposed on chain, in the pending set, or by an off-chain signature.
    fn next(&mut self, chain: &Chain, pending: &[SignedTx]) -> Option<H48> {
        let exposure = Exposure::open(&self.wallet).unwrap_or_default();
        let roots: Vec<H48> = self.queue.iter().map(|q| q.1).collect();
        let info = lookup(chain, pending, &roots);
        let pick = self.queue.iter().zip(info).find(|((i, _), r)| !r.exposed && !exposure.contains(self.vault, *i));
        if pick.is_none() && !self.exhausted {
            eprintln!("all payout addresses are exposed; mining paused, restart the node to derive more");
        }
        self.exhausted = pick.is_none();
        pick.map(|((_, root), _)| *root)
    }
}

pub struct Config {
    pub listen: SocketAddr,
    pub peers: Vec<SocketAddr>,
    pub mine: Option<Payouts>,
    pub threads: usize,
    /// Mine with a shared 2 GiB dataset instead of per-thread light caches.
    pub fast: bool,
    /// Stop cleanly when resident memory exceeds this many bytes.
    pub max_memory: Option<u64>,
}

/// Mining work remains valid until `epoch` changes.
struct Job {
    epoch: u64,
    block: Block,
    key: H48,
}

enum Event {
    Connected { id: u64, addr: SocketAddr, dialed: Option<SocketAddr>, tx: SyncSender<Msg> },
    DialFailed(SocketAddr),
    Message { id: u64, msg: Msg },
    Closed { id: u64 },
    Rpc { msg: Msg, reply: Sender<Msg> },
    Template { reply: Sender<Option<Job>> },
    Mined(Block),
    Tick,
}

struct Peer {
    addr: SocketAddr,
    dialed: Option<SocketAddr>,
    tx: SyncSender<Msg>,
    /// The handshake completes only after receiving the peer's `Hello`.
    ready: bool,
    /// Address for reconnecting to the peer.
    listen: Option<SocketAddr>,
    /// Sync while the peer advertises more cumulative work than we have.
    work: u128,
    /// When the peer last delivered a new block, or completed the handshake.
    progress: Instant,
}

struct Node {
    store: Store,
    pow: Pow,
    peers: HashMap<u64, Peer>,
    addrs: HashSet<SocketAddr>,
    seeds: Vec<SocketAddr>,
    payouts: Option<Payouts>,
    paused: bool,
    hashes: Arc<AtomicU64>,
    dialing: HashSet<SocketAddr>,
    /// Dialing these addresses reached this node itself.
    selfs: HashSet<SocketAddr>,
    nonce: u64,
    port: u16,
    /// Miners abandon stale work when the tip or pending transactions change.
    epoch: Arc<AtomicU64>,
    events: SyncSender<Event>,
    ids: Arc<AtomicU64>,
    max_memory: Option<u64>,
    memory_warned: bool,
}

/// A slot in a bounded pool of connections, released when dropped.
pub struct Permit(Arc<AtomicUsize>);

impl Permit {
    pub fn take(pool: &Arc<AtomicUsize>, max: usize) -> Option<Permit> {
        let mut n = pool.load(Ordering::SeqCst);
        while n < max {
            match pool.compare_exchange_weak(n, n + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return Some(Permit(pool.clone())),
                Err(now) => n = now,
            }
        }
        None
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Encrypts a new connection, then relays its messages until either side closes it.
fn spawn_peer(events: &SyncSender<Event>, ids: &AtomicU64, mut stream: TcpStream, dialed: Option<SocketAddr>, permit: Option<Permit>) {
    let (events, id) = (events.clone(), ids.fetch_add(1, Ordering::Relaxed));
    thread::spawn(move || {
        let _permit = permit;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(HANDSHAKE));
        let _ = stream.set_write_timeout(Some(HANDSHAKE));
        let session = stream.peer_addr().and_then(|a| Ok((a, secure::handshake(&mut stream, &crate::NET.chain_id(), dialed.is_some())?)));
        let w = stream.try_clone();
        let (Ok((addr, (mut sealer, mut opener))), Ok(mut w)) = (session, w) else {
            if let Some(a) = dialed {
                let _ = events.send(Event::DialFailed(a));
            }
            return;
        };
        let _ = stream.set_read_timeout(Some(IDLE));
        let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
        let (tx, rx) = sync_channel::<Msg>(QUEUE);
        thread::spawn(move || {
            for m in rx {
                if sealer.write(&mut w, &m).is_err() {
                    break;
                }
            }
            let _ = w.shutdown(Shutdown::Both); // Wake the reader so it can exit too.
        });
        if events.send(Event::Connected { id, addr, dialed, tx }).is_err() {
            return;
        }
        let mut r = BufReader::new(stream);
        while let Ok(msg) = opener.read(&mut r) {
            if events.send(Event::Message { id, msg }).is_err() {
                return;
            }
        }
        let _ = events.send(Event::Closed { id });
    });
}

fn short(id: &H48) -> String {
    id[..6].iter().map(|b| format!("{b:02x}")).collect()
}

impl Node {
    fn send(&mut self, id: u64, m: Msg) {
        let Some(p) = self.peers.get(&id) else { return };
        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = p.tx.try_send(m) {
            self.drop_peer(id, "send queue full");
        }
    }

    fn broadcast(&mut self, m: &Msg, except: Option<u64>) {
        let ids: Vec<u64> = self.peers.iter().filter(|(i, p)| p.ready && Some(**i) != except).map(|(i, _)| *i).collect();
        for id in ids {
            self.send(id, m.clone());
        }
    }

    /// Drops the sender so the writer closes the connection.
    fn drop_peer(&mut self, id: u64, why: &str) {
        if let Some(p) = self.peers.remove(&id)
            && p.ready
        {
            println!("disconnected from {}: {why}", p.addr);
        }
    }

    fn hello(&self) -> Msg {
        let c = &self.store.tree.chain;
        Msg::Hello { protocol: PROTOCOL, chain_id: c.chain_id(), height: c.tip().height, work: c.work(), port: self.port, nonce: self.nonce }
    }

    fn handle(&mut self, ev: Event) {
        match ev {
            Event::Connected { id, addr, dialed, tx } => {
                if let Some(d) = dialed {
                    self.dialing.remove(&d);
                }
                let inbound = self.peers.values().filter(|p| p.dialed.is_none()).count();
                if dialed.is_none() && inbound >= INBOUND {
                    return; // Dropping tx closes the connection.
                }
                self.peers.insert(id, Peer { addr, dialed, tx, ready: false, listen: None, work: 0, progress: Instant::now() });
                let h = self.hello();
                self.send(id, h);
            }
            Event::DialFailed(a) => {
                self.dialing.remove(&a);
            }
            Event::Closed { id } => self.drop_peer(id, "connection closed"),
            Event::Message { id, msg } => {
                if self.peers.contains_key(&id) {
                    self.on_message(id, msg);
                }
            }
            Event::Rpc { msg, reply } => {
                let _ = reply.send(self.on_rpc(msg));
            }
            Event::Template { reply } => {
                let c = &self.store.tree.chain;
                // Advertised work is unverified, so only peers still delivering blocks pause mining.
                let syncing = self.peers.values().any(|p| p.ready && p.work > c.work() && p.progress.elapsed() < SYNC_TIMEOUT);
                let payout = self.payouts.as_mut().filter(|_| !syncing && !self.paused).and_then(|p| p.next(c, &self.store.pending));
                let job = payout.map(|to| {
                    let block = c.template(to, &mempool::ordered(&self.store.pending), now());
                    let key = c.pow_key(block.header.height);
                    Job { epoch: self.epoch.load(Ordering::SeqCst), block, key }
                });
                let _ = reply.send(job);
            }
            Event::Mined(b) => {
                // Output 0 pays the miner; any others pay puzzle winners.
                let outs = &b.txs[0].tx.outputs;
                let (reward, prizes) = (outs[0].value, outs.len() - 1);
                if let Ok(Accepted::Tip { .. }) = self.on_block(b, None) {
                    match prizes {
                        0 => println!("  mined locally, reward {}", coins(reward)),
                        n => println!("  mined locally, reward {}, also paid {n} puzzle prizes", coins(reward)),
                    }
                } // Otherwise another thread or peer won the race for this height.
            }
            Event::Tick => {
                self.check_memory();
                self.drop_stalled();
                self.dial();
            }
        }
    }

    /// Opens connections to known addresses until the outbound target is met.
    fn dial(&mut self) {
        let out = self.peers.values().filter(|p| p.dialed.is_some()).count() + self.dialing.len();
        if out >= OUTBOUND {
            return;
        }
        let connected: HashSet<SocketAddr> =
            self.peers.values().flat_map(|p| [p.dialed, p.listen, Some(p.addr)]).flatten().collect();
        let mut candidates: Vec<SocketAddr> = self.seeds.iter().chain(&self.addrs).copied()
            .filter(|a| !connected.contains(a) && !self.dialing.contains(a) && !self.selfs.contains(a)).collect();
        candidates.sort_unstable();
        candidates.dedup();
        // Try seeds first and shuffle the rest.
        candidates.sort_by_cached_key(|a| (!self.seeds.contains(a), OsRng.next_u32()));
        for a in candidates.into_iter().take(OUTBOUND - out) {
            self.dialing.insert(a);
            let (events, ids) = (self.events.clone(), self.ids.clone());
            thread::spawn(move || match TcpStream::connect_timeout(&a, Duration::from_secs(5)) {
                Ok(s) => spawn_peer(&events, &ids, s, Some(a), None),
                Err(_) => drop(events.send(Event::DialFailed(a))),
            });
        }
    }

    fn on_message(&mut self, id: u64, msg: Msg) {
        let ready = self.peers[&id].ready;
        match msg {
            Msg::Hello { protocol, chain_id, height, work, port, nonce } => {
                let p = &self.peers[&id];
                if nonce == self.nonce {
                    if let Some(d) = p.dialed {
                        self.selfs.insert(d);
                    }
                    return self.drop_peer(id, "self-connection");
                }
                if ready || protocol != PROTOCOL || chain_id != self.store.tree.chain.chain_id() {
                    return self.drop_peer(id, "protocol or network mismatch");
                }
                let listen = (port != 0).then(|| SocketAddr::new(p.addr.ip(), port));
                let p = self.peers.get_mut(&id).expect("checked above");
                (p.ready, p.work, p.listen, p.progress) = (true, work, listen, Instant::now());
                println!("connected to {} ({}, height {height})", p.addr, if p.dialed.is_some() { "outbound" } else { "inbound" });
                if let Some(l) = listen
                    && self.addrs.len() < MAX_ADDRS
                {
                    self.addrs.insert(l);
                }
                self.send(id, Msg::GetAddr);
                for t in self.store.pending.clone() {
                    self.send(id, Msg::Tx(t));
                }
                if work > self.store.tree.chain.work() {
                    let loc = self.store.tree.chain.locator();
                    self.send(id, Msg::GetBlocks(loc));
                }
            }
            _ if !ready => self.drop_peer(id, "handshake required"),
            Msg::GetBlocks(loc) => {
                let c = &self.store.tree.chain;
                let start = loc.iter().find_map(|x| c.height_of(x)).unwrap_or(0) + 1;
                let (mut out, mut bytes) = (vec![], 0);
                for b in c.blocks_from(start).take(BATCH_BLOCKS) {
                    bytes += b.encode().len() + 4;
                    if bytes > BATCH_BYTES && !out.is_empty() {
                        break;
                    }
                    out.push(b);
                }
                self.send(id, Msg::Blocks(out));
            }
            Msg::Blocks(bs) => {
                let (mut new, last) = (false, bs.last().map(|b| b.header.id()));
                for b in bs {
                    match self.on_block(b, Some(id)) {
                        Ok(Accepted::Known) => {}
                        Ok(Accepted::Orphan) => return self.resync(id),
                        Ok(_) => new = true,
                        Err(e) => return self.punish(id, e),
                    }
                }
                let ours = self.store.tree.chain.work();
                let p = self.peers.get_mut(&id).expect("still connected");
                if new {
                    p.progress = Instant::now();
                }
                if !new {
                    p.work = p.work.min(ours); // The peer has no more blocks to offer.
                } else if p.work > ours {
                    // Resume from the last block received. A main chain locator could repeat the same side chain batch.
                    let mut loc = self.store.tree.chain.locator();
                    loc.splice(0..0, last);
                    self.send(id, Msg::GetBlocks(loc));
                }
            }
            Msg::Block(b) => match self.on_block(b, Some(id)) {
                Ok(Accepted::Orphan) => self.resync(id),
                Ok(Accepted::Tip { .. }) => {
                    let w = self.store.tree.chain.work();
                    self.peers.get_mut(&id).expect("still connected").work = w;
                }
                Ok(_) => {}
                Err(e) => self.punish(id, e),
            },
            Msg::Tx(t) => drop(self.on_tx(t, Some(id))), // Double spends and confirmed transactions are common. Do not penalize peers.
            Msg::GetAddr => {
                let mut list: Vec<SocketAddr> = self.addrs.iter().copied().collect();
                list.sort_by_cached_key(|_| OsRng.next_u32());
                list.truncate(100);
                self.send(id, Msg::Addr(list));
            }
            Msg::Addr(list) => {
                for a in list.into_iter().take(100) {
                    if self.addrs.len() < MAX_ADDRS && a.port() != 0 && !a.ip().is_unspecified() {
                        self.addrs.insert(a);
                    }
                }
            }
            _ => self.drop_peer(id, "unsupported message"),
        }
    }

    /// Writes state to disk. Memory and disk must not diverge, so a write failure stops the node;
    /// the next start reloads the last state written completely.
    /// Warns at 80% of `--max-memory` and stops cleanly at the limit, after saving.
    fn check_memory(&mut self) {
        let (Some(limit), Some(used)) = (self.max_memory, crate::resources::resident()) else { return };
        let mib = |b: u64| b >> 20;
        if used >= limit {
            self.persist();
            eprintln!("memory use {} MiB reached --max-memory {} MiB; stopped after saving", mib(used), mib(limit));
            std::process::exit(2);
        }
        if used >= limit / 5 * 4 && !self.memory_warned {
            self.memory_warned = true;
            eprintln!("warning: memory use {} MiB is above 80% of --max-memory {} MiB", mib(used), mib(limit));
        }
    }

    fn persist(&mut self) {
        if let Err(e) = self.store.save() {
            eprintln!("failed to write to disk, stopping: {e}");
            std::process::exit(1);
        }
    }

    /// Drops peers whose advertised work has not materialized within `SYNC_TIMEOUT`.
    fn drop_stalled(&mut self) {
        let ours = self.store.tree.chain.work();
        let stalled: Vec<u64> = self.peers.iter()
            .filter(|(_, p)| p.ready && p.work > ours && p.progress.elapsed() >= SYNC_TIMEOUT)
            .map(|(id, _)| *id).collect();
        for id in stalled {
            self.drop_peer(id, "sync stalled");
        }
    }

    fn resync(&mut self, id: u64) {
        let loc = self.store.tree.chain.locator();
        self.send(id, Msg::GetBlocks(loc));
    }

    /// Disconnects peers for invalid blocks, except for future timestamps that may reflect clock skew.
    fn punish(&mut self, id: u64, e: BlockError) {
        if !matches!(e, BlockError::Future | BlockError::RandomX(_)) {
            self.drop_peer(id, &format!("invalid block: {e:?}"));
        }
    }

    fn on_block(&mut self, b: Block, from: Option<u64>) -> Result<Accepted, BlockError> {
        let announce = Msg::Block(b.clone());
        let r = self.store.tree.accept(b, now(), &mut self.pow)?;
        if let Accepted::Tip { disconnected } = &r {
            // Most transactions from disconnected blocks remain valid on the new chain.
            let back: Vec<SignedTx> = disconnected.iter().rev().flat_map(|b| b.txs[1..].iter().cloned()).collect();
            let old = std::mem::replace(&mut self.store.pending, back.clone());
            self.store.pending.extend(old);
            self.persist();
            // Other peers may never have seen the restored transactions.
            let resend: Vec<SignedTx> =
                back.into_iter().filter(|t| self.store.pending.iter().any(|p| p.tx.txid() == t.tx.txid())).collect();

            self.epoch.fetch_add(1, Ordering::SeqCst);
            let c = &self.store.tree.chain;
            let t = c.tip();
            let src = from.and_then(|i| self.peers.get(&i)).map_or("local".to_string(), |p| p.addr.to_string());
            if !disconnected.is_empty() {
                println!("switched to a chain with more work, blocks disconnected: {}", disconnected.len());
            }
            println!(
                "height {}, block {}..., source: {src}, transfers: {}, next difficulty: {}",
                t.height, short(&c.tip_id()), c.block(t.height).map_or(0, |b| b.txs.len() - 1), c.next_target().work()
            );
            self.broadcast(&announce, from);
            for t in resend {
                self.broadcast(&Msg::Tx(t), None);
            }
            self.release();
        }
        Ok(r)
    }

    /// Submits scheduled reveals whose window has opened. Failures are expected: a reveal may already be
    /// confirmed, or its commit may not be confirmed yet, so each is retried on every new tip.
    fn release(&mut self) {
        for t in self.store.due() {
            let id = t.tx.txid();
            if !self.store.pending.iter().any(|p| p.tx.txid() == id) && self.on_tx(t, None).is_ok() {
                println!("submitted scheduled puzzle reveal {}...", short(&id));
            }
        }
    }

    fn schedule(&mut self, t: SignedTx) -> Result<(), String> {
        let c = &self.store.tree.chain;
        let (rules, next) = (c.params.puzzle, c.tip().height + 1);
        let r = reveal_round(&t).ok_or("only puzzle reveals can be scheduled")?;
        if next >= (r + 1) * rules.k {
            return Err("the reveal window for this round has closed".into());
        }
        if self.store.scheduled.len() >= MAX_SCHEDULED {
            return Err("too many scheduled reveals".into());
        }
        if !self.store.scheduled.contains(&t) {
            self.store.scheduled.push(t);
            self.persist();
        }
        self.release();
        Ok(())
    }

    fn on_tx(&mut self, t: SignedTx, from: Option<u64>) -> Result<(), String> {
        let id = t.tx.txid();
        if self.store.pending.iter().any(|p| p.tx.txid() == id) {
            return Ok(());
        }
        let c = &self.store.tree.chain;
        relay::check(&t, c.sunset(c.tip().height + 1)).map_err(|e| format!("non-standard transaction: {e:?}"))?;
        c.accepts(&self.store.pending, &t).map_err(|e| format!("invalid transaction: {e:?}"))?;
        for id in mempool::admit(&mut self.store.pending, &t)? {
            println!("evicted transaction {}... for a higher fee rate", short(&id));
        }
        self.persist();
        self.epoch.fetch_add(1, Ordering::SeqCst);
        println!("received transaction {}..., pending: {}", short(&id), self.store.pending.len());
        self.broadcast(&Msg::Tx(t), from);
        Ok(())
    }

    fn on_rpc(&mut self, msg: Msg) -> Msg {
        match msg {
            Msg::Scan { roots, offset } if roots.len() <= MAX_SCAN => {
                let (chain, pending) = (&self.store.tree.chain, &self.store.pending);
                let ids: Vec<H48> = pending.iter().map(|t| t.tx.txid()).collect();
                let snapshot = h("RIME/scan-snapshot", &[&chain.tip_id(), ids.as_flattened()]);
                let (infos, more) = page(lookup(chain, pending, &roots), offset as usize, PAGE);
                Msg::Found { snapshot, infos, more }
            }
            Msg::Submit(t) => Msg::Done(self.on_tx(t, None).err().unwrap_or_default()),
            Msg::Schedule(t) => Msg::Done(self.schedule(t).err().unwrap_or_default()),
            Msg::GetPuzzle(r) => Msg::Puzzle(crate::puzzle::info(&self.store.tree.chain, r)),
            Msg::GetStatus => {
                let c = &self.store.tree.chain;
                Msg::Status(Status {
                    height: c.tip().height,
                    tip: c.tip_id(),
                    work: c.work(),
                    next_work: c.next_target().work(),
                    supply: c.utxo().values().map(|x| x.prev.output.value).sum(),
                    utxos: c.utxo().len() as u32,
                    pending: self.store.pending.len() as u32,
                    peers: self.peers.values().filter(|p| p.ready).count() as u32,
                    mining: match (&self.payouts, self.paused) {
                        (None, _) => Mining::Off,
                        (_, true) => Mining::Paused,
                        _ => Mining::On,
                    },
                    hashes: self.hashes.load(Ordering::Relaxed),
                })
            }
            Msg::SetMining(_) if self.payouts.is_none() => Msg::Done("mining is off; start the node with --mine <wallet>".into()),
            Msg::SetMining(on) => {
                self.paused = !on;
                self.epoch.fetch_add(1, Ordering::SeqCst); // Stop current jobs.
                println!("mining {}", if on { "resumed" } else { "paused" });
                Msg::Done(String::new())
            }
            Msg::GetBlockRange { from, count } => {
                let c = &self.store.tree.chain;
                let limit = (count as usize).min(32);
                let (mut out, mut bytes) = (Vec::with_capacity(limit), 0usize);
                for h in from..=c.tip().height {
                    if out.len() >= limit {
                        break;
                    }
                    let Some(b) = c.block(h) else { break };
                    let sz = b.encode().len();
                    if !out.is_empty() && bytes + sz > BATCH_BYTES {
                        break;
                    }
                    bytes += sz;
                    out.push(b);
                }
                Msg::Blocks(out)
            }
            Msg::GetTx(id) => {
                if let Some(t) = self.store.pending.iter().find(|t| t.tx.txid() == id) {
                    return Msg::TxFound { height: None, tx: Some(t.clone()) };
                }
                let c = &self.store.tree.chain;
                let tip = c.tip().height;
                let floor = tip.saturating_sub(2_000);
                for h in (floor..=tip).rev() {
                    if let Some(b) = c.block(h)
                        && let Some(t) = b.txs.into_iter().find(|t| t.tx.txid() == id)
                    {
                        return Msg::TxFound { height: Some(h), tx: Some(t) };
                    }
                }
                Msg::TxFound { height: None, tx: None }
            }
            Msg::GetTemplate(payout) => {
                let c = &self.store.tree.chain;
                let block = c.template(payout, &self.store.pending, now());
                let pow_key = c.pow_key(block.header.height);
                Msg::Template { block, pow_key }
            }
            Msg::SubmitBlock(b) => {
                Msg::Done(self.on_block(b, None).err().map(|e| format!("{e:?}")).unwrap_or_default())
            }
            Msg::GetBlockByHash(id) => {
                let c = &self.store.tree.chain;
                if let Some(h) = c.height_of(&id) {
                    let confirmations = c.tip().height.saturating_sub(h).saturating_add(1);
                    Msg::BlockFound { confirmations, block: c.block(h) }
                } else {
                    Msg::BlockFound { confirmations: 0, block: None }
                }
            }
            _ => Msg::Done("unsupported request".into()),
        }
    }
}

/// Coins per `Found` page, well under the message and list limits.
const PAGE: usize = 500;

/// Keeps every root's flags but only coins `offset..offset + limit` counted across all roots.
fn page(mut infos: Vec<RootInfo>, offset: usize, limit: usize) -> (Vec<RootInfo>, bool) {
    let total: usize = infos.iter().map(|i| i.coins.len()).sum();
    let mut skip = offset;
    let mut room = limit;
    for i in &mut infos {
        let n = i.coins.len();
        let from = skip.min(n);
        let to = from + room.min(n - from);
        i.coins = i.coins.drain(from..to).collect();
        skip -= from;
        room -= to - from;
    }
    (infos, offset + limit < total)
}

/// Looks up `roots` page by page through `call`, restarting if the node's state changes between pages.
pub fn fetch(roots: &[H48], mut call: impl FnMut(Msg) -> Res<Msg>) -> Res<Vec<RootInfo>> {
    'retry: for _ in 0..5 {
        let (mut all, mut first): (Vec<RootInfo>, Option<H48>) = (vec![], None);
        let mut offset = 0;
        loop {
            let Msg::Found { snapshot, infos, more } = call(Msg::Scan { roots: roots.to_vec(), offset })? else {
                return Err("unexpected node response".into());
            };
            if infos.len() != roots.len() || first.is_some_and(|f| f != snapshot) {
                continue 'retry;
            }
            first = Some(snapshot);
            offset += infos.iter().map(|i| i.coins.len() as u32).sum::<u32>();
            if all.is_empty() {
                all = infos;
            } else {
                all.iter_mut().zip(infos).for_each(|(a, i)| a.coins.extend(i.coins));
            }
            if !more {
                return Ok(all);
            }
        }
    }
    Err("node state kept changing during the wallet scan; try again".into())
}

/// Sends an RPC request to the local node, authenticated by the cookie in its data directory.
pub fn call(addr: SocketAddr, m: &Msg) -> Res<Msg> {
    let path = crate::store::dir().join("rpc.cookie");
    let cookie = std::fs::read(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| format!("failed to connect to local node: {e}"))?;
    s.write_all(&cookie)?;
    net::write(&mut s, m)?;
    Ok(net::read(&mut s)?)
}

fn ask(events: &SyncSender<Event>, msg: Msg) -> Res<Msg> {
    let (reply, rx) = channel();
    events.send(Event::Rpc { msg, reply }).map_err(|_| "node stopped")?;
    Ok(rx.recv()?)
}

fn miner(events: SyncSender<Event>, epoch: Arc<AtomicU64>, hashes: Arc<AtomicU64>, fast: Option<Datasets>, start: u64, step: u64) {
    let mut pow = Pow::default();
    let mut vm: Option<(H48, Vm)> = None;
    loop {
        let (reply, rx) = channel();
        if events.send(Event::Template { reply }).is_err() {
            return;
        }
        let Ok(job) = rx.recv() else { return };
        let Some(Job { epoch: g, mut block, key }) = job else {
            thread::sleep(Duration::from_secs(1));
            continue;
        };
        if vm.as_ref().is_none_or(|v| v.0 != key) {
            vm = fast.as_ref().and_then(|d| d.vm(&key)).map(|v| (key, v));
        }
        block.header.nonce = start;
        let begun = Instant::now();
        while epoch.load(Ordering::SeqCst) == g && begun.elapsed() < Duration::from_secs(30) {
            let header = block.header.encode();
            let hash = match &vm {
                Some((_, v)) => v.hash(&header),
                None => match pow.hash(&key, &header) {
                    Ok(h) => h,
                    Err(_) => return,
                },
            };
            hashes.fetch_add(1, Ordering::Relaxed);
            if Target(block.header.target).met_by(&hash) {
                let _ = events.send(Event::Mined(block));
                break;
            }
            block.header.nonce += step;
        }
    }
}

pub fn run(cfg: Config) -> Res {
    let store = Store::open(false).map_err(|e| format!("{e} (is another node running?)"))?;
    let listener = TcpListener::bind(cfg.listen).map_err(|e| format!("failed to listen on {}: {e}", cfg.listen))?;
    let port = listener.local_addr()?.port();
    let rpc = TcpListener::bind("127.0.0.1:0")?;
    let rpc_addr = rpc.local_addr()?;
    // Local RPC clients prove they can read the data directory, so other users on the machine cannot connect.
    let mut secret = [0; 32];
    OsRng.fill_bytes(&mut secret);
    let cookie: Vec<u8> = secret.iter().flat_map(|b| format!("{b:02x}").into_bytes()).collect();
    crate::keyfile::write(&store.dir().join("rpc.cookie").to_string_lossy(), &String::from_utf8_lossy(&cookie), true)?;
    std::fs::write(store.dir().join("rpc.addr"), rpc_addr.to_string())?;
    let (events, rx): (SyncSender<Event>, Receiver<Event>) = sync_channel(EVENTS);
    let ids = Arc::new(AtomicU64::new(0));
    let (ev, i) = (events.clone(), ids.clone());
    thread::spawn(move || {
        // Inbound slots are reserved before the handshake; the node enforces the same limit after it.
        let pool = Arc::new(AtomicUsize::new(0));
        for s in listener.incoming().flatten() {
            if let Some(p) = Permit::take(&pool, INBOUND) {
                spawn_peer(&ev, &i, s, None, Some(p));
            }
        }
    });
    let ev = events.clone();
    thread::spawn(move || {
        let pool = Arc::new(AtomicUsize::new(0));
        for s in rpc.incoming().flatten() {
            let Some(permit) = Permit::take(&pool, RPC_CONNS) else { continue };
            let (ev, cookie) = (ev.clone(), cookie.clone());
            thread::spawn(move || {
                let _permit = permit;
                let mut s = s;
                let mut given = vec![0; cookie.len() + 1]; // The cookie file ends with a newline.
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                if s.read_exact(&mut given).is_err() || given.iter().zip(&cookie).fold(0, |d, (a, b)| d | (a ^ b)) != 0 {
                    return;
                }
                let _ = s.set_read_timeout(None);
                while let Ok(msg) = net::read(&mut s) {
                    let Ok(r) = ask(&ev, msg) else { return };
                    if net::write(&mut s, &r).is_err() {
                        return;
                    }
                }
            });
        }
    });
    let ev = events.clone();
    thread::spawn(move || {
        while ev.send(Event::Tick).is_ok() {
            thread::sleep(Duration::from_secs(3));
        }
    });
    let epoch = Arc::new(AtomicU64::new(0));
    let mining = cfg.mine.is_some();
    let fast = cfg.fast.then(Datasets::default);
    let hashes = Arc::new(AtomicU64::new(0));
    if mining {
        for t in 0..cfg.threads {
            let (ev, g, f, n) = (events.clone(), epoch.clone(), fast.clone(), hashes.clone());
            thread::spawn(move || miner(ev, g, n, f, t as u64, cfg.threads as u64));
        }
    }
    let c = &store.tree.chain;
    println!("listening on {}, height {}, local RPC {rpc_addr}", cfg.listen, c.tip().height);
    match mining {
        true if cfg.fast => println!("mining threads: {} (fast mode: building a 2 GiB dataset on all cores, light mode until it is ready)", cfg.threads),
        true => println!("mining threads: {} (light mode, about 256 MiB per thread; --fast is about 6x faster with 2.3 GiB)", cfg.threads),
        false => println!("mining disabled (use --mine <wallet> to enable)"),
    }
    println!("press Ctrl-C to stop (data saved in {})\n", store.dir().display());
    let mut node = Node {
        store, pow: Pow::default(), peers: HashMap::new(), addrs: HashSet::new(), seeds: cfg.peers,
        dialing: HashSet::new(), selfs: HashSet::new(), nonce: OsRng.next_u64(), port,
        epoch, events, ids, payouts: cfg.mine, paused: false, hashes, max_memory: cfg.max_memory, memory_warned: false,
    };
    node.release();
    for ev in rx {
        node.handle(ev);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rime_core::tx::Output;

    #[test]
    fn pages_cover_every_coin_once() {
        let coin = |n: u32| (([0; 48], n), Output { value: 1, policy_version: 0, policy_root: [0; 48] }, 0);
        let infos: Vec<RootInfo> = [3, 0, 5].iter().scan(0, |next, &k| {
            let coins = (*next..*next + k).map(coin).collect();
            *next += k;
            Some(RootInfo { coins, used: true, ..Default::default() })
        }).collect();
        let mut seen = vec![];
        let mut offset = 0;
        loop {
            let (p, more) = page(infos.clone(), offset, 2);
            assert_eq!(p.len(), 3);
            seen.extend(p.iter().flat_map(|i| i.coins.iter().map(|c| c.0.1)));
            offset += 2;
            if !more {
                break;
            }
        }
        assert_eq!(seen, (0..8).collect::<Vec<_>>());
    }
}
