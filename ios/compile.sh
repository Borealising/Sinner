#!/bin/bash
set -eu
cd "$(dirname "$0")/../game"
export IPHONEOS_DEPLOYMENT_TARGET=17.0
cargo rustc -j "${JOBS:-4}" --lib -p ffx-play --profile quick --target aarch64-apple-ios --crate-type staticlib
