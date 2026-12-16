use rime_chain::block::{Block, SignedTx};
use rime_chain::chain::*;
use rime_chain::pow::Pow;
use rime_core::Error;
use rime_core::policy::{Expr, Policy};
use rime_core::tx::{Input, Output, POLICY_V0, Tx};
use rime_core::witness::{Reveal, Witness};

const NOW: u64 = DEVNET.genesis_time + 1_000_000;

/// An anyone-can-spend policy keeps chain tests independent of signatures.
fn open() -> Policy { Policy::new(vec![Expr::After(0)]).unwrap() }

/// Connects a block without mining it.
fn grow(c: &mut Chain, n: usize, pending: &[SignedTx]) {
    for _ in 0..n { c.connect(c.template(open().root(), pending, NOW), NOW, None).unwrap(); }
}

fn spend(c: &Chain, height: usize, fee: u64) -> SignedTx {
    spend_tx(&c.block(height as u32).unwrap().txs[0].tx, fee)
}

fn spend_tx(prev: &Tx, fee: u64) -> SignedTx {
    let out = Output { value: prev.outputs[0].value - fee, policy_version: POLICY_V0, policy_root: open().root() };
    let input = Input { prev_txid: prev.txid(), prev_index: 0, sequence: 0 };
    let tx = Tx { inputs: vec![input], outputs: vec![out], aux: vec![], lock_height: 0, fee };
    SignedTx::new(tx, vec![Witness::Full(Reveal::new(&open(), 0, vec![]))])
}

/// Recomputes the Merkle root after modifying a template and returns the rejection reason.
fn reject(c: &mut Chain, pending: &[SignedTx], f: impl Fn(&mut Block)) -> BlockError {
    let mut b = c.template(open().root(), pending, NOW);
    f(&mut b);
    (b.header.tx_root, b.header.witness_root) = b.roots();
    let before = (c.tip_id(), c.utxo().len());
    let e = c.connect(b, NOW, None).unwrap_err();
    assert_eq!(before, (c.tip_id(), c.utxo().len()));
    e
}

#[test]
fn spending_rules() {
    let mut c = Chain::new(DEVNET);
    grow(&mut c, 9, &[]);
    let t = spend(&c, 1, 500);
    assert_eq!(c.accepts(&[], &t), Err(BlockError::MissingCoin)); // At height 10 the output still lacks 10 confirmations.
    grow(&mut c, 1, &[]);
    assert_eq!(c.accepts(&[], &t), Ok(()));
    let twin = spend(&c, 1, 1); // Spends the same coin as t.
    // Reject double spends and excessive coinbase rewards.
    assert_eq!(reject(&mut c, std::slice::from_ref(&t), |b| b.txs.push(twin.clone())), BlockError::MissingCoin);
    assert_eq!(reject(&mut c, &[], |b| b.txs[0].tx.outputs[0].value += 1), BlockError::Coinbase);
    assert_eq!(reject(&mut c, &[], |b| b.txs[0].tx.inputs[0].sequence = 0), BlockError::Coinbase);
    let mut bad = t.clone();
    bad.tx.outputs[0].value += 1;
    assert_eq!(reject(&mut c, &[], |b| b.txs.push(bad.clone())), BlockError::Tx(Error::Amount));
    // A child can spend its parent in the same block. The miner collects both fees.
    let child = spend_tx(&t.tx, 300);
    grow(&mut c, 1, &[t.clone(), t.clone(), child]);
    let b = c.block(c.tip().height).unwrap();
    assert_eq!((b.txs.len(), b.txs[0].tx.outputs[0].value), (3, 49 * COIN + 800));
    assert_eq!(c.accepts(&[], &t), Err(BlockError::MissingCoin));
    let total: u64 = c.utxo().values().map(|x| x.prev.output.value).sum();
    assert_eq!(total, 11 * 49 * COIN);
    for b in c.blocks_from(1) { assert_eq!(Block::decode(&b.encode()), Ok(b)); }
}

