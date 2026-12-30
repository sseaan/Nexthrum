#!/usr/bin/env bash
# Run the stream-path benchmark against isolated checkouts.
#
# Never touches the real app data, real Gotify servers, or the system keychain:
# only loopback 127.0.0.1 servers and process temp dirs are used.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

MODE="baseline"
BASELINE_COMMIT="${BASELINE_COMMIT:-527b020}"
MESSAGES=500
DUPLICATE_EVERY=10
ROUNDS=5
WARMUP=1
POLL_INTERVALS="200,1"
OUTPUT_JSON=""
OUTPUT_MD=""
BASELINE_JSON="$REPO_ROOT/docs/benchmarks/stream-baseline.json"
BASELINE_MD="$REPO_ROOT/docs/benchmarks/stream-baseline.md"
NEW_JSON="$REPO_ROOT/docs/benchmarks/stream-new.json"
NEW_MD="$REPO_ROOT/docs/benchmarks/stream-new.md"
COMPARE_MD="$REPO_ROOT/docs/benchmarks/stream-comparison.md"
KEEP_TMP=0

usage() {
  cat <<'EOF'
Usage: tools/stream-benchmark/run.sh [options]

Options:
  --mode baseline|new|both     Which implementation to benchmark (default: baseline)
  --commit <rev>               Baseline git revision (default: 527b020)
  --messages <n>               Unique messages in the burst (default: 500, max 1000)
  --duplicate-every <n>        Resend every nth frame as a duplicate (default: 10)
  --rounds <n>                 Measured rounds (default: 5)
  --warmup <n>                 Warmup rounds (default: 1)
  --poll-intervals <csv>       Baseline simulated old-host poll intervals ms (default: 200,1)
  --output-json <path>         Report JSON path (single-mode only)
  --output-md <path>           Report Markdown path (single-mode only)
  --keep-temp                  Keep temporary checkouts (prints path)
  -h, --help                   Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode) MODE="$2"; shift 2 ;;
    --commit) BASELINE_COMMIT="$2"; shift 2 ;;
    --messages) MESSAGES="$2"; shift 2 ;;
    --duplicate-every) DUPLICATE_EVERY="$2"; shift 2 ;;
    --rounds) ROUNDS="$2"; shift 2 ;;
    --warmup) WARMUP="$2"; shift 2 ;;
    --poll-intervals) POLL_INTERVALS="$2"; shift 2 ;;
    --output-json) OUTPUT_JSON="$2"; shift 2 ;;
    --output-md) OUTPUT_MD="$2"; shift 2 ;;
    --keep-temp) KEEP_TMP=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

case "$MODE" in
  baseline|new|both) ;;
  *) echo "invalid --mode: $MODE (expected baseline, new, or both)" >&2; exit 2 ;;
esac
if [[ -n "$OUTPUT_JSON" && "$MODE" == "both" ]]; then
  echo "--output-json cannot be used with --mode both" >&2
  exit 2
fi
if [[ -n "$OUTPUT_JSON" ]]; then
  BASELINE_JSON="$OUTPUT_JSON"
  NEW_JSON="$OUTPUT_JSON"
fi
if [[ -n "$OUTPUT_MD" ]]; then
  BASELINE_MD="$OUTPUT_MD"
  NEW_MD="$OUTPUT_MD"
fi

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/nexthrum-stream-bench.XXXXXX")"
cleanup() {
  if [[ "$KEEP_TMP" == "1" ]]; then
    echo "kept temp checkout: $TMP_ROOT" >&2
  else
    rm -rf "$TMP_ROOT"
  fi
}
trap cleanup EXIT

TARGET_ROOT="${BENCH_TARGET_DIR:-/tmp/nexthrum-stream-bench-target}"
RUSTC_VERSION="$(rustc --version 2>/dev/null || echo unknown)"
BIN=""

stage_harness() {
  local mode="$1"
  local dest="$2"
  cp -R "$SCRIPT_DIR/harness" "$dest"
  cp "$dest/Cargo.$mode.toml" "$dest/Cargo.toml"
  rm -f "$dest/Cargo.baseline.toml" "$dest/Cargo.new.toml"
}

run_harness_env() {
  local output="$1"
  shift
  local home_dir="$TMP_ROOT/empty-home-$RANDOM"
  local tmp_dir="$TMP_ROOT/tmp-$RANDOM"
  mkdir -p "$home_dir" "$tmp_dir"
  # Empty HOME + dedicated TMPDIR guarantee no real app data / keychain paths.
  env -i \
    HOME="$home_dir" \
    TMPDIR="$tmp_dir" \
    PATH="/usr/bin:/bin:/usr/sbin:/sbin" \
    "$BIN" "$@" \
    --rustc-version "$RUSTC_VERSION" \
    --output "$output"
}

