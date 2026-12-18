#!/bin/sh
# Builds the BPF objects the crate's tests load, from the sources beside this file.
#
#   build.sh                 rebuild, and write steer, bad, cross, shared and faults (.bpf.o)
#   build.sh --check         rebuild, and compare each with the committed object: exit 1 if one is stale
#   build.sh --guard <file>  only the path guard below, on one file: exit 1 if it names a path
#
# steer.bpf.o and bad.bpf.o are plain Rust (programs/), built by the nightly that
# programs/rust-toolchain.toml pins, with `-Z build-std=core` and that toolchain's own LLVM
# tools as the linker (link.sh). cross.bpf.o and shared.bpf.o are cross.bpf.c and shared.bpf.c
# built by clang, and faults.bpf.o is shared.bpf.c with -DARENA_FAULTS. Both builds remap every path, so an object is the same bytes wherever it is built and names no directory of
# the machine that built it; the script refuses to write one in which an absolute path is left.
#
# The Rust objects depend only on the pinned compiler, so the check holds on any machine. The
# C object depends on the installed clang, so a difference there is reported and does not fail
# the check. Where a tool is absent, the script says what it skipped and exits 0.
#
# DEVLIB_BPF_FIXTURE_TARGET names the build directory; the default is programs/target.
set -eu
# The real directory: the compiler names files by it, whatever link the script was reached through.
here=$(cd "$(dirname "$0")" && pwd -P)
check=
[ "${1:-}" = --check ] && check=1
target=${DEVLIB_BPF_FIXTURE_TARGET:-$here/programs/target}
stale=0

# Refuses an object that names a place on the machine that built it. It is an allow-list:
# every string of the object that reads as an absolute path must be under /rust/ (the
# standard library's sources, remapped below), so a path nobody thought to remap (a
# dependency beside programs/, the registry) is refused whatever directory it is in.
# An absolute path is a `/` that no path character comes before, a name, and another `/`:
# anywhere in a string, not only at its start (a panic message carries one in its middle).
clean() {
  named=$(strings -a "$1" | grep -oE '(^|[^A-Za-z0-9_.+~-])/[A-Za-z0-9_.+-]+/' |
    sed 's|^[^/]||' | grep -vx '/rust/' || true)
  if [ -n "$named" ]; then
    echo "build.sh: $1 names a path that was not remapped:" >&2
    echo "$named" | sort -u | head -5 >&2
    exit 1
  fi
}

if [ "${1:-}" = --guard ]; then
  clean "${2:?build.sh --guard <file>}"
  echo "build.sh: $2 names no path"
  exit 0
fi

# place <built> <name>: writes the object, or with --check compares it.
place() {
  clean "$1"
  if [ -z "$check" ]; then
    cp "$1" "$here/$2"
    echo "$2: written ($(wc -c < "$1") bytes)"
  elif cmp -s "$1" "$here/$2"; then
    echo "$2: matches its sources ($(wc -c < "$1") bytes)"
  elif [ "$2" = cross.bpf.o ] || [ "$2" = shared.bpf.o ] || [ "$2" = faults.bpf.o ]; then
    echo "$2: differs from the committed object, which another clang built: not a failure"
  else
    echo "$2: stale: run tests/fixtures/build.sh and commit the object" >&2
    stale=1
  fi
}

# The toolchain file decides the compiler: an inherited choice (a cargo that runs this script
# sets one) would override it. A missing toolchain is reported, never downloaded.
unset RUSTUP_TOOLCHAIN CARGO RUSTC RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET
export RUSTUP_AUTO_INSTALL=0
if ! (cd "$here/programs" && rustc --version >/dev/null 2>&1); then
  echo "skipped: the nightly of programs/rust-toolchain.toml is not installed (rustup toolchain install, with rust-src and llvm-tools)"
else
  sysroot=$(cd "$here/programs" && rustc --print sysroot)
  # The last prefix that matches a path is the one applied, so the widest come first: the
  # registry and the repository (a dependency by path beside programs/), then programs/.
  cargo_home=${CARGO_HOME:-${HOME:-/nonexistent}/.cargo}
  repo=$(cd "$here" && git rev-parse --show-toplevel 2>/dev/null || echo "$here")
  remap="--remap-path-prefix=$cargo_home=./cargo --remap-path-prefix=$repo=./repo --remap-path-prefix=$here=./.."
  (cd "$here/programs" &&
    RUSTFLAGS="-C linker=$here/link.sh $remap --remap-path-prefix=$here/programs=. --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rust" \
      cargo build --quiet --release --locked --target-dir "$target")
  place "$target/bpfel-unknown-none/release/steer" steer.bpf.o
  place "$target/bpfel-unknown-none/release/bad" bad.bpf.o
fi

if ! command -v clang >/dev/null 2>&1 || ! command -v llvm-objcopy >/dev/null 2>&1; then
  echo "skipped: clang or llvm-objcopy is not installed: cross.bpf.o is not rebuilt"
else
  mkdir -p "$target"
  (cd "$here" &&
    clang -O2 -g -target bpf -fdebug-prefix-map="$here"=. -ffile-prefix-map="$here"=. \
      -I"/usr/include/$(uname -m)-linux-gnu" -c cross.bpf.c -o "$target/cross.bpf.o")
  llvm-objcopy --strip-debug "$target/cross.bpf.o"
  place "$target/cross.bpf.o" cross.bpf.o
  (cd "$here" &&
    clang -O2 -g -target bpf -fdebug-prefix-map="$here"=. -ffile-prefix-map="$here"=. \
      -I"/usr/include/$(uname -m)-linux-gnu" -c shared.bpf.c -o "$target/shared.bpf.o")
  llvm-objcopy --strip-debug "$target/shared.bpf.o"
  place "$target/shared.bpf.o" shared.bpf.o
  (cd "$here" &&
    clang -O2 -g -target bpf -DARENA_FAULTS -fdebug-prefix-map="$here"=. -ffile-prefix-map="$here"=. \
      -I"/usr/include/$(uname -m)-linux-gnu" -c shared.bpf.c -o "$target/faults.bpf.o")
  llvm-objcopy --strip-debug "$target/faults.bpf.o"
  place "$target/faults.bpf.o" faults.bpf.o
fi
exit "$stale"