#[test]
fn header_rules() {
    let mut c = Chain::new(DEVNET);
    grow(&mut c, 3, &[]);
    for (f, name) in [
        (Box::new(|b: &mut Block| b.header.height += 1) as Box<dyn Fn(&mut Block)>, "height"),
        (Box::new(|b| b.header.prev_id[0] ^= 1), "prev_id"),
        (Box::new(|b| b.header.time = DEVNET.genesis_time), "time"),
        (Box::new(|b| b.header.target -= 1), "target"),
        (Box::new(|b| b.header.hist_root[0] ^= 1), "hist_root"),
        (Box::new(|b| b.header.version = 0x100), "version"),
    ] {
        assert_eq!(reject(&mut c, &[], f), BlockError::Header(name));
    }
    let mut b = c.template(open().root(), &[], NOW);
    b.header.time = NOW + 241;
    assert_eq!(c.connect(b, NOW, None), Err(BlockError::Future));
    let mut b = c.template(open().root(), &[], NOW);
    b.header.tx_root[0] ^= 1;
    assert_eq!(c.connect(b, NOW, None), Err(BlockError::Body));
    let mut b = c.template(open().root(), &[], NOW);
    b.header.aux_root[0] = 1;
    assert_eq!(c.connect(b, NOW, None), Err(BlockError::Body));
}

#[test]
fn emission() {
    let total: u64 = (0..7).map(|i| subsidy(i * 1_051_200) * 1_051_200).sum();
    assert_eq!(total, 104_298_750 * COIN);
    assert_eq!([7, 100, 4000].map(|i| subsidy(i * 1_051_200)), [COIN / 2; 3]);
}

#[test]
fn real_pow() {
    let (mut c, mut pow) = (Chain::new(DEVNET), Pow::default());
    c.mine(open().root(), &[], NOW, &mut pow).unwrap();
    let good = c.block(1).unwrap();
    let mut fresh = Chain::new(DEVNET);
    let rejected = (1..200).filter(|i| {
        let mut b = good.clone();
        b.header.nonce += i;
        Chain::new(DEVNET).connect(b, NOW, Some(&mut pow)) == Err(BlockError::Pow)
    }).count();
    assert!((170..199).contains(&rejected), "{rejected}"); // Expect about 15/16 to fail.
    fresh.connect(good, NOW, Some(&mut pow)).unwrap();
    assert_eq!(fresh.tip_id(), c.tip_id());
}

mod fork {
    use super::*;
    use rime_chain::tree::{Accepted, Tree};

    /// Builds on `c`'s tip using `salt` to distinguish branches.
    fn next(c: &Chain, salt: u64, pending: &[SignedTx]) -> Block {
        let mut b = c.template(open().root(), pending, NOW + salt);
        b.header.nonce = salt;
        b
    }

    fn state(c: &Chain) -> (H48, Vec<(Outpoint, u64)>) {
        let mut u: Vec<_> = c.utxo().iter().map(|(o, x)| (*o, x.prev.output.value)).collect();
        u.sort();
        (c.tip_id(), u)
    }

    use rime_chain::chain::Outpoint;
    use rime_core::hash::H48;

