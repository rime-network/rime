# Known issues and limitations

This document lists the known limitations of the T0 public testnet (`testnet-t0r1`). If something here is worse than described, report it privately (see [SECURITY.md](../SECURITY.md)).

## Security

- **Unaudited.** No part of the code or the cryptographic dependencies (`fips203`, `fips204`, `fips205`, `sha3`, `chacha20poly1305`, `x25519-dalek`, `argon2`, `randomx-rs`) has been audited for this use.
- **Rented hashpower.** Rime uses standard RandomX, so CPU hashpower rented from Monero markets can mine it. While the network is small, anyone with modest rented hashpower can reorganize it. See [RFC 0002](rfc/0002-t1-consensus.md).
- **Unauthenticated peers.** The encrypted handshake hides traffic from passive observers, but a man in the middle can relay or drop it. With few seed nodes, eclipse attacks are easy. Blocks and transactions are still fully verified.
- **One seed node.** `seed.rime.network` is the only bootstrap node and also runs the faucet. If it is down, new nodes need `--peer` addresses from other users.
- **Public keys appear when spending.** Spending from a Standard address reveals its public key in the mempool. Use a fresh address for every payment and never receive again at a spent address.

## Node

- **Startup snapshot.** The node periodically persists `chainstate.dat` and replays only blocks after it on startup; a corrupt or mismatched snapshot is discarded and rebuilt from `blocks.dat`. `rime check` still revalidates the full chain from genesis.
- **Reorganization depth.** A node keeps undo data for 10,080 blocks and at most 4,096 side-chain blocks. A deeper or longer competing chain needs a resync from scratch.
- **Memory.** Light-mode mining uses about 256 MiB per thread; `--fast` needs about 2.3 GiB. Use `--max-memory` to stop the node cleanly before the system runs out.
- **Mempool limits.** The node holds at most 1,000 ordinary transactions and requires 10 grains per weight unit. Underpaying transactions are not relayed.

## Wallet

- **Recovery phrases are Rime-only.** They use the BIP-39 English words but a different checksum, so other wallets reject them on purpose. Keys differ per network: the same phrase gives different addresses on devnet and the testnet.
- **No watch-only wallets.** There is no extended public key, so checking a balance with `rime balance` needs the wallet file.
- **Large witnesses.** Vault spends carry both an ML-DSA-65 and an SLH-DSA-128s signature (about 13 KB), and signing with SLH-DSA takes about a second per input.

## Network and releases

- **Resets.** The testnet can restart from a new genesis at any time. Balances, puzzle entries, and pending transactions do not carry over. T1 starts from its own genesis.
- **Unsigned binaries.** Release archives are checksummed but not code-signed; macOS asks for `xattr -d com.apple.quarantine rime`.
- **Protocol upgrades break old nodes.** Only the latest release connects to the seed node.

## Puzzle track

- **One puzzle family.** Only F0 (the strip-baseline tour) exists. A new family needs a hard fork.
- **Stay online for reveals.** A committed entry wins only if your node is running during the 40-block reveal window to submit the pre-signed reveal.
