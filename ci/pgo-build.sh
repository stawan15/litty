#!/bin/sh
# Build a Profile-Guided Optimization (PGO) binary for the host platform using the headless
# `litty bench` workload as training data.
#
# Usage: ci/pgo-build.sh
# Output: target/pgo/release/litty
# Requires llvm-profdata (Xcode command line tools on macOS, or rustup component
# llvm-tools-preview on Linux).
set -eu
cd "$(dirname "$0")/.."
ROOT=$(pwd)
PROFDATA=""
# Prefer the toolchain's own llvm-profdata: system/Xcode LLVM versions can be too old for the
# raw profile format emitted by the selected rustc.
SYSROOT=$(rustc --print sysroot)
PROFDATA=$(find "$SYSROOT" -name llvm-profdata -type f 2>/dev/null | head -1 || true)
if [ -z "$PROFDATA" ]; then
  echo "pgo-build: llvm-profdata not found (run: rustup component add llvm-tools-preview)" >&2
  exit 1
fi

TARGET_DIR="$ROOT/target/pgo"
INST_DIR="$ROOT/target/pgo-instrumented"
PROFILE_DIR="$ROOT/target/pgo-profile"
rm -rf "$PROFILE_DIR"
mkdir -p "$PROFILE_DIR"

echo "pgo-build: instrumented build" >&2
RUSTFLAGS="-Cprofile-generate=$PROFILE_DIR" CARGO_TARGET_DIR="$INST_DIR" cargo build --release
echo "pgo-build: training with litty bench" >&2
LITTY_BENCH_ITERS="${LITTY_BENCH_ITERS:-160}" "$INST_DIR/release/litty" bench >/dev/null

"$PROFDATA" merge -o "$PROFILE_DIR/litty.profdata" "$PROFILE_DIR"/*.profraw
echo "pgo-build: optimized build" >&2
RUSTFLAGS="-Cprofile-use=$PROFILE_DIR/litty.profdata" CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release
echo "pgo-build: $TARGET_DIR/release/litty"