    #[test]
    fn reorg_to_more_work() {
        let mut a = Chain::new(DEVNET);
        grow(&mut a, 10, &[]);
        // After 10 shared blocks, branch b grows one block longer and spends a coin also spent on a.
        let mut b = Chain::new(DEVNET);
        for blk in a.blocks_from(1) { b.connect(blk.clone(), NOW, None).unwrap(); }
        let t = spend(&a, 1, 700);
        let mut tree = Tree::new(a);
        let a1 = next(&tree.chain, 1, std::slice::from_ref(&t));
        assert_eq!(tree.accept_trusted(a1.clone(), NOW), Ok(Accepted::Tip { disconnected: vec![] }));
        let before = state(&tree.chain);
        let mut side = vec![];
        for i in 0..2 {
            let blk = next(&b, 100 + i, if i == 1 { std::slice::from_ref(&t) } else { &[] });
            b.connect(blk.clone(), NOW, None).unwrap();
            side.push(blk);
        }
        assert_eq!(tree.accept_trusted(side[0].clone(), NOW), Ok(Accepted::Side)); // Equal work favors the first arrival.
        assert_eq!(tree.chain.tip_id(), before.0);
        assert_eq!(tree.accept_trusted(side[1].clone(), NOW), Ok(Accepted::Tip { disconnected: vec![a1.clone()] }));
        assert_eq!(state(&tree.chain), state(&b));
        assert_eq!(tree.accept_trusted(side[1].clone(), NOW), Ok(Accepted::Known));
        // Two more blocks on the old branch trigger a reorg back to it.
        let mut a = Chain::new(DEVNET);
        for blk in tree.chain.blocks_from(1).take(10) { a.connect(blk.clone(), NOW, None).unwrap(); }
        a.connect(a1, NOW, None).unwrap();
        for i in 0..2 {
            let blk = next(&a, 200 + i, &[]);
            a.connect(blk.clone(), NOW, None).unwrap();
            let r = tree.accept_trusted(blk, NOW).unwrap();
            assert_eq!(matches!(r, Accepted::Tip { .. }), i == 1);
        }
        assert_eq!(state(&tree.chain), state(&a));
        let orphan = next(&a, 30, &[]);
        let mut grandchild = Chain::new(DEVNET);
        for blk in a.blocks_from(1) { grandchild.connect(blk.clone(), NOW, None).unwrap(); }
        grandchild.connect(orphan, NOW, None).unwrap();
        assert_eq!(tree.accept_trusted(next(&grandchild, 31, &[]), NOW), Ok(Accepted::Orphan));
    }

    #[test]
    fn invalid_branch_is_rolled_back() {
        let mut a = Chain::new(DEVNET);
        grow(&mut a, 10, &[]);
        let mut b = Chain::new(DEVNET);
        for blk in a.blocks_from(1) { b.connect(blk.clone(), NOW, None).unwrap(); }
        let mut tree = Tree::new(a);
        tree.accept_trusted(next(&tree.chain, 1, &[]), NOW).unwrap();
        let before = state(&tree.chain);
        // The second coinbase overpays by 1 grain, detectable only during a reorg.
        let first = next(&b, 100, &[]);
        b.connect(first.clone(), NOW, None).unwrap();
        let mut bad = next(&b, 101, &[]);
        bad.txs[0].tx.outputs[0].value += 1;
        (bad.header.tx_root, bad.header.witness_root) = bad.roots();
        assert_eq!(tree.accept_trusted(first, NOW), Ok(Accepted::Side));
        assert_eq!(tree.accept_trusted(bad.clone(), NOW), Err(BlockError::Coinbase));
        assert_eq!(state(&tree.chain), before);
        assert!(tree.accept_trusted(bad, NOW).is_err());
    }

    #[test]
    fn wrong_body_does_not_condemn_the_header() {
        let mut a = Chain::new(DEVNET);
        grow(&mut a, 10, &[]);
        let mut fork = Chain::new(DEVNET);
        for blk in a.blocks_from(1).take(9) { fork.connect(blk.clone(), NOW, None).unwrap(); }
        let mut tree = Tree::new(a);
        // The same header arrives first with a tampered body, on the tip and on a side branch.
        let good = next(&tree.chain, 1, &[]);
        let mut tampered = good.clone();
        tampered.txs[0].tx.outputs[0].value -= 1;
        assert_eq!(tree.accept_trusted(tampered, NOW), Err(BlockError::Body));
        assert_eq!(tree.accept_trusted(good, NOW), Ok(Accepted::Tip { disconnected: vec![] }));
        let side = next(&fork, 50, &[]);
        let mut tampered = side.clone();
        tampered.txs.clear();
        assert_eq!(tree.accept_trusted(tampered, NOW), Err(BlockError::Body));
        assert_eq!(tree.accept_trusted(side, NOW), Ok(Accepted::Side));
    }

