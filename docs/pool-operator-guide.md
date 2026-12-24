# Rime Network Pool Operator Guide (`v0.3.8-t0r1`)

This document specifies how to run a Rime mining pool against a local `rime node` using the built-in JSON-RPC 2.0 daemon (`rime pool-rpc`) and how to speak the `rx/rime` Stratum protocol supported by the official open-source miners (`rime pool-mine` and Rime Desktop Wallet `v0.3.7+`).

## 1. Prerequisites and Node Setup

Download the latest release binary and verify `SHA256SUMS` from:
`https://github.com/rime-network/rime/releases`

1. Create a pool payout wallet (Vault dual-PQ address recommended for long-term keys, or Standard single-PQ):

```bash
rime new pool.wallet
rime address pool.wallet
```

2. Run a synced node in one process (systemd service recommended):

```bash
rime node --peer seed.rime.network:9333
```

3. Start the JSON-RPC 2.0 pool server against the local running node:

```bash
printf '%s\n' "$(openssl rand -hex 32)" > /etc/rime/rpc.token
chmod 600 /etc/rime/rpc.token

rime pool-rpc \
  --payout <your_trime1_payout_address> \
  --listen 127.0.0.1:8332 \
  --token-file /etc/rime/rpc.token
```

Security note: `rime pool-rpc` refuses to bind to any non-loopback address unless `--token` or `--token-file` is provided. Use `--token-file` in production so the secret does not appear in process listings (`ps`). When a token is configured, send `Authorization: Bearer <secret>` on every `POST /` request.

## 2. JSON-RPC 2.0 Methods (`POST /`)

All methods accept standard JSON-RPC 2.0 payloads (`{"jsonrpc":"2.0","id":1,"method":"...","params":[...]}`) up to 8 MiB.

### `getblockchaininfo`
Returns current chain height, tip hash (48-byte BLAKE3-384 hex, 96 chars), next block work difficulty, peer count, mempool size, and total supply (in atomic units; `1 RIME = 100,000,000` atomic units).

```bash
curl -s -H "Authorization: Bearer $(cat /etc/rime/rpc.token)" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getblockchaininfo","params":[]}' \
  http://127.0.0.1:8332/
```

Response `result`:
```json
{
  "chain": "testnet-t0r1",
  "blocks": 6070,
  "bestblockhash": "<96-char hex>",
  "difficulty": 42055,
  "peers": 3,
  "mempool_txs": 0,
  "supply": 29743000000000
}
```

### `getblocktemplate`
Returns a fresh unsolved block template, the active RandomX key (`pow_key`), the 48-byte big-endian block target, the 268-byte encoded header (`header_hex`), the full encoded block (`block_hex`), and `longpollid` (the current tip hash for BIP-22 long-polling). Pass an optional `[address]` string or BIP-22 object `[{"longpollid":"<prev_tip>","address":"<optional_trime1>"}]` to block up to 30 seconds until a new tip arrives instead of tight polling.

```bash
curl -s -H "Authorization: Bearer $(cat /etc/rime/rpc.token)" \
  -d '{"jsonrpc":"2.0","id":2,"method":"getblocktemplate","params":[{"longpollid":"<previous_tip_hex>"}]}' \
  http://127.0.0.1:8332/
```

Key `result` fields:
- `height`: block height being mined (`u32`)
- `previousblockhash`: 48-byte parent block hash (96 hex chars)
- `longpollid`: 48-byte current tip hash (pass back in `getblocktemplate` to wait up to 30s for the next block)
- `bits`: compact target (8 hex chars)
- `target`: full 48-byte big-endian target (96 hex chars)
- `difficulty`: expected hashes per block (`u64`)
- `pow_key`: 48-byte RandomX seed hash for the current epoch (96 hex chars)
- `nonce_offset`: `68` (byte offset of the 8-byte little-endian `nonce` inside `header_hex` and the start of `block_hex`)
- `header_hex`: 268-byte serialized block header (536 hex chars)
- `block_hex`: full serialized block (starts with the same 268-byte header)
- `coinbasevalue`: block reward + fees in atomic units (`1 RIME = 1e8`)
- `tx_count`: number of transactions in the template (including coinbase)

### `submitblock`
Validates and broadcasts a solved block. Patch the winning 8-byte little-endian nonce into `block_hex` at byte offset `68` (`hex` chars `136..152`), then submit:

