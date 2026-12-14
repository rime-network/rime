# Rime — A proof-of-work ledger with dual post-quantum signatures

**Technical whitepaper · Draft v0.4 · 2026-12-09**

> **Status.** Design draft. The Rust implementation runs the T0 public testnet (`testnet-t0r1`) with both mining tracks; it awaits an independent audit. Features planned for later releases are marked in §13, and RFC 0002 specifies the T1 consensus changes. Desktop timings were measured on one M4 laptop (see 5.5 and 8.2, code in `bench/`). Timings marked “benchmark pending” are order-of-magnitude estimates.

---

## Contents

0. Abstract
1. At a glance
2. Background and design goals
3. Threat model and three scenarios
4. Hashing and domain separation
5. Signature schemes
6. Policy language specification
7. Transactions and blocks
8. Dual-track mining
9. Lowering barriers to participation
10. Network layer
11. Machine-readable conventions
12. Cryptographic agility and upgrades
13. Rust implementation roadmap
14. Open questions
15. Appendix A — Parameters
16. Appendix B — Calculation details
17. References

---

## 0. Abstract

A ledger can outlive a signature scheme. An output created today may be spent decades from now, and confidence in the scheme that locks it may change in between. Rime is a proof-of-work UTXO chain, implemented in Rust, built so that **no single hardness assumption can take the coins with it: users must be able to move between assumptions without losing funds.**

Five ideas underpin the design.

1. **Declarative spending policies with hash commitments.** An output stores only a 48-byte policy root to represent the policy. A small, loop-free language of total functions describes the policy. A Merkle tree commits to the leaves, and a spend reveals only the leaf it uses. The default Vault address requires both ML-DSA-65 and SLH-DSA-128s. Forgery requires breaking both assumptions. Standard is opt-in and accepts either signature, offering fast lattice spends and a hash-based emergency branch.
2. **Explicit sunset rules.** Once a signature algorithm is deemed insecure, a soft fork marks it as sunset. Its signatures must still be valid but **can no longer authorize a spend on their own**. This disables the branch in an `Or` template and leaves the security of an `And` template dependent on the remaining algorithm. Funds remain unfrozen wherever the holder can still sign with a trusted algorithm.
3. **Dual-track PoW.** The hashpower track (98% of the subsidy) uses standard RandomX v1 for security and fork choice. The puzzle track (2%) runs an on-chain optimization contest every 180 blocks with commit–reveal and deterministic O(n) scoring. It has no role in fork choice.
4. **Accessible participation first.** We cap block weight at 2 MWU. Planned features include UTXO snapshot commitments for faster sync (T1+), FlyClient-style proofs for light wallets and a share chain for small miners. An ordinary laptop is the baseline device. Phones serve only as wallets and do not mine or compete.
5. **Machine readability.** Fixed-width little-endian integers, no varints, a unique encoding, fixed 57-byte outputs and explicit transaction fees. Static analysis determines spendability, witness size bounds and verification cost without executing a policy. There are no AI-specific features.

The principal cost is block space: post-quantum signatures are large. A 1-in-2-out Vault transaction is about 13.5 KB, allowing about **1.18 TPS**. The Standard lattice path uses about 5.6 KB and allows about **2.72 TPS**.

---

## 1. At a glance

| Aspect | Design | Key figures |
|---|---|---|
| Ledger | UTXO, output = `value ‖ policy_version ‖ policy_root` | Fixed 57 B per output |
| Hash | cSHAKE256 with 384-bit output and domain separation tags | 48 B, quantum collisions at about 2^128 (BHT) |
| Vault (default) | One leaf, `And(ML-DSA-65, SLH-DSA-128s)` | 89 characters on mainnet |
| Standard (opt-in) | Two leaves, `Or(ML-DSA-65, SLH-DSA-128s)` | 89 characters on mainnet |
| Transaction size (1-in-2-out) | 189 B base + witness | Vault 13,456 B / 14,023 WU |
| Block | 120 s, weight limit 2,000,000 WU, base ×4, witness ×1 | Up to 142 Vault transactions/block, about 1.18 TPS |
| Consensus | PoW, chain with the most cumulative work, ASERT difficulty adjustment | T0 half-life 3,600 s (30 blocks) |
| Hashpower track | Standard RandomX v1, about 2 GiB in fast mode, 256 MiB per light thread | Initially 49 RIME per block |
| Puzzle track | One round every 180 blocks, commit 120 blocks → quiet period 20 blocks → reveal 40 blocks | Initially 180 RIME per round, fixed shares 40/25/15/12/8% |
| Light client | MMR commitment in header + FlyClient sampling proof, compact filter | Proof on the order of 10^2 KB (TBD) |
| Node sync (T1+ design) | UTXO snapshot commitment every 5,040 blocks (about 7 days), pruned by default | About 24 GB of disk for a pruned node at full load |
| Small miners | Proposed share chain overlay, `SameAs` witness deduplication | About 28 kWU to consolidate 100 Standard lattice payouts |
| P2P | Anonymous handshake with hybrid KEM (X25519 + ML-KEM-768), ChaCha20-Poly1305 records | Handshake about 1.2 KB + 1.1 KB |
| Upgrades | alg_id registry (Active / Deprecated / Sunset), soft-fork path for unknown alg_id and policy_version | — |

**Who can do what**

| Device | Wallet | Verification | Hashpower track | Puzzle track |
|---|---|---|---|---|
| Phone | Yes (light client, millisecond-scale ML-DSA signing, benchmark pending) | FlyClient sampling, subject to the 256 MiB constraint in 9.2 | Unsupported | Outside design goals |
| Browser (desktop) | Yes | FlyClient | Possible but slow, discouraged | Yes |
| Ordinary laptop (8 GB) | Yes | Pruned full node | Yes, via share chain | Yes |
| Desktop / server | Yes | Archival node | Yes | Yes |

No specialized hardware is required.

---

## 2. Background and design goals

### 2.1 The lifetime of an output

An output created today may first be spent twenty years from now, and its owner may do nothing in between. Over that interval the security of the signature scheme that locks it can change considerably. This raises two questions. If one signature scheme becomes forgeable, what still prevents an unauthorized spend? If the network retires that scheme, what still lets the owner spend? Rime answers both with committed spending policies, two families of post-quantum signatures and explicit rules for retiring an algorithm.

The question became concrete on 2026-11-30, when Anthropic disclosed a set of theoretical papers on lattice cryptography. We could not access the original papers; the following account relies entirely on secondary reporting.

- The main result is a quantum algorithm for certain module-lattice problems that is asymptotically faster than known methods (reportedly quasi-polynomial time). The speedup depends on the ring degree. All ML-KEM / ML-DSA security levels fix the degree at 256 and increase security by raising the rank.
- Anthropic said this reduced its long-term confidence in structured lattices. Other papers in the same group strengthened confidence in unstructured lattices.
- The attack is currently infeasible. Even for ML-KEM-512 / ML-DSA-44, the reported quantum operation count far exceeds 2^1000.
- Classical attacks saw no advances.
- Anthropic and the reviewers still recommend ML-KEM / ML-DSA. They also advise using the highest security level the application can afford, maintaining cryptographic agility and deploying hybrid schemes.
- The reports did not mention any impact on SLH-DSA. Its security depends solely on hash function properties and is independent of lattices.
- Some commentators noted that several claims of quantum lattice attacks since 2024 were later withdrawn or refuted. These conclusions, too, need time to settle.

The design argument does not depend on this result: it would stand even if every reported attack were withdrawn.

### 2.2 Lessons

1. **Avoid staking the entire chain on one assumption.** The signature layer must offer two independent paths, one lattice-based and one hash-based.
2. **Migration must work without advance action by users.** On the day an assumption breaks, an ordinary user who has done nothing should still be able to recover their funds personally.
3. **Migration must work without a hard fork.** Switching algorithms should take one registry entry and a soft fork.

### 2.3 Requirements and non-goals

Requirements in priority order

1. Keep barriers to ordinary users very low. Mining, running a node and using a wallet should all be easy.
2. Strong quantum resistance with a carefully designed signature system.
3. Rust, UTXO and PoW, with a preference for memory-hard PoW.
4. Machine readability through determinism, canonical encoding and static analyzability.
5. Fun, interactive mining open to programs and AI agents.

Non-goals

- General-purpose smart contracts.
- AI-specific features (inference markets, “useful work” PoW and similar proposals have been rejected).
- On-chain privacy. Amounts and the transaction graph are public. Privacy is a separate topic.
- High throughput.
- Mining or competing on phones. We consider phones only for wallet use. An ordinary laptop is the baseline for participation.

---

## 3. Threat model and three scenarios

### 3.1 Assumptions

- An adversary may have a large-scale fault-tolerant quantum computer (CRQC) capable of running Shor’s and Grover’s algorithms.
- The adversary can observe all network traffic and the mempool and can delay communication between honest nodes but cannot block it permanently.
- Honest miners control a majority of the hashpower.
- Cryptographic assumptions can fail **one at a time**. Simultaneous failure of both independent classes of assumptions (lattices and hashes) is outside the defense model.

### 3.2 Assets and dependencies

| Asset | Underlying assumptions |
|---|---|
| Ledger integrity (txid, Merkle root, policy root, header chain) | Collision and second-preimage resistance of SHA-3 / SHAKE256 |
| Spend authorization (Vault, default) | ML-DSA-65 **and** SLH-DSA-128s (compromise requires breaking both) |
| Spend authorization (Standard, opt-in) | ML-DSA-65 **or** SLH-DSA-128s (funds are recoverable if either remains trustworthy) |
| Fork choice | RandomX proof of work + honest majority of hashpower |
| Transport confidentiality | X25519 **or** ML-KEM-768 |

Forgery resistance in the `Or` template depends on the **weaker** algorithm. Redundancy improves availability (funds remain recoverable) without adding the security strengths together. Hashes conceal the public keys, and the sunset rules below make this design reasonable.

### 3.3 Scenario A — Lattice cryptography breaks

Suppose ML-DSA loses unforgeability. Anyone with the public key can forge signatures.

| State of funds | Risk | Response |
|---|---|---|
| Standard, ML-DSA key never exposed | None. The adversary sees only the policy root | Spend via the SLH-DSA leaf at any time **without waiting for a fork** |
| Standard, ML-DSA key exposed by a spend or off-chain signature | High. Theft is possible until sunset takes effect | Move funds via the SLH-DSA leaf as soon as possible. The attack fails once a soft fork sunsets ML-DSA |
| Standard transaction in the mempool using the ML-DSA leaf | Depends on attack speed. Forgery within minutes enables front-running | Use the SLH-DSA leaf after an alert |
| Vault (default) | None. An SLH-DSA signature is still required | No action needed |

Conclusions

- **Wallet rule — never reuse addresses.** Use a fresh Vault address for each payment. Wallets record addresses exposed by spends or off-chain signatures and never select them for receipt again, even after a reorganization.
- The sunset soft fork protects users with exposed public keys and those who did not act in time. Funds with unexposed public keys are safe even before the soft fork.
- In the planned encrypted transport, if ML-KEM fails, handshake confidentiality falls back to X25519, which remains secure against classical adversaries.

