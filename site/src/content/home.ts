export const tagline = 'Proof of work. Two post-quantum signatures by default.'

export const principle = {
  label: '01 / Signatures',
  title: 'Two signatures to spend.',
  text: 'Vault is the default address. Every spend needs a lattice-based signature and a hash-based signature, so if one scheme fails, the other still stands in the way of forgery.',
  note: 'Vault uses ML-DSA-65 and SLH-DSA-128s. The optional Standard address accepts either one, trading some protection for faster everyday payments.',
  link: 'Read the threat model',
  to: '/whitepaper#sec-3',
}

export const mining = {
  label: '02 / Block subsidy',
  title: 'Miners find blocks. Solvers shorten tours.',
  tracks: [
    {
      share: '98%',
      title: 'Proof of work',
      text: 'Mine with RandomX on an ordinary laptop. Nodes follow the valid chain with the most cumulative work.',
      link: 'Run a node',
      to: '/mine',
    },
    {
      share: '2%',
      title: 'Puzzles',
      text: 'Every 180 blocks, solvers race to find a shorter route through 16,384 points. Up to five distinct scores win a prize. Unclaimed shares are never minted. Puzzles never affect fork choice.',
      link: 'See the puzzle rules',
      to: '/puzzle',
    },
  ],
}

export const machine = {
  label: '03 / Encoding',
  title: 'Every output is 57 bytes.',
  text: 'Transactions state their fees. Integers have fixed widths. Each policy has one canonical encoding, so a program can list its spending conditions and bound the size and cost of a witness before running anything.',
  link: 'See the encoding rules',
  to: '/whitepaper#sec-11',
  sizes: [['input', '56 B'], ['output', '57 B'], ['header', '268 B']],
}

export const status = {
  label: '04 / Network',
  title: 'The public testnet is running.',
  text: 'Run a node, mine from a laptop or enter the current puzzle round.',
  faucet: 'https://faucet.rime.network',
  note: 'T1 will begin from a new genesis.',
  link: 'View the roadmap',
  to: '/roadmap',
}
