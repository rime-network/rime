//! Wallet scanning, coin selection, and transaction signing.
use crate::{Res, authorize};
use rime_chain::block::SignedTx;
use rime_chain::chain::{Chain, Outpoint};
use rime_chain::relay;
use rime_core::hash::H48;
use rime_core::keys::Account;
use rime_core::tx::{Aux, Input, Output, POLICY_V0, Prevout, Tx};
use rime_core::witness::Witness;
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::thread;

/// Derive addresses in parallel and stop scanning after a full batch of unused addresses.
const BATCH: u32 = 8;
const MAX_INPUTS: usize = 2000;

struct Slot {
    account: Account,
    /// Coins spendable in the next block.
    coins: Vec<(Outpoint, Prevout)>,
    immature: u64,
    used: bool,
    /// A previous spend exposed this address's public key.
    exposed: bool,
}

pub struct Wallet {
    slots: Vec<Slot>,
    vault: bool,
}

/// A spendable output owned by the wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoinInfo {
    pub outpoint: Outpoint,
    pub value: u64,
    pub height: u32,
    pub index: u32,
    pub exposed: bool,
}

/// Fee and size preview for a payment, computed without recording exposure or signing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    pub fee: u64,
    pub change: u64,
    pub inputs: usize,
    pub addresses: usize,
    pub weight: usize,
}

/// Address state including pending transactions, also returned by RPC.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RootInfo {
    /// Coins spendable in the next block.
    pub coins: Vec<(Outpoint, Output, u32)>,
    pub immature: u64,
    /// Whether the address has ever received funds.
    pub used: bool,
    /// A previous spend exposed this address's public key.
    pub exposed: bool,
}

/// Looks up addresses as if all pending transactions had confirmed.
pub fn lookup(chain: &Chain, pending: &[SignedTx], roots: &[H48]) -> Vec<RootInfo> {
    let want: HashSet<&H48> = roots.iter().collect();
    let mut info: HashMap<H48, RootInfo> = HashMap::new();
    let next = chain.tip().height + 1;
    let mut coins: HashMap<Outpoint, Prevout> = HashMap::new();
    let mut owner = HashMap::<Outpoint, H48>::new();
    for r in &want {
        let (received, spent) = chain.root_history(r);
        let i = info.entry(**r).or_default();
        (i.used, i.exposed) = (received > 0, spent > 0);
    }
    for (o, c) in chain.utxo().iter().filter(|(_, c)| want.contains(&c.prev.output.policy_root)) {
        owner.insert(*o, c.prev.output.policy_root);
        if chain.mature(c, next) {
            coins.insert(*o, c.prev);
        } else {
            info.entry(c.prev.output.policy_root).or_default().immature += c.prev.output.value;
        }
    }
    for t in pending {
        for i in &t.tx.inputs {
            let o = (i.prev_txid, i.prev_index);
            if let Some(r) = owner.get(&o) {
                info.entry(*r).or_default().exposed = true;
            }
            coins.remove(&o);
        }
        let id = t.tx.txid();
        for (i, out) in t.tx.outputs.iter().enumerate().filter(|(_, x)| want.contains(&x.policy_root)) {
            owner.insert((id, i as u32), out.policy_root);
            info.entry(out.policy_root).or_default().used = true;
        }
    }
    // Pending change can fund another transaction.
    for t in pending {
        let id = t.tx.txid();
        for (i, output) in t.tx.outputs.iter().enumerate().filter(|(_, x)| want.contains(&x.policy_root)) {
            let o = (id, i as u32);
            if !pending.iter().any(|p| p.tx.inputs.iter().any(|x| (x.prev_txid, x.prev_index) == o)) {
                coins.insert(o, Prevout { output: *output, height: next });
            }
        }
    }
    for (o, p) in coins {
        info.entry(p.output.policy_root).or_default().coins.push((o, p.output, p.height));
    }
    roots.iter().map(|r| {
        let mut i = info.get(r).cloned().unwrap_or_default();
        i.coins.sort_unstable_by_key(|c| c.0);
        i
    }).collect()
}