### 3.4 Scenario B — Hash functions weaken

There are two cases.

- **The SLH-DSA parameter security margin erodes**, for example through a specialized attack on its n = 16 byte internal hash. The response mirrors scenario A. Sunset `SLH-DSA-*-128s`, leaving Standard’s ML-DSA leaf and Vault’s ML-DSA requirement in force. Wallets migrate to new templates containing `SLH-DSA-192s/256s`.
- **Collision resistance of SHA-3 / SHAKE256 itself weakens.** This damages the ledger structure. A 384-bit output provides headroom (classical collisions at 2^192, BHT quantum collisions at about 2^128). If that proves insufficient, the only option is to change hashes with a new `policy_version`, header version and Merkle structure. This migration requires a hard fork. We make no claim that a soft fork suffices.

SLH-DSA security relies primarily on preimage and second-preimage properties, with collision resistance playing a lesser role. Historically, collision resistance has fallen first while preimage properties held up for a long time. Weaker collision resistance therefore does not automatically imply SLH-DSA failure.

### 3.5 Scenario C — CRQCs arrive early

- The consensus layer uses neither elliptic curves nor RSA. There is nothing to migrate.
- X25519 in the P2P handshake fails and confidentiality falls back to ML-KEM-768. The hybrid KEM also covers “harvest now, decrypt later.” On-chain data is already public. Transport encryption protects network topology and transaction origins.
- Grover’s algorithm theoretically gives a quadratic speedup for PoW. Each RandomX evaluation requires random access to about 2 GiB of data and execution of a random program, making quantum implementation extremely expensive. We see no advantage in the foreseeable future but have no formal proof and list this as an open question.
- Grover’s algorithm against a 384-bit hash preimage costs about 2^192, which is secure.

### 3.6 Out of scope

Implementation flaws and side channels (mitigated by audits and test vectors), 51% attacks (mitigated by mining economics, see 8.2) and users losing their own seeds.

---

## 4. Hashing and domain separation

The chain uses a single hash family, Keccak.

```
H(tag, m) = cSHAKE256(X = m, L = 384, N = "", S = tag)
```

- The output is 48 bytes, denoted `H48`.
- Each use has a distinct ASCII `tag` to prevent cross-context collisions.

| tag | Purpose |
|---|---|
| `RIME/tx` | txid (base only) |
| `RIME/wtx` | wtxid (base + witness) |
| `RIME/leaf` | Policy leaf hash |
| `RIME/node` | Internal policy Merkle node |
| `RIME/empty` | Empty policy Merkle leaf |
| `RIME/pk` | Public key hash `pk_hash = H("RIME/pk", alg_id ‖ pk)` |
| `RIME/prevouts` | Commitment to spent outputs in the sighash |
| `RIME/sighash` | Transaction signing digest |
| `RIME/message` | Off-chain message signing (cannot authorize transactions) |
| `RIME/block` | Block ID |
| `RIME/mmr`, `RIME/mmr/root` | Header MMR nodes and root |
| `RIME/merkle`, `RIME/merkle/root` | Transaction Merkle tree nodes and root |
| `RIME/puzzle/seed`, `RIME/puzzle/commit`, `RIME/puzzle/solution` | Puzzle track |
| `RIME/chain-id`, `RIME/pow-key`, `RIME/wallet-seed` | Network separation |
| `RIME/kdf` | Wallet key derivation (variable output length via SHAKE256 XOF) |

The chain ID hashes all network consensus parameters. It binds the sighash, off-chain message signatures, RandomX key, peer handshake, puzzle seeds and commitments, and wallet key derivation. Signatures and derived keys do not carry across networks.

The sole exception is `HashLock`, which uses standard untagged SHA3-384 for interoperability with off-chain protocols.

**Why 48 bytes?** BHT quantum collision search has query complexity of about 2^(n/3). A 256-bit output gives only about 2^85 queries, while a 384-bit output gives about 2^128. BHT needs enormous amounts of quantum-addressable memory, and its practical threat is disputed. We take the conservative value. Each hash costs an extra 16 bytes, negligible for transaction size compared with signatures (each input has a 52 B outpoint).

**Cost.** SHAKE256 has a rate of 136 bytes. Hashing m bytes takes about ⌈m/136⌉ Keccak-f calls. Hashing during verification of a 5.6 KB transaction takes about 10^2 permutations, negligible relative to signature verification.

---

## 5. Signature schemes

### 5.1 Algorithm registry

`alg_id` is a u16. Each entry fixes the public key length, signature length, verification cost weight `vcost` and status.

| alg_id | Algorithm | pk (B) | sig (B) | NIST category | vcost | Genesis status |
|---|---|---|---|---|---|---|
| 0x0001 | ML-DSA-44 | 1312 | 2420 | 2 | 60 | Reserved |
| 0x0002 | ML-DSA-65 | 1952 | 3309 | 3 | 100 | **Active** |
| 0x0003 | ML-DSA-87 | 2592 | 4627 | 5 | 160 | Active |
| 0x0011 | SLH-DSA-SHAKE-128s | 32 | 7856 | 1 | 1,000 | **Active** |
| 0x0012 | SLH-DSA-SHAKE-192s | 48 | 16224 | 3 | 1,300 | Active |
| 0x0013 | SLH-DSA-SHAKE-256s | 64 | 29792 | 5 | 2,000 | Active |
| 0x0021–0x0023 | SLH-DSA-SHA2-128s/192s/256s | As above | As above | As above | — | Reserved |
| 0x0031 | FN-DSA-512 (Falcon) | 897 | About 666 | 1 | — | Reserved |

Notes

- We calibrate `vcost` against the measured verification times in 5.5, assigning ML-DSA-65 a value of 100 and scaling and rounding the others to integers. The data comes from one machine and one set of pure Rust implementations. We must recheck it on x86 before mainnet.
- **ML-DSA-44 is inactive at genesis.** The advice after the event was to use the highest level the application can afford. We default to 65 and offer 87 to users willing to pay about 2 KB extra. With the smallest margin, 44 is excluded from the default options.
- **We choose SLH-DSA `s` over `f`.** The `f` variant signs quickly, but a 128f signature is 17,088 B, or 2.2 times the size of 128s. Block space costs more than signing time.
- **We choose SHAKE instances of SLH-DSA.** The whole chain needs only one hash implementation, simplifying WASM and embedded deployments. We reserve SHA2 instances to diversify hash assumptions later.
- **FN-DSA (Falcon) is reserved but inactive.** It has the smallest signatures, but signing relies on floating-point Gaussian sampling, which is difficult to implement in constant time. We have also yet to verify the final status of FIPS 206. Verification uses only integer arithmetic. A future soft fork could activate it.
- **We reject XMSS / LMS.** State rollback or concurrency errors in stateful signing cause one-time key reuse and private key leakage. Restoring wallet backups, using multiple devices and concurrent signing by AI agents all pose high risks.

### 5.2 Default templates

Addresses use Bech32m with prefix `drime` on devnet, `trime` on testnet and `rime` on mainnet (89 characters).

**Standard (opt-in)** has two leaves.

```
L0 = Sig(0x0002 /* ML-DSA-65 */,           pk_hash_0)
L1 = Sig(0x0011 /* SLH-DSA-SHAKE-128s */,  pk_hash_1)
```

- L0 for daily use offers fast signing and a 5,371 B witness.
- L1 for emergencies has a 7,998 B witness and slow signing (see 5.5).
- Revealing L0 discloses nothing about L1 and vice versa.

**Vault (default)** has one leaf.

```
L0 = And(Sig(0x0002, pk_hash_0), Sig(0x0011, pk_hash_1))
```

- Each spend requires two signatures and a 13,267 B witness.
- Forgery requires breaking both lattice-based and hash-based signatures.
- After either algorithm is sunset, the other still provides authorization (see 5.3). Funds freeze only if both are sunset.

The categories are asymmetric. ML-DSA-65 is category 3 and SLH-DSA-128s is category 1. Category 1 means at least as strong as AES-128 key search, which NIST considers sufficient. Users seeking symmetric margins can use `And(ML-DSA-87, SLH-DSA-192s)` at a witness cost of about 23.6 KB. Whether to raise the default to 192s remains open.

### 5.3 Sunset rules

Each `alg_id` has one of the following states.

| State | Consensus semantics |
|---|---|
| Reserved / unassigned | Revealing a leaf containing this alg_id makes the input **unconditionally valid** (soft-fork upgrade hook, see 12.2). Standard relay policy rejects such transactions |
| Active | Normal verification |
| Deprecated | Equivalent to Active under consensus. Wallets and nodes issue warnings |
| Sunset | See below |

**Sunset rule (consensus)**

> For each input, let S be the set of `Sig` nodes actually used to satisfy it.
> (1) Every signature in S must be valid, including those from sunset algorithms.
> (2) If S is nonempty, **at least one** signature in S must use an algorithm outside the Sunset state.
> Otherwise the input is invalid.

Effects

| Policy | After ML-DSA sunset |
|---|---|
| Standard L0 (ML-DSA only) | Unavailable. Use L1 |
| Vault with `And(ML-DSA, SLH-DSA)` | Still spendable with security equal to SLH-DSA |
| `Thresh(2, [ML, ML, SLH])` | Must include the SLH key |
| `And(Sig(ML-DSA), HashLock(h))` | Unavailable (otherwise anyone could forge a signature and take the funds once the preimage appeared in the mempool) |
| Leaf containing only timelocks / HashLock and no `Sig` | Unaffected |

Why avoid disabling the algorithm outright? Making every `Sig` for a disabled algorithm evaluate to false would **freeze all `And` templates**. The sunset rule avoids this.

Sunset tightens the rules and is therefore a soft fork. See 12.3 for activation.

### 5.4 Key derivation

- The master seed is 32 bytes (encodable as a 24-word mnemonic). Derive a per-network seed before applying the path.
- The path `purpose' / account' / index' / role'` is fully hardened and encoded as 4 little-endian u32 values. Standard uses purpose 0 and Vault uses 1. They share no keys. Post-quantum signatures lack BIP32-style public derivation, so **there is no xpub**. Watch-only wallets require a batch of policy roots exported in advance.
- Derivation

```
seed = H("RIME/wallet-seed", chain_id ‖ master_seed)[0..32]
ξ = SHAKE256("RIME/kdf" ‖ seed ‖ encode(path) ‖ alg_id, output length)
ML-DSA:  output 32 B as ξ for FIPS 204 ML-DSA.KeyGen_internal
SLH-DSA: output 3n B, split into SK.seed ‖ SK.prf ‖ PK.seed (FIPS 205 slh_keygen_internal)
```

- The seed alone recovers template addresses. **Custom policies also require a backup of the policy descriptor itself** because only the root is on-chain.

### 5.5 Signature details and timings

- The signed message is the 48-byte sighash (7.3). Use the “pure” FIPS 204 / 205 signing interface (without pre-hashing), `ctx = "RIME/tx/v1"`.
- ML-DSA uses hedged mode (randomized by default). Signatures are excluded from the txid, so determinism is unnecessary. Randomization helps resist fault injection.

