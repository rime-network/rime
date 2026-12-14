//! Puzzle round lifecycle (8.4): score-level dedup, missing reveals, fixed prizes, settlement, and reorgs.
use rime_chain::block::SignedTx;
use rime_chain::chain::*;
use rime_chain::puzzle::Rules;
use rime_core::Error;
use rime_core::hash::H48;
use rime_core::policy::{Expr, Policy};
use rime_core::puzzle::{Instance, RevealData, encode_solution, normalize, prizes};
use rime_core::tx::{Aux, Input, Output, POLICY_V0, Tx};
use rime_core::witness::{Reveal, Witness};

const NOW: u64 = DEVNET.genesis_time + 1_000_000;
/// Each 10-block round uses offsets 0-4 for commits, 5-6 for silence, and 7-9 for reveals.
/// The newest seed block is at `rK - 2`, and round `r` settles at `(r + 1)K + 2`.
const P: Params = Params { maturity: 1, puzzle: Rules { k: 10, commit: 5, quiet: 2, lag: 2, confirm: 2, n: 8 }, ..DEVNET };

fn open() -> Policy { Policy::new(vec![Expr::After(0)]).unwrap() }

fn grow(c: &mut Chain, pending: &[SignedTx]) {
    for (i, t) in pending.iter().enumerate() {
        if let Err(e) = c.accepts(&pending[..i], t) { panic!("height {}, transaction {i}: {e:?}", c.tip().height + 1); }
    }
    let b = c.template(open().root(), pending, NOW);
    assert_eq!(b.txs.len(), pending.len() + 1, "block omitted a transaction");
    c.connect(b, NOW, None).unwrap();
}

/// Spends the coinbase at height `h` with puzzle records.
fn ptx(c: &Chain, h: usize, aux: Vec<Aux>, reveals: Vec<RevealData>) -> SignedTx {
    let prev = &c.block(h as u32).unwrap().txs[0].tx;
    let out = Output { value: prev.outputs[0].value - 1000, policy_version: POLICY_V0, policy_root: open().root() };
    let input = Input { prev_txid: prev.txid(), prev_index: 0, sequence: 0 };
    let tx = Tx { inputs: vec![input], outputs: vec![out], aux, lock_height: 0, fee: 1000 };
    SignedTx { tx, witnesses: vec![Witness::Full(Reveal::new(&open(), 0, vec![]))], reveals }
}

fn perms(n: u16) -> Vec<Vec<u16>> {
    let mut out = vec![];
    let mut rest: Vec<u16> = (1..n).collect();
    fn go(cur: &mut Vec<u16>, rest: &mut Vec<u16>, out: &mut Vec<Vec<u16>>) {
        if rest.is_empty() {
            out.push(cur.clone());
        }
        for i in 0..rest.len() {
            let x = rest.remove(i);
            cur.push(x);
            go(cur, rest, out);
            cur.pop();
            rest.insert(i, x);
        }
    }
    go(&mut vec![0], &mut rest, &mut out);
    out
}

struct Player {
    data: RevealData,
}

impl Player {
    fn new(tag: u8, tour: &[u16]) -> Player {
        Player { data: RevealData { payout_root: [tag; 48], salt: [tag; 32], solution: encode_solution(&normalize(tour)) } }
    }
    fn commit(&self, c: &Chain, r: u32) -> Aux {
        Aux::Commit { round: r, commitment: self.data.commitment(&c.chain_id(), r, &c.puzzle_seed(r).unwrap()) }
    }
}

fn reveal_of(commit: &SignedTx, r: u32) -> Aux {
    Aux::Reveal { round: r, commit_txid: commit.tx.txid(), aux_index: 0 }
}

