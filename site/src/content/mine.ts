export const overview = {
  label: 'RandomX / CPU mining',
  title: 'Run a node. Mine a block.',
  intro: 'An ordinary laptop is enough to start. Rime uses standard RandomX v1 for proof of work. Miners receive 98% of the block subsidy, initially 49 RIME per block, plus transaction fees.',
}

export const equipment = [
  'Light mode is the default. It uses about 256 MiB per mining thread, plus 256 MiB for verification.',
  'Add --fast to build a shared 2 GiB dataset. On the reference laptop it mines about six times faster. The node checks every block in light mode before accepting it.',
]

export const setup = {
  title: 'Join the T0 testnet',
  intro: 'On Linux or macOS, the first line installs a prebuilt release and verifies its checksum. On Windows, download the zip from GitHub Releases. To build from source instead, use Rust 1.89 or later with CMake.',
  build: 'curl -sSf https://rime.network/install.sh | sh\n\n# or build from source\ngit clone https://github.com/shimotsuki-ren/rime.git && cd rime\ncargo build --release',
  path: 'The commands below assume rime is on your PATH. You can also replace rime with ./target/release/rime in each command.',
  terminals: [
    {
      title: 'Terminal 1 · Create a wallet and mine',
      text: 'Write down the 24-word recovery phrase that rime new prints. The node connects to the seed node and keeps its data in ./testnet-t0r1. Leave this terminal running.',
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
