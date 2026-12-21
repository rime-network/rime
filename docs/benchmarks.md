# Post-Quantum Consensus Signature Benchmarks

This document records reproducible, release-mode measurements of all five active signature algorithms in `rime-core` (pure Rust `fips204 =0.5.0` and `fips205 =0.5.0`, `#![forbid(unsafe_code)]`).

## How to Reproduce

```bash
cargo run --release -p rime-core --example pq_bench
```

## Reference Measurements (`aarch64` / macOS, single core)

| Algorithm | Public Key (B) | Signature (B) | T0 `vcost` | Keygen (ms) | Sign (ms) | Verify (ms) | Measured Relative `vcost` |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ML-DSA-65` | 1,952 | 3,309 | 100 | 0.53 | 0.50 | 0.128 | 100 |
| `ML-DSA-87` | 2,592 | 4,627 | 160 | 0.36 | 0.71 | 0.233 | 182 |
| `SLH-DSA-SHAKE-128s` | 32 | 7,856 | 1,000 | 154.53 | 2,001.50 | 1.911 | 1,489 |
| `SLH-DSA-SHAKE-192s` | 48 | 16,224 | 1,300 | 447.47 | 3,771.73 | 1.955 | 1,524 |
| `SLH-DSA-SHAKE-256s` | 64 | 29,792 | 2,000 | 403.87 | 2,909.75 | 5.963 | 4,646 |

## Block-Space and Verification Profiles (`2,000,000 WU` cap, `120 s` target)

For a canonical 1-input, 2-output UTXO transaction (base weight `4x`, witness weight `1x`, fixed 57-byte outputs, zero varints):

| Address Template | Witness (B) | Total Tx (B) | Local Sign | Single-Core Verify | Max Tx / Block | Sustained TPS | Full-Block Verify (1 core) |
|---|---:|---:|---:|---:|---:|---:|---:|
| **Vault (default)**: `And(ML-DSA-65, SLH-DSA-128s)` | 13,267 | 13,456 | ~2.00 s | ~2.04 ms | ~142 | 1.18 | ~290 ms |
| **Standard (opt-in)**: `Or -> ML-DSA-65` | 5,371 | 5,560 | ~0.50 ms | ~0.13 ms | ~326 | 2.72 | ~42 ms |

## Key Engineering Takeaways

1. **Block space, not verification CPU, is the binding constraint.** Even if every transaction in a full 2,000,000 WU block uses dual post-quantum Vault signatures (`13,267 B` witness), verifying all 142 transactions takes roughly `290 ms` on a single core against a `120 s` target block interval.
2. **Trading local signing time for permanent chain bytes is worth it.** Selecting `SLH-DSA-SHAKE-128s` (`7,856 B`, `~2.0 s` local signing) over `128f` (`17,088 B`) saves `9,232 B` per input forever on disk and across P2P gossip, at the cost of a one-time 2-second wait in the sender's wallet.
3. **Why x86/ARM `vcost` calibration is a mainnet gate.** On `aarch64`, `SLH-DSA-SHAKE-256s` verifies `46.5x` slower than `ML-DSA-65`, compared to the preliminary T0 `vcost` ratio of `20x` (`2000` vs `100`). Before mainnet freeze, `vcost` weights will be recalibrated across both x86-64 and ARM64 reference hardware.