/// Addresses whose public keys have left this machine, stored beside the wallet file.
/// The chain cannot show off-chain signatures, and a reorg can hide an on-chain spend,
/// so exposure is recorded locally before any signature is released.
#[derive(Debug, Default)]
pub struct Exposure {
    path: Option<String>,
    set: HashSet<(bool, u32)>,
}

impl Exposure {
    /// Loads the log for `wallet`. A missing log means nothing has been exposed yet.
    pub fn open(wallet: &str) -> Res<Exposure> {
        let path = format!("{wallet}.exposed");
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("failed to read {path}: {e}").into()),
        };
        let mut set = HashSet::new();
        for line in text.lines() {
            let entry = match line.split_once(' ') {
                Some(("standard", i)) => i.parse().map(|i| (false, i)),
                Some(("vault", i)) => i.parse().map(|i| (true, i)),
                _ => return Err(format!("corrupt line in {path}: {line}").into()),
            };
            set.insert(entry.map_err(|_| format!("corrupt line in {path}: {line}"))?);
        }
        Ok(Exposure { path: Some(path), set })
    }

    /// Tracks exposure in memory only, for throwaway wallets.
    pub fn memory() -> Exposure {
        Exposure::default()
    }

    /// Returns the first index above every recorded exposure for the template.
    pub fn next_fresh(&self, vault: bool) -> u32 {
        self.set.iter().filter(|e| e.0 == vault).map(|e| e.1 + 1).max().unwrap_or(0)
    }

    pub fn contains(&self, vault: bool, index: u32) -> bool {
        self.set.contains(&(vault, index))
    }

    /// Durably records exposed addresses. Call before signing.
    pub fn record(&mut self, vault: bool, indices: &[u32]) -> Res {
        let new: Vec<u32> = indices.iter().copied().filter(|&i| !self.contains(vault, i)).collect();
        if let Some(path) = &self.path
            && !new.is_empty()
        {
            let name = if vault { "vault" } else { "standard" };
            let lines: String = new.iter().map(|i| format!("{name} {i}\n")).collect();
            let mut f = OpenOptions::new().create(true).append(true).open(path)?;
            f.write_all(lines.as_bytes())?;
            f.sync_data()?;
        }
        self.set.extend(new.into_iter().map(|i| (vault, i)));
        Ok(())
    }
}

struct Selection<'a> {
    picked: Vec<(&'a Account, Outpoint, Prevout)>,
    fee: u64,
    change: u64,
    weight: usize,
    change_root: H48,
}

impl Wallet {
    /// Scans one template in index order, calling `query` once per batch.
    /// Scanning stops after a batch that has never been used or exposed.
    pub fn scan(
        seed: &[u8; 32], vault: bool, exposure: &Exposure, mut query: impl FnMut(&[H48]) -> Res<Vec<RootInfo>>,
    ) -> Res<Wallet> {
        let mut slots: Vec<Slot> = vec![];
        loop {
            let start = slots.len() as u32;
            let batch: Vec<Account> = thread::scope(|s| {
                let h: Vec<_> = (start..start + BATCH).map(|i| s.spawn(move || Account::derive(seed, i, vault))).collect();
                h.into_iter().map(|h| h.join().expect("key derivation")).collect()
            });
            let roots: Vec<H48> = batch.iter().map(|a| a.policy.root()).collect();
            let infos = query(&roots)?;
            if infos.len() != roots.len() {
                return Err("incomplete scan response from node".into());
            }
            slots.extend(batch.into_iter().zip(infos).zip(start..).map(|((account, i), n)| {
                let coins = i.coins.into_iter()
                    .filter(|c| c.1.policy_version == POLICY_V0)
                    .map(|(o, output, height)| (o, Prevout { output, height })).collect();
                let exposed = i.exposed || exposure.contains(vault, n);
                Slot { account, coins, immature: i.immature, used: i.used, exposed }
            }));
            if slots[start as usize..].iter().all(|s| !s.used && !s.exposed) {
                return Ok(Wallet { slots, vault });
            }
        }
    }

    pub fn local(seed: &[u8; 32], vault: bool, exposure: &Exposure, chain: &Chain, pending: &[SignedTx]) -> Wallet {
        Wallet::scan(seed, vault, exposure, |r| Ok(lookup(chain, pending, r))).expect("local lookup is complete")
    }

