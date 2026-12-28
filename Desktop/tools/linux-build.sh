#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export DELTATORX_VERSION=${DELTATORX_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)}
[[ "$DELTATORX_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
if [[ "${1:-}" != --staged ]]; then bash tools/linux-engines.sh; fi
cargo build --workspace --locked --release
out=dist/DeltaTorX
mkdir -p dist/release
rm -rf "$out"
mkdir -p "$out"
cp -R vendor/linux "$out/engines"
install -m755 target/release/{deltatorx,deltatorx-cli} linux/install.sh "$out/"
cp ../LICENSE linux/README.md linux/io.horvickk.DeltaTorX.desktop "$out/"
python3 tools/notices.py "$(rustc -vV | sed -n 's/^host: //p')"
"$out/deltatorx-cli" --version | grep -Fx "DeltaTorX $DELTATORX_VERSION"
"$out/deltatorx" --self-test
name="deltatorx-v$DELTATORX_VERSION-linux-$(uname -m).tar.gz"
tar -C dist -czf "dist/release/$name" DeltaTorX
sha256sum "dist/release/$name"
