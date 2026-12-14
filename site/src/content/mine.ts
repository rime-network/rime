export const overview = {
  label: 'RandomX / PoW',
  title: 'Mining and running a node',
  intro: 'The hashpower track uses CPU and memory for standard RandomX v1 proof of work and receives 98% of the block subsidy, initially 49 RIME per block. Nodes select the valid chain with the most cumulative work.',
}

export const equipment = [
  'An ordinary laptop is enough. The node defaults to RandomX light mode, using about 256 MiB per thread plus 256 MiB for verification.',
  'Add --fast for roughly 6× the speed. All cores build a shared 2 GiB dataset. The node verifies blocks found in fast mode in light mode before acceptance.',
]

export const setup = {
  title: 'Join the T0 testnet',
  intro: 'On Linux or macOS, the first line installs a prebuilt release and verifies its checksum. On Windows, download the zip from GitHub Releases. To build from source instead, use Rust 1.89 or later with CMake.',
  build: 'curl -sSf https://rime.network/install.sh | sh\n\n# or build from source\ngit clone https://github.com/shimotsuki-ren/rime.git && cd rime\ncargo build --release',
  path: 'The commands below assume rime is on your PATH. You can also replace rime with ./target/release/rime in each command.',
  warning: 'T0 uses plaintext TCP and the network may be reset at any time. Write down the recovery phrase that rime new prints. Test coins have no value. Use a fresh wallet.',
  terminals: [
    {
      title: 'Terminal 1 · Create a wallet and mine',
      text: 'The node connects to the seed node and keeps its data in ./testnet-t0. Leave this terminal running.',
      commands: 'rime new a.wallet\nrime node --peer seed.rime.network:9333 --mine a.wallet --threads 2',
    },
    {
      title: 'Terminal 2 · Check node status',
      text: 'While the node runs, status, balance and send use it automatically.',
      commands: 'rime status\nrime balance a.wallet',
    },
    {
      title: 'Optional · Get test coins',
      text: 'Mining rewards mature after 100 blocks. To start sooner, paste the first address printed here into the faucet at faucet.rime.network.',
      commands: 'rime address a.wallet',
    },
    {
      title: 'Optional · Send a transfer',
      text: 'Replace <recipient-address>, including the brackets, with a trime1 address.',
      commands: 'rime send a.wallet <recipient-address> 1',
    },
  ],
}
