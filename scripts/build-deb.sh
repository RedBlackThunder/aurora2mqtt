#!/usr/bin/env bash
# Build a static binary and the Debian package into dist/.
# Needs cargo-zigbuild, cargo-deb and zig (pip package "ziglang").
set -euo pipefail

target="${1:?usage: $0 <rust target triple>}"
cd "$(dirname "$0")/.."

# Reproducible timestamps inside the package.
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}"
export SOURCE_DATE_EPOCH

rustup target add "$target"
cargo zigbuild --release --locked --target "$target"
# The binary is already stripped by the release profile.
cargo deb --no-build --no-strip --target "$target" --output dist/
