#!/bin/bash
# usage: scripts/cargo.sh <cargo args...>: cargo on this workspace, from anywhere, with one
# target directory (CARGO_TARGET_DIR, default target) and no incremental or debug info.
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$ROOT/target}
cd "$ROOT"
sub=$1; shift
exec cargo $TOOLCHAIN "$sub" --manifest-path "$ROOT/Cargo.toml" "$@"