    #[test]
    fn invalid_side_block_evicts_descendants() {
        let mut a = Chain::new(DEVNET);
        grow(&mut a, 10, &[]);
        let mut b = Chain::new(DEVNET);
        for blk in a.blocks_from(1) { b.connect(blk.clone(), NOW, None).unwrap(); }
        let mut tree = Tree::new(a);
        for i in 0..3 {
            tree.accept_trusted(next(&tree.chain, i, &[]), NOW).unwrap();
        }
        // Branch b: a valid block, an overpaying coinbase, then a child of the bad block.
        let first = next(&b, 100, &[]);
        b.connect(first.clone(), NOW, None).unwrap();
        let mut bad = next(&b, 101, &[]);
        bad.txs[0].tx.outputs[0].value += 1;
        (bad.header.tx_root, bad.header.witness_root) = bad.roots();
        let mut skip = Chain::new(DEVNET);
        for blk in b.blocks_from(1) { skip.connect(blk.clone(), NOW, None).unwrap(); }
        skip.connect(next(&b, 101, &[]), NOW, None).unwrap();
        let mut child = next(&skip, 102, &[]);
        child.header.prev_id = bad.header.id();
        (child.header.tx_root, child.header.witness_root) = child.roots();
        assert_eq!(tree.accept_trusted(first, NOW), Ok(Accepted::Side));
        assert_eq!(tree.accept_trusted(bad.clone(), NOW), Ok(Accepted::Side));
        assert_eq!(tree.accept_trusted(child.clone(), NOW), Ok(Accepted::Side));
        // One more block makes the branch heavier; the reorg fails at `bad` and evicts its subtree.
        let mut grand = next(&skip, 103, &[]);
        grand.header.prev_id = child.header.id();
        grand.header.height = child.header.height + 1;
        (grand.header.tx_root, grand.header.witness_root) = grand.roots();
        assert_eq!(tree.accept_trusted(grand.clone(), NOW), Err(BlockError::Coinbase));
        assert!(!tree.knows(&child.header.id()));
        assert_eq!(tree.accept_trusted(child, NOW), Err(BlockError::Header("known invalid")));
        assert_eq!(tree.accept_trusted(grand, NOW), Err(BlockError::Header("known invalid")));
    }

    #[test]
    fn locator() {
        let mut c = Chain::new(DEVNET);
        grow(&mut c, 40, &[]);
        let hs: Vec<u32> = c.locator().iter().map(|id| c.height_of(id).unwrap()).collect();
        assert_eq!(hs, [40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 29, 25, 17, 1, 0]);
    }
}

#[test]
fn aux_commitments_and_version_signals() {
    let mut c = Chain::new(DEVNET);
    grow(&mut c, 1, &[]);
    // Unknown commitment types and soft-fork signal bits are valid once committed in the header.
    let mut b = c.template(open().root(), &[], NOW);
    b.aux = vec![(7, [1; 48]), (9, [2; 48])];
    b.header.aux_root = b.aux_root();
    b.header.version = 1 | 1 << 8;
    assert_ne!(b.header.aux_root, [0; 48]);
    assert_eq!(Block::decode(&b.encode()).as_ref(), Ok(&b));
    c.connect(b, NOW, None).unwrap();
    // An aux list that does not match the header is a body error; another header format is invalid.
    let mut b = c.template(open().root(), &[], NOW);
    b.aux = vec![(1, [3; 48])];
    assert_eq!(c.connect(b.clone(), NOW, None), Err(BlockError::Body));
    b.aux.clear();
    b.header.version = 2;
    assert_eq!(c.connect(b, NOW, None), Err(BlockError::Header("version")));
    // Zero, repeated, or unordered types do not decode.
    for aux in [vec![(0, [0; 48])], vec![(2, [0; 48]), (2, [0; 48])], vec![(3, [0; 48]), (2, [0; 48])]] {
        let mut b = c.template(open().root(), &[], NOW);
        b.aux = aux;
        assert!(Block::decode(&b.encode()).is_err());
    }
}

#[test]
fn rewinds_exactly_max_reorg_blocks() {
    let mut c = Chain::new(DEVNET);
    let mut now = DEVNET.genesis_time;
    for _ in 0..MAX_REORG + 5 {
        now += 120;
        c.connect(c.template(open().root(), &[], now), now, None).unwrap();
    }
    let tip = c.tip().height;
    assert!(c.can_rewind_to(tip - MAX_REORG) && !c.can_rewind_to(tip - MAX_REORG - 1));
    for _ in 0..MAX_REORG {
        assert!(c.disconnect().is_some());
    }
    assert_eq!(c.disconnect(), None);
    // A short chain rewinds to genesis but not past it.
    let mut c = Chain::new(DEVNET);
    grow(&mut c, 3, &[]);
    assert!(c.can_rewind_to(0));
    assert!((0..3).all(|_| c.disconnect().is_some()) && c.disconnect().is_none());
}

