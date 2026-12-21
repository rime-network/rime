# Protocol Comparison: Rime vs. Major L1 & Post-Quantum Chains

This table compares Rime (`testnet-t0r1`) against established Proof-of-Work, privacy, smart-contract, and post-quantum Layer-1 blockchains across cryptography, transport security, mining distribution, and explicit engineering trade-offs.

All figures reflect deployed production or active testnet consensus behavior as of late 2026 rather than unshipped roadmaps.

## Side-by-Side Architecture Matrix

| Dimension | **Rime Network** (`testnet-t0r1`) | **Bitcoin** | **Monero** | **Kaspa** | **QRL** (Mainnet) | **Ethereum** |
|---|---|---|---|---|---|---|
| **Spend Signatures** | **Dual PQ default**: `And(ML-DSA-65, SLH-DSA-SHAKE-128s)` (stateless NIST FIPS 204 + 205); opt-in `Or` | `ECDSA` / `Schnorr` (`secp256k1`, classical) | `CLSAG` (`Ed25519` ring sigs, classical) | `Schnorr` / `ECDSA` (`secp256k1`, classical) | `XMSS` (stateful hash-based Merkle trees) | `ECDSA` (`secp256k1`) + `BLS12-381` (classical) |
| **PQ Live at Genesis?** | **Yes** (lattice + hash-based dual requirement) | No (soft-fork research / BIP-360 discussions) | No | No (PQ research on roadmap) | **Yes** (single-family stateful hash-based) | No (multi-year AA + consensus roadmap) |
| **Single-Family Failure Resistance** | **Yes** (breaking lattices alone cannot spend Vault UTXOs) | N/A (single ECC assumption) | N/A (single ECC assumption) | N/A (single ECC assumption) | Relies on hash security only (no lattice layer) | N/A (ECC + pairing assumptions) |
| **Typical Witness / Sig Size** | `13,267 B` (Vault dual) / `5,371 B` (Standard ML-DSA-65) | `64–72 B` | `~1.5–2.5 KB` (ring + Bulletproofs+) | `64 B` | `~2.5 KB` (XMSS tree height dependent) | `65 B` |
| **P2P Transport Encryption** | **Hybrid `X25519 + ML-KEM-768`** + `ChaCha20-Poly1305` | `BIP-324 v2` (`secp256k1`, classical) | Plaintext (optional Tor / I2P) | Classical | Classical TLS | `RLPx` / `libp2p` (`secp256k1` / Noise) |
| **Consensus & Mining** | `98% RandomX v1` CPU PoW + `2% F0 TSP Puzzle` (`0%` fork weight) | `SHA-256d` PoW (ASIC) | `RandomX` PoW (CPU) | `kHeavyHash` BlockDAG PoW (ASIC) | `RandomX` PoW (migrating to PoS in Zond) | Proof of Stake |
| **Genesis / Launch** | **Fair launch** (`0` premine, `261/268` zero genesis bytes, `21M` cap) | **Fair launch** (`0` premine, `21M` cap) | **Fair launch** (`0` premine, tail emission) | **Fair launch** (`0` premine, `28.7B` cap) | ICO / premine at genesis | Crowdsale / premine (`72M ETH` at genesis) |
| **State / Script Model** | Minimal UTXO, 48 B Merkle policy roots, **zero varints**, fixed 57 B outputs | UTXO + Bitcoin Script | UTXO + RingCT privacy | UTXO BlockDAG | Account model | Account model + EVM |
| **Language & Safety** | Pure Rust (`edition 2024`, `#![forbid(unsafe_code)]` in `rime-core`) | C++ | C++ | Rust (`rusty-kaspa`) | Python / Go (`Zond`) | Multi-client (Go, Rust, etc.) |

## Honest Engineering Trade-Offs (Where Rime Gives Ground)

Every consensus design pays a price. Rime explicitly accepts four constraints in exchange for conservative, stateless, dual-family post-quantum security:

1. **Throughput ceiling (`1.18–2.72 TPS`):** Requiring `13,267 B` dual post-quantum witnesses inside a `2,000,000 WU` block cap (`120 s` target interval) limits sustained Vault throughput to ~142 tx/block (`1.18 TPS`), or ~326 tx/block (`2.72 TPS`) for opt-in Standard ML-DSA-65 addresses. Classical chains like Bitcoin and Kaspa fit orders of magnitude more transactions per megabyte.
2. **Local Vault signing latency (`~2.0 s`):** Selecting `SLH-DSA-SHAKE-128s` (`7,856 B`) over `128f` (`17,088 B`) saves `9.2 KB` per input on chain forever, at the cost of ~2.0 seconds of local wallet signing time on ARM64 (see [`docs/benchmarks.md`](benchmarks.md)).
3. **No on-chain privacy or general smart contracts:** Unlike Monero, Rime transactions are transparent UTXOs (using hybrid ML-KEM-768 encryption at the P2P network layer only). Unlike Ethereum, Rime has no Turing-complete VM, only static Merkle spending policies (`Sig`, `And`, `Or`, `After`, `Hash`).
4. **Maturity and audit status:** Bitcoin, Monero, Kaspa, QRL, and Ethereum have years of mainnet battle-testing and deep liquidity. Rime is an experimental public testnet (`testnet-t0r1`) gated on an external security audit (M7) and x86/ARM `vcost` calibration before mainnet.

## Why Not Just Use One Post-Quantum Scheme?

- **Why not stateful hash-based signatures (`XMSS` / `LMS`)?** Stateful schemes produce smaller signatures (~2.5 KB), but reusing a leaf index after a wallet backup restore or multi-device sync permanently compromises the private key. Rime uses stateless NIST `SLH-DSA-SHAKE-128s` (FIPS 205) so standard 24-word seed backups remain safe to restore anywhere.
- **Why not lattice-only (`ML-DSA-65` alone)?** Lattice cryptography is fast (`0.50 ms` sign, `0.13 ms` verify) and smaller (`3,309 B`), but younger than hash-based security assumptions. Rime's default Vault policy requires `And(ML-DSA-65, SLH-DSA-SHAKE-128s)` so an unexpected break in lattice math still cannot spend funds.
