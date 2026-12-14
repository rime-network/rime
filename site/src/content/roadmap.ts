export const overview = {
  label: 'Rust / v0.4',
  title: 'Roadmap and status',
  intro: 'Progress follows the milestones and exit criteria in section 13 of the whitepaper. T0 is a resettable public testnet with no economic value. After the remaining work in RFC 0001, T1 starts with a new genesis and no carried balances.',
}

interface Milestone {
  id: string
  title: string
  status: 'Complete' | 'Partial' | 'Incomplete'
  detail: string
}

export const milestones: Milestone[] = [
  {
    id: 'M0', title: 'Specification freeze and test vectors', status: 'Incomplete',
    detail: 'Freeze the v1.0 specification and compare encoding and hash vectors across two independent implementations. The whitepaper is currently a v0.4 draft.',
  },
  {
    id: 'M1', title: 'Encoding, cryptography and policies', status: 'Partial',
    detail: 'Signatures and spending policies have experimental implementations. The full scope includes a static analyzer, property tests for encoding round trips and witness bounds, and fuzzing.',
  },
  {
    id: 'M2', title: 'Benchmarks', status: 'Partial',
    detail: 'Partial desktop tests on an M4 cover signing, verification, RandomX and TSP solving. Tests on x86, phones and WASM are pending. The vcost weights need recalibration.',
  },
  {
    id: 'M3', title: 'Consensus, PoW and a local devnet', status: 'Complete',
    detail: 'rime demo produces blocks, spends via both Standard branches and Vault and demonstrates sunset. It uses standard RandomX parameters.',
  },
  {
    id: 'M4', title: 'Networking, sync, snapshots and pruning', status: 'Partial',
    detail: 'Multi-node sync and fork switching work over connections encrypted with a hybrid X25519 + ML-KEM-768 handshake. Compact blocks, snapshot sync and pruning remain unimplemented.',
  },
  {
    id: 'M5', title: 'Puzzle track, light client and browser wallet', status: 'Partial',
    detail: 'F0 contests, automatic reveals and settlement work on devnet. The light client and browser wallet are pending.',
  },
  {
    id: 'M6', title: 'Share chain and reference miner', status: 'Partial',
    detail: 'The CLI supports light and fast mining. The local dashboard can pause and resume mining. The share chain is still planned.',
  },
  {
    id: 'M7', title: 'External audit', status: 'Incomplete',
    detail: 'The audit covers cryptographic wrappers, consensus and P2P. Mainnet will be considered only after all findings are resolved.',
  },
]