#[test]
fn full_round() {
    let mut c = Chain::new(P);
    for _ in 0..10 { grow(&mut c, &[]); } // At height 10 the seed blocks up to height 8 exist.
    let inst = Instance::generate(&c.puzzle_seed(1).unwrap(), 8);
    let base = inst.baseline();
    let mut all = perms(8);
    all.sort_by_key(|p| inst.length(p));
    let scores: Vec<u64> = all.iter().map(|p| inst.length(p)).collect();
    let [best, mid, third] = [0, 1, 2].map(|k| {
        let mut distinct = scores.clone();
        distinct.dedup();
        let target = distinct[k];
        assert!(target < base, "expected three scores below the baseline");
        all[scores.iter().position(|&x| x == target).unwrap()].clone()
    });
    let worst = all.last().unwrap().clone();
    assert!(inst.length(&worst) >= base);
    let (alice, bob, carol, dave, erin) =
        (Player::new(1, &best), Player::new(2, &best), Player::new(3, &best), Player::new(4, &mid), Player::new(5, &third));
    let worse = Player::new(6, &worst); // Does not beat the baseline and cannot qualify.

    // Commit at heights 11-12.
    let ca = ptx(&c, 1, vec![alice.commit(&c, 1)], vec![]);
    let cw = ptx(&c, 2, vec![worse.commit(&c, 1)], vec![]);
    grow(&mut c, &[ca.clone(), cw.clone()]); // 11
    let cb = ptx(&c, 3, vec![bob.commit(&c, 1)], vec![]);
    let cc = ptx(&c, 4, vec![carol.commit(&c, 1)], vec![]);
    let cd = ptx(&c, 5, vec![dave.commit(&c, 1)], vec![]);
    let ce = ptx(&c, 6, vec![erin.commit(&c, 1)], vec![]);
    assert_eq!(c.accepts(&[], &ptx(&c, 7, vec![Aux::Commit { round: 2, commitment: [0; 48] }], vec![])), Err(BlockError::Tx(Error::Puzzle)));
    grow(&mut c, &[cb.clone(), cc, cd.clone(), ce.clone()]); // 12
    grow(&mut c, &[]);
    grow(&mut c, &[]); // 14
    // The quiet period rejects both commits and reveals.
    assert_eq!(c.accepts(&[], &ptx(&c, 7, vec![alice.commit(&c, 1)], vec![])), Err(BlockError::Tx(Error::Puzzle)));
    let ra = ptx(&c, 7, vec![reveal_of(&ca, 1)], vec![alice.data.clone()]);
    assert_eq!(c.accepts(&[], &ra), Err(BlockError::Tx(Error::Puzzle)));
    grow(&mut c, &[]);
    grow(&mut c, &[]); // 16
    assert_eq!(c.round_state(1).unwrap().commits.len(), 6);

    // Reveal at heights 17-19.
    let mut stolen = alice.data.clone();
    stolen.payout_root = [9; 48]; // Copy Alice's solution but redirect the payout.
    assert_eq!(c.accepts(&[], &ptx(&c, 8, vec![reveal_of(&ca, 1)], vec![stolen])), Err(BlockError::Tx(Error::Puzzle)));
    let rw = ptx(&c, 8, vec![reveal_of(&cw, 1)], vec![worse.data.clone()]);
    assert_eq!(c.accepts(&[], &rw), Err(BlockError::Tx(Error::Puzzle)));
    // Bob reveals the best score first, but Alice committed earlier and takes the place when she reveals.
    let rb = ptx(&c, 8, vec![reveal_of(&cb, 1)], vec![bob.data.clone()]);
    let rd = ptx(&c, 9, vec![reveal_of(&cd, 1)], vec![dave.data.clone()]);
    grow(&mut c, &[rb, rd]); // 17
    let payouts = |c: &Chain| -> Vec<H48> { c.round_state(1).unwrap().ranking().iter().map(|e| e.payout).collect() };
    assert_eq!(payouts(&c), [[2; 48], [4; 48]]);
    let re = ptx(&c, 10, vec![reveal_of(&ce, 1)], vec![erin.data.clone()]);
    grow(&mut c, &[ra.clone(), re]); // 18
    assert_eq!(c.accepts(&[], &ptx(&c, 11, vec![reveal_of(&ca, 1)], vec![alice.data.clone()])), Err(BlockError::Tx(Error::Puzzle)));
    grow(&mut c, &[]); // 19. Carol never reveals.
    assert_eq!(payouts(&c), [[1; 48], [4; 48], [5; 48]]);

    // Round 1 settles at height 22 from a pool of 10 blocks * 1 RIME. Places 4 and 5 are vacant and never minted.
    grow(&mut c, &[]);
    grow(&mut c, &[]); // 21
    let pool = c.pool(1);
    assert_eq!(pool, 10 * COIN);
    let amounts = prizes(pool, 3);
    assert_eq!(amounts, [4 * COIN, 2 * COIN + COIN / 2, COIN + COIN / 2]);
    let mut b = c.template(open().root(), &[], NOW);
    let paid: Vec<(u64, H48)> = b.txs[0].tx.outputs[1..].iter().map(|o| (o.value, o.policy_root)).collect();
    assert_eq!(paid, [(amounts[0], [1; 48]), (amounts[1], [4; 48]), (amounts[2], [5; 48])]);
    // Reject substituted recipients and underpayments.
    b.txs[0].tx.outputs[1].policy_root = [9; 48];
    (b.header.tx_root, b.header.witness_root) = b.roots();
    assert_eq!(c.connect(b, NOW, None), Err(BlockError::Coinbase));
    let mut b = c.template(open().root(), &[], NOW);
    b.txs[0].tx.outputs.truncate(1);
    (b.header.tx_root, b.header.witness_root) = b.roots();
    assert_eq!(c.connect(b, NOW, None), Err(BlockError::Coinbase));
    let before = (c.round_state(1).cloned(), c.utxo().len());
    grow(&mut c, &[]); // 22
    assert!(c.round_state(1).is_none(), "settled rounds leave active state");
    let total: u64 = c.utxo().values().map(|x| x.prev.output.value).sum();
    assert_eq!(total, 22 * 49 * COIN + 8 * COIN); // Fees return to the miner.

    // Disconnecting the settlement and reveal blocks restores all state.
    c.disconnect();
    assert_eq!((c.round_state(1).cloned(), c.utxo().len()), before);
    for _ in 0..5 { c.disconnect(); }
    assert_eq!(c.tip().height, 16);
    assert_eq!(c.round_state(1).unwrap().entries.len(), 0);
    assert!(c.round_state(1).unwrap().commits.values().all(|x| !x.revealed));

    // On the alternate chain only Dave reveals: he takes first place, and the other 60% is never minted.
    let rd = ptx(&c, 9, vec![reveal_of(&cd, 1)], vec![dave.data.clone()]);
    grow(&mut c, &[rd]);
    for _ in 0..4 { grow(&mut c, &[]); } // 21
    let b = c.template(open().root(), &[], NOW);
    assert_eq!(b.txs[0].tx.outputs[1..].iter().map(|o| o.value).collect::<Vec<_>>(), [4 * COIN]);
    grow(&mut c, &[]); // 22
    rollback_matches_replay(c);
}

