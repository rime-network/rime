# Formal Consensus Invariant Proofs in Anthropic AnTT (Rattle Proof Layer)

This directory contains machine-checked formal specifications and proofs of core Rime Network consensus invariants written in **AnTT** (the Cartesian cubical dependent type theory and proof checker from [Anthropic's Rattle](https://github.com/anthropics/rattle)).

> **Scope and honesty note:** Rime's production node, consensus engine, and wallet remain 100% pure Rust (`edition 2024`, `#![forbid(unsafe_code)]` in `rime-core`), because Rattle/AnTT is explicitly an unmaintained research preview. These `.antt` proofs mathematically verify the protocol's core spend-policy and emission invariants with zero axioms and zero holes (`?`), independent of unit tests.

## Verified Theorems

### 1. Merkle Spend Policy (`src/Policy.antt`, mirroring `crates/rime-core/src/policy.rs`)
- `vault_succeeds_when_both_valid`: Default Vault (`And(ML-DSA-65, SLH-DSA-128s)`) evaluates to `true` when both signature families verify.
- `vault_safe_under_lattice_break`: Even if an adversary completely breaks `ML-DSA-65` (forging `lattice_valid = true`), a Vault output **cannot** be spent without a valid `SLH-DSA` hash-based signature (`eval vault_policy env ≡ false`).
- `vault_safe_without_lattice`: Symmetrically, a Vault output cannot be spent without a valid lattice signature.
- `standard_survives_lattice_break`: Opt-in Standard outputs (`Or(ML-DSA-65, SLH-DSA-128s)`) remain spendable via their `SLH-DSA` backup leaf when lattice signatures are disabled (`rime verify --lattice-broken`).
- `timelock_blocks_early_spend`: Any policy gated by `After lock_h` evaluates to `false` strictly before `lock_h`.

### 2. UTXO Conservation and RFC 0003 Emission (`src/Emission.antt`, mirroring `docs/rfc/0003-mainnet-fair-launch.md`)
- `utxo_conservation_bounds`: `out_sum + fee ≡ in_sum` implies `out_sum ≤ in_sum` and `fee ≤ in_sum`.
- `ramp_endpoints`: The RFC 0003 7-day linear slow-start ramp starts at exactly `10 RIME` (`h = 0`) and reaches exactly `50 RIME` (`h = 5,040`).
- `ramp_within_bounds`: For every `h ≤ 5,040`, `10 RIME ≤ ramp_reward(h) ≤ 50 RIME`.
- `ramp_monotone`: For every `h1 ≤ h2`, `ramp_reward(h1) ≤ ramp_reward(h2)`.
- `tail_floor_never_violated`: Effective block subsidy never drops below the permanent `0.5 RIME` (`50,000,000` atomic units) tail floor.

## How to Reproduce

1. Build `antt` from [anthropics/rattle](https://github.com/anthropics/rattle) (`cd antt && cargo build --release -p antt`).
2. Create `antt-project.json` in `formal/antt/` pointing `std` and `native` mounts to your local `rattle/antt/lib` and `rattle/antt/lib/native`:

```json
{
  "name": "rime_formal",
  "mounts": {
    "std": "/path/to/rattle/antt/lib",
    "native": "/path/to/rattle/antt/lib/native"
  },
  "native-extensions": ["nat"]
}
```

3. Run the machine checker with zero holes and no cache:

```sh
antt check --no-cache src
```

Exit code `0` confirms every theorem is mechanically verified with zero axioms and zero holes.
