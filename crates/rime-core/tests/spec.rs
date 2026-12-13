//! Checks the values and rules in `docs/whitepaper.md`.
use rime_core::alg::*;
use rime_core::hash::{H48, sha3_384};
use rime_core::keys::{Account, Key, Path};
use rime_core::policy::{Expr, Policy, leaf_hash};
use rime_core::tx::*;
use rime_core::witness::{Reveal, Witness};
use rime_core::{Error, address};
use rand_core::{OsRng, RngCore};

const SEED: [u8; 32] = [7; 32];
const CID: H48 = [0x11; 48];

fn and(a: Expr, b: Expr) -> Expr { Expr::And(Box::new(a), Box::new(b)) }
fn or(a: Expr, b: Expr) -> Expr { Expr::Or(Box::new(a), Box::new(b)) }
fn key(i: u32, alg: u16) -> Key { Key::derive(&SEED, Path { purpose: 9, account: 0, index: i, role: 0 }, alg).unwrap() }
fn one(e: Expr) -> Policy { Policy::new(vec![e]).unwrap() }

/// Builds a transaction with `n` inputs sharing one policy and `outs` outputs.
fn tx(p: &Policy, n: usize, outs: usize) -> (Tx, Vec<Prevout>) {
    let output = Output { value: 1000, policy_version: POLICY_V0, policy_root: p.root() };
    let inputs = (0..n).map(|i| Input { prev_txid: [1; 48], prev_index: i as u32, sequence: 0 }).collect();
    let outputs = (0..outs).map(|_| Output { value: (1000 * n as u64 - 10 * outs as u64) / outs as u64, ..output }).collect::<Vec<_>>();
    let fee = 1000 * n as u64 - outputs.iter().map(|o| o.value).sum::<u64>();
    (Tx { inputs, outputs, aux: vec![], lock_height: 0, fee }, vec![Prevout { output, height: 100 }; n])
}

fn witness(p: &Policy, leaf: usize, t: &(Tx, Vec<Prevout>), pre: Vec<Vec<u8>>, keys: &[&Key]) -> Witness {
    let m = t.0.sighash(&CID, &t.1, &leaf_hash(&p.leaves()[leaf].encode()));
    let mut items = pre;
    for k in keys { items.extend([k.pk.clone(), k.sign(&mut OsRng, &m).unwrap()]); }
    Witness::Full(Reveal::new(p, leaf, items))
}

#[test]
fn templates_match_whitepaper_and_survive_sunset() {
    let s = Account::derive(&SEED, 0, false);
    let v = Account::derive(&SEED, 0, true);
    for (a, leaf, keys, size, weight, sunset_ok) in [
        (&s, 0, vec![&s.ml], 5371, 6127, false),
        (&s, 1, vec![&s.slh], 7998, 8754, true),
        (&v, 0, vec![&v.ml, &v.slh], 13267, 14023, true),
    ] {
        let t = tx(&a.policy, 1, 2);
        let w = [witness(&a.policy, leaf, &t, vec![], &keys)];
        assert_eq!(w[0].encode().len(), size);
        assert_eq!(a.policy.analyze(&[]).leaves[leaf].max_witness, size);
        assert_eq!(a.policy.analyze(LATTICE).leaves[leaf].spendable, sunset_ok);
        assert_eq!(t.0.weight(&w), weight);
        assert_eq!(t.0.verify(&CID, &t.1, &w, 200, &[]), Ok(()));
        assert_eq!(t.0.verify(&CID, &t.1, &w, 200, LATTICE), if sunset_ok { Ok(()) } else { Err(Error::Sunset) });
        assert_eq!(Witness::read(&mut &w[0].encode()[..]), Ok(w[0].clone()));
        // Any transaction change invalidates the signature.
        let mut bad = t.0.clone();
        bad.outputs[0].policy_root[0] ^= 1;
        assert_eq!(bad.verify(&CID, &t.1, &w, 200, &[]), Err(Error::Signature));
    }
    assert!(s.policy.analyze(&[]).survives_lattice_break);
    assert_eq!(v.policy.analyze(&[]).leaves[0].max_vcost, 1100);
    // The vault freezes when both algorithms sunset.
    assert!(!v.policy.analyze(&[ML_DSA_65, SLH_DSA_128S]).leaves[0].spendable);
    // The vault still requires a valid signature from the sunset algorithm.
    let t = tx(&v.policy, 1, 1);
    let Witness::Full(mut r) = witness(&v.policy, 0, &t, vec![], &[&v.ml, &v.slh]) else { unreachable!() };
    r.items[1][0] ^= 1;
    assert_eq!(t.0.verify(&CID, &t.1, &[Witness::Full(r)], 200, LATTICE), Err(Error::Signature));
}

