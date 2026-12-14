#!/bin/sh
# Installs the latest rime release for Linux or macOS.
# Usage: curl -sSf https://rime.network/install.sh | sh
# Set RIME_VERSION to pin a release and RIME_INSTALL_DIR to choose where rime goes (default ~/.local/bin).
set -eu

repo=shimotsuki-ren/rime
dir=${RIME_INSTALL_DIR:-$HOME/.local/bin}

fail() { echo "install.sh: $*" >&2; exit 1; }

case "$(uname -s)" in
  Linux) os=unknown-linux-gnu ;;
  Darwin) os=apple-darwin ;;
  *) fail "unsupported system $(uname -s); on Windows, download the zip from https://github.com/$repo/releases" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) fail "unsupported CPU $(uname -m)" ;;
esac

version=${RIME_VERSION:-$(curl -sSf "https://api.github.com/repos/$repo/releases?per_page=1" |
  sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)}
[ -n "$version" ] || fail "could not find the latest release"

name="rime-$version-$arch-$os"
url="https://github.com/$repo/releases/download/$version"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "downloading $name"
curl -sSfL -o "$tmp/$name.tar.gz" "$url/$name.tar.gz"
curl -sSfL -o "$tmp/SHA256SUMS" "$url/SHA256SUMS"

expected=$(grep " $name.tar.gz\$" "$tmp/SHA256SUMS" | cut -d ' ' -f 1)
if command -v sha256sum > /dev/null; then
  actual=$(sha256sum "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
else
  actual=$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
fi
[ -n "$expected" ] && [ "$expected" = "$actual" ] || fail "checksum mismatch for $name.tar.gz"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dir"
install -m 755 "$tmp/$name/rime" "$dir/rime"
echo "installed rime $version to $dir/rime"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "add $dir to your PATH, for example: export PATH=\"$dir:\$PATH\"" ;;
esac
cat <<EOF

next steps:
  rime new miner.wallet
  rime node --peer seed.rime.network:9333 --mine miner.wallet
test coins: https://faucet.rime.network
EOF
