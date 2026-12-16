# Security policy

This codebase is unaudited. Test coins have no value, and the testnet may be reset at any time. Do not import seeds or keys that protect real funds.

## Reporting a vulnerability

Report privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Please do not open a public issue for anything that could let someone

- create coins, spend coins they do not own, or bypass a signature or policy check,
- make nodes accept an invalid block or reject a valid one (consensus splits),
- crash, stall, or exhaust the memory of a node or the faucet from the network,
- read a wallet seed, a passphrase, or the local RPC cookie, or
- break the encrypted peer handshake.

Include the output of `rime version`, steps to reproduce, and the impact you expect. A minimal test case or a patch is welcome.

## What to expect

The maintainer is a single pseudonymous volunteer. Expect an acknowledgement within a few days. Fixes ship as a new release; a consensus fix on the testnet may ship with a reset instead. Reporters are credited in the release notes unless they prefer otherwise. There is no bug bounty.

## Scope

In scope: everything under the `rime-network` organization, including the node, CLI wallet, desktop wallet (`rime-wallet`), faucet, and specifications. Already known limitations are listed in [docs/known-issues.md](docs/known-issues.md); reports that show they are worse than described are still useful.

Out of scope: rented hashpower attacks on the testnet (a small chain cannot prevent them), social engineering, and issues in third-party services such as GitHub or the domain registrar.
