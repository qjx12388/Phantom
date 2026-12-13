#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

if ! command -v cargo-ndk >/dev/null 2>&1; then
  echo "cargo-ndk is required (cargo install cargo-ndk) along with Android NDK." >&2
  exit 1
fi

rustup target add aarch64-linux-android x86_64-linux-android
cargo ndk -t arm64-v8a -t x86_64 -o apps/android/app/src/main/jniLibs build --release -p phantom-mobile
