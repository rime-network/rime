# Frequently asked questions

## What is Rime?

A proof-of-work chain written in Rust. Its default spending policy requires two post-quantum signatures, one lattice-based (ML-DSA) and one hash-based (SLH-DSA). If either scheme alone becomes forgeable, the other still protects the funds, under the assumptions in the [whitepaper](whitepaper.md).

## Why "Rime"?

Rime is ice that gathers on a cold surface, grain by grain. It is also an old spelling of *rhyme*. The smallest unit of RIME is the grain, and the maintainer's pseudonym, Shimotsuki, means *frost month*.

## Do the coins have value? Is there a token sale?

No. The testnet coins have no value and the network may be reset at any time. There is no sale, no premine, and no foundation allocation. Genesis issues nothing; every coin comes from mining or the puzzle track.

## Why post-quantum, and why two signature schemes?

Shor's algorithm would break the elliptic-curve signatures most chains use. ML-DSA (lattices) is fast and small but rests on a younger assumption; SLH-DSA (hashes) rests only on hash functions but is large and slow. A Vault address requires both, so forging a spend means breaking both. Standard addresses accept either, and a soft fork can retire a broken scheme while hidden public keys stay safe.

## Can I mine on my laptop?

Yes. That is the design target. Install `rime`, create a wallet, and run a node with `--mine`; see the [mining guide](https://rime.network/mine). Light mode needs about 256 MiB per thread, `--fast` about 2.3 GiB for roughly six times the speed. Phones are wallets only.

## What is the puzzle track?

Every 180 blocks a new travelling-salesman-style instance is derived from the chain. Anyone can commit a tour, then reveal it; the shortest valid tours that beat a simple baseline share 2% of the subsidy. Scores are checked by every node, but rankings never affect which chain wins. People, scripts, and AI agents compete on equal terms. See the [puzzle page](https://rime.network/puzzle) or try the [playground](https://rime.network/play).

## Is Rime a fork of Monero or Bitcoin?

No. It is a new Rust codebase with its own transaction format, policies, and puzzle track. It borrows RandomX (from Monero) for proof of work, ASERT for difficulty, and ideas such as Merkle-committed spending policies and FlyClient-style header commitments.

## Who builds it?

A pseudonymous maintainer, Ren Shimotsuki. The project is open source under MIT or Apache-2.0. Judge it by the code, the specifications, and the test vectors.

## How do I get test coins?

Claim them at [faucet.rime.network](https://faucet.rime.network), or mine: coinbase rewards become spendable after 100 blocks (about 3 hours and 20 minutes).

## What happens when the testnet resets?

A new release ships with a new network name and genesis; the old data directory is simply ignored. Balances, entries, and pending transactions do not carry over. Create a fresh wallet or keep using your recovery phrase: it derives new addresses for the new network.

## How do I report a bug or a vulnerability?

Bugs: open an issue. Vulnerabilities: report privately as described in [SECURITY.md](../SECURITY.md). Known limitations are listed in [known-issues.md](known-issues.md).