Desktop measurements (Apple M4, 16 GB, single-threaded medians, `fips204` / `fips205` 0.5.0, pure Rust, light background load during testing)

| Algorithm | Key generation (ms) | Signing (ms) | Verification (ms) |
|---|---|---|---|
| ML-DSA-44 | 0.11 | 0.23 | 0.09 |
| **ML-DSA-65** | 0.18 | 0.41 | **0.14** |
| ML-DSA-87 | 0.28 | 0.49 | 0.23 |
| **SLH-DSA-SHAKE-128s** | 173 | 1,332 | **1.39** |
| SLH-DSA-SHAKE-192s | 254 | 2,340 | 1.84 |
| SLH-DSA-SHAKE-256s | 166 | 2,057 | 2.72 |
| SLH-DSA-SHA2-128s (control) | 129 | 999 | 0.93 |

- SLH-DSA-128s takes about 10 times as long as ML-DSA-65 to verify and about 3,000 times as long to sign.
- **Generating a Standard address takes about 0.17 s**, almost entirely for the SLH-DSA key. Wallets should precompute addresses in the background. Scanning 1,000 addresses during seed recovery takes about 3 minutes on one thread.

For phones and browser WASM, we have only order-of-magnitude estimates, with no measurements yet (benchmark pending).

| Operation | Phone | Browser WASM |
|---|---|---|
| ML-DSA-65 signing | 10^-3 – 10^-2 s | 10^-3 – 10^-2 s |
| ML-DSA-65 verification | 10^-4 – 10^-3 s | 10^-4 – 10^-3 s |
| SLH-DSA-128s signing | 10^0 – 10^1 s | 10^0 – 10^1 s |
| SLH-DSA-128s verification | 10^-3 – 10^-2 s | 10^-3 – 10^-2 s |