#[test]
fn two_of_three() {
    let k: Vec<Key> = (0..3).map(|i| key(i, ML_DSA_65)).collect();
    let p = one(Expr::Thresh(2, k.iter().map(Key::expr).collect()));
    let t = tx(&p, 1, 2);
    let w = witness(&p, 0, &t, vec![vec![0b101, 0]], &[&k[0], &k[2]]);
    assert_eq!((w.encode().len(), p.analyze(&[]).leaves[0].max_witness), (10697, 10697));
    assert_eq!(t.0.verify(&CID, &t.1, &[w], 200, &[]), Ok(()));
    for map in [vec![0b001, 0], vec![0b111, 0], vec![0b1001, 0], vec![0b101]] {
        let w = witness(&p, 0, &t, vec![map], &[&k[0], &k[2]]);
        assert_eq!(t.0.verify(&CID, &t.1, &[w], 200, &[]), Err(Error::Items));
    }
    let pair = |a: usize, b: usize| and(k[a].expr(), k[b].expr());
    let split = Policy::new(vec![pair(0, 1), pair(0, 2), pair(1, 2)]).unwrap();
    assert_eq!(split.analyze(&[]).leaves[2].max_witness, 10736);
    assert!(!split.analyze(&[]).survives_lattice_break);
    let t = tx(&split, 1, 1);
    let w = witness(&split, 2, &t, vec![], &[&k[1], &k[2]]);
    assert_eq!(t.0.verify(&CID, &t.1, &[w], 200, &[]), Ok(()));
    // Thresh(2, [ML, ML, SLH]) remains spendable after the lattice sunset.
    let mixed = one(Expr::Thresh(2, vec![k[0].expr(), k[1].expr(), Expr::Sig(SLH_DSA_128S, [0; 48])]));
    assert!(mixed.analyze(LATTICE).leaves[0].spendable);
}

#[test]
fn same_as_merges_cheaply_and_rechecks_older() {
    let k = key(0, ML_DSA_65);
    let p = Policy::new(vec![k.expr(), and(k.expr(), Expr::Older(50))]).unwrap();
    let t = tx(&p, 100, 1);
    let mut w = vec![witness(&p, 0, &t, vec![], &[&k])];
    w.resize(100, Witness::SameAs(0));
    assert_eq!(t.0.weight(&w), 28372);
    assert_eq!(t.0.verify(&CID, &t.1, &w, 200, &[]), Ok(()));
    for bad in [1, 2, 200] {
        let mut w = w.clone();
        w[1] = Witness::SameAs(bad);
        assert_eq!(t.0.verify(&CID, &t.1, &w, 200, &[]), Err(Error::SameAs));
    }
    // The second input is too young. Reusing a signature still requires a separate timelock check.
    let mut t = tx(&p, 2, 1);
    t.1[1].height = 160;
    let w = [witness(&p, 1, &t, vec![], &[&k]), Witness::SameAs(0)];
    assert_eq!(t.0.verify(&CID, &t.1, &w, 200, &[]), Err(Error::TimeLock));
    assert_eq!(t.0.verify(&CID, &t.1, &w, 210, &[]), Ok(()));
    // Witnesses cannot be shared across policies.
    t.1[1].output.policy_root = one(Expr::After(0)).root();
    let w = [witness(&p, 0, &t, vec![], &[&k]), Witness::SameAs(0)];
    assert_eq!(t.0.verify(&CID, &t.1, &w, 300, &[]), Err(Error::SameAs));
}

#[test]
fn locks_branches_and_strict_items() {
    let k = key(0, ML_DSA_65);
    let x = vec![5u8; 32];
    let p = one(or(and(k.expr(), Expr::HashLock(sha3_384(&x))), and(k.expr(), Expr::After(500))));
    let t = tx(&p, 1, 1);
    let m = t.0.sighash(&CID, &t.1, &leaf_hash(&p.leaves()[0].encode()));
    let (pk, sig) = (k.pk.clone(), k.sign(&mut OsRng, &m).unwrap());
    let run = |items: Vec<Vec<u8>>, height| t.0.verify(&CID, &t.1, &[Witness::Full(Reveal::new(&p, 0, items))], height, &[]);
    assert_eq!(run(vec![vec![0], pk.clone(), sig.clone(), x.clone()], 200), Ok(()));
    assert_eq!(run(vec![vec![0], pk.clone(), sig.clone(), vec![6; 32]], 200), Err(Error::Preimage));
    assert_eq!(run(vec![vec![1], pk.clone(), sig.clone()], 499), Err(Error::TimeLock));
    assert_eq!(run(vec![vec![1], pk.clone(), sig.clone()], 500), Ok(()));
    assert_eq!(run(vec![vec![2], pk.clone(), sig.clone()], 500), Err(Error::Items));
    assert_eq!(run(vec![vec![1], pk.clone(), sig.clone(), vec![]], 500), Err(Error::Items));
    assert_eq!(run(vec![vec![1], pk.clone()], 500), Err(Error::Items));
    assert_eq!(run(vec![vec![1], key(1, ML_DSA_65).pk, sig], 500), Err(Error::PublicKey));
}

