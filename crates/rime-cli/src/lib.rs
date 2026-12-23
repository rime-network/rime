mod dashboard;
pub mod fast;
mod faucet;
mod http;
pub mod keyfile;
mod mempool;
pub mod net;
pub mod node;
mod pool_mine;
mod pool_rpc;
pub mod puzzle;
mod resources;
mod secure;
mod solver;
pub mod store;
pub mod wallet;

use rime_chain::block::SignedTx;
use rime_chain::chain::{BlockError, COIN, Chain, DEVNET, Params};

/// The network this build joins.
/// The network this binary joins: the T0 testnet, or devnet when built with `--features devnet`.
#[cfg(not(feature = "devnet"))]
pub const NET: Params = rime_chain::chain::TESTNET;
#[cfg(feature = "devnet")]
pub const NET: Params = DEVNET;
use rime_chain::pow::Pow;
use rime_core::alg::LATTICE;
use rime_core::hash::{H48, h};
use rime_core::keys::{Account, Key};
use rime_core::policy::leaf_hash;
use rime_core::tx::POLICY_V0;
use rime_core::witness::{Context, Reveal, Witness};
use rime_core::{Error, address};
use rand_core::{OsRng, RngCore};
use std::io::Write;
use std::{env, fs, process::ExitCode};
use net::Msg;
use std::net::SocketAddr;
use store::{Store, now, running_node};
use wallet::{Exposure, Wallet};

const USAGE: &str = "usage:
  rime demo                                    try recovery after an ML-DSA break (about a minute)
  rime version                                 show the version and network

wallet:
  rime new <wallet>                            create a wallet and show its 24-word recovery phrase
  rime restore <wallet>                        recreate a wallet from its recovery phrase
  rime phrase <wallet>                         show the recovery phrase
  rime passphrase <wallet>                     set, change, or remove the wallet passphrase
  rime address <wallet> [index] [--standard]   show a vault address (default) or a standard one
  rime sign <wallet> <index> <daily|backup|vault> <message> <signature-file>
  rime verify <address> <message> <signature-file> [--lattice-broken]

node (joins the T0 testnet; data directory ./testnet-t0r1, override with RIME_DIR):
  rime node [--listen host:port] [--peer host:port]... [--mine <wallet>] [--threads N] [--fast] [--max-memory MiB]
                                              run a node (default: 0.0.0.0:9333)
  rime mine <wallet> [blocks]                  mine blocks offline
  rime balance <wallet>                        show wallet balances
  rime send <wallet> <address> <amount> [vault|daily|backup]
                                              submit a transfer for the next block; vault (default)
                                              spends vault funds, daily or backup spends standard funds
  rime status                                  show chain status
  rime check                                   revalidate the entire chain, including proof of work
  rime puzzle                                  list puzzle commands (status, solve, commit, ...)
  rime wallet [wallet] [--listen 127.0.0.1:8334] [--no-open]
                                               local web wallet and node console (default <data-dir>/wallet)
  rime dashboard [--wallet <file>] [--listen 127.0.0.1:8334] [--no-open]
                                               alias for rime wallet
  rime faucet <wallet> [--listen host:port] [--amount RIME] [--behind-proxy]
                                              serve a testnet faucet paid from <wallet>
  rime pool-rpc --payout <address> [--listen 127.0.0.1:8332] [--token <secret> | --token-file <path>]
                                              serve JSON-RPC 2.0 for mining pools
  rime pool-mine --pool <host:port> --address <address> [--pass <worker>] [--threads N] [--fast]
                                              open-source Stratum CPU miner (rx/rime; --fast uses 2 GiB dataset, ~6x faster)
balance, send, status, and puzzle use local RPC when the node is running.

encrypted wallets ask for their passphrase, or read RIME_PASSPHRASE (and RIME_NEW_PASSPHRASE when changing it).

warning: unaudited software; test coins have no value. The testnet may be reset at any time.";