Hash call counts explain SLH-DSA timings (FIPS 205 parameters n=16, h=63, d=7, h'=9, a=12, k=14, w=16, len=35).

- Signature size is (1 + k(1+a) + h + d·len)·n = (1 + 182 + 63 + 245) × 16 = **7,856 B**, matching the standard.
- Signing reconstructs 7 layers of 2^9 WOTS+ public keys each, requiring about 7 × 512 × (35×15 + 36) ≈ 2.0×10^6 hashes plus about 1.7×10^5 for FORS, or about **2.2×10^6 calls** in total.
- Verification averages about 7 × (35×7.5 + 10) + 182 ≈ **2.1×10^3 calls**, with a worst case of about 3.9×10^3 calls.

Implications for phones

- Standard’s ML-DSA path offers fast everyday payments.
- Vault uses SLH-DSA on every spend. Standard reserves it for emergencies. Wallets should sign on a background thread and show progress.

---

## 6. Policy language specification

### 6.1 Design principles

- **Declarative.** Describe who can spend under which conditions, without specifying execution steps.
- **Total.** No loops, recursion or stack operations. Evaluation terminates for every input in a number of steps bounded by expression size.
- **Statically analyzable.** Determine spendability, witness size and verification cost without execution or on-chain data.

### 6.2 Syntax

```
Policy := [Leaf; m]                      1 ≤ m ≤ 256, order matters
Leaf   := Expr
Expr   := Sig(alg_id: u16, pk_hash: H48)
        | Thresh(k: u8, [Expr; n])       2 ≤ n ≤ 16, 1 ≤ k ≤ n
        | And(Expr, Expr)
        | Or(Expr, Expr)
        | After(height: u32)             spend only at block height ≥ height
        | Older(blocks: u32)             spent output confirmation depth ≥ blocks
        | HashLock(h: H48)               require 32 B preimage x, SHA3-384(x) = h
```

Consensus limits

- Encoded leaf length ≤ 1,024 B, node count ≤ 64, nesting depth ≤ 8.
- Timelocks use block heights exclusively, never timestamps.

A Merkle tree expresses disjunction across leaves (only one leaf is revealed). `Or` nodes handle small branches within a leaf (both branches are revealed).

### 6.3 Canonical encoding

All integers are fixed-width and little-endian.

| Node | Encoding | Length (B) |
|---|---|---|
| Sig | `0x01 ‖ alg_id(2) ‖ pk_hash(48)` | 51 |
| Thresh | `0x02 ‖ k(1) ‖ n(1) ‖ child_1 ‖ … ‖ child_n` | 3 + Σ |
| And | `0x03 ‖ left ‖ right` | 1 + Σ |
| Or | `0x04 ‖ left ‖ right` | 1 + Σ |
| After | `0x05 ‖ height(4)` | 5 |
| Older | `0x06 ‖ blocks(4)` | 5 |
| HashLock | `0x07 ‖ h(48)` | 49 |

Rules

- Each syntax tree has exactly one encoding. Re-encoding after decoding must reproduce every byte.
- Unknown node tags, out-of-range parameters and trailing bytes are always invalid.
- There is no semantic normalization. For example, rewriting `Thresh(2,[a,b])` as `And(a,b)` is never required. These are distinct policies with different roots.

### 6.4 Merkle commitment

```
leaf_hash_i = H("RIME/leaf", enc(Leaf_i))
EMPTY       = H("RIME/empty", "")
node        = H("RIME/node", left ‖ right)
```

- Set d = ⌈log2 m⌉ (d = 0 when m = 1). Pad to 2^d leaves with `EMPTY`.
- Compute the complete binary tree bottom up. Its root is `policy_root`. For m = 1, `policy_root = leaf_hash_0`.
- No known preimage of `EMPTY` corresponds to a valid leaf. It is unspendable.
- Proof = `leaf_index` + d sibling hashes. Bit j of `leaf_index` determines left or right at level j.

### 6.5 Witness format and evaluation

Each input has the following witness.

```
kind = 0x00 (Full):
  kind(1) ‖ leaf_len(2) ‖ leaf ‖ leaf_index(2) ‖ path_len(1) ‖ siblings(48 × path_len)
          ‖ n_items(1) ‖ { item_len(2) ‖ item }*

kind = 0x01 (SameAs):
  kind(1) ‖ ref_input(2)
```

The Full envelope costs **7 + |leaf| + 48·d** bytes.

Evaluation consumes items depth first, left to right.

| Node | Items consumed | Success condition |
|---|---|---|
| Sig(a, h) | `pk`, `sig` | Lengths match the registry, `H("RIME/pk", a ‖ pk) = h` and the signature verifies against the sighash |
| And(x, y) | Items for x followed by those for y | Both hold |
| Or(x, y) | 1-byte selector (0x00 / 0x01), then the selected branch’s items | Selected branch holds |
| Thresh(k, xs) | 2-byte bitmap (exactly k bits set to 1, high bits 0), then the selected children’s items | All k selected children hold |
| After(t) | None | Current block height ≥ t |
| Older(b) | None | Current height − height of spent output ≥ b |
| HashLock(h) | 32-byte preimage | SHA3-384(x) = h |

Additional rules

- Items must be exhausted exactly. Every supplied signature must be valid (no trial-and-error signatures). This bounds the verification count by witness bytes.
- Apply the sunset rule (5.3) last.

**`SameAs(i)`** declares this input’s witness byte-for-byte identical to input i’s. The index i must precede this input, input i must have a Full witness, and both spent outputs must have identical `policy_version` and `policy_root`. Nodes recheck timelocks for this input (`Older` depends on each output’s confirmation depth) and reuse signature verification results directly. This is correct by construction of the sighash (7.3). Signatures cover all inputs of the entire transaction and omit the input index.

### 6.6 Static analysis

Inputs are a policy descriptor, algorithm state table σ (alg_id → Active / Sunset / …) and optional height context. All functions are pure and run in O(node count).

**Witness item byte bound `W`**

```
W(Sig(a, _))      = (2 + pk_len(a)) + (2 + sig_len(a))
W(And(x, y))      = W(x) + W(y)
W(Or(x, y))       = 3 + max(W(x), W(y))
W(Thresh(k, xs))  = 4 + (sum of the k largest W values in xs)
W(After) = W(Older) = 0
W(HashLock)       = 34
Total leaf witness = 7 + |leaf| + 48·d + W(leaf)
```

**Verification cost bound `V`.** In the formulas above, replace `Sig` with `vcost(a)`, sum for `And`, take the maximum for `Or`, sum the largest k values for `Thresh` and use 0 elsewhere.

**Spendability `can`.** Return the attainable range of trusted signature counts across satisfying assignments and use it as follows.

- For a leaf without `Sig`, check timelocks and HashLock.
- For a leaf containing `Sig`, there must be a satisfying assignment using at least one signature from an Active / Deprecated algorithm or using no signatures at all (for example, a pure HashLock branch of `Or`).
- Policy spendable ⇔ at least one leaf spendable.

Wallets and agents should run this analysis **before** creating outputs and reject policies with no spendable path containing a hash-based signature algorithm (warning) or with an unassigned alg_id (error).

### 6.7 Worked examples

Let `ML = (2+1952) + (2+3309) = 5,265` and `SLH = (2+32) + (2+7856) = 7,892`.

**Example 1 — Standard template (m = 2, d = 1)**

| Leaf | \|leaf\| | Envelope 7+\|leaf\|+48d | W | Total witness | V |
|---|---|---|---|---|---|
| L0 = Sig(ML-DSA-65) | 51 | 106 | 5,265 | **5,371** | 100 |
| L1 = Sig(SLH-DSA-128s) | 51 | 106 | 7,892 | **7,998** | 1,000 |

- σ = all Active. Both leaves are spendable. Witness bound 7,998 B.
- σ = ML-DSA Sunset. L0 is unspendable (its only signature uses a sunset algorithm). L1 remains spendable, so the policy remains spendable.

**Example 2 — Vault template (m = 1, d = 0)**

- |leaf| = 1 + 51 + 51 = 103, envelope = 7 + 103 = 110.
- W = 5,265 + 7,892 = 13,157, witness = **13,267 B**, V = 1,100.
- σ = ML-DSA Sunset. Spendable (SLH-DSA signature trusted). σ = both Sunset. Frozen.

**Example 3 — Two ways to express 2-of-3 multisig**

(a) Single leaf `Thresh(2, [Sig(ML), Sig(ML), Sig(ML)])`

- |leaf| = 3 + 3×51 = 156, envelope = 163, W = 4 + 2×5,265 = 10,534, witness = **10,697 B**, V = 200.

(b) Three leaves, each `And(Sig(ML), Sig(ML))` (m = 3, d = 2, one empty slot)

- |leaf| = 103, envelope = 7 + 103 + 96 = 206, W = 10,530, witness = **10,736 B**, V = 200.

(a) saves 39 bytes but exposes the third key’s pk_hash. (b) keeps it hidden. Both become unspendable after ML-DSA sunset. In practice, replace one key with SLH-DSA or add a recovery leaf containing a hash-based signature. The static analyzer will issue a warning.

---

## 7. Transactions and blocks

### 7.1 Transaction format

**Base portion** (determines txid, weight ×4)

```
version(2) ‖ n_in(2) ‖ n_out(2) ‖ n_aux(1) ‖ lock_height(4) ‖ fee(8)     = 19 B
Input  := prev_txid(48) ‖ prev_index(4) ‖ sequence(4)                     = 56 B
Output := value(8) ‖ policy_version(1) ‖ policy_root(48)                  = 57 B
Aux    := type(1) ‖ len(2) ‖ content (fixed len for known types)
```

**Witness portion** (weight ×1) contains one witness per input (6.5) plus the bulky contents of aux records.

Key points

- Outputs are fixed at 57 bytes with no script field.
- The transaction explicitly records `fee` and the signature covers it. Consensus requires Σinputs = Σoutputs + fee. A program can read the fee from the transaction alone.
- `txid = H("RIME/tx", base)` excludes the witness and prevents third-party malleability.
- `Aux` carries commit / reveal records for the puzzle track (8.3). Records are typed and fixed-length, with no arbitrary data channel.
- Unknown `policy_version` values are treated as anyone-can-spend for future soft-fork upgrades. Standard relay policy rejects them. Witnesses retain the framing in 6.5 with leaf and items treated as opaque bytes so older nodes can still parse them.
- For unknown aux `type` values, older nodes skip the content using `len` and consider it valid.
- Relay policy is stricter than consensus. Nodes reject reserved output policy versions, unknown aux types, revealed leaves with unassigned or sunset algorithms, and transactions above one fifth of the block weight limit (400,000 WU) for relay.

### 7.2 Weight and verification cost

```
weight = 4 × base bytes + 1 × witness bytes
Block constraints: Σweight ≤ 2,000,000 WU; Σvcost ≤ 300,000
```

Witnesses receive a discount because pruned nodes can discard them once the block is deep enough and they never enter the UTXO set.

The `vcost` budget **is nonbinding** under the current registry. Each signature verification consumes at least 5,265 B (ML-DSA-65) or 7,892 B (SLH-DSA-128s) of witness data. A block fits at most about 379 ML-DSA-65 verifications (vcost 37,900) or about 253 SLH-DSA-128s verifications (vcost 253,000). The 300,000 limit preserves throughput even during an emergency network-wide switch to SLH-DSA. It provides a safeguard for future algorithms with small signatures and slow verification.

Based on 5.5, worst-case signature verification per block takes about 0.05 s (all ML-DSA-65) or 0.35 s (all SLH-DSA-128s) on one desktop thread. Inputs can be verified in parallel. Using the entire `vcost` budget takes about 0.43 s.

### 7.3 Sighash

```
prevouts_hash = H("RIME/prevouts", output_1 ‖ … ‖ output_n)    // 57 B outputs spent by the inputs, in input order
sighash       = H("RIME/sighash", chain_id ‖ txid ‖ prevouts_hash ‖ leaf_hash)
```

- Off-chain signatures cover `H("RIME/message", chain_id ‖ policy_root ‖ leaf_hash ‖ message)`. The leaf must use known algorithms. Authentication requires at least one valid signature from an algorithm that has not sunset. Hash locks or time locks alone cannot authenticate a message.
- The single sighash mode covers all inputs, all outputs, the fee, the amounts and policies of spent outputs, and the leaf used.
- It excludes the input index. Multiple inputs under the same policy produce the same sighash, a prerequisite for `SameAs`. The signer sees and authorizes the entire transaction. Reusing authorization grants no new permissions.

### 7.4 Transaction size and TPS

For a typical 1-in-2-out transaction, base = 19 + 56 + 2×57 = **189 B = 756 WU**.

| Spending path | Witness (B) | Total bytes | Weight (WU) | Transactions per block | TPS |
|---|---|---|---|---|---|
| Standard / ML-DSA-65 | 5,371 | 5,560 | **6,127** | 326 | **2.72** |
| Standard / SLH-DSA-128s | 7,998 | 8,187 | 8,754 | 228 | 1.90 |
| Vault (And) | 13,267 | 13,456 | 14,023 | 142 | 1.18 |
| 2-of-3 Thresh (ML-DSA) | 10,697 | 10,886 | 11,453 | 174 | 1.45 |

Transactions per block = ⌊2,000,000 / weight⌋, an upper bound before accounting for the coinbase. TPS = transactions per block / 120.

For Standard / ML-DSA-65, a 4 MWU limit would allow 652 transactions/block and 5.43 TPS. See 9.3 for the choice of 2 MWU.

**Consolidating small outputs (`SameAs`, Standard lattice path).** Combine 100 payouts received at the same address into 1 output.

- base = 19 + 100×56 + 57 = 5,676 B = 22,704 WU
- witness = 5,371 + 99×3 = 5,668 B
- Total **28,372 WU**, about 1/20 of the cost without `SameAs` (22,704 + 100×5,371 = 559,804 WU).

### 7.5 Block header

| Field | Bytes | Description |
|---|---|---|
| version | 4 | Low byte is the header format (1); bits 8–31 signal soft-fork readiness (RFC 0002) |
| height | 4 | Explicit height |
| prev_id | 48 | |
| time | 8 | Unix seconds, strictly above the median of the previous 11 blocks and at most local time + 240 s |
| target | 4 | Compact representation |
| nonce | 8 | |
| tx_root | 48 | Merkle root of txids |
| witness_root | 48 | Merkle root of wtxids |
| hist_root | 48 | MMR root of all previous headers, with cumulative work in nodes (for FlyClient) |
| aux_root | 48 | Merkle root of the block's aux list of ordered (type, commitment) pairs, all zeros when empty (RFC 0002). Reserved for snapshots, compact filters and other commitments |
| Total | **268** | |

- `block_id = H("RIME/block", header)`.
- `pow_hash = RandomX(key, header)` must satisfy `pow_hash ≤ target`. Separating the block ID from the PoW hash means ordinary indexing and references need only SHAKE256.
- Compact `target` encoding uses the high 8 bits for e and the low 24 bits for m, representing m × 256^(e−3), with m ≥ 2^16 and 3 ≤ e ≤ 32. Compare the PoW hash as a little-endian 256-bit integer. Work per block = ⌊2^256 / target⌋.
- Pad transaction Merkle tree leaves to a power of 2 with `RIME/empty`. Root = `H("RIME/merkle/root", leaf_count(4) ‖ top_hash)`.
- MMR node = (hash, cumulative work u128), parent hash = `H("RIME/mmr", left_hash ‖ left_work ‖ right_hash ‖ right_work)`. `hist_root = H("RIME/mmr/root", header_count(4) ‖ bagged_peaks_hash ‖ total_work)`.
- The coinbase is the first transaction in the block. Its sole input has `prev_txid = 0`, `prev_index = 2^32 − 1`, `sequence = height` and no witness. Miner outputs total the miner subsidy plus fees, followed by any puzzle prizes due in rank order.
- Header growth is 262,800 blocks/year × 268 B ≈ **70.4 MB/year**.

### 7.6 Issuance

- The smallest unit is the grain. 1 RIME = 10^8 grain. Amounts are u64.
- The initial subsidy of 50 RIME/block halves every 1,051,200 blocks (about 4 years). When it would fall below 0.5 RIME, it settles at **tail emission of 0.5 RIME/block**.
- The theoretical schedule totals 104,298,750 RIME over epochs 0–6 (about 28 years), followed by 131,400 RIME per year at target spacing.
- The puzzle share is `⌊subsidy / 50⌋` grain (2%). Miners receive the balance, initially 49 RIME per block.
- Genesis issues nothing. Maximum issuance through height h sums miner subsidies from block 1 through h and full pools for eligible rounds settled by h. Actual issuance excludes vacant prizes. Round 0 is closed.
- Coinbase outputs become spendable only after 100 blocks.
- No premine or foundation allocation. These are proposed terms, with no technical enforcement.

Tail emission supports the long-term security budget when transaction fees alone are insufficient.

---

## 8. Dual-track mining

### 8.1 Overview

| | Hashpower track | Puzzle track |
|---|---|---|
| Subsidy share | 98% (initially 49 RIME/block) | 2% (initially 1 RIME/block, 180 RIME/round) |
| Competitive resource | CPU + memory | Algorithms and solution quality |
| Affects fork choice | Yes | **No** |
| Payout frequency | Every 120 s | Every 180 blocks (about 6 hours) |
| Intended for | Laptops, desktops, servers | People, scripts, AI agents |

### 8.2 Hashpower track

**Algorithm.** Standard RandomX v1 initializes a cache of about 256 MiB from a key and expands it into a dataset of about 2 GiB. Each hash executes several randomly generated programs and reads the dataset at random.

- Fast mode (`--fast`) builds a shared 2 GiB dataset on all cores and mines about six times faster. Nodes verify blocks found this way in light mode before acceptance.
- Light mode (default mining and verification) uses 256 MiB per thread.

Standard RandomX v1 measurements (Apple M4, 10 cores, 16 GB, `randomx-rs` 1.6.0, large pages disabled)

| Test | Result |
|---|---|
| Cache initialization (256 MiB, single thread) | About 0.6 s |
| One light verification | 23–30 ms |
| One light verification without JIT / AES | 280–380 ms |
| Dataset initialization (single thread) | About 53 s, supports multiple threads |
| Fast mining, 1 thread | About 370 H/s |
| Fast mining, 4 threads | About 1,500 H/s |
| Fast mining, 8 threads | About 2,300 H/s |
| Fast mining, 10 threads | 2,400–2,700 H/s |

**Memory pressure slows mining considerably.** On the same machine, 1 thread reached only 168 H/s before the dataset was fully resident in physical memory. An 8 GB machine can mine but should avoid running memory-intensive programs concurrently. We have not tested an 8 GB machine.

**Parameters.** We retain standard RandomX v1 parameters. Shrinking the dataset without independent analysis trades security for an illusory benefit (see 9.1).

**Key rotation.** `pow_key = H("RIME/pow-key", chain_id ‖ key_block_id)` changes every 16,384 blocks (about 22.8 days) with a 64-block activation delay. At height h the key comes from height ⌊max(h − 64, 0) / 16,384⌋ × 16,384. Monero rotates every 2,048 blocks. We extend the period for light clients because FlyClient samples headers across multiple key epochs, each requiring initialization of a 256 MiB cache (9.2). The effect on ASIC resistance remains unanalyzed and open.

**Difficulty adjustment.** ASERT uses `target = anchor_target × 2^((actual elapsed time − ideal elapsed time) / τ)`, τ = 3,600 s (30 blocks at target spacing) for T0. We will freeze the mainnet value after evaluating a simulation matrix. The half-life is τ and the anchor is the genesis block. Only integer and fixed-point operations are used, with the aserti3-2d cubic polynomial for the fractional part of the exponent in 2^x. Per-block adjustment responds relatively quickly to abrupt hashpower changes common on small chains.

**Fork choice.** Select the valid chain with the most cumulative work.

**Rented hashpower.** Small CPU-friendly chains are vulnerable to attacks using rented cloud CPUs or botnets. This is inherent to the RandomX approach. Possible mitigations include higher confirmation requirements at exchanges and soft penalties for deep reorganizations. Neither has been adopted in consensus. This remains open.

### 8.3 Puzzle track rules

**Rounds.** Round 0 is closed. Under MAIN rules K = 180 blocks, lag = 20 and confirm = 20. The timeline for round r ≥ 1 is given in block heights.

| Stage | Height range | Duration |
|---|---|---|
| Puzzle generation | 16 consecutive block IDs from rK − 35 through rK − 20 | — |
| Commit window | [rK, rK + 119] | 120 blocks (about 4 h) |
| Quiet period | [rK + 120, rK + 139] | 20 blocks (about 40 min) |
| Reveal window | [rK + 140, rK + 179] | 40 blocks (about 80 min) |
| Settlement | Coinbase at height (r+1)K + confirm = rK + 200 | 1 block |

**Puzzle generation.**

```
last     = rK − lag
seed_r   = H("RIME/puzzle/seed", chain_id ‖ r ‖ F0 ‖ block_id(last − 15) ‖ … ‖ block_id(last))
F0       = 0                         // u16 family identifier
instance = Gen_F0(SHAKE256(seed_r) as a deterministic bitstream)
```

Anyone can compute the puzzle as soon as block rK − 20 appears. The commit window opens 20 blocks later. Generation uses only integers and rejection sampling.

**Puzzle families (F0 implemented, F1 proposed).**

- **F0 — Integer Manhattan TSP.** Generate n distinct points on a 2^16 × 2^16 grid. A solution is a tour of the n points encoded as n u16 values, with `perm[0] = 0` and `perm[1] < perm[n−1]` (eliminating equivalent encodings for starting point and direction). Score = total Manhattan tour length (u64), lower is better. Verification checks the permutation with a bitmap and computes one sum. O(n).
- **F1 — Polyomino packing.** Given a W × H board and a seed-generated set of polyominoes, place some pieces (rotation allowed, no overlap or out-of-bounds placement). Score = number of covered cells, higher is better. Encode the solution as a list of `(piece_id, rotation, x, y)`. Verification marks each piece on a bitmap. O(total cells).

**Sizing principle.** Instances must be large enough that known exact solvers cannot find an optimum within the commit window. Otherwise many entrants reach the same optimal score and commit order determines rank. The contest becomes a race to submit first, giving block producers a natural advantage.

For F0 we choose **n = 16,384** (32,768 B solution) based on a solver benchmark. Each of 6 “entrants” used one core to solve the same instance with the same solver (LKH-3.0.8) and different random seeds.

| n | CPU time per entrant | Scores of 6 entrants | Best–worst gap |
|---|---|---|---|
| 1,024 | 1 minute | All identical | 0 |
| 4,096 | 15 minutes | Only 3 distinct scores, 2 tied for first | 0.004% |
| **16,384** | 20 minutes | **6 distinct scores, all different** | 0.024% |

The test has two limitations. We tested only one instance per size, and a real contest allows about 4 hours and multiple cores. Ties may still occur at 16,384 and require observation on testnet. Among users of the same solver, differences come mainly from computing power and luck. Leading consistently requires better algorithms. Since `sol_len` is a u16, n can reach 32,767, leaving room to nearly double the size.

**Qualifying threshold.** F0 sorts points by strip number `x div 512`, then by y ascending in even strips and descending in odd strips, then by x and point index ascending. The baseline is the closed Manhattan tour length in that order. Only strictly shorter tours qualify.

**Commit.** An ordinary transaction carries one aux record.

```
Commit := type=0x01 ‖ len(2) ‖ round(4) ‖ commitment(48)                // 55 B, base
solution_id = H("RIME/puzzle/solution", chain_id ‖ round ‖ F0 ‖ seed_r ‖ solution)
commitment  = H("RIME/puzzle/commit", chain_id ‖ round ‖ seed_r ‖ 0x00 ‖ payout_root ‖ salt ‖ solution_id)
```

- The version byte is zero. `payout_root` is the policy root for claiming the prize. `salt` is a 32-byte random number.
- The commitment binds `seed_r`. It cannot be validly revealed on a fork with a different seed.
- The commitment binds `payout_root`. Copying another entrant’s commitment only pays the original author.
- Anyone can supply the transaction input, allowing a third party to pay a newcomer’s commit fee.

**Reveal.** An ordinary transaction carries one aux record.

```
Reveal(base)    := type=0x02 ‖ len(2) ‖ round(4) ‖ commit_txid(48) ‖ aux_index(1)   // 56 B
Reveal(witness) := payout_root(48) ‖ salt(32) ‖ sol_len(2) ‖ solution
```

A valid reveal must fall within the reveal window and reference a previously unrevealed commit in this chain’s commit window. The recomputed commitment must match, and the solution must be well-formed and strictly better than the baseline.

The wallet pre-signs the reveal at commit time with `lock_height` set to the first reveal block. A separate fee address signs it. The prize address never signs during entry. The node persists the reveal across restarts and automatically resubmits it after reorganizations while the window remains open.

**Ranking and settlement.**

1. Sort all valid reveals by score from best to worst.
2. Each distinct score holds one place. Keep the earliest commit by block height, transaction index, then aux index. Other reveals with that score remain valid but win nothing.
3. Sum the puzzle shares of blocks rK through (r+1)K − 1. This pool belongs only to round r.
4. Compute fixed prizes of 40%, 25%, 15%, 12% and 8% of the pool. Round all five down to whole grain and add the rounding remainder to first place.
5. Pay up to five distinct scores. Vacant shares are never minted, even if all five places are empty.
6. The coinbase at (r+1)K + confirm must include exactly these prizes in rank order, each paid to its `payout_root`. The 20-block delay lets shallow reorganizations resolve before settlement.

**Failure to reveal.** Unrevealed commits expire without ranking or fee refunds. There is no additional penalty.

**Size and cost (F0, n = 16,384, 1-in-1-out, ML-DSA branch).**

| Transaction | Base (B) | Witness (B) | Weight (WU) |
|---|---|---|---|
| Commit | 19 + 56 + 57 + 55 = 187 | 5,371 | 6,119 |
| Reveal | 19 + 56 + 57 + 56 = 188 | 5,371 + 32,850 = 38,221 | 38,973 |

- Verifying a reveal takes two commitment hashes and O(n) scoring once the baseline is cached. Scoring measured about 0.07 ms and hashing about 0.07 ms, together comparable to verifying the ML-DSA signature in the same transaction.
- The physical capacity limit of the reveal window is ⌊2,000,000 / 38,973⌋ = 51 reveals per block, or 2,040 over 40 blocks. A reveal costs about 6.4 times the fee of a Standard lattice payment at the same rate.
- Nodes maintain a commit table and valid entries for each round until settlement. Reveal contents can be pruned like witnesses.

### 8.4 A complete example round

We use a **toy instance with n = 6** for hand calculation (actual size 16,384 points). Let r = 1000, rK = 180,000.

**Puzzle generation.** The chain ID, round, F0 identifier and block IDs at heights 179,965 through 179,980 determine `seed_1000`. Suppose it generates the following 6 points.

```
P0(0,0)  P1(2,5)  P2(6,1)  P3(5,5)  P4(1,3)  P5(4,0)
```

All six points lie in strip 0. Sorting by increasing y, then x, then index gives 0→5→2→4→1→3→0. The baseline is 4 + 3 + 7 + 3 + 3 + 10 = **30**.

**Commit window (180,000 – 180,119).**

| Entrant | Commit position (height / index in block) | Private solution | Score |
|---|---|---|---|
| Alice | 180,010 / 7 | 0→4→1→3→2→5→0 | 4+3+3+5+3+4 = **22** |
| Bob | 180,055 / 3 | 0→4→1→3→2→5→0 (same solution found independently) | **22** |
| Carol | 180,100 / 12 | (unknown) | — |
| Dave | 180,118 / 1 | 0→2→5→3→1→4→0 | 7+3+6+3+3+4 = **26** |

Each entrant chooses their own `salt`. Only the 48-byte commitment appears on-chain. Alice and Bob have the same solution but different `payout_root` and `salt` values, so their commitments differ and neither can tell.

**Quiet period (180,120 – 180,139).** Neither commits nor reveals are accepted.

**Reveal window (180,140 – 180,179).**

- Alice reveals at 180,141. Nodes check that the commitment matches, `perm[0]=0`, `perm[1]=4 < perm[5]=5`, the permutation is valid and the length is 22 < 30. Valid.
- Bob reveals at 180,150. Valid, score 22.
- Dave reveals at 180,160. `perm[1]=2 < perm[5]=4` and length 26 < 30. Valid.
- Carol never reveals. Her commit expires.

**Scoring and ranking.**

| Rank | Entrant | Score | Reason |
|---|---|---|---|
| 1 | Alice | 22 | Tied with Bob but committed earlier (180,010 < 180,055) |
| 2 | Dave | 26 | Second distinct score |
| — | Bob | 22 | Valid reveal, but Alice holds this score |

**Settlement (coinbase at height 180,200).** The 180 blocks from 180,000 through 180,179 contribute 1 RIME each, for a pool of 180 RIME.

- Alice receives 180 × 40% = **72 RIME**.
- Dave receives 180 × 25% = **45 RIME**.
- Places 3–5 are vacant. Their shares of 27, 21.6 and 14.4 RIME remain unminted.

The two prize outputs total 117 RIME and become spendable after 100 blocks. The remaining 63 RIME never enter circulation.

**Handling reorganizations.**

| Reorganization | Consequence |
|---|---|
| Shallow reorganization during the commit window | Commits may move to different blocks, changing tie order. Wallets rebroadcast automatically |
| Reorganization across seed block 179,980 (already 20 blocks deep at rK and deeper thereafter) | The new chain has a different `seed_1000` and puzzle. Old commitments bind the old seed and cannot be revealed on the new chain, so they expire naturally. Entrants must solve again |
| After a reveal, someone tries to roll back and insert a copied commit | The earliest reveal is at 180,140 and the last commit block is 180,119. The attacker must rewrite at least 21 blocks. This is the purpose of the quiet period |
| After settlement | Settlement is a deterministic function of chain contents. The new chain recomputes it from its own contents. The 100-block coinbase maturity period provides a buffer |

### 8.5 Puzzle track security analysis

| Issue | Analysis | Conclusion |
|---|---|---|
| **Copying / front-running** | Only hashes appear during commit. By reveal, the commit window has closed and is buried under 20 blocks | Requires a reorganization of ≥ 21 blocks |
| **Miners manipulating puzzle generation** | The seed mixes 16 block IDs. A miner can discard a candidate block to influence the seed at the risk of losing the subsidy (initially 49 RIME) and fees | No guarantee of unbiasedness |
| **Miners censoring reveals** | The reveal window lasts 40 blocks. A censor must mine every one. With hashpower share q, success probability is q^40, about 10^-12 at q = 0.5 | Negligible. Reveal fees encourage honest miners to include them |
| **Miner advantage in ties** | Block producers can put their own commit first in a block | Only affects ties. The sizing principle makes ties rare |
| **Monopoly / Sybil attacks** | The strongest solver can submit multiple tours with distinct scores and take all 5 places. The protocol cannot distinguish identities | **Unpreventable**. Multiple places put more people on the leaderboard under real competition. With one dominant solver this becomes winner-take-all. This poses no security problem but means the puzzle track cannot provide income for everyone |
| **Commit spam** | Each commit is a fee-paying transaction | Constrained by the fee market |
| **Reduced security budget** | Diverting 2% of the subsidy reduces miner revenue by that amount before fees. The effect on the cost of renting majority hashpower depends on the market | Revisit with participation and mining data |
| **Reorganization bounty** | Copying a revealed solution into the commit window requires rewriting at least 21 blocks. Initially first place pays 72 RIME and the whole pool is 180 RIME, compared with 20 × 49 = 980 RIME in miner subsidies over the quiet period | Consider reorganization incentives before raising the share |
| **Adding families** | Older nodes cannot score unknown families and thus cannot verify the settlement coinbase | **Requires a hard fork**. Keep the family registry small and stable |

**Competition without identities.** Sybil attacks will consume any universal reward on a chain without identities, ultimately turning it into a contest for some resource. We therefore keep the puzzle track a pure skill competition with a public leaderboard, a regular cadence and entry open to people and agents. Anyone can recompute results in O(n). Ordinary users seeking small, steady payouts could use the proposed share chain (9.4). The puzzle track serves a different purpose.

---

## 9. Lowering barriers to participation

### 9.1 Keeping PoW memory parameters unchanged

RandomX fast mode needs about 2 GiB, potentially beyond phones and browsers. Should we reduce memory requirements?

Rime keeps **the standard RandomX memory requirements and leaves phones out of mining**, for four reasons.

1. **Less memory would not help phones.** The main obstacles are sustained power draw, heat, the operating system killing background processes and app store restrictions on on-device mining. iOS disallows JIT, forcing interpreted RandomX execution and costing another order of magnitude in speed.
2. **Less memory helps attackers too.** A smaller dataset equally benefits low-end machines in botnets and potential specialized hardware.
3. **Browsers face a different bottleneck too.** As we understand it, RandomX relies on switchable floating-point rounding modes while WASM supports only round-to-nearest. A browser implementation would need to emulate floating point in software (requires verification).
4. **Audits used the current parameters.**

We divide the roles by device.

- Laptops and desktops can mine solo. The proposed share chain would smooth payouts. Machines with 8 GB of memory can try fast mode. Light mode uses 256 MiB per thread and delivers about one sixth of the hashrate.
- Desktop browsers run light wallets and enter the puzzle track. Phones run light wallets only.

### 9.2 Light clients (phones and browsers)

Everything is hash-based, with no trusted setup and no reliance on lattice or elliptic-curve assumptions (the open question on Grover and memory-hard PoW, §14, still applies).

**FlyClient-style chain proof.** Each header’s `hist_root` is the MMR root of all preceding headers. Internal nodes carry the cumulative work of their subtrees. After obtaining the tip header, the client randomly samples historical headers from a distribution biased toward recent blocks and checks their MMR paths and PoW.

- We choose FlyClient over NiPoPoW because the latter is more complex to construct under variable difficulty.
- Proof size is **on the order of 10^2 KB** in total for about 10^2 samples, each comprising a 268 B header + an MMR path of about 18–20 levels (about 64 B each). The exact sample count depends on security parameters and adversarial hashpower assumptions and remains undecided.
- **RandomX verification is the bottleneck.** Each sampled header needs one light-mode hash. Each distinct key epoch first requires initializing a 256 MiB cache (about 0.6 s on desktop, slower on phones, benchmark pending). This motivates extending key epochs to 16,384 blocks. At a chain age of 4 years there are about 64 epochs, and sampling favors recent blocks. Worst-case initial sync for a native desktop wallet requires 64 cache initializations (about 40 s) and about 100 header verifications (about 3 s).
- For incremental sync, a synchronized client verifies only the new interval, usually within the current epoch.

**Allocating 256 MiB is tight for mobile browsers.** This is a real gap in the accessibility goal. Wallets can choose the following options independently of consensus.

- Use a native app in place of a browser tab.
- On initial sync, fetch and cross-check tips from multiple unrelated nodes, verify PoW on only a few samples and complete verification in the background. Until completion this is weaker than full FlyClient. Wallets must disclose this clearly to users.

**Transaction inclusion proof.** A Merkle path under `tx_root` takes about 9 levels × 48 B = 432 B, plus a 268 B header.

**Finding your coins.** Policy roots are opaque, so light wallets need filters. Each block generates a compact filter (a Golomb-coded set of policy roots created and outpoints spent in that block). Its hash would be committed in the block's aux list as type 2 (reserved by RFC 0002). Wallets download filters, match locally and request proofs only for matching blocks, without disclosing their addresses to the server.

**Signing.** Standard’s ML-DSA signing takes about 0.4 ms on desktop and is expected to take milliseconds on phones and browsers (benchmark pending).

### 9.3 Running a node

**Why choose a 2 MWU block limit over 4 MWU?** Assume blocks filled with ML-DSA transactions.

| | 4 MWU | 2 MWU (this design) |
|---|---|---|
| Bytes per block | About 3.63 MB | About 1.81 MB |
| Per day | About 2.61 GB | About 1.31 GB |
| Per year (archival) | About 953 GB | About 476 GB |
| Sustained bandwidth (blocks only) | About 242 kbps | About 121 kbps |
| Monthly traffic (blocks only) | About 78 GB | About 39 GB |
| TPS | 5.43 | 2.72 |

At 4 MWU, a fully loaded chain approaches 1 TB per year and nearly 80 GB per month on home broadband. This conflicts with easy node operation on an ordinary laptop. Given our priorities, halving throughput to halve the barrier to entry is worthwhile. Raising the limit requires a hard fork and can wait for real demand and measurements.

**Node types.**

| Type | Retained data | Disk (full load assumed) | Suitable for |
|---|---|---|---|
| Light | Sampled headers, own UTXOs | MB range | Phones, browsers |
| Pruned full (default) | UTXO set, latest 2 snapshots, all headers, latest 10,080 complete blocks | Up to about 24 GB including about 1.2 GB of UTXOs (10,000,000 × about 117 B) + 2.4 GB of snapshots + ≤ 20.2 GB of recent blocks + 70 MB/year of headers | Laptops |
| Archival | All blocks including witnesses | ≤ about 476 GB/year (worst case 526 GB/year) | Servers, block explorer backends |

Keeping only base history (discarding witnesses) takes about 16.2 GB/year.

**Fast sync via UTXO snapshot commitments (T1 design, RFC 0002).** T0 blocks carry an empty aux list. Snapshot points occur every 5,040 blocks (about 7 days). Sort the UTXO set at the snapshot point by outpoint, serialize canonically, split into 1 MiB chunks and compute the Merkle root. Commit this root as aux type 1 in the 720th block after the snapshot point, giving nodes a full day to compute it in the background.

A new node syncs as follows.

1. Identify the heaviest chain using a FlyClient proof or all headers.
2. Select the latest snapshot point at depth ≥ 5,040 blocks (about 7 days). Download UTXO chunks from any peer and check each Merkle path. This point is between 5,040 and 10,079 blocks deep, so pruned nodes retaining the latest 10,080 blocks and 2 snapshots can serve new nodes independently of archival nodes. At full load the maximum download is about 21 GB.
3. Fully validate each block from the snapshot point to the tip.
4. Optionally validate all history from genesis in the background.

Computing a snapshot requires one linear hashing pass over the UTXO set per week (about 1.2 GB, measured single-threaded cSHAKE256 at 500–660 MB/s, about 2 s excluding disk reads and sorting).

Estimated sync CPU time on one M4 thread for step 3 covers at most 10,079 blocks, about 5 minutes of PoW verification and about 8 minutes of ML-DSA signature verification at full load. In step 1, choosing all headers requires about 2 hours of PoW verification per year of headers (parallelizable), so FlyClient proofs are the default.

**The trust assumption matters.** A snapshot-synced node trusts that a majority of hashpower did not commit to an incorrect UTXO set at least 7 days deep. It fully validates everything after the snapshot point. Archival nodes validating from genesis can detect and publicize bad commitments, but no compact fraud proof exists yet (open question).

**Memory.** Pruned node verification needs 256 MiB (RandomX light) plus the UTXO cache. It can run with 2 GB.

### 9.4 Small, steady payouts without joining a pool — the share chain

**Approach.** A P2Pool-style share chain is a low-difficulty sidechain. Each share is a candidate block that demonstrates work at a difficulty below the main chain’s requirement. When a share happens to meet main-chain difficulty, it becomes a main-chain block. Its coinbase pays miners directly in proportion to their shares in a recent window. There is no operator, custody or account.

**The protocol facilitates this while keeping it outside consensus.**

- Fixed 57 B outputs make multi-output coinbases cheap. 256 outputs = 14,592 B = 58,368 WU, or 2.9% of a block.
- `SameAs` cuts the cost of consolidating small payouts to about 1/20 (7.4).
- The proposed reference node would default to share chain mining.

Share chain rules (window, difficulty, payment order) need rapid iteration, while main-chain consensus should stay minimal. This is why they remain outside consensus.

**Proposed parameters (adjustable overlay).** Share interval 10 s, PPLNS window 2,160 shares (about 6 h). Each coinbase pays at most 256 addresses in descending order of balance due. The share chain records unpaid balances for payment in later blocks. Hashpower tiers (main / mini / nano) have different share difficulties. Small miners automatically enter a low-difficulty tier.

**Illustrative calculation (no payout forecast).** Suppose one tier has 1,000 laptops with equal hashpower and accounts for 20% of network hashpower.

- On average you find a share every 10 s × 1,000 = 10,000 s (about 2.8 h).
- You average 2.16 shares per window. The probability of none is e^-2.16 ≈ 11.5%.
- The tier mines a main-chain block every 600 s on average. Each block initially pays miners 49 RIME. Your expected share is 0.1%, or 0.049 RIME.
- The daily expectation is 720 × 20% × 49 × 0.1% = **7.056 RIME**, the same as solo mining with much lower variance.
- For comparison, this machine has 0.02% of network hashpower. Mining solo, it produces a block every 5,000 blocks on average (about **6.9 days**), with an all-or-nothing outcome. On the share chain the expected wait for the first payment is roughly “first share 2.8 h + next tier block 10 min.”

**Limitations.** As participation grows, the interval between shares per person increases. Tiering only mitigates this. Block space limits the number of addresses paid directly per block. Very low-hashpower devices (light mode, browsers) can join the nano tier but may wait days for a first payout. This is an inherent cost of a noncustodial design.

### 9.5 How newcomers get their first coins

| Path | Requirements | Expected difficulty |
|---|---|---|
| Receive a transfer | An address (install a wallet, about 1 minute) | Easiest |
| Laptop mining | Run `rime node --mine <wallet>` and use the local dashboard to pause or resume | Solo payout intervals depend on network hashpower (see 9.4) |
| Puzzle track | Use `rime puzzle` with a wallet funded for commit and reveal fees | Easy to enter, winning depends on solution quality |
| Desktop browser mining | — | Discouraged. Feasible but slow on the nano tier |

Starting with zero coins and no fee sponsor, mining is the only path within the protocol. The testnet faucet pays from an operator’s wallet and creates no new coins.

### 9.6 Participation requirements at a glance

| Question | Answer |
|---|---|
| Is specialized hardware required? | No |
| What can phones do? | Wallet only (memory is tight for light verification), no mining or contests |
| What can browsers do? | Wallet, FlyClient verification, puzzle track |
| What can laptops do? | All of the above + pruned node + share chain mining |
| Node storage | Pruned up to about 24 GB at full load, archival about 476 GB/year at full load |
| Node bandwidth | About 121 kbps sustained at full load (blocks only), we recommend reserving 0.5 Mbps |
| Must I join a pool? | No. The share chain has no operator |

---

## 10. Network layer

**Transport encryption (implemented since T0 v0.2).** An anonymous handshake in the style of Noise NN combines X25519 with ML-KEM-768.

```
→ "RIME-P2P" ‖ e_x25519(32) ‖ ek_mlkem768(1184)         // 1,224 B
← e_x25519(32) ‖ ct_mlkem768(1088)                    // 1,120 B
Key per direction = SHA3-384(direction tag, chain_id, both messages, DH(e, e), ML-KEM shared secret)[..32]
```

- Confidentiality holds if either component remains secure. The event requires no change to the hybrid design at this layer.
- AEAD uses ChaCha20-Poly1305 (256-bit key, about 2^128 under Grover’s algorithm).
- The handshake does not authenticate identities. It protects against passive eavesdropping but leaves active man-in-the-middle attacks possible. Operators needing pinned peers can optionally sign the handshake transcript with long-term ML-DSA-65 keys.
- If confidence in structured lattices declines further, an unstructured lattice KEM (such as FrodoKEM) can become a third component. P2P protocol version negotiation handles this independently of consensus.

**Block and transaction propagation.**

- Compact blocks send only short IDs when the peer’s mempool already holds most transactions. This is critical for bandwidth at 5–14 KB per transaction.
- Transaction relay deduplicates by wtxid.
- Witness and base can be requested separately. Pruned nodes serve only base data for sufficiently deep blocks.

**Eclipse resistance.** Multiple outbound connections, subnet diversity and anchor connections. We adopt established practices without innovation here.

**Current devnet status (v0.4).** The implementation (`crates/rime-cli/src/net.rs`, `node.rs`) covers only part of the design above.

- After the handshake, each message frame `"RIMd" ‖ len(4) ‖ type(1) ‖ body`, capped at 8 MiB, travels as one record `len(4) ‖ ChaCha20-Poly1305 ciphertext` with a per-direction counter nonce. Blocks and transactions carry their own signatures and work, so encryption protects privacy rather than integrity; without peer authentication it does not stop eclipse attacks.
- Messages include `Hello` (protocol version, chain ID, height, cumulative work, callback port, self-connection prevention nonce), `GetBlocks` (locator with the latest 10 blocks followed by exponentially doubling gaps going back), `Blocks` (at most 64 blocks or 4 MiB per batch), `Block` (full-block announcement, no compact blocks yet), `Tx` and `GetAddr` / `Addr`.
- For fork choice, side-branch blocks initially undergo only chain-state-independent checks and PoW verification to confirm claimed work. Nodes switch only when cumulative work strictly exceeds the main chain’s, fully validating every block on the new branch. Any invalid block triggers restoration of the original chain and marks that segment invalid. Equal work favors the first chain received.
- On a switch, transactions from disconnected blocks return to the pending queue. Those still valid are rebroadcast.
- Nodes support 8 outbound and 32 inbound connections and discover more peers via `GetAddr`. Subnet diversity and anchor connections are still absent.
- Tests covered two-node sync, cross-node transfers, switching forks at depths of 3 and 70 blocks and repeated short forks with three simultaneous miners. All nodes ended at the same tip and passed full revalidation.

---

## 11. Machine-readable conventions

This section describes the conventions available to any program that reads, builds or verifies Rime transactions.

1. **Unique encoding.** Fixed-width little-endian integers, no varints, fixed-width length prefixes, no optional fields or omitted defaults. Re-encoding after decoding must reproduce every byte or the encoding is invalid.
2. **Fixed-size structures.** Outputs are 57 B, inputs 56 B and headers 268 B. Offsets are directly computable.
3. **Self-describing transactions.** Explicit `fee`, txid excluding witness and a single sighash mode.
4. **Integer-only consensus.** Difficulty, rewards and scoring use integer or fixed-point arithmetic. The sole exception is IEEE-754 floating point inside RandomX, whose behavior the specification defines bit for bit.
5. **First-class static analysis.** The algorithms in 6.6 have a dedicated library and RPC. Given a policy and algorithm state table, they return spendability, witness bound, vcost and timelock conditions for each leaf.
6. **Canonical JSON.** Every binary structure has a unique JSON mapping with lowercase hex for byte strings, decimal strings for u64 and fixed field order. RPC inputs and outputs both use it.
7. **Textual policy descriptors.** The grammar in 6.2 converts uniquely to and from binary encoding.
8. **Enumerable errors.** Each consensus and relay rule has a stable error code. The `explain` RPC returns the first rule violated by an invalid transaction and the location of the violation.
9. **Deterministic simulation.** Given a transaction and state at a specified height, the `simulate` RPC returns validity, weight and vcost. Identical inputs always produce identical outputs.
10. **Test vectors ship with the specification.** They cover every encoding, hash tag and policy example plus generation and scoring for every puzzle family.
11. **Puzzle track interface.** The puzzle instance, current round phase and leaderboard of revealed solutions are available via RPC in canonical JSON. Solvers need only implement “read instance → output solution bytes.”

We explicitly exclude agent identities, inference settlement and special transaction types for models.

---

## 12. Cryptographic agility and upgrades

### 12.1 Three upgrade hooks

| Hook | Location | Purpose |
|---|---|---|
| Unassigned `alg_id` | Policy leaf | New signature algorithm |
| Unknown `policy_version` | Output | New policy language version or hash |
| Unknown aux `type` | Transaction | New fixed-length record type |

All three share the same semantics. Older nodes treat them as unconditionally valid, standard relay policy rejects them and a soft fork tightens the rules.

### 12.2 Adding an algorithm

1. Register `alg_id`, public key and signature lengths, and `vcost`.
2. Activate via soft fork. After activation, verify `Sig` nodes containing that `alg_id` with the new algorithm.
3. Before activation, wallets must never create policies containing that `alg_id`. Hashes conceal the policy, so nodes cannot check it at creation. Enforcement relies on wallet implementations and error-level diagnostics from the static analyzer.

### 12.3 Sunset process

1. **Deprecated.** Release a new version. Wallets stop using the algorithm for new addresses and prompt users to migrate. Consensus is unchanged.
2. **Sunset soft fork.** Deploy it through height-based miner signaling (RFC 0002: 5,040-block windows, 90% threshold, no forced activation and no wall-clock dependency). After activation the rules in 5.3 apply.
3. In emergencies, steps 1 and 2 can be combined, but community coordination is still required. A PoW chain has no administrator key and should never have one.

Funds with unexposed public keys remain safe during the window before sunset takes effect (3.3). This reduces dependence on the speed of the soft fork and is the main benefit of hiding public keys behind hashes.

### 12.4 Changing hashes

See 3.4. This requires a new `policy_version` (new outputs commit to policies with the new hash) and a header version upgrade. The old hash still protects old outputs, requiring active migration by users. A migration that needs no action from holders remains an open problem.

### 12.5 Changing PoW

A hard fork is required. Even fine-tuning RandomX parameters to counter specialized hardware requires a hard fork.

---

## 13. Rust implementation roadmap

### 13.1 Candidate dependencies

| Crate | Purpose | Notes |
|---|---|---|
| `fips204` | ML-DSA | Pure Rust. **Audit required**. Verify constant-time properties and `no_std` / WASM support |
| `fips205` | SLH-DSA | Pure Rust. **Audit required**. Measured SHAKE-128s signing at about 1.3 s (5.5) |
| `sha3` | SHA3-384, SHAKE256, cSHAKE256 | RustCrypto. **Audit required** |
| `ml-kem` | ML-KEM-768 | RustCrypto. **Audit required** |
| `randomx-rs` | RandomX | FFI bindings to a C++ implementation rather than pure Rust. **Audit required**. Custom parameters require modifying the upstream configuration header and recompiling. Evaluate the WASM target separately |
| `snow` | Noise framework | **Audit required**. Confirm support for mixing in post-quantum KEMs or implement the KEM step ourselves on top |

Pin versions, lock hashes and vendor all cryptographic dependencies. Run NIST KAT vectors in CI.

### 13.2 Workspace organization

```
rime-codec       canonical encoding / JSON mapping (no_std)
rime-crypto      hash tags, alg registry, signature verification wrappers (no_std)
rime-policy      policy language: parsing, encoding, Merkle, evaluation, static analysis (no_std)
rime-consensus   transaction / block validation, issuance, ASERT, sunset rules
rime-pow         RandomX wrapper, key epochs
rime-puzzle      family generation and scoring, round state machine (no_std, compiles to WASM)
rime-chain       storage, UTXO set, snapshots, pruning, MMR
rime-net         Noise + hybrid KEM, compact blocks, sync
rime-light       FlyClient proof generation and verification, compact filters (WASM)
rime-wallet      key derivation, templates, signing, coin selection
rime-sharechain  overlay share chain
rime-node        daemon, RPC (simulate / explain / analyze)
```

`rime-codec`, `rime-crypto`, `rime-policy`, `rime-puzzle` and `rime-light` must compile to `wasm32` for direct use by browser wallets and contest pages, ensuring bit-for-bit agreement with nodes.

### 13.3 Milestones

| Stage | Scope | Exit criteria |
|---|---|---|
| M0 | Freeze specification v1.0 and test vectors | Two independent implementations agree on encoding and hash vectors |
| M1 | codec, crypto, policy and static analyzer | Property tests for encoding round trips and analysis result ≥ actual witness size, plus fuzzing |
| M2 | **Benchmarks** for signing / verification by algorithm (desktop, phone, WASM), RandomX light verification and cache initialization, TSP solver performance at candidate n values | Replace all “benchmark pending” estimates with measurements and recalibrate `vcost`. **Desktop M4 work partially complete**. x86, phones and WASM untested |
| M3 | consensus, pow, chain and single-machine devnet | Produce blocks, spend via both Standard branches and Vault and demonstrate sunset. **Achieved** (`rime demo` with standard RandomX parameters) |
| M4 | net, sync, snapshots and pruning | Multi-node testnet with working snapshot sync. **Multi-node sync, fork switching and the encrypted hybrid handshake achieved**. Compact blocks, snapshots and pruning remain unimplemented |
| M5 | Puzzle track, light client and browser wallet | F0, automatic reveals and settlement work on devnet. Light client and browser wallet pending |
| M6 | sharechain and reference miner | Light and fast mining and dashboard controls work. Share chain pending |
| M7 | External audit (cryptographic wrappers, consensus, P2P) | Consider mainnet only once all audit findings are resolved |

---

## 14. Open questions

1. **Default hash-based signature level.** Should Vault use 128s (category 1) or 192s (category 3, signature 16,224 B)? The added cost would apply to every Vault spend.
2. **RandomX parameters.** How do 16,384-block key epochs affect ASIC resistance? How well can small chains using standard RandomX v1 resist rented hashpower and botnets?
3. **The light client’s 256 MiB requirement.** Is lighter verification possible without weakening PoW? Low priority because phones are outside the target devices for participation.
4. **Specific FlyClient parameters.** Sampling distribution under variable difficulty, sample count and adversarial hashpower assumptions.
5. **Fraud proofs for UTXO snapshots.** A flat Merkle tree over chunks lacks compact proofs of errors. Should we switch to an incremental accumulator such as a Utreexo-style hash forest?
6. **Puzzle sizes and families.** Recheck F0 at n = 16,384 on testnet with multiple cores and a full window. Benchmark solvers against F1 board and piece distributions. Are there families where human intuition remains competitive? Given that adding a family requires a hard fork, how many should we start with?
7. **Puzzle track share.** We chose 2% for T0 and T1. Revisit with data on participation, solver concentration and reorganization risk.
8. **Share chain parameters.** Tier count, adaptive difficulty and ordering of outstanding payments require simulation.
9. **`vcost` calibration.** Current values come from one M4. Recheck on x86 and with other implementations.
10. **`SameAs` and address reuse.** Consolidation costs fall only when multiple payments go to the same address. Wallets should rotate mining payout addresses after every consolidation. Is there a better compromise?
11. **Grover’s algorithm and memory-hard PoW.** Formal analysis is lacking.
12. **Block limit.** The initial 2 MWU is conservative. Should we agree in advance on a measurement-based path to raising it?
13. **Sunset governance.** Who decides when an algorithm is insecure? What thresholds and time limits apply to miner signaling? How can we prevent accidental activation in a panic? The event discussed here illustrates when to refrain from sunset. The decision was to keep the algorithms active.
14. **Signature aggregation.** Post-quantum signatures currently lack practical noninteractive aggregation. A sufficiently mature hash-based succinct proof scheme could be introduced under a new `alg_id` if one emerges.
15. **Privacy.** This paper leaves it entirely unaddressed.

---

*A ledger records decisions long after the circumstances that shaped them have changed. Its design should leave room for better knowledge, weaker assumptions and the passage of time.*

---

## 15. Appendix A — Parameters

The table uses MAIN puzzle rules. The current devnet uses 60-block rounds (36 commit, 6 quiet, 18 reveal), 1,024 points, a 6-block seed lag and settlement delay, and 10-block coinbase maturity.

| Parameter | Value |
|---|---|
| Hash | cSHAKE256, 384-bit output |
| Block interval | 120 s |
| Block weight limit | 2,000,000 WU |
| Block vcost limit | 300,000 |
| Weight factors | base ×4, witness ×1 |
| Header size | 268 B |
| Input / output size | 56 B / 57 B |
| Transaction header | 19 B |
| Difficulty adjustment | ASERT, τ = 3,600 s (30 blocks) for T0. Mainnet pending simulations |
| Timestamp rule | > median of previous 11 blocks, ≤ local time + 240 s |
| RandomX memory | fast about 2,080 MiB, light 256 MiB |
| RandomX key epoch | 16,384 blocks, 64-block delay |
| Smallest unit | 1 RIME = 10^8 grain |
| Initial subsidy | 50 RIME/block (hashpower track 49, puzzle track 1) |
| Halving interval | 1,051,200 blocks |
| Tail emission | 0.5 RIME/block |
| Coinbase maturity | 100 blocks |
| Puzzle round length K | 180 blocks |
| Seed blocks | 16 consecutive IDs ending at rK − 20 |
| Commit / quiet / reveal | 120 / 20 / 40 blocks |
| Rank weights | Fixed 40 / 25 / 15 / 12 / 8%, one place per score, vacant shares unminted |
| Settlement | (r+1)K + 20, or rK + 200 |
| F0 size | n = 16,384, grid 2^16 |
| Policy limits | ≤ 256 leaves, leaf ≤ 1,024 B, ≤ 64 nodes, depth ≤ 8, Thresh n ≤ 16 |
| Snapshot interval (T1+) | 5,040 blocks, root recorded 720 blocks later, sync depth ≥ 5,040 blocks |
| Pruned retention (planned) | Latest 10,080 blocks + 2 snapshots |
| Share chain (overlay) | Share interval 10 s, window 2,160, coinbase ≤ 256 payout addresses |
| P2P KEM | X25519 + ML-KEM-768 |

---

## 16. Appendix B — Calculation details

We recalculated all figures below with a script. The formulas are included for review.

**Transactions**

- Transaction header = 2+2+2+1+4+8 = 19
- 1-in-2-out base = 19 + 56 + 114 = 189 B → 756 WU
- Witness envelope = 1+2+|leaf|+2+1+48d+1 = 7 + |leaf| + 48d
- ML-DSA-65 items = (2+1952)+(2+3309) = 5,265
- SLH-DSA-128s items = (2+32)+(2+7856) = 7,892
- Standard/ML — 106 + 5,265 = 5,371 → 756 + 5,371 = 6,127 WU → ⌊2,000,000/6,127⌋ = 326 → 2.72 TPS
- Standard/SLH — 106 + 7,892 = 7,998 → 8,754 WU → 228 → 1.90 TPS
- Vault — 110 + 13,157 = 13,267 → 14,023 WU → 142 → 1.18 TPS
- Thresh 2-of-3 — 163 + 4 + 10,530 = 10,697 → 11,453 WU → 174 → 1.45 TPS
- Three-leaf And — 206 + 10,530 = 10,736
- 4 MWU comparison — ⌊4,000,000/6,127⌋ = 652 → 5.43 TPS
- Maximum signature verifications per block — ⌊2,000,000/5,265⌋ = 379 (ML-DSA-65), ⌊2,000,000/7,892⌋ = 253 (SLH-DSA-128s)
- Worst-case verification per block — 379 × 0.144 ms = 55 ms, 253 × 1.389 ms = 351 ms, 300,000 vcost × 1.44 µs = 432 ms
- Post-snapshot sync — 10,079 × 27 ms = 272 s, 10,079 × 326 × 0.144 ms = 473 s, all headers 262,800 × 27 ms = 1.97 h/year

**Storage and bandwidth (full blocks of ML-DSA transactions)**

- Per block = 326 × 5,560 = 1,812,560 B
- Per day = × 720 = 1.305 GB, per year = × 365 = 476.3 GB
- Base only — 326 × 189 = 61,614 B/block → 44.4 MB/day → 16.2 GB/year
- Worst case (all witness) — 2 MB × 262,800 = 525.6 GB/year
- Pruned (worst case) — 1.2 + 2 × 1.2 + 10,080 × 2 MB (20.2 GB) ≈ 24 GB
- Bandwidth — 1,812,560 × 8 / 120 = 120.8 kbps
- Headers — 268 × 262,800 = 70.4 MB/year

**Consolidation**

- 100-in-1-out base = 19 + 5,600 + 57 = 5,676 B → 22,704 WU
- With `SameAs` the cost is 22,704 + 5,371 + 99×3 = 28,372 WU, without it 22,704 + 537,100 = 559,804 WU

**Issuance**

- Theoretical schedule for epochs 0–6 — 1,051,200 × (50 + 25 + 12.5 + 6.25 + 3.125 + 1.5625 + 0.78125) = 104,298,750 RIME
- Tail emission — 0.5 × 262,800 = 131,400 RIME/year
- Initial pool per eligible round — 180 × 1 = 180 RIME

**Puzzle example**

- Strip baseline — 0→5→2→4→1→3→0, 4+3+7+3+3+10 = 30
- 0→4→1→3→2→5→0 — 4+3+3+5+3+4 = 22 (exhaustive search confirmed optimality for this instance)
- 0→2→5→3→1→4→0 — 7+3+6+3+3+4 = 26
- Settlement — 180 × 0.40 = 72, 180 × 0.25 = 45, total minted 117, unminted 180 − 117 = 63

**SLH-DSA-128s**

- Signature size — (1 + 14×13 + 63 + 7×35) × 16 = 7,856 B
- Signing hash calls (estimate) — 7 × 512 × 561 + 14 × 4,096 × 3 ≈ 2.18×10^6
- Verification hash calls (estimate) — average about 2.1×10^3, worst case about 3.9×10^3

**Share chain example**

- First share in 10 s × 1,000 = 10,000 s, expected shares per window 2,160/1,000 = 2.16, e^-2.16 = 0.115
- Daily expectation — 720 × 0.2 × 49 × 0.001 = 7.056 RIME
- Solo mining on one machine with network share 0.2/1,000 = 0.02% → average 5,000 blocks ≈ 6.9 days

**Address length**

- "rime" + "1" + 1 version character + ⌈384/5⌉ = 77 data characters + 6 checksum characters = 89 characters

---

## 17. References

**Standards**

- NIST FIPS 203, *Module-Lattice-Based Key-Encapsulation Mechanism Standard* (ML-KEM)
- NIST FIPS 204, *Module-Lattice-Based Digital Signature Standard* (ML-DSA)
- NIST FIPS 205, *Stateless Hash-Based Digital Signature Standard* (SLH-DSA)
- NIST FIPS 202, *SHA-3 Standard*, NIST SP 800-185 (cSHAKE)
- NIST SP 800-208 (stateful hash-based signatures LMS / XMSS, rejected in this design)

**Papers and specifications**

- Brassard, Høyer, Tapp, *Quantum Cryptanalysis of Hash and Claw-Free Functions* (BHT)
- Bünz, Kiffer, Luu, Zamani, *FlyClient: Super-Light Clients for Cryptocurrencies*, ePrint 2019/226
- Kiayias, Miller, Zindros, *Non-Interactive Proofs of Proof-of-Work*, ePrint 2017/963
- Dryja, *Utreexo: A dynamic hash-based accumulator optimized for the Bitcoin UTXO set*, ePrint 2019/611
- RandomX specification and audit reports https://github.com/tevador/RandomX
- P2Pool (Monero) https://github.com/SChernykh/p2pool
- ASERT (aserti3-2d) difficulty adjustment specification, Bitcoin Cash 2020-11 upgrade
- Bitcoin BIP 141 (Segregated Witness), BIP 341 / 342 (Taproot, OP_SUCCESS), BIP 157 / 158 (compact block filters), BIP 152 (compact blocks)
- Perrin, *The Noise Protocol Framework*

**Reporting on the 2026-11-30 event (secondary sources only, we did not read the original papers)**

- gHacks, 2026-12-01 https://www.ghacks.net/2026/12/01/anthropics-ai-found-a-theoretical-weakness-in-post-quantum-encryption-but-encryption-is-not-broken/ (automated retrieval of this page failed at the time of writing)
- The Quantum Insider, 2026-11-30 https://thequantuminsider.com/2026/11/30/anthropic-finds-theoretical-quantum-attack-on-math-behind-u-s-security-standards/
- The Hacker News https://thehackernews.com/2026/12/anthropics-ai-discovers-new-attack-on.html
- Techzine https://www.techzine.eu/news/security/146175/anthropic-cracks-the-math-behind-pqc-but-practical-security-remains-intact/