    /// Returns the spendable and immature balances, in that order.
    pub fn balance(&self) -> (u64, u64) {
        let coins = self.slots.iter().flat_map(|s| &s.coins).map(|c| c.1.output.value).sum();
        (coins, self.slots.iter().map(|s| s.immature).sum())
    }

    /// Returns the index of the first address whose public key has never been exposed.
    pub fn receive_index(&self) -> u32 {
        self.slots.iter().position(|s| !s.exposed).expect("last batch is unexposed") as u32
    }

    pub fn receive(&self) -> &Account {
        &self.slots[self.receive_index() as usize].account
    }

    /// Returns the `k`-th address that has never been used or exposed, with its index.
    pub fn fresh(&self, k: usize) -> Option<(u32, &Account)> {
        self.slots.iter().enumerate().filter(|(_, s)| !s.used && !s.exposed).nth(k).map(|(i, s)| (i as u32, &s.account))
    }

    /// Returns all currently spendable outputs across scanned addresses.
    pub fn utxos(&self) -> Vec<CoinInfo> {
        let mut out = vec![];
        for (i, s) in self.slots.iter().enumerate() {
            for (o, p) in &s.coins {
                out.push(CoinInfo {
                    outpoint: *o,
                    value: p.output.value,
                    height: p.height,
                    index: i as u32,
                    exposed: s.exposed,
                });
            }
        }
        out
    }

    /// Estimates the fee, change, and weight of a payment without modifying exposure or signing.
    pub fn estimate(&self, to: H48, amount: u64, how: &str) -> Res<Estimate> {
        let s = self.select(to, amount, how, 0)?;
        let mut addrs = HashSet::new();
        for (a, _, _) in &s.picked {
            addrs.insert(*a as *const Account);
        }
        Ok(Estimate { fee: s.fee, change: s.change, inputs: s.picked.len(), addresses: addrs.len(), weight: s.weight })
    }

    pub fn pay(&self, exposure: &mut Exposure, chain_id: &H48, to: H48, amount: u64, how: &str) -> Res<SignedTx> {
        self.build(exposure, chain_id, to, amount, how, vec![])
    }