/// Disconnecting block by block must reproduce, at every height, the state of a replay from genesis.
fn rollback_matches_replay(mut c: Chain) {
    let mut replay = Chain::new(P);
    let mut digests = vec![replay.state_digest()];
    for b in c.blocks_from(1) {
        replay.connect(b.clone(), NOW, None).unwrap();
        digests.push(replay.state_digest());
    }
    assert_eq!(c.state_digest(), *digests.last().unwrap());
    while c.disconnect().is_some() {
        assert_eq!(c.state_digest(), digests[c.tip().height as usize], "height {}", c.tip().height);
    }
}

#[test]
fn empty_rounds_mint_nothing() {
    let mut c = Chain::new(P);
    for _ in 0..42 { grow(&mut c, &[]); }
    assert!([22, 32, 42].iter().all(|&h| c.block(h).unwrap().txs[0].tx.outputs.len() == 1));
    assert_eq!(c.pool(3), 10 * COIN); // No rollover from empty rounds.
    let total: u64 = c.utxo().values().map(|x| x.prev.output.value).sum();
    assert_eq!(total, 42 * 49 * COIN);
}

#[test]
fn seeds_bind_the_chain_and_round() {
    let c = Chain::new(P);
    let other = Chain::new(Params { name: "other", ..P });
    assert_ne!(c.chain_id(), other.chain_id());
    let ids = [[1; 48], [2; 48]];
    let seed = |cid: &H48, r: u32| rime_core::puzzle::seed(cid, r, &ids);
    assert_ne!(seed(&c.chain_id(), 1), seed(&other.chain_id(), 1));
    assert_ne!(seed(&c.chain_id(), 1), seed(&c.chain_id(), 2));
    assert_eq!(P.puzzle.seed_heights(1), Some(0..=8));
    assert_eq!(rime_chain::puzzle::MAIN.seed_heights(1), Some(145..=160));
    assert_eq!(P.puzzle.settles(22), Some(1));
    assert_eq!(P.puzzle.settles(20), None);
}