```bash
curl -s -H "Authorization: Bearer $(cat /etc/rime/rpc.token)" \
  -d '{"jsonrpc":"2.0","id":3,"method":"submitblock","params":["<solved_block_hex>"]}' \
  http://127.0.0.1:8332/
```

Returns `"result": null` on acceptance, or error code `-25` with a rejection reason string.

### `getblockhash`
Returns the canonical main-chain 48-byte block hash at `<height>`, or error `-8` if out of range.

```bash
curl -s -H "Authorization: Bearer $(cat /etc/rime/rpc.token)" \
  -d '{"jsonrpc":"2.0","id":4,"method":"getblockhash","params":[6070]}' \
  http://127.0.0.1:8332/
```

### `getblock`
Returns canonical block metadata, `confirmations`, and `tx` txid list for a 48-byte (96 hex char) block hash. Returns JSON-RPC error `-5` (`"block not found"`) if the block was orphaned or unknown, which lets payout engines detect uncles/orphans cleanly.

```bash
curl -s -H "Authorization: Bearer $(cat /etc/rime/rpc.token)" \
  -d '{"jsonrpc":"2.0","id":5,"method":"getblock","params":["<96-char-block-hash>"]}' \
  http://127.0.0.1:8332/
```

### `validateaddress`
Validates a Bech32m address (`trime1...` on testnet, `rime1...` on mainnet) without requiring a running node.

```bash
curl -s -H "Authorization: Bearer $(cat /etc/rime/rpc.token)" \
  -d '{"jsonrpc":"2.0","id":6,"method":"validateaddress","params":["trime1..."]}' \
  http://127.0.0.1:8332/
```

## 3. PoW Hashing and `rx/rime` Stratum Protocol

Rime uses RandomX (`rx/rime`) over the 268-byte serialized block header:
- **Hash input**: the 268-byte `header_hex` with the miner's nonce written at byte offset `68`.
- **RandomX key**: the 48-byte `pow_key` returned by `getblocktemplate`.
- **Hash output**: 32-byte RandomX digest. A header meets the block target when the 32-byte digest (zero-padded / compared against the 48-byte big-endian block target) is `<= target`.

The official open-source Stratum miners (`rime pool-mine` and Rime Desktop Wallet `v0.3.7+`) speak standard XMRig-style newline-delimited JSON-RPC over TCP:

1. **Client `login`**:
```json
{"id":1,"jsonrpc":"2.0","method":"login","params":{"login":"<trime1_addr>","pass":"x","agent":"rime/0.3.7"}}
```

2. **Server `login` response / `job` push**:
```json
{
  "id": 1,
  "jsonrpc": "2.0",
  "result": {
    "id": "<session_id>",
    "job": {
      "job_id": "<job_id>",
      "blob": "<268-byte header_hex>",
      "seed_hash": "<48-byte pow_key hex>",
      "target": "<8-byte little-endian share target hex>",
      "height": 6070,
      "nonce_offset": 68,
      "nonce_size": 4
    }
  }
}
```
Notes on `job` fields:
- `nonce_offset` defaults to `68` and `nonce_size` may be `4` (4-byte LE nonce, with bytes `72..76` carrying pool extra-nonce or zeros) or `8` (full 8-byte LE nonce). Both are supported by `rime pool-mine`.
- `target` supports standard 4-byte (`u32` LE) or 8-byte (`u64` LE) XMRig compact share targets (compared against the last 4 or 8 bytes of the 32-byte RandomX hash as little-endian unsigned integers).

3. **Client `submit`**:
```json
{"id":2,"jsonrpc":"2.0","method":"submit","params":{"id":"<session_id>","job_id":"<job_id>","nonce":"<hex>","result":"<32-byte hash hex>"}}
```

## 4. Testing Your Pool with the Official Open-Source Miner

Verify share submission and acceptance directly against your Stratum port using the official Rust binary:

```bash
rime pool-mine \
  --pool <your-pool-host>:<port> \
  --address <your_trime1_addr> \
  --threads 4 \
  --max-shares 3
```

You should see `[pool-mine] share ACCEPTED` within seconds once difficulty is tuned.

## 5. Getting Listed

Once your testnet pool is live and accepting shares from `rime pool-mine`, share your pool URL and Stratum endpoints in `#mining-and-pools` on Discord (`https://discord.gg/rXW9MAfXR`) or open an issue/PR to be listed under Community Testnet Pools on `https://rime.network/mine`.