#[test]
fn transaction_rules() {
    let p = one(Expr::After(0));
    let w = |n| vec![Witness::Full(Reveal::new(&p, 0, vec![])); n];
    let t = tx(&p, 2, 1);
    assert_eq!(t.0.verify(&CID, &t.1, &w(2), 200, &[]), Ok(()));
    let check = |f: &dyn Fn(&mut Tx), e| {
        let mut x = t.0.clone();
        f(&mut x);
        assert_eq!(x.verify(&CID, &t.1, &w(2), 200, &[]), Err(e));
    };
    check(&|x| x.fee += 1, Error::Amount);
    check(&|x| x.outputs[0].value = u64::MAX, Error::Amount);
    check(&|x| x.inputs[1] = x.inputs[0], Error::DuplicateInput);
    check(&|x| x.lock_height = 201, Error::TimeLock);
    // The commitment excludes this leaf.
    let other = one(Expr::After(1));
    let bad = vec![Witness::Full(Reveal::new(&other, 0, vec![])); 2];
    assert_eq!(t.0.verify(&CID, &t.1, &bad, 200, &[]), Err(Error::MerkleProof));
    // Consensus accepts unknown algorithms for soft forks, but the analyzer must flag them.
    let hook = one(Expr::Sig(0x7777, [0; 48]));
    let t = tx(&hook, 1, 1);
    assert_eq!(t.0.verify(&CID, &t.1, &[Witness::Full(Reveal::new(&hook, 0, vec![]))], 200, &[]), Ok(()));
    assert!(hook.analyze(&[]).leaves[0].unknown_alg);
}

#[test]
fn decoding_is_canonical() {
    let mut deep = Expr::After(1);
    for _ in 0..7 { deep = and(deep, Expr::Older(2)); }
    assert!(Policy::new(vec![deep.clone()]).is_ok());
    assert!(Policy::new(vec![and(deep, Expr::After(0))]).is_err());
    assert!(Policy::new(vec![Expr::Thresh(3, vec![Expr::After(1); 2])]).is_err());
    assert!(Policy::new(vec![Expr::Thresh(1, vec![Expr::After(1)])]).is_err());
    assert!(Policy::new(vec![]).is_err());
    // Arbitrary bytes must never panic. Accepted encodings must round-trip byte for byte.
    let (mut buf, mut ok) = ([0u8; 64], 0);
    for _ in 0..200_000 {
        OsRng.fill_bytes(&mut buf);
        for b in &mut buf[..12] { *b %= 8; }
        for n in [5, 11, 17, 64] {
            if let Ok(e) = Expr::decode(&buf[..n]) { ok += 1; assert_eq!(e.encode(), &buf[..n]); }
        }
        let mut r = &buf[..];
        if let Ok(w) = Witness::read(&mut r) { assert_eq!(w.encode(), &buf[..64 - r.len()]); }
    }
    assert!(ok > 1000);
}

#[test]
fn every_algorithm_signs() {
    for alg in [ML_DSA_65, ML_DSA_87, SLH_DSA_128S, SLH_DSA_192S, SLH_DSA_256S] {
        let (k, a, m): (_, _, H48) = (key(0, alg), info(alg).unwrap(), [3; 48]);
        let sig = k.sign(&mut OsRng, &m).unwrap();
        assert_eq!((k.pk.len(), sig.len()), (a.pk_len, a.sig_len));
        assert!(verify(alg, &k.pk, &m, &sig) && !verify(alg, &k.pk, &[4; 48], &sig) && !verify(alg, &k.pk, &m, &sig[1..]));
    }
}

#[test]
fn address_round_trip_and_typos() {
    let root: H48 = core::array::from_fn(|i| i as u8 * 5);
    let s = address::encode("rime", 0, &root);
    assert_eq!(s.len(), 89);
    assert_eq!(address::decode("rime", &s), Some((0, root)));
    assert_eq!(address::decode("rime", &s.to_uppercase()), Some((0, root)));
    for i in 5..89 {
        let mut b = s.clone().into_bytes();
        b[i] = if b[i] == b'q' { b'p' } else { b'q' };
        assert_eq!(address::decode("rime", std::str::from_utf8(&b).unwrap()), None);
    }
    println!("{s}\n{}", address::encode("rime", 0, &Account::derive(&SEED, 0, false).policy.root()));
}

#[test]
fn messages_need_a_trusted_signature() {
    use rime_core::witness::Context;
    let x = [9u8; 32];
    let p = Policy::new(vec![Expr::HashLock(sha3_384(&x)), Expr::After(0)]).unwrap();
    let digest = |lh: &H48| sha3_384(lh);
    for (leaf, items) in [(0, vec![x.to_vec()]), (1, vec![])] {
        let r = Reveal::new(&p, leaf, items);
        let ctx = Context { height: 0, prev_height: 0, sunset: &[] };
        assert_eq!(r.check(&p.root(), digest, &ctx, true), Ok(0));
        assert_eq!(r.authenticate(&p.root(), digest, &ctx), Err(Error::Signature));
    }
}