#[test]
fn encoding() {
    let inst = Instance::generate(&[7; 48], 1024);
    assert_eq!(inst.points.len(), 1024);
    assert_eq!(inst, Instance::generate(&[7; 48], 1024));
    let tour: Vec<u16> = (0..1024).rev().collect();
    let sol = encode_solution(&normalize(&tour));
    assert_eq!(inst.score(&sol), Ok(inst.length(&tour)));
    // The strip tour is far shorter than visiting points in random order.
    assert!(inst.baseline() * 4 < inst.length(&tour));
    assert_eq!(inst.score(&encode_solution(&tour)), Err(Error::Puzzle)); // Noncanonical encoding.
    let mut dup = normalize(&tour);
    dup[5] = dup[6];
    assert_eq!(inst.score(&encode_solution(&dup)), Err(Error::Puzzle));
    let t = ptx_roundtrip();
    assert_eq!(SignedTx::read(&mut &t.encode()[..], false), Ok(t));
}

fn ptx_roundtrip() -> SignedTx {
    let d = RevealData { payout_root: [1; 48], salt: [2; 32], solution: vec![3; 10] };
    let aux = vec![Aux::Commit { round: 3, commitment: [4; 48] }, Aux::Reveal { round: 3, commit_txid: [5; 48], aux_index: 1 },
        Aux::Other { ty: 77, data: vec![1, 2, 3] }];
    let tx = Tx { inputs: vec![], outputs: vec![], aux, lock_height: 0, fee: 0 };
    SignedTx { tx, witnesses: vec![], reveals: vec![d] }
}

#[test]
fn main_parameters() {
    use rime_chain::puzzle::MAIN;
    use std::time::Instant;
    let t = Instant::now();
    let inst = Instance::generate(&[3; 48], MAIN.n);
    let base = inst.baseline();
    let built = t.elapsed();
    // Strips near the optimal width for this density (about 880) beat the 512-wide baseline.
    let mut order: Vec<u16> = (0..MAIN.n as u16).collect();
    order.sort_by_key(|&i| {
        let (x, y) = inst.points[i as usize];
        (x / 880, if (x / 880).is_multiple_of(2) { y } else { u16::MAX - y })
    });
    let sol = encode_solution(&normalize(&order));
    let t = Instant::now();
    let score = inst.score(&sol).unwrap();
    let scored = t.elapsed();
    assert!(score < base, "{score} >= {base}");
    assert!(built.as_millis() < 500 && scored.as_millis() < 50, "generate {built:?}, score {scored:?}");
}
