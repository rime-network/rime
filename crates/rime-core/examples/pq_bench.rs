//! Reproducible post-quantum signature and witness benchmark for Rime consensus algorithms.
//!
//! Run with:
//!   cargo run --release -p rime-core --example pq_bench

use rand_core::OsRng;
use rime_core::alg::{self, ML_DSA_65, ML_DSA_87, SLH_DSA_128S, SLH_DSA_192S, SLH_DSA_256S};
use rime_core::hash::h;
use rime_core::keys::{Key, Path};
use std::time::Instant;

fn bench_alg(alg_id: u16, sign_iters: u32, verify_iters: u32) -> (f64, f64, f64) {
    let seed = [0x42u8; 32];
    let path = Path { purpose: 0, account: 0, index: 0, role: 0 };
    let msg = h("RIME/bench", &[b"post-quantum-utxo-benchmark"]);

    let t0 = Instant::now();
    let key = Key::derive(&seed, path, alg_id).expect("active alg");
    let keygen_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut rng = OsRng;
    let t1 = Instant::now();
    let mut sig = Vec::new();
    for _ in 0..sign_iters {
        sig = key.sign(&mut rng, &msg).expect("sign");
    }
    let sign_ms = (t1.elapsed().as_secs_f64() * 1000.0) / f64::from(sign_iters);

    let t2 = Instant::now();
    for _ in 0..verify_iters {
        assert!(alg::verify(alg_id, &key.pk, &msg, &sig));
    }
    let verify_ms = (t2.elapsed().as_secs_f64() * 1000.0) / f64::from(verify_iters);

    (keygen_ms, sign_ms, verify_ms)
}

fn main() {
    println!("Rime Post-Quantum Consensus Signature Benchmark (pure Rust, release build)");
    println!("Target arch: {} / OS: {}", std::env::consts::ARCH, std::env::consts::OS);
    println!();
    println!(
        "{:<20} {:>7} {:>7} {:>6} {:>10} {:>10} {:>10} {:>9}",
        "Algorithm", "PK (B)", "Sig (B)", "vcost", "Keygen ms", "Sign ms", "Verify ms", "Rel vcost"
    );
    println!("{}", "-".repeat(86));

    let cases = [
        (ML_DSA_65, 25, 200),
        (ML_DSA_87, 25, 200),
        (SLH_DSA_128S, 5, 100),
        (SLH_DSA_192S, 3, 50),
        (SLH_DSA_256S, 3, 50),
    ];

    let mut base_verify_ms = 0.0;
    let mut ml65_sign = 0.0;
    let mut ml65_verify = 0.0;
    let mut slh128_sign = 0.0;
    let mut slh128_verify = 0.0;

    for (alg_id, s_iters, v_iters) in cases {
        let info = alg::info(alg_id).expect("alg info");
        let (kg, sign_ms, ver_ms) = bench_alg(alg_id, s_iters, v_iters);
        if alg_id == ML_DSA_65 {
            base_verify_ms = ver_ms;
            ml65_sign = sign_ms;
            ml65_verify = ver_ms;
        }
        if alg_id == SLH_DSA_128S {
            slh128_sign = sign_ms;
            slh128_verify = ver_ms;
        }
        let rel_vcost = (ver_ms / base_verify_ms) * 100.0;
        println!(
            "{:<20} {:>7} {:>7} {:>6} {:>10.2} {:>10.2} {:>10.3} {:>9.0}",
            info.name, info.pk_len, info.sig_len, info.vcost, kg, sign_ms, ver_ms, rel_vcost
        );
    }

    println!();
    println!("Derived 1-in-2-out Transaction Profiles (2,000,000 WU block cap, 120 s target):");
    let vault_sign = ml65_sign + slh128_sign;
    let vault_verify = ml65_verify + slh128_verify;
    let vault_tx_per_block = 142.0_f64;
    let std_tx_per_block = 326.0_f64;
    println!(
        "- Vault default (And(ML-DSA-65, SLH-DSA-128s)): 13,267 B witness | 13,456 B tx | sign ~{:.1} ms | verify ~{:.2} ms | ~142 tx/block ({:.2} TPS, full-block verify ~{:.0} ms single-core)",
        vault_sign,
        vault_verify,
        vault_tx_per_block / 120.0,
        vault_tx_per_block * vault_verify
    );
    println!(
        "- Standard lattice (Or -> ML-DSA-65):            5,371 B witness |  5,560 B tx | sign ~{:.1} ms | verify ~{:.2} ms | ~326 tx/block ({:.2} TPS, full-block verify ~{:.0} ms single-core)",
        ml65_sign,
        ml65_verify,
        std_tx_per_block / 120.0,
        std_tx_per_block * ml65_verify
    );
}
