#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

echo "=== Building Release Binaries (phantom, phantomd) ==="
cargo build --release -p phantom-desktop -p phantomd >/dev/null

PHANTOM_BIN="$ROOT/target/release/phantom"
PHANTOMD_BIN="$ROOT/target/release/phantomd"
GHOSTTY_BIN="/Applications/Ghostty.app/Contents/MacOS/ghostty"

echo
echo "=== 1. Binary Size Comparison ==="
for bin in "$PHANTOM_BIN" "$PHANTOMD_BIN" "$GHOSTTY_BIN"; do
  if [[ -f "$bin" ]]; then
    bytes=$(stat -f%z "$bin" 2>/dev/null || stat -c%s "$bin")
    mb=$(awk "BEGIN { printf \"%.2f MB\", $bytes / (1024*1024) }")
    printf "  %-48s %10s (%s bytes)\n" "$(basename "$bin")" "$mb" "$bytes"
  else
    printf "  %-48s (not found)\n" "$bin"
  fi
done

echo
echo "=== 2. Phantom VT Core Throughput & 100k-Line Memory Benchmark ==="
cargo bench -p phantom-vt --quiet
"$PHANTOM_BIN" --bench-vt

echo
echo "=== 3. Daemon (phantomd) Idle Footprint Measurement ==="
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT
"$PHANTOMD_BIN" --data-dir "$TMP_DIR" run --quic-addr 127.0.0.1:17420 --ws-addr 127.0.0.1:17421 >/dev/null 2>&1 &
DAEMON_PID=$!
sleep 0.6
if kill -0 "$DAEMON_PID" 2>/dev/null; then
  read -r rss_kb pcpu < <(ps -o rss=,pcpu= -p "$DAEMON_PID")
  rss_mb=$(awk "BEGIN { printf \"%.2f MB\", $rss_kb / 1024 }")
  echo "  phantomd idle RSS: $rss_mb (${rss_kb} KiB) | idle CPU: ${pcpu}%"
  kill "$DAEMON_PID" 2>/dev/null || true
  wait "$DAEMON_PID" 2>/dev/null || true
fi

if [[ -x "$GHOSTTY_BIN" ]]; then
  echo
  echo "=== 4. Local Ghostty Version ==="
  "$GHOSTTY_BIN" --version | head -n 6
fi
