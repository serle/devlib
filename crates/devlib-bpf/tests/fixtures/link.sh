#!/bin/sh
# A stand-in for bpf-linker that needs nothing outside the Rust toolchain. rustc calls it as the
# linker of the bpfel-unknown-none target (`-C linker=<this file>`), with bpf-linker's arguments.
# That target's "object files" are LLVM bitcode (LLVM's portable intermediate form), so linking is:
#   llvm-link   merge the crate's bitcode with the functions it needs from its libraries (.rlib)
#   opt         make everything but the exported symbols private, drop what is unused, optimise
#   llc         generate BPF instructions and write the ELF object, with BTF from the debug info
# All three come from the same toolchain as rustc (rustup component `llvm-tools`), so the LLVM
# versions always match. What bpf-linker does and this does not: rewriting Rust debug info that
# the kernel's BTF checks refuse (generic type names, unnamed arguments, enums with data).
set -eu
# rustc runs this with RUSTUP_TOOLCHAIN set, so a bare `rustc` here is the toolchain that called it
: "${LLVM_TOOLS:=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin}"
[ -x "$LLVM_TOOLS/llc" ] || { echo "llc-link: no llc in $LLVM_TOOLS: add the rustup component llvm-tools" >&2; exit 2; }
out= ; cpu=v3 ; objs= ; libs= ; syms=
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out=$2; shift 2 ;;
    --cpu) [ "$2" = generic ] || cpu=$2; shift 2 ;;
    --export-symbols) syms=$2; shift 2 ;;
    -L) shift 2 ;;
    -O*|--debug|--btf) shift ;;
    *.o) # rustc also passes a small ELF listing the exported symbols; only bitcode is linked
         if [ "$(head -c 2 "$1")" = BC ]; then objs="$objs $1"; fi; shift ;;
    *.rlib) libs="$libs $1"; shift ;;
    *) echo "llc-link: unknown argument $1" >&2; exit 2 ;;
  esac
done
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
# shellcheck disable=SC2086
"$LLVM_TOOLS/llvm-link" -o "$tmp/crate.bc" $objs
# Libraries are linked in only when the crate calls into them: linking them also brings their
# debug info, which makes a 17 KB object 59 KB (measured) for no gain.
if [ -z "$("$LLVM_TOOLS/llvm-nm" -u "$tmp/crate.bc")" ]; then
  cp "$tmp/crate.bc" "$tmp/all.bc"
else
  members= ; n=0   # the bitcode members of each library, in a fixed order
  for lib in $libs; do
    n=$((n + 1)); mkdir "$tmp/$n"; (cd "$tmp/$n" && "$LLVM_TOOLS/llvm-ar" x "$lib")
    for m in $(ls "$tmp/$n" | LC_ALL=C sort); do
      if [ "$(head -c 2 "$tmp/$n/$m")" = BC ]; then members="$members $tmp/$n/$m"; fi
    done
  done
  # shellcheck disable=SC2086
  "$LLVM_TOOLS/llvm-link" -o "$tmp/all.bc" "$tmp/crate.bc" --only-needed $members
fi
"$LLVM_TOOLS/opt" -passes='internalize,globaldce,default<O2>' --internalize-public-api-file="$syms" -o "$tmp/opt.bc" "$tmp/all.bc"
"$LLVM_TOOLS/llc" -march=bpfel -mcpu="$cpu" ${LLC_MATTR:+-mattr=$LLC_MATTR} -filetype=obj -O2 -o "$out" "$tmp/opt.bc"
if [ -n "${BPF_STRIP_DWARF:-}" ]; then "$LLVM_TOOLS/llvm-objcopy" --strip-debug "$out"; fi
undef=$("$LLVM_TOOLS/llvm-nm" -u "$out" || true)
if [ -n "$undef" ]; then echo "llc-link: undefined symbols:" >&2; echo "$undef" >&2; exit 1; fi
