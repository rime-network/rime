# RFC 0001 — Path to a public testnet

**Status** — Accepted 2026-12-13.

This document records the decisions for the first public networks: what ships in T0, the protocol rules it uses, and the fixes required before T0 and T1.

---

## 1. Two release stages

| | **T0 public experimental network** | **T1 public testnet** |
|---|---|---|
| Goal | Get real users competing as soon as possible and collect participation and network data | Validate the protocol and long-term operation, freeze parameters |
| Timing | Target of 3–4 weeks | Depends on T0 data |
| Resets | At any time | With advance notice |
| Transport | Encrypted since v0.2 (unauthenticated) | Encrypted |
| Wallet | Separate test wallet, importing real seeds prohibited | Encrypted wallet |
| Storage | In-memory chain, streaming reads, resource alerts, safe shutdown when limits are exceeded | Transactional on-disk state (S1/S2) |
| Distribution | Prebuilt archives, local dashboard (status and mining start/stop), faucet | Full installers and dashboard |
| Genesis | Separate genesis | New genesis, no balances carried over |

Neither network has economic value. There is no promise of an airdrop or conversion to mainnet coins. Section 4 lists the T0 acceptance criteria.

## 2. Protocol decisions

| Item | Decision |
|---|---|
| Default address | **Vault — `And(ML-DSA-65, SLH-DSA-128s)`**. Users can opt into Standard (`Or`) for small everyday payments |
| Address lifecycle | Allocate a fresh address for every payment received. Permanently mark addresses as exposed once used to sign, even across reorgs. Retire mining addresses after limited reuse |
| PoW | Standard RandomX v1, **key epoch 16,384, lag 64**. Bind the PoW key to the chain ID |
| ASERT | Use **τ = 3,600 s** for T0. Freeze the T1 value from {1800, 3600, 7200, 14400, 28800} based on the simulation matrix |
| Network isolation | Derive the chain ID from the genesis manifest and bind it to sighash, message signatures, puzzle seeds, the handshake, and the KDF. Use separate address HRPs `drime` / `trime` / `rime` |
| aux_root | Keep all zeros for T0. For T1, use the Merkle root of an ordered (type, commitment) list. Nodes check only structure for unknown types. *Superseded: the typed aux list shipped with the `testnet-t0r1` reset (RFC 0002).* |
| Puzzle subsidy | **2%**, no rollover |
| Rank prizes | Fixed shares of 40/25/15/12/8. With fewer than 5 places filled, leave vacant shares unminted and undistributed |
| Deduplication and ties | **One place per score**. The earliest commit wins among entries with the same score. The rest remain valid transactions but earn no prize. Remove tie_key |
| Rounds | 180 blocks per round by height (no wall clock). 120 blocks for commit, 20 for quiet, 40 for reveal. **Settlement at S+200** (20 blocks later than today) |
| Seed | Combine the 16 block IDs from S−35 through S−20 and bind to the chain ID. No claim of unbiasedness |
| Baseline | Replace the current identity permutation with a strip scan (strip width 512) |
| Issuance measures | Revise the whitepaper to distinguish the theoretical schedule, maximum issuance through a given height, and actual amount minted |

## 3. Fix priorities (P01–P30)

- **Required before T0 (23 items)** — P01–P07, P09–P15, P17–P21, P23–P25, P27.
- **Minimal implementation for T0, full implementation for T1** — P26, P29, P30.
- **Required before T1** — P08, P16, P22, P26, P28, P29, P30.