run_baseline() {
  local report="$TMP_ROOT/report-baseline.json"
  local src="$TMP_ROOT/baseline-src"
  mkdir -p "$src"
  git -C "$REPO_ROOT" archive "$BASELINE_COMMIT" | tar -x -C "$src"
  if [[ ! -f "$src/crates/nexthrum-ffi/src/lib.rs" ]]; then
    echo "baseline archive missing crates/nexthrum-ffi" >&2
    exit 1
  fi
  stage_harness baseline "$src/tools/stream-benchmark-harness"
  # Only the temporary checkout's workspace manifest is modified.
  python3 - "$src/Cargo.toml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
needle = "members = ["
if needle not in text:
    raise SystemExit("workspace members block not found in temporary Cargo.toml")
text = text.replace(needle, needle + '\n    "tools/stream-benchmark-harness",', 1)
open(path, "w", encoding="utf-8").write(text)
PY

  local mode_target="$TARGET_ROOT/baseline"
  CARGO_TARGET_DIR="$mode_target" cargo build --manifest-path "$src/Cargo.toml" -p stream-benchmark-harness --release
  BIN="$mode_target/release/stream-benchmark-harness"
  run_harness_env "$report" \
    --commit "$BASELINE_COMMIT" \
    --messages "$MESSAGES" \
    --duplicate-every "$DUPLICATE_EVERY" \
    --rounds "$ROUNDS" \
    --warmup "$WARMUP" \
    --poll-intervals "$POLL_INTERVALS"

  mkdir -p "$(dirname "$BASELINE_JSON")" "$(dirname "$BASELINE_MD")"
  cp "$report" "$BASELINE_JSON"
  python3 "$SCRIPT_DIR/summarize.py" baseline "$BASELINE_JSON" "$BASELINE_MD"
  echo "wrote $BASELINE_JSON" >&2
  echo "wrote $BASELINE_MD" >&2
}

run_new() {
  local report="$TMP_ROOT/report-new.json"
  local src="$TMP_ROOT/new-src"
  mkdir -p "$src/crates" "$src/tools"
  for crate in nexthrum-core nexthrum-gotify nexthrum-storage nexthrum-client; do
    if [[ ! -d "$REPO_ROOT/crates/$crate" ]]; then
      echo "missing crates/$crate; new client not ready" >&2
      exit 1
    fi
    cp -R "$REPO_ROOT/crates/$crate" "$src/crates/$crate"
  done
  if [[ ! -f "$src/crates/nexthrum-client/src/lib.rs" ]] ||
     ! grep -q "pub fn start_loopback" "$src/crates/nexthrum-client/src/lib.rs"; then
    echo "crates/nexthrum-client does not expose Client::start_loopback yet; new client not ready" >&2
    exit 1
  fi
  if grep -R "nexthrum-ffi" -n "$src/crates/nexthrum-client/Cargo.toml"; then
    echo "unexpected nexthrum-ffi dependency in new client" >&2
    exit 1
  fi
  if [[ -f "$REPO_ROOT/Cargo.lock" ]]; then
    cp "$REPO_ROOT/Cargo.lock" "$src/Cargo.lock"
  fi
  cat > "$src/Cargo.toml" <<'EOF'
[workspace]
members = [
    "crates/nexthrum-core",
    "crates/nexthrum-gotify",
    "crates/nexthrum-storage",
    "crates/nexthrum-client",
    "tools/stream-benchmark-harness",
]
resolver = "2"
EOF
  stage_harness new "$src/tools/stream-benchmark-harness"
  local mode_target="$TARGET_ROOT/new"
  CARGO_TARGET_DIR="$mode_target" cargo build --manifest-path "$src/Cargo.toml" -p stream-benchmark-harness --release
  BIN="$mode_target/release/stream-benchmark-harness"

  local revision
  revision="$(git -C "$REPO_ROOT" rev-parse --short HEAD 2>/dev/null || echo unknown)+working-tree"
  run_harness_env "$report" \
    --revision "$revision" \
    --messages "$MESSAGES" \
    --duplicate-every "$DUPLICATE_EVERY" \
    --rounds "$ROUNDS" \
    --warmup "$WARMUP"

  mkdir -p "$(dirname "$NEW_JSON")" "$(dirname "$NEW_MD")"
  cp "$report" "$NEW_JSON"
  python3 "$SCRIPT_DIR/summarize.py" new "$NEW_JSON" "$NEW_MD"
  echo "wrote $NEW_JSON" >&2
  echo "wrote $NEW_MD" >&2
}

if [[ "$MODE" == "baseline" || "$MODE" == "both" ]]; then
  run_baseline
fi
if [[ "$MODE" == "new" || "$MODE" == "both" ]]; then
  run_new
fi
if [[ "$MODE" == "both" ]]; then
  python3 "$SCRIPT_DIR/compare.py" "$BASELINE_JSON" "$NEW_JSON" "$COMPARE_MD"
  echo "wrote $COMPARE_MD" >&2
fi