#[test]
fn soft_fork_activation_signals_locks_in_and_sunsets_lattice() {
    use rime_chain::activation::{Deployment, Rule, State};

    let d = Deployment { rule: Rule::LatticeSunset, bit: 8, activation_height: 20, window: 5, threshold: 5 };
    let mut c = Chain::new(DEVNET);
    c.set_deployments(vec![d]);
    let mut now = DEVNET.genesis_time;
    for h in 1..=20 {
        now += 120;
        let b = c.template(open().root(), &[], now);
        let expected_version = if (5..10).contains(&h) { 1 | (1 << 8) } else { 1 };
        assert_eq!(b.header.version, expected_version, "height {h}");
        c.connect(b, now, None).unwrap();
    }
    assert_eq!(c.deployment_state(&d, 4), State::Defined);
    assert_eq!(c.deployment_state(&d, 5), State::Started);
    assert_eq!(c.deployment_state(&d, 10), State::LockedIn);
    assert_eq!(c.deployment_state(&d, 19), State::LockedIn);
    assert_eq!(c.deployment_state(&d, 20), State::Active);
    assert!(c.sunset(19).is_empty());
    assert!(!c.sunset(20).is_empty());
}

#[test]
fn state_snapshot_commitment_required_only_at_publication_heights() {
    use rime_chain::activation::{Deployment, Rule};
    use rime_chain::chain::SNAPSHOT_AUX_TYPE;

    let d = Deployment { rule: Rule::StateSnapshot, bit: 9, activation_height: 20, window: 5, threshold: 5 };
    let mut c = Chain::new(DEVNET);
    c.set_deployments(vec![d]);
    c.set_snapshot_schedule(10, 2);
    let mut now = DEVNET.genesis_time;
    let mut snap_20 = [0; 48];
    for h in 1..=20 {
        now += 120;
        let b = c.template(open().root(), &[], now);
        c.connect(b, now, None).unwrap();
        if h == 20 {
            snap_20 = c.snapshot_commitment();
        }
    }

    // Height 21 is active but not a publication height: aux type 1 must be rejected.
    now += 120;
    let mut bad_non_pub = c.template(open().root(), &[], now);
    bad_non_pub.aux = vec![(SNAPSHOT_AUX_TYPE, snap_20)];
    bad_non_pub.header.aux_root = bad_non_pub.aux_root();
    assert_eq!(c.connect(bad_non_pub, now, None), Err(BlockError::Header("snapshot")));
    let b21 = c.template(open().root(), &[], now);
    assert!(b21.aux.is_empty());
    c.connect(b21, now, None).unwrap();

    // Height 22 publishes the snapshot from height 20 (20 + lag 2).
    now += 120;
    let b22 = c.template(open().root(), &[], now);
    assert_eq!(b22.aux, vec![(SNAPSHOT_AUX_TYPE, snap_20)]);

    // Missing commitment is rejected.
    let mut missing = b22.clone();
    missing.aux.clear();
    missing.header.aux_root = missing.aux_root();
    assert_eq!(c.connect(missing, now, None), Err(BlockError::Header("snapshot")));

    // Wrong commitment is rejected.
    let mut wrong = b22.clone();
    wrong.aux = vec![(SNAPSHOT_AUX_TYPE, [0xaa; 48])];
    wrong.header.aux_root = wrong.aux_root();
    assert_eq!(c.connect(wrong, now, None), Err(BlockError::Header("snapshot")));

    // Valid publication connects cleanly and survives disconnect/reconnect.
    c.connect(b22.clone(), now, None).unwrap();
    let digest = c.state_digest();
    assert_eq!(c.disconnect(), Some(b22.clone()));
    c.connect(b22, now, None).unwrap();
    assert_eq!(c.state_digest(), digest);
}