| ID | Fix |
|---|---|
| P01 | Classify header, body, transient, and internal errors separately. Mark only permanently invalid blocks bad |
| P02 | Index side-branch parents and children, evict whole branches, and keep every side branch rooted in the main chain |
| P03 | Check encoding, size, target, transaction root, witness root, and header rules before storing a side block |
| P04 | Reschedule branches that failed for transient reasons instead of condemning them |
| P05 | Add a full state digest (UTXOs, MMR, work, puzzle state) and test rollback against replay |
| P06 | Compute work exactly with wide integers and saturating sums; specify compact targets and rounding |
| P07 | Introduce a chain ID that binds every signature domain, the PoW key, the handshake, and key derivation; per-network address prefixes |
| P08 | Versioned aux commitments |
| P09 | Allow skipping PoW checks only for tests and blocks verified locally |
| P10 | Bind the puzzle seed and solution ID to the chain ID; replace the identity baseline with the strip tour |
| P11 | Deduplicate by score: one place per score, taken by the earliest commit |
| P12 | Track per-block puzzle changes as a delta instead of cloning round state per transaction |
| P13 | Undo puzzle state incrementally on disconnect |
| P14 | 2% puzzle share, fixed prizes, no rollover, settlement delayed by 20 blocks |
| P15 | Production-parameter fixtures and multi-round reorg tests |
| P16 | Benchmarks reuse the consensus generation, normalization, and scoring code |
| P17 | Paginate wallet scans with a cursor and a tip-and-mempool snapshot |
| P18 | Message authentication requires at least one valid signature from an active algorithm |
| P19 | Persist address exposure, so exposed addresses are never reused after restarts, off-chain signatures, or reorgs |
| P20 | Mining threads receive a queue of payout addresses and never hold the wallet seed |
| P21 | Count only the miner's own outputs as earnings and show puzzle prizes separately |
| P22 | Relay deduplication by wtxid and a txid index in the mempool |
| P23 | Shuffle peer lists with keys generated once per element |
| P24 | Pause mining only for peers that are actually delivering blocks; drop stalled peers |
| P25 | Bounded event queues, connection permits, socket timeouts, and message size limits |
| P26 | Atomic persistence and an explicit stop on write failure |
| P27 | Relay policy stricter than consensus for reserved versions, aux types, and algorithms |
| P28 | Wallet encryption, key zeroization, and separation of keys from the node |
| P29 | Incremental mempool validation with block capacity handled separately |
| P30 | Coin selection by actual weight, distinguishing mature, immature, and pending funds |

## 4. T0 deliverables

- Consensus and puzzles — the 23 fixes above plus puzzle rules v1.
- Puzzle CLI — `status` / `instance` / `solve` / `score` / `commit` / `reveal` / `jobs` / `leaderboard` / `result`, all supporting `--json`. Support automatic reveal and recovery after restarts and reorgs.
- Mining — a working fast mining mode. Miners receive only a queue of pregenerated payout addresses and never access the wallet seed.
- Local dashboard — bind only to loopback, require authentication, and validate Origin.
- Official website — off-chain Playground (WASM scoring), live leaderboard, faucet.
- Release — prebuilt binaries for three platforms.

### T0 acceptance criteria

| ID | Criterion |
|---|---|
| T0-01 | Five nodes in at least three independent network environments run for 72 hours without unintended splits |
| T0-02 | At least 10 full rounds with production parameters settle identically on all nodes |
| T0-03 | Artificial forks across seed, commit, reveal, and settlement match replay results |
| T0-04 | Identical solutions, tied scores, late reveals of early commits, and vacant places follow the rules |
| T0-05 | Issuance matches an independent calculation block by block |
| T0-06 | Mempool and network queues stay bounded under sustained load |
| T0-07 | Wallet balances recover after restart and exposed addresses are never reassigned |
| T0-08 | Automatic reveals recover after restarts, brief outages, and shallow reorgs |
| T0-09 | ARM64 and x86-64 agree on the same consensus fixtures |
| T0-10 | New users can run a node, obtain test coins, and enter a round without compiling |
| T0-11 | Website, CLI, and dashboard disclose unauthenticated transport, test wallets, lack of value, and reset risk |
| T0-12 | The local dashboard has no public listener and no unauthenticated mining controls |

The 3–4 weeks are a target. If the criteria are unmet, the offline Playground and release candidates ship first.

## 5. Data to collect during T0 to set T1 parameters

- Valid reveals, distinct solutions, distinct scores, tie rate, gaps between the top five scores, and solver concentration per round.
- Distributions of actual commit and reveal window durations, maximum difficulty fluctuations, and automatic reveal success rate.
- Growth in node resource use over time.

## 6. Settled choices

1. **Puzzle subsidy share: 2%.** First place earns 72 RIME per round, roughly 1.5 PoW blocks. 5% was rejected for T0: a larger prize raises the incentive to reorganize the chain around settlement. Raising the share to 3% is considered only after at least 28 days (about 112 rounds) of observation, and only if: the median round has at least 15 valid independent solutions; solvers from at least five distinct maintainers take part consistently; no single known solver family wins 60% or more of prizes; hashpower shows no sustained concentration; and no contest-related reorg clustering is observed.
2. **Default address: Vault.** Every spend carries both signatures: about 13.5 KB per transaction (5.6 KB for Standard), and about 1 second to sign on a laptop. Funds stay safe if either signature scheme breaks. Standard remains available as an explicit choice.
3. **Two-stage release.** The resettable T0 ships first, targeting 3–4 weeks; T1 follows on a new genesis. (T0 launched with plaintext transport; encrypted transport arrived in v0.2.)
4. **Name.** Rime (ticker RIME, smallest unit grain, address prefix `rime1`, hash domains `RIME/…`).
