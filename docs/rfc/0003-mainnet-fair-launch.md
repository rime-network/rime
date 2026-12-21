# RFC 0003: Mainnet Fair Launch, Anti-Instamine Emission, and Governance

**Status:** Draft (open for miner, pool operator, and community review)
**Date:** 2026-12-21
**Depends on:** [RFC 0001](0001-public-testnet.md), [RFC 0002](0002-t1-consensus.md)

Early proof-of-work networks launched into small, slow-moving communities. Today, rented cloud CPU fleets, automated bots, and mercenary farm scripts can capture a disproportionate share of a new chain's first 48 hours at minimum difficulty before independent pools and home miners even finish compiling.

This RFC proposes concrete consensus and launch-process rules for Rime mainnet to prevent instamine concentration, preserve long-term latecomer participation, and document the protocol's conservative governance boundaries.

## Summary of Proposals

| # | Item | Proposal | Target |
|---|---|---|---|
| 1 | Slow-start emission | Linear subsidy ramp from `1.0 RIME` to `50.0 RIME` over the first `21,600` blocks (~30 days) | Mainnet genesis |
| 2 | Verifiable genesis | Anchor mainnet genesis entropy to a pre-announced future Bitcoin mainnet block hash | Mainnet genesis |
| 3 | Long-term issuance | Zero premine, permanent `0.5 RIME/block` tail emission, evaluate smooth decay vs. 4-year halving | Mainnet freeze |
| 4 | Non-hashrate access | Keep 2% `F0` optimization puzzle at `0%` fork-choice weight; allow future `F1`/`F2` tracks via soft fork | Mainnet & post-launch |
| 5 | Governance boundary | Two-layer RFC + 90% hashpower soft-fork signaling (RFC 0002); no on-chain coin-voting DAO | Permanent |

## 1. 30-Day Linear Slow-Start (`h = 1..21,600`)

On `testnet-t0r1`, block subsidy begins immediately at `50 RIME` at height `1`. While convenient for testing, full issuance at height `1` rewards whoever scripts the fastest launch-minute cloud deployment.

For mainnet, block subsidy during the first `RAMP = 21,600` blocks (~30 days at the 120-second target interval) ramps linearly from `1.0 RIME` to `50.0 RIME`:

```text
if h == 0:
    subsidy = 0
else if h < 21_600:
    subsidy = 1 * COIN + (49 * COIN * h) / 21_600
else:
    subsidy = base_schedule(h - 21_600)
```

Combined with Rime's per-block ASERT difficulty adjustment (`tau = 3,600 s`), a 30-day ramp makes short-term cloud-rental instamining uneconomical while giving independent mining pools (`rime pool-rpc`), block explorers, and home CPU miners a full month to onboard before peak issuance begins.

## 2. Verifiable No-Ninja Genesis

To guarantee that no party, including the original author, can mine blocks before public launch:

1. Final mainnet consensus parameters, audit resolution notes (M7), and reproducible release binaries (`SHA256SUMS`) are published at least **14 days** before launch.
2. The mainnet genesis commitment is bound to the block hash of a specific, pre-announced **future Bitcoin mainnet block height** `H_btc` chosen to land after the announcement window.
3. Until `H_btc` is mined on Bitcoin, the mainnet RandomX seed and genesis block hash are cryptographically unpredictable, preventing any private pre-mining.
4. Genesis itself issues `0 RIME` (zero premine, zero developer tax, zero foundation allocation). Testnet `T0` and `T1` coins carry zero value and do not convert to mainnet.

## 3. Long-Term Distribution and Tail Emission

Rime already enforces a permanent `0.5 RIME/block` tail emission (`subsidy(h).max(COIN / 2)`) so miner security budgets and new-entrant participation never drop to zero.

Before freezing mainnet parameters, this RFC invites community comparison between two post-ramp schedules:

- **Option A (Current T0 schedule):** Fixed `1,051,200`-block halving (~4 years) starting at `50 RIME`, flooring at `0.5 RIME/block`.
- **Option B (Smooth decay):** Continuous per-block or monthly geometric decay with the same asymptotic supply profile and `0.5 RIME/block` tail, avoiding abrupt 50% revenue cliffs every four years.

## 4. Turning Algorithmic Competition into a Fair Entry Point

In an era of automated agents and optimization scripts, trying to ban automation is futile. Rime's `2%` puzzle track channels algorithmic competition into deterministic, `O(n)`-verifiable optimization problems (`F0`: 16,384-point Euclidean/Manhattan TSP) with **zero weight in PoW fork choice**.

Even if mainnet CPU hashrate grows by orders of magnitude over several years, a newcomer with a single laptop and a stronger heuristic can still win the 180-block puzzle pool without capital lock-up or hardware farms. Future soft forks may introduce additional `O(n)`-verifiable optimization tracks (`F1`, `F2`) without altering the core RandomX security model.

## 5. Conservative Two-Layer Governance (No Coin-Voting DAO)

Rime already implements a height-based soft-fork signaling engine in `crates/rime-chain/src/activation.rs` (RFC 0002, item 5):

- **On-chain signaling:** Header version bits `8..=31` carry up to 24 parallel deployment signals across a `WINDOW = 5,040`-block window (~7 days), requiring `THRESHOLD = 4,536` blocks (**90% hashpower**) to lock in.
- **Emergency cryptographic agility:** `LatticeSunset` is built into the activation engine so the network can retire `ML-DSA` and fall back cleanly to hash-based `SLH-DSA` if lattice assumptions ever degrade.
- **No on-chain coin-voting DAO:** Token-weighted on-chain governance is intentionally excluded. In practice, coin voting concentrates power in custodial exchanges, whales, and bribery markets.
- **Final check:** Off-chain RFCs (`docs/rfc/`), public benchmarks (`docs/benchmarks.md`), and open review determine what ships in node releases; independent full-node operators retain final veto power over which consensus rules they run.

## Open Questions for Review

Feedback is requested in GitHub Discussions and Discord (`#dev-and-crypto` / `#mining-and-pools`) on:

1. Is **30 days** (`21,600` blocks) the right slow-start ramp, or would **14 days** (`10,080` blocks) strike a better balance for early pool operators?
2. Should mainnet keep the classic **4-year halving** (Option A) or move to **smooth geometric decay** (Option B)?
3. Are there additional `pool-rpc` or Stratum primitives needed before `T1` and mainnet launch?