    fn select(&self, to: H48, amount: u64, how: &str, extra: usize) -> Res<Selection<'_>> {
        let leaf = match (self.vault, how) {
            (true, "vault") => 0,
            (false, "daily") => 0,
            (false, "backup") => 1,
            _ => return Err("spending mode does not match wallet template".into()),
        };
        let change_root = self.slots.iter().map(|s| s.account.policy.root()).zip(&self.slots)
            .find(|(r, s)| !s.used && !s.exposed && *r != to).expect("last batch is fresh").0;
        let mut order: Vec<&Slot> = self.slots.iter().filter(|s| !s.coins.is_empty()).collect();
        order.sort_by_key(|s| !s.exposed); // Drain exposed addresses first.
        let mut picked: Vec<(&Account, Outpoint, Prevout)> = vec![];
        let (mut sum, mut witness) = (0u64, 0);
        let (mut fee, mut weight) = (0, 0);
        for s in order {
            let room = MAX_INPUTS - picked.len();
            let coins = &s.coins[..s.coins.len().min(room)];
            if coins.is_empty() {
                break;
            }
            witness += s.account.policy.analyze(&[]).leaves[leaf].max_witness + 3 * (coins.len() - 1);
            picked.extend(coins.iter().map(|(o, p)| (&s.account, *o, *p)));
            sum += coins.iter().map(|c| c.1.output.value).sum::<u64>();
            weight = 4 * (19 + 56 * picked.len() + 2 * 57) + extra + witness;
            fee = weight as u64 * relay::FEE_RATE;
            if amount.checked_add(fee).is_some_and(|n| sum >= n) {
                break;
            }
        }
        let change = amount.checked_add(fee).and_then(|n| sum.checked_sub(n))
            .ok_or("insufficient spendable balance (newly mined coins must mature)")?;
        Ok(Selection { picked, fee, change, weight, change_root })
    }

    /// Builds and signs a transaction carrying `aux` records, draining each selected address
    /// so no funds remain under a newly exposed public key. Records the exposure before signing.
    pub fn build(&self, exposure: &mut Exposure, chain_id: &H48, to: H48, amount: u64, how: &str, aux: Vec<Aux>) -> Res<SignedTx> {
        let extra = 4 * aux.iter().map(|a| a.encode().len()).sum::<usize>();
        let Selection { picked, fee, change: rest, change_root: change, .. } = self.select(to, amount, how, extra)?;
        let out = |value, policy_root| Output { value, policy_version: POLICY_V0, policy_root };
        let mut outputs = vec![out(amount, to)];
        if rest > 0 {
            outputs.push(out(rest, change));
        }
        let inputs = picked.iter().map(|(_, o, _)| Input { prev_txid: o.0, prev_index: o.1, sequence: 0 }).collect();
        let tx = Tx { inputs, outputs, aux, lock_height: 0, fee };
        let prev: Vec<Prevout> = picked.iter().map(|p| p.2).collect();
        let spent: Vec<u32> = self.slots.iter().enumerate()
            .filter(|(_, s)| picked.iter().any(|p| std::ptr::eq(p.0, &s.account)))
            .map(|(i, _)| i as u32).collect();
        exposure.record(self.vault, &spent)?;
        let (mut witnesses, mut first) = (vec![], 0);
        for (i, (a, _, p)) in picked.iter().enumerate() {
            if i > 0 && prev[first].output.policy_root == p.output.policy_root {
                witnesses.push(Witness::SameAs(first as u16));
            } else {
                first = i;
                witnesses.push(authorize(a, how, |lh| tx.sighash(chain_id, &prev, lh))?);
            }
        }
        Ok(SignedTx::new(tx, witnesses))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rime_chain::chain::DEVNET;
    use rime_chain::pow::Pow;

    #[test]
    fn payments_meet_relay_policy() {
        let (seed, mut pow, mut ex) = ([7; 32], Pow::default(), Exposure::memory());
        let mut c = Chain::new(DEVNET);
        let cid = c.chain_id();
        let mut now = DEVNET.genesis_time;
        // Blocks 1 and 2 pay a vault and a standard address of the same seed, and mature together.
        for i in 0..DEVNET.maturity + 2 {
            now += 120;
            let to = Wallet::local(&seed, i % 2 == 0, &ex, &c, &[]).receive().policy.root();
            c.mine(to, &[], now, &mut pow).unwrap();
        }
        for (vault, how) in [(true, "vault"), (false, "daily"), (false, "backup")] {
            let to = Wallet::local(&[8; 32], true, &ex, &c, &[]).receive().policy.root();
            let w = Wallet::local(&seed, vault, &ex, &c, &[]);
            let est = w.estimate(to, rime_chain::chain::COIN, how).unwrap();
            let t = w.pay(&mut ex, &cid, to, rime_chain::chain::COIN, how).unwrap();
            assert_eq!(est.fee, t.tx.fee, "{how}");
            assert_eq!(est.inputs, t.tx.inputs.len(), "{how}");
            assert_eq!(relay::check(&t, &[]), Ok(()), "{how}");
            c.accepts(&[], &t).unwrap();
        }
    }

    #[test]
    fn exposure_survives_restart() {
        let file = std::env::temp_dir().join(format!("rime-test-{}.wallet", std::process::id()));
        let file = file.to_str().unwrap();
        let _ = fs::remove_file(format!("{file}.exposed"));
        let chain = Chain::new(crate::NET);
        let mut e = Exposure::open(file).unwrap();
        assert_eq!(Wallet::local(&[1; 32], false, &e, &chain, &[]).receive_index(), 0);
        e.record(false, &[0, 1]).unwrap();
        let e = Exposure::open(file).unwrap();
        assert!(e.contains(false, 1) && !e.contains(true, 1));
        assert_eq!(e.next_fresh(false), 2);
        assert_eq!(Wallet::local(&[1; 32], false, &e, &chain, &[]).receive_index(), 2);
        fs::remove_file(format!("{file}.exposed")).unwrap();
    }
}
