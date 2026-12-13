//! M2 benchmarks for signatures, hashing, RandomX, and F0 puzzles (Manhattan TSP).
//!   rime-bench crypto | randomx | gen <n> <seed> | score <n> <seed> <tour-file>
use sha3::digest::{ExtendableOutput, Update, XofReader};
use sha3::{CShake256, CShake256Core};
use std::{collections::HashSet, hint::black_box, time::Instant};

/// Returns the median time in milliseconds over at least 5 runs spanning at least `secs` seconds.
fn median_ms(secs: f64, mut f: impl FnMut()) -> f64 {
    let (start, mut v) = (Instant::now(), vec![]);
    while v.len() < 5 || start.elapsed().as_secs_f64() < secs {
        let t = Instant::now();
        f();
        v.push(t.elapsed().as_secs_f64() * 1e3);
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn xof(tag: &str, m: &[u8]) -> impl XofReader + use<> {
    let mut h = CShake256::from_core(CShake256Core::new(tag.as_bytes()));
    h.update(m);
    h.finalize_xof()
}

const MSG: [u8; 48] = [7; 48];
const CTX: &[u8] = b"RIME/tx/v1";

macro_rules! mldsa {
    ($($m:ident),*) => {$({
        use fips204::{$m as a, traits::{KeyGen, SerDes, Signer, Verifier}};
        let kg = median_ms(1.0, || { black_box(a::KG::keygen_from_seed(&[1; 32])); });
        let (pk, sk) = a::KG::keygen_from_seed(&[1; 32]);
        let pkb = pk.clone().into_bytes();
        let sign = median_ms(2.0, || { black_box(sk.try_sign(&MSG, CTX).unwrap()); });
        let sig = sk.try_sign(&MSG, CTX).unwrap();
        // Include public key decoding because nodes decode the key on every verification.
        let ver = median_ms(2.0, || assert!(a::PublicKey::try_from_bytes(black_box(pkb)).unwrap().verify(&MSG, &sig, CTX)));
        println!("{:<22} pk {:>5} sig {:>6}  keygen {kg:>9.3} ms  sign {sign:>9.3} ms  verify {ver:>7.3} ms", stringify!($m), pkb.len(), sig.len());
    })*};
}
macro_rules! slhdsa {
    ($($m:ident $n:literal),*) => {$({
        use fips205::{$m as a, traits::{KeyGen, SerDes, Signer, Verifier}};
        let kg = median_ms(1.0, || { black_box(a::KG::keygen_from_seed(&[1; $n], &[2; $n], &[3; $n])); });
        let (pk, sk) = a::KG::keygen_from_seed(&[1; $n], &[2; $n], &[3; $n]);
        let pkb = pk.into_bytes();
        let sign = median_ms(3.0, || { black_box(sk.try_sign(&MSG, CTX, true).unwrap()); });
        let sig = sk.try_sign(&MSG, CTX, true).unwrap();
        let ver = median_ms(2.0, || assert!(a::PublicKey::try_from_bytes(black_box(&pkb).clone()).unwrap().verify(&MSG, &sig, CTX)));
        println!("{:<22} pk {:>5} sig {:>6}  keygen {kg:>9.3} ms  sign {sign:>9.3} ms  verify {ver:>7.3} ms", stringify!($m), pkb.len(), sig.len());
    })*};
}

fn crypto() {
    mldsa!(ml_dsa_44, ml_dsa_65, ml_dsa_87);
    slhdsa!(slh_dsa_shake_128s 16, slh_dsa_shake_192s 24, slh_dsa_shake_256s 32, slh_dsa_sha2_128s 16);
    let buf = vec![1u8; 64 << 20];
    let ms = median_ms(1.0, || { let mut o = [0; 48]; xof("RIME/tx", black_box(&buf)).read(&mut o); black_box(o); });
    println!("cSHAKE256 throughput   {:.0} MB/s", buf.len() as f64 / 1e3 / ms);
}

struct Shared(randomx_rs::RandomXDataset);
// SAFETY: The dataset is read-only after initialization and the handle uses `Arc`.
unsafe impl Send for Shared {}

fn randomx() {
    use randomx_rs::*;
    let rec = RandomXFlag::get_recommended_flags();
    println!("recommended flags {rec:?}");
    let t = Instant::now();
    let cache = RandomXCache::new(rec, b"test key 000").unwrap();
    println!("cache init (256 MiB)   {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let light = RandomXVM::new(rec, Some(cache.clone()), None).unwrap();
    let h: String = light.calculate_hash(b"This is a test").unwrap().iter().map(|b| format!("{b:02x}")).collect();
    println!("hash                   {h}\nmatches v1 test vector {}", h == "639183aae1bf4c9a35884cb46b09cad9175f04efd7684e7262a0ac1c2f0b4e3f");
    let header = [9u8; 268];
    println!("light verify, JIT      {:.2} ms", median_ms(5.0, || { black_box(light.calculate_hash(&header).unwrap()); }));
    let soft = RandomXCache::new(RandomXFlag::FLAG_DEFAULT, b"test key 000").unwrap();
    let vm = RandomXVM::new(RandomXFlag::FLAG_DEFAULT, Some(soft), None).unwrap();
    println!("light verify, no JIT/AES {:.2} ms", median_ms(5.0, || { black_box(vm.calculate_hash(&header).unwrap()); }));
    let t = Instant::now();
    let ds = RandomXDataset::new(rec, cache, 0).unwrap();
    println!("dataset init, 1 thread {:.0} s", t.elapsed().as_secs_f64());
    // Two 10-thread runs fault in the dataset pages. Repeat the first case at the end to check stability.
    for threads in [10u64, 10, 10, 8, 4, 1, 4, 10] {
        let hs: Vec<_> = (0..threads).map(|i| {
            let d = Shared(ds.clone());
            std::thread::spawn(move || {
                let d = d;
                let vm = RandomXVM::new(rec | RandomXFlag::FLAG_FULL_MEM, None, Some(d.0.clone())).unwrap();
                let (t, mut n, mut hd) = (Instant::now(), 0u64, [0u8; 268]);
                hd[0] = i as u8;
                while t.elapsed().as_secs() < 10 {
                    hd[8..16].copy_from_slice(&n.to_le_bytes());
                    black_box(vm.calculate_hash(&hd).unwrap());
                    n += 1;
                }
                n as f64 / t.elapsed().as_secs_f64()
            })
        }).collect();
        let rate: f64 = hs.into_iter().map(|h| h.join().unwrap()).sum();
        println!("fast mining {threads:>2} threads {rate:.0} H/s");
    }
}

fn points(n: usize, seed: u64) -> Vec<(u16, u16)> {
    let mut r = xof("RIME/puzzle/seed", &seed.to_le_bytes());
    let (mut seen, mut v, mut b) = (HashSet::new(), vec![], [0u8; 4]);
    while v.len() < n {
        r.read(&mut b);
        let p = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
        if seen.insert(p) { v.push(p); }
    }
    v
}

/// Returns `None` for an invalid permutation.
fn score(p: &[(u16, u16)], tour: &[u16]) -> Option<u64> {
    let mut seen = vec![false; p.len()];
    if tour.len() != p.len() || tour.iter().any(|&i| seen.get_mut(i as usize).is_none_or(|s| std::mem::replace(s, true))) {
        return None;
    }
    let d = |a: u16, b: u16| { let (a, b) = (p[a as usize], p[b as usize]); (a.0.abs_diff(b.0) as u64) + a.1.abs_diff(b.1) as u64 };
    Some(tour.iter().zip(tour.iter().cycle().skip(1)).map(|(&a, &b)| d(a, b)).sum())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = || points(a[1].parse().unwrap(), a[2].parse().unwrap());
    match a.first().map(String::as_str) {
        Some("crypto") => crypto(),
        Some("randomx") => randomx(),
        Some("gen") => {
            let p = inst();
            println!("TYPE : TSP\nDIMENSION : {}\nEDGE_WEIGHT_TYPE : MAN_2D\nNODE_COORD_SECTION", p.len());
            for (i, (x, y)) in p.iter().enumerate() { println!("{} {x} {y}", i + 1); }
            println!("EOF");
        }
        Some("score") => {
            let p = inst();
            let tour: Vec<u16> = std::fs::read_to_string(&a[3]).unwrap().lines().map(|l| l.parse().unwrap()).collect();
            let us = median_ms(0.2, || { black_box(score(&p, black_box(&tour))); }) * 1e3;
            println!("score {:?}  ({us:.1} us)", score(&p, &tour));
        }
        _ => eprintln!("usage: rime-bench crypto | randomx | gen <n> <seed> | score <n> <seed> <tour-file>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whitepaper_example() {
        let p = [(0, 0), (2, 5), (6, 1), (5, 5), (1, 3), (4, 0)];
        assert_eq!(score(&p, &[0, 1, 2, 3, 4, 5]), Some(36));
        assert_eq!(score(&p, &[0, 4, 1, 3, 2, 5]), Some(22));
        assert_eq!(score(&p, &[0, 2, 5, 3, 1, 4]), Some(26));
        assert_eq!(score(&p, &[0, 0, 5, 3, 1, 4]), None);
        assert_eq!(score(&p, &[0, 9, 5, 3, 1, 4]), None);
    }
}
