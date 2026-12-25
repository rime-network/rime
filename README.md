# Rime

Rime is a quantum-resistant proof-of-work UTXO chain written from scratch in Rust (`edition 2024`, `#![forbid(unsafe_code)]` in `rime-core`). It pairs RandomX v1 CPU mining with dual stateless NIST post-quantum signatures by default: Vault outputs require both `ML-DSA-65` (FIPS 204) and `SLH-DSA-SHAKE-128s` (FIPS 205), over hybrid `X25519 + ML-KEM-768` encrypted P2P transport. A separate 2% optimization contest (`F0`) has zero weight in fork choice.

[Website](https://rime.network) · [Live Explorer](https://rime.network/explorer) · [Desktop Wallet](https://github.com/rime-network/rime-wallet/releases) · [AnTT Formal Proofs](formal/antt/README.md) · [PQ Benchmarks](docs/benchmarks.md) · [L1 Comparison](docs/comparison.md) · [RFC 0003](docs/rfc/0003-mainnet-fair-launch.md) · [Discord](https://discord.gg/rXW9MAfXR)

This release joins the T0 public testnet (`testnet-t0r1`, addresses start with `trime1`). Use a fresh test wallet: T0 may reset, its coins have no value, and the code is unaudited. See [known issues](docs/known-issues.md).

## Install

On Linux or macOS, install the latest prebuilt release (checksums are verified):

```sh
curl -sSf https://rime.network/install.sh | sh
```

On Windows, or to inspect the archives yourself, download from [Releases](https://github.com/rime-network/rime/releases). To build from source instead, follow the next section.

## Build and mine

Use Rust 1.89+ and CMake. From the repository root, run

```sh
cargo build --release
export PATH="$PWD/target/release:$PATH"
rime new miner.wallet
rime node --peer seed.rime.network:9333 --mine miner.wallet --threads 2
```

Light mining uses about 256 MiB per thread. Add `--fast` to build a shared 2 GiB dataset on all cores for roughly 6× the speed. The node verifies blocks found in fast mode in light mode before acceptance.

Leave the node running. In each new terminal, use the same directory and repeat the PATH export. Node data defaults to `./testnet-t0r1`. To override it, set the same `RIME_DIR` in every terminal before starting. Wallet paths are separate. Local commands find the running node through its data directory.

## Pool mining and pool RPC

You can mine on compatible `rx/rime` Stratum pools directly from the official open-source Rust `rime` binary (`v0.3.6+`) on macOS, Linux, and Windows with no closed-source miner binaries:

```sh
rime pool-mine --pool rime.koboldpool.com:4300 --address <your_trime1_addr> --threads 4
```

Independent community testnet pool: [Kobold Pool](https://koboldpool.com/rime/) (`rime.koboldpool.com:4300` PPLNS / `4310` Solo, testnet only).

To run your own mining pool against a synced local node, attach the built-in JSON-RPC 2.0 server (`getblockchaininfo`, `getblocktemplate`, `submitblock`, `getblockhash`, `getblock`, `validateaddress`). See the full [Pool Operator Guide](docs/pool-operator-guide.md) for JSON-RPC examples and the `rx/rime` Stratum wire specification:

```sh
rime pool-rpc --payout <your_trime1_addr> --listen 127.0.0.1:8332 --token-file /path/to/secret
```

## Benchmarks and protocol comparison

Reproduce release-mode timings for all five active pure-Rust post-quantum signature algorithms (`fips204` + `fips205`) on your own hardware:

```sh
cargo run --release -p rime-core --example pq_bench
```

On a single ARM64 core, verifying a full `2,000,000 WU` block of 142 dual-signature Vault transactions (`13,267 B` witness each) takes roughly `290 ms` against a `120 s` target block interval. See [docs/benchmarks.md](docs/benchmarks.md) (and [Discussion #5](https://github.com/rime-network/rime/discussions/5) for x86-64 `vcost` calibration) and [docs/comparison.md](docs/comparison.md) for a side-by-side matrix against Bitcoin, Monero, Kaspa, QRL, and Ethereum.

## Check balances and send

```sh
rime status
rime balance miner.wallet
rime new recipient.wallet
rime address recipient.wallet
```

Mining rewards mature after 100 blocks. To get test coins sooner, use the faucet at https://faucet.rime.network. Once funds are available, replace `<address>` with the first line printed by the address command.

```sh
rime send miner.wallet <address> 1
rime balance recipient.wallet
```

Vault requires both ML-DSA-65 and SLH-DSA-128s by default. Forgery requires breaking both. Use `rime address recipient.wallet 0 --standard` to opt into either signature. Spend Standard funds with `daily` for fast payments or `backup` for emergencies as the last argument to `send`.

Use a fresh index for each payment. Keep the wallet’s `.exposed` log. Never receive at an address that has signed a spend or an off-chain message.

## Enter a puzzle

Run `rime puzzle status` and wait for a commit window. Round 0 is closed. Each round lasts 180 blocks (about 6 hours) and uses 16,384 points; the [whitepaper](docs/whitepaper.md#83-puzzle-track-rules) gives the rules. For a local devnet with 60-block rounds, build with `cargo build --release --features devnet`.

```sh
# One-command automatic solver, commit, and reveal loop (v0.3.7+):
rime puzzle auto miner.wallet 30 --watch

# Or run each step manually:
rime puzzle instance points.json
rime puzzle solve points.json tour.bin 10
rime puzzle score points.json tour.bin
rime puzzle commit miner.wallet tour.bin
rime puzzle jobs miner.wallet
rime puzzle leaderboard
```

Commit a tour strictly shorter than the strip baseline while the same window is open. The wallet pre-signs a reveal locked to the first reveal block. The prize address never signs the entry. Keep the node online through the reveal window. It saves scheduled reveals across restarts and retries after reorganizations.

Use the round number from `jobs` with `rime puzzle leaderboard <round>` and, after settlement, `rime puzzle result <round>`. Add `--json` to any puzzle command.

## Desktop app, local wallet, and faucet

A native cross-platform desktop client (Tauri v2 for macOS, Windows, and Linux) lives in [rime-network/rime-wallet](https://github.com/rime-network/rime-wallet). It embeds the Rust wallet and node over IPC with no local HTTP port.

From the CLI, you can also open the local web wallet and node console (binds to loopback only and opens your default browser on macOS, Linux, and Windows; pass `--no-open` on headless machines):

```sh
rime wallet miner.wallet
```

Or run `rime wallet` with no file argument to use `<data-dir>/wallet`, where you can create or restore a 24-word wallet, check Vault and Standard balances, preview fees, send transfers, and pause or resume mining. Keep the printed access link private.

To run a local faucet with the node running:

```sh
rime faucet miner.wallet --listen 127.0.0.1:8335 --amount 10
```

The faucet at `http://127.0.0.1:8335` pays 10 RIME per claim from the funded Vault wallet.

## More

- [rime.network](https://rime.network), [Live Explorer](https://rime.network/explorer), [Discord](https://discord.gg/rXW9MAfXR), and [@rime_network](https://x.com/rime_network) on X
- [PQ Benchmarks](docs/benchmarks.md), [L1 Comparison](docs/comparison.md), [AnTT Formal Proofs](formal/antt/README.md), and [zero-dependency F0 starter solver](examples/f0_starter.py)

<sub>Registry verification: pqb-verify-143</sub>
- [FAQ](docs/faq.md) and [known issues](docs/known-issues.md)
- [Security policy](SECURITY.md) and [code of conduct](CODE_OF_CONDUCT.md)
- [Whitepaper](docs/whitepaper.md), [RFC 0001](docs/rfc/0001-public-testnet.md) (public testnet), [RFC 0002](docs/rfc/0002-t1-consensus.md) (consensus before T1), [RFC 0003](docs/rfc/0003-mainnet-fair-launch.md) (mainnet fair-launch draft)

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
