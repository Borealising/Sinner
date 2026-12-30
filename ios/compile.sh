#!/bin/bash
set -eu
cd "$(dirname "$0")/../game"
export IPHONEOS_DEPLOYMENT_TARGET=17.0
# Use encoded arguments so paths with spaces remain a single remapping.
root="$(cd ../.. && pwd -P)"
separator=$'\x1f'
flags="${CARGO_ENCODED_RUSTFLAGS:-}"
if [ -z "$flags" ] && [ -n "${RUSTFLAGS:-}" ]; then flags="${RUSTFLAGS// /$separator}"; fi
export CARGO_ENCODED_RUSTFLAGS="${flags:+$flags$separator}--remap-path-prefix=$HOME=/build${separator}--remap-path-prefix=$root=/src"
cargo rustc --locked -j "${JOBS:-4}" --lib -p ffx-play --profile quick --target aarch64-apple-ios --crate-type staticlib
