#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

TARGET="${1:-aarch64-apple-ios-sim}"
rustup target add "$TARGET"
cargo build --release -p phantom-mobile --target "$TARGET"
echo "Built libphantom_mobile.a at target/$TARGET/release/libphantom_mobile.a"
