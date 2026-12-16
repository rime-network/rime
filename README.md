# Rime

Rime is a quantum-resistant proof-of-work chain written in Rust. It uses a UTXO ledger, RandomX mining and two post-quantum signature schemes: the default address, Vault, requires both ML-DSA-65 and SLH-DSA-128s. A separate optimization contest awards up to 2% of the block subsidy and has no role in fork choice.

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

- [rime.network](https://rime.network) and [@rime_network](https://x.com/rime_network) on X
- [FAQ](docs/faq.md) and [known issues](docs/known-issues.md)
- [Security policy](SECURITY.md) and [code of conduct](CODE_OF_CONDUCT.md)
- [Whitepaper](docs/whitepaper.md), [RFC 0001](docs/rfc/0001-public-testnet.md) (public testnet), [RFC 0002](docs/rfc/0002-t1-consensus.md) (consensus before T1)

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