pub type Res<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Exits quietly when stdout closes early, as in `rime balance w | head -1`, like other command-line tools.
#[cfg(unix)]
fn default_sigpipe() {
    unsafe extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }
    // SAFETY: restores the default disposition (0) of SIGPIPE (13) before any thread starts.
    unsafe { signal(13, 0) };
}

pub fn run_cli() -> ExitCode {
    #[cfg(unix)]
    default_sigpipe();
    let args: Vec<String> = env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match a[..] {
        ["new", file] => new(file),
        ["restore", file] => restore(file),
        ["phrase", file] => master(file).map(|m| println!("{}", keyfile::phrase(&m))),
        ["passphrase", file] => passphrase(file),
        ["address", file] => show(file, "0", true),
        ["address", file, "--standard"] => show(file, "0", false),
        ["address", file, i] => show(file, i, true),
        ["address", file, i, "--standard"] => show(file, i, false),
        ["sign", file, i, how, msg, out] => sign(file, i, how, msg, out),
        ["verify", addr, msg, file] => verify(addr, msg, file, &[]),
        ["verify", addr, msg, file, "--lattice-broken"] => verify(addr, msg, file, LATTICE),
        ["mine", file] => mine(file, "1"),
        ["mine", file, n] => mine(file, n),
        ["balance", file] => balance(file),
        ["send", file, to, amount] => send(file, to, amount, "vault"),
        ["send", file, to, amount, how @ ("daily" | "backup" | "vault")] => send(file, to, amount, how),
        ["status"] => status(false),
        ["check"] => status(true),
        ["demo"] => demo(),
        ["version" | "--version"] => {
            println!("rime {} ({})", env!("CARGO_PKG_VERSION"), NET.name);
            Ok(())
        }
        ["node", ref rest @ ..] => node_cmd(rest),
        ["puzzle", ref rest @ ..] => puzzle::run(rest),
        ["faucet", ref rest @ ..] => faucet::run(rest),
        ["pool-rpc", ref rest @ ..] => pool_rpc::run(rest),
        ["pool-mine", ref rest @ ..] => pool_mine::run(rest),
        ["wallet" | "dashboard", ref rest @ ..] => dashboard::run(rest),
        _ => Err(USAGE.into()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn new(file: &str) -> Res {
    let mut seed = [0; 32];
    OsRng.try_fill_bytes(&mut seed)?;
    create(file, &seed)?;
    println!("recovery phrase, the only backup of this wallet; write it down and keep it offline:\n{}", keyfile::phrase(&seed));
    Ok(())
}

fn restore(file: &str) -> Res {
    let words = if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        rpassword::prompt_password("recovery phrase: ")?
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line
    };
    create(file, &keyfile::from_phrase(&words)?)
}

/// Writes a new wallet file, encrypted if the user chooses a passphrase.
fn create(file: &str, seed: &keyfile::Seed) -> Res {
    if fs::exists(file)? {
        return Err(format!("{file} already exists").into());
    }
    let pass = keyfile::new_passphrase()?;
    keyfile::write(file, &keyfile::encode(seed, pass.as_deref())?, false)?;
    let state = if pass.is_some() { "encrypted" } else { "unencrypted; add a passphrase with rime passphrase" };
    let a = Account::derive(&network_seed(seed), 0, true);
    println!("created {file} ({state})\ndefault address: {}", addr(&a));
    Ok(())
}

fn passphrase(file: &str) -> Res {
    let seed = master(file)?;
    let pass = keyfile::new_passphrase()?;
    keyfile::write(file, &keyfile::encode(&seed, pass.as_deref())?, true)?;
    println!("{file} is now {}", if pass.is_some() { "encrypted" } else { "unencrypted" });
    Ok(())
}

/// Derives this network's key seed from the wallet's master seed, so keys never repeat across networks.
pub fn network_seed(master: &[u8; 32]) -> [u8; 32] {
    h("RIME/wallet-seed", &[&NET.chain_id(), master])[..32].try_into().expect("48 > 32")
}

/// Reads a wallet file's master seed, asking for the passphrase if it is encrypted.
fn master(file: &str) -> Res<keyfile::Seed> {
    let text = fs::read_to_string(file).map_err(|e| format!("failed to read {file}: {e}"))?;
    keyfile::decode(&text, || keyfile::passphrase(file)).map_err(|e| format!("{file}: {e}").into())
}

/// Reads a wallet file and returns the key seed for this network.
fn load(file: &str) -> Res<[u8; 32]> {
    Ok(network_seed(&master(file)?))
}

pub fn addr(a: &Account) -> String {
    address::encode(NET.hrp, POLICY_V0, &a.policy.root())
}

fn show(file: &str, index: &str, vault: bool) -> Res {
    let index = index.parse()?;
    let a = Account::derive(&load(file)?, index, vault);
    println!("{}", addr(&a));
    if Exposure::open(file)?.contains(vault, index) {
        println!("warning: this address has signed before and its public key is public; do not receive funds here");
    }
    let r = a.policy.analyze(&[]);
    for (i, l) in r.leaves.iter().enumerate() {
        let name = match (vault, i) {
            (true, _) => "both signatures required",
            (_, 0) => "daily ML-DSA-65",
            _ => "backup SLH-DSA-128s",
        };
        println!("  {name}: witness {} B, verification cost {}", l.max_witness, l.max_vcost);
    }
    println!("  spendable after a lattice break: {}", if r.survives_lattice_break { "yes" } else { "no" });
    Ok(())
}

/// Authorizes a spend using `digest` to derive the signed message from the leaf hash.
fn authorize(a: &Account, how: &str, digest: impl Fn(&H48) -> H48) -> Res<Witness> {
    let (leaf, keys): (usize, Vec<&Key>) = match how {
        "daily" => (0, vec![&a.ml]),
        "backup" => (1, vec![&a.slh]),
        "vault" => (0, vec![&a.ml, &a.slh]),
        _ => return Err(USAGE.into()),
    };
    let msg = digest(&leaf_hash(&a.policy.leaves()[leaf].encode()));
    let mut items = vec![];
    for k in keys {
        items.extend([k.pk.clone(), k.sign(&mut OsRng, &msg)?]);
    }
    Ok(Witness::Full(Reveal::new(&a.policy, leaf, items)))
}

/// A separate domain prevents off-chain message signatures from authorizing transactions.
fn message_digest(root: &H48, leaf: &H48, msg: &str) -> H48 {
    h("RIME/message", &[&NET.chain_id(), root, leaf, msg.as_bytes()])
}

fn sign(file: &str, index: &str, how: &str, msg: &str, out: &str) -> Res {
    let (index, vault) = (index.parse()?, how == "vault");
    let a = Account::derive(&load(file)?, index, vault);
    // A signature reveals the public key, so stop receiving at this address first.
    Exposure::open(file)?.record(vault, &[index])?;
    let root = a.policy.root();
    let w = authorize(&a, how, |lh| message_digest(&root, lh, msg))?.encode();
    let mut f = fs::File::create_new(out).map_err(|e| format!("failed to create {out}: {e}"))?;
    f.write_all(&w)?;
    println!("address: {}\nsignature written to {out} ({} B)", addr(&a), w.len());
    Ok(())
}

fn verify(address: &str, msg: &str, file: &str, sunset: &[u16]) -> Res {
    let (version, root) = address::decode(NET.hrp, address).ok_or("invalid address")?;
    if version != POLICY_V0 {
        return Err("unsupported address version".into());
    }
    let data = fs::read(file).map_err(|e| format!("failed to read {file}: {e}"))?;
    let mut b = &data[..];
    let Ok(Witness::Full(r)) = Witness::read(&mut b) else { return Err("invalid signature file".into()) };
    if !b.is_empty() {
        return Err("invalid signature file".into());
    }
    let ctx = Context { height: 0, prev_height: 0, sunset };
    r.authenticate(&root, |lh| message_digest(&root, lh, msg), &ctx).map_err(|e| format!("invalid signature: {}", explain(e)))?;
    println!("signature valid");
    Ok(())
}

fn explain(e: Error) -> String {
    match e {
        Error::Sunset => "signing algorithm disabled".into(),
        Error::Signature => "signature does not match the message".into(),
        Error::MerkleProof => "signature does not belong to this address".into(),
        e => format!("{e:?}"),
    }
}

/// Parses a RIME amount with up to 8 decimal places.
pub fn parse_amount(s: &str) -> Option<u64> {
    let (i, f) = s.split_once('.').unwrap_or((s, "0"));
    if f.is_empty() || f.len() > 8 || ![i, f].iter().all(|x| x.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    i.parse::<u64>().ok()?.checked_mul(COIN)?.checked_add(format!("{f:0<8}").parse().ok()?).filter(|&v| v > 0)
}

fn hex8(id: &H48) -> String {
    id[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn coins(v: u64) -> String {
    format!("{}.{:08} RIME", v / COIN, v % COIN)
}

fn node_cmd(args: &[&str]) -> Res {
    let mut cfg = node::Config { listen: "0.0.0.0:9333".parse()?, peers: vec![], mine: None, threads: 1, fast: false, max_memory: None };
    let addr = |s: &str| -> Res<SocketAddr> {
        use std::net::ToSocketAddrs;
        Ok(s.to_socket_addrs().map_err(|e| format!("invalid address {s}: {e}"))?.next().ok_or("invalid address")?)
    };
    let mut it = args.iter();
    while let Some(&flag) = it.next() {
        if flag == "--fast" {
            cfg.fast = true;
            continue;
        }
        let v = *it.next().ok_or(USAGE)?;
        match flag {
            "--listen" => cfg.listen = addr(v)?,
            "--peer" => cfg.peers.push(addr(v)?),
            "--mine" => cfg.mine = Some(node::Payouts::derive(v, &load(v)?, true)?),
            "--max-memory" => cfg.max_memory = Some(v.parse::<u64>().ok().filter(|&m| m >= 512).ok_or("--max-memory takes MiB, at least 512")? << 20),
            "--threads" => cfg.threads = v.parse().ok().filter(|n| (1..=64).contains(n)).ok_or("thread count must be between 1 and 64")?,
            _ => return Err(USAGE.into()),
        }
    }
    node::run(cfg)
}

pub fn remote_wallet(node: SocketAddr, seed: &[u8; 32], vault: bool, exposure: &Exposure) -> Res<Wallet> {
    Wallet::scan(seed, vault, exposure, |roots| node::fetch(roots, |m| node::call(node, &m)))
}

pub fn remote_status(node: SocketAddr) -> Res<net::Status> {
    match node::call(node, &Msg::GetStatus)? {
        Msg::Status(s) => Ok(s),
        m => Err(format!("unexpected node response: {m:?}").into()),
    }
}

fn mine(file: &str, n: &str) -> Res {
    if running_node().is_some() {
        return Err("node already running, use 'rime node --mine <wallet>' to mine online".into());
    }
    let (seed, n, mut s, mut pow) = (load(file)?, n.parse::<u32>()?, Store::open(false)?, Pow::default());
    let payout = Wallet::local(&seed, true, &Exposure::open(file)?, &s.tree.chain, &s.pending).receive().policy.root();
    for _ in 0..n {
        for t in s.due() {
            if !s.pending.contains(&t) && s.tree.chain.accepts(&s.pending, &t).is_ok() {
                s.pending.push(t);
            }
        }
        let pending = s.pending.clone();
        let b = s.tree.chain.mine(payout, &pending, now(), &mut pow).map_err(|e| format!("failed to mine block: {e:?}"))?;
        println!("block {}, transfers: {}, reward: {}", b.header.height, b.txs.len() - 1, coins(b.txs[0].tx.outputs[0].value));
        s.save()?;
    }
    Ok(())
}

fn balance(file: &str) -> Res {
    let (seed, exposure) = (load(file)?, Exposure::open(file)?);
    let (node, local) = match running_node() {
        Some(n) => (Some(n), None),
        None => (None, Some(Store::open(false)?)),
    };
    for (name, vault) in [("vault", true), ("standard", false)] {
        let w = match (&local, node) {
            (Some(s), _) => Wallet::local(&seed, vault, &exposure, &s.tree.chain, &s.pending),
            (_, Some(n)) => remote_wallet(n, &seed, vault, &exposure)?,
            _ => unreachable!(),
        };
        let (ready, immature) = w.balance();
        println!("{name}: available {}, immature {}\n  receiving address: {}", coins(ready), coins(immature), addr(w.receive()));
    }
    let pending = match (&local, node) {
        (Some(s), _) => s.pending.len(),
        (_, Some(n)) => remote_status(n)?.pending as usize,
        _ => unreachable!(),
    };
    if pending > 0 {
        println!("pending transfers included in balances: {pending}");
    }
    Ok(())
}

fn send(file: &str, to: &str, amount: &str, how: &str) -> Res {
    let (seed, mut exposure) = (load(file)?, Exposure::open(file)?);
    let Some((POLICY_V0, root)) = address::decode(NET.hrp, to) else { return Err("invalid address".into()) };
    let amount = parse_amount(amount).ok_or("invalid amount")?;
    if how != "daily" {
        println!("signing with SLH-DSA, about a second per address...");
    }
    if let Some(n) = running_node() {
        let t = remote_wallet(n, &seed, how == "vault", &exposure)?.pay(&mut exposure, &NET.chain_id(), root, amount, how)?;
        let (fee, weight) = (t.tx.fee, t.weight());
        match node::call(n, &Msg::Submit(t))? {
            Msg::Done(e) if e.is_empty() => {}
            Msg::Done(e) => return Err(e.into()),
            m => return Err(format!("unexpected node response: {m:?}").into()),
        }
        println!("broadcast {} for the next block, fee {} ({weight} WU)", coins(amount), coins(fee));
        return Ok(());
    }
    let mut s = Store::open(false)?;
    let t = Wallet::local(&seed, how == "vault", &exposure, &s.tree.chain, &s.pending)
        .pay(&mut exposure, &s.tree.chain.chain_id(), root, amount, how)?;
    s.tree.chain.accepts(&s.pending, &t).map_err(|e| format!("invalid transaction: {e:?}"))?;
    println!("queued {} for the next block, fee {} ({} WU)", coins(amount), coins(t.tx.fee), t.weight());
    s.pending.push(t);
    s.save()
}

fn status(full: bool) -> Res {
    if let Some(n) = running_node() {
        if full {
            return Err("stop the node first (check requires exclusive access to the data directory)".into());
        }
        let s = remote_status(n)?;
        println!("height {}, tip {}... (node running, peers: {})", s.height, hex8(&s.tip), s.peers);
        println!("issued {}, unspent outputs: {}, pending: {}", coins(s.supply), s.utxos, s.pending);
        println!("expected hashes for next block: {}, cumulative work: {}", s.next_work, s.work);
        return Ok(());
    }
    let st = Store::open(full)?;
    let s = &st.tree;
    let supply: u64 = s.chain.utxo().values().map(|c| c.prev.output.value).sum();
    let id = hex8(&s.chain.tip_id());
    println!("height {}, tip {id}...\nissued {}, unspent outputs: {}, pending: {}", s.chain.tip().height, coins(supply), s.chain.utxo().len(), st.pending.len());
    println!("expected hashes for next block: {}, cumulative work: {}", s.chain.next_target().work(), s.chain.work());
    if full {
        println!("verified all blocks and proofs of work");
    }
    Ok(())
}

/// Demonstrates mining, transfers, lattice sunset, and recovery on an in-memory devnet, whatever network the binary joins.
fn demo() -> Res {
    const SUNSET: u32 = 14;
    let (mut me, mut friend) = ([0; 32], [0; 32]);
    OsRng.try_fill_bytes(&mut me)?;
    OsRng.try_fill_bytes(&mut friend)?;
    let mut c = Chain::new(Params { lattice_sunset: Some(SUNSET), ..DEVNET });
    let cid = c.chain_id();
    let (mut pow, mut ex) = (Pow::default(), Exposure::memory());
    let mut block = |c: &mut Chain, txs: &[SignedTx]| -> Res {
        let to = Wallet::local(&me, false, &Exposure::memory(), c, &[]).receive().policy.root();
        let b = c.mine(to, txs, now(), &mut pow).map_err(|e| format!("failed to mine block: {e:?}"))?;
        if b.txs.len() != txs.len() + 1 {
            return Err("block omitted a transaction".into());
        }
        Ok(())
    };
    let friend_has = |c: &Chain| Wallet::local(&friend, false, &Exposure::memory(), c, &[]).balance().0;
    let to = Account::derive(&friend, 0, false).policy.root();
    let vault = Account::derive(&me, 0, true).policy.root();

    println!("1. mining 11 blocks with RandomX...");
    for _ in 0..11 {
        block(&mut c, &[])?;
    }
    let (ready, immature) = Wallet::local(&me, false, &ex, &c, &[]).balance();
    println!("   available {}, immature {}", coins(ready), coins(immature));

    println!("2. sending 20 RIME to a friend and depositing 10 RIME in the vault with the daily key");
    let a = Wallet::local(&me, false, &ex, &c, &[]).pay(&mut ex, &cid, to, 20 * COIN, "daily")?;
    let b = Wallet::local(&me, false, &ex, &c, std::slice::from_ref(&a)).pay(&mut ex, &cid, vault, 10 * COIN, "daily")?;
    block(&mut c, &[a, b])?;
    println!("   friend's balance: {}", coins(friend_has(&c)));

    block(&mut c, &[])?;
    println!("3. lattice signatures sunset across the network at height {SUNSET}");
    let w = Wallet::local(&me, false, &ex, &c, &[]);
    match c.accepts(&[], &w.pay(&mut ex, &cid, to, 5 * COIN, "daily")?) {
        Err(BlockError::Tx(Error::Sunset)) => println!("   daily signature rejected (forged signatures would also fail)"),
        r => return Err(format!("expected daily signature rejection, got {r:?}").into()),
    }
    let backup = w.pay(&mut ex, &cid, to, 5 * COIN, "backup")?;
    let vault = Wallet::local(&me, true, &ex, &c, &[]).pay(&mut ex, &cid, to, 5 * COIN, "vault")?;
    block(&mut c, &[backup, vault])?;
    println!("   sent 5 RIME with the backup key\n   sent 5 RIME with both vault keys\n   friend's balance: {}", coins(friend_has(&c)));
    if friend_has(&c) != 30 * COIN {
        return Err("unexpected demo result".into());
    }
    println!("\nthe seed still lets you recover funds after sunset.\nwarning: before sunset, funds at standard addresses with exposed public keys may be stolen.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_amount;

    #[test]
    fn amounts() {
        for (s, v) in [("1", Some(100_000_000)), ("0.00000001", Some(1)), ("12.5", Some(1_250_000_000))] {
            assert_eq!(parse_amount(s), v);
        }
        for s in ["", "0", "-1", "1.", "+1", "1.123456789", "1e3", "99999999999999999999", "184467440738"] {
            assert_eq!(parse_amount(s), None, "{s}");
        }
    }
}
