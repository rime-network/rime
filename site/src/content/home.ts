import { warning } from './shared'

export const tagline = 'A PoW UTXO chain built on more than one hardness assumption.'

export const principle = {
  label: '01 / Signature policy',
  title: 'What if lattice signatures fail?',
  text: 'Vault, the default address, requires both ML-DSA-65 and SLH-DSA-128s. An attacker must break both schemes to forge a spend.',
  note: 'Opt into Standard for fast ML-DSA spends and an emergency SLH-DSA branch. Either signature can spend the funds.',
  link: 'Read the threat model',
  to: '/whitepaper#sec-3',
}

export const mining = {
  label: '02 / Dual-track mining',
  title: 'Hashpower selects the chain. Algorithms solve puzzles.',
  tracks: [
    {
      share: '98%',
      title: 'Hashpower track',
      text: 'RandomX runs on an ordinary laptop. Nodes follow the valid chain with the most cumulative work.',
      link: 'Run a node',
      to: '/mine',
    },
    {
      share: '2%',
      title: 'Puzzle track',
      text: 'Each 180-block round rewards up to five distinct scores. Vacant shares stay unminted. Rankings have no effect on fork choice.',
      link: 'See the puzzle rules',
      to: '/puzzle',
    },
  ],
}

export const machine = {
  label: '03 / Machine readability',
  title: 'Programs can read transactions directly.',
  text: 'Integers have fixed widths and use little-endian encoding. Transactions state their fees. Programs can determine spending conditions, witness size limits and verification costs without running the policy.',
  link: 'See the encoding rules',
  to: '/whitepaper#sec-11',
  sizes: [['input', '56 B'], ['output', '57 B'], ['header', '268 B']],
}

export const status = {
  label: '04 / Status',
  title: 'Still experimental.',
  text: 'The T0 public testnet is running: mine from a laptop, claim test coins at faucet.rime.network, and enter puzzle rounds. T0 can be reset at any time and uses plaintext transport. T1 starts from a new genesis.',
  note: warning,
  link: 'View the roadmap',
  to: '/roadmap',
}
