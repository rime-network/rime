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
  title: 'Run two devnet nodes locally',
  intro: 'Build rime from the repository root with Rust 1.89 or later. This example uses Homebrew to install CMake, which RandomX needs to compile.',
  build: 'brew install cmake\ncargo build --release',
  path: 'The commands below assume rime is on your PATH. You can also replace rime with ./target/release/rime in each command.',
  warning: 'The node uses plaintext TCP and wallet files are unencrypted. Use only for testing.',
  terminals: [
    {
      title: 'Terminal 1 · Create a wallet and mine',
      text: 'The first node uses the n1 directory. Leave this terminal running.',
      commands: 'rime new a.wallet\nRIME_DIR=n1 rime node --listen 127.0.0.1:9333 --mine a.wallet --threads 2',
    },
    {
      title: 'Terminal 2 · Connect to the first node',
      text: 'Give the second node its own RIME_DIR. To test across two computers, replace the loopback addresses with the corresponding local network IP addresses.',
      commands: 'RIME_DIR=n2 rime node --listen 127.0.0.1:9334 --peer 127.0.0.1:9333',
    },
    {
      title: 'Terminal 3 · Check node status',
      text: 'While the node runs, status, balance and send automatically use local RPC.',
      commands: 'RIME_DIR=n2 rime status',
    },
    {
      title: 'Optional · Test a transfer',
      text: 'Replace <recipient-address>, including the brackets, with a test address before running this command. Coinbase outputs become spendable after 10 blocks on devnet.',
      commands: 'RIME_DIR=n2 rime send a.wallet <recipient-address> 1',
    },
  ],
}
