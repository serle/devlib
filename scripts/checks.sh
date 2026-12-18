#!/bin/bash
# Every check of the tip over every family, each lane's output kept, with test counts.
# The hardware lanes (CUDA kernel, RDMA traffic, fabrics, the real drive) are not run here: they
# are built and linted only. No sudo and no privileged launcher: bpf's end-to-end steer test
# says it is skipped (DEVLIB_XDP_RUN unset), and that one skip is the only one allowed.
export CARGO_INCREMENTAL=0
# Run from anywhere: the repository is this script's parent. CHECKS_WORK holds each lane's
# output and the separate target directories (default target/checks); CARGO_TARGET_DIR is the
# main build's (default target). worldports is the commit Cargo.lock holds.
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
S=${CHECKS_WORK:-$ROOT/target/checks}
C=$ROOT/scripts/cargo.sh
O=$S/full
mkdir -p $O $S/out
fail=0; lanes=0
TYPED="ibverbs mlx5dv cuda nvml dpdk spdk bpf"
THIN="vulkan doca nvshmem xrt opae efvi"
HERE="vulkan"            # thin families whose library this machine has
ALL="$TYPED $THIN"
PROTOCOLS="wayland"      # families that speak to a process over a socket and open no library
run() { local name=$1; shift; local f="$O/$(echo "$name" | tr ' []+/' '_____').out"; lanes=$((lanes+1))
  if "$@" > "$f" 2>&1 < /dev/null; then s=ok; else s=FAIL; fail=1; fi
  local counts=$(grep -ah "^test result" "$f" | awk '{p+=$4; f+=$6; i+=$8} END {if (NR) printf "%d passed, %d failed, %d ignored in %d binaries", p, f, i, NR}')
  local skipped=$(grep -ac "skipped:" "$f")
  echo "$s   $name   $counts   skipped-lines=$skipped"; [ $s = FAIL ] && tail -40 "$f"; }
# A lane that must fail, with a line of its output that says why.
refuses() { local name=$1 want=$2; shift 2; local f="$O/$(echo "$name" | tr ' []+/' '_____').out"; lanes=$((lanes+1))
  if "$@" > "$f" 2>&1 < /dev/null; then echo "FAIL   $name   (it built)"; fail=1
  elif grep -q "$want" "$f"; then echo "ok   $name   refused: $(grep -m1 "$want" "$f" | cut -c1-110)"
  else echo "FAIL   $name   (failed for another reason)"; fail=1; tail -20 "$f"; fi; }
# The interpreter's lanes share nothing with the rest but the source (a target directory of their
# own), so they run beside it; what they said is told at the end.
miri_lanes() {
  lanes=0; fail=0
  # Strict provenance, under Stacked Borrows and again under Tree Borrows.
  M() { ( cd $ROOT && CARGO_TARGET_DIR=$S/target-miri MIRIFLAGS="-Zmiri-strict-provenance $TREE" cargo +nightly miri test --manifest-path $ROOT/Cargo.toml "$@" ); }
  # bpf first: the main lanes look for what its tests leave running, at their end.
  TREE=-Zmiri-tree-borrows run "miri bpf lib [tree]" M -p devlib-bpf --lib
  run "miri devlib lib" M -p devlib --lib --all-features
  # Every family with unsafe of its own (opae has no unit test: its one unsafe calls the library).
  for fam in $TYPED vulkan xrt efvi opae; do run "miri $fam lib" M -p devlib-$fam --lib; done
  for fam in $PROTOCOLS; do run "miri $fam" M -p devlib-$fam --lib --test session --test sizes --test hands; done
  # The lease table: both tables, on one thread and across threads, under both models.
  LEASE="-p devlib --all-features --test leases --test lease_stage --test leases_shared --test lease_owners --test lease_booked"
  run "miri doorbell" M -p devlib-doorbell --lib
  TREE=-Zmiri-tree-borrows run "miri mlx5dv lib [tree]" M -p devlib-mlx5dv --lib
  run "miri leases [stacked]" M $LEASE
  TREE=-Zmiri-tree-borrows run "miri leases [tree]" M $LEASE
  # An owner that never ended leaks on purpose: its file runs with the leak check off.
  TREE=-Zmiri-ignore-leaks run "miri lease leaks [stacked]" M -p devlib --all-features --test lease_leaks --test counted_leaks
  TREE="-Zmiri-ignore-leaks -Zmiri-tree-borrows" run "miri lease leaks [tree]" M -p devlib --all-features --test lease_leaks --test counted_leaks
  TREE=-Zmiri-tree-borrows run "miri devlib lib [tree]" M -p devlib --lib --all-features
  echo "aside lanes=$lanes fail=$fail"
}
miri_lanes > "$O/miri_lanes.txt" 2>&1 &
miri=$!
run fmt $C fmt --all --check
# The core's feature sets: none, firmware, all (with the test-only two).
for f in "" firmware ALL; do
  if [ "$f" = ALL ]; then fl=(--all-features); elif [ -z "$f" ]; then fl=(); else fl=(--features "$f"); fi
  run "clippy core [$f]" $C clippy -p devlib --all-targets "${fl[@]}" -- -D warnings
  run "clippy core lib [$f]" $C clippy -p devlib --lib "${fl[@]}" -- -D warnings
  run "test core [$f]" $C test -p devlib "${fl[@]}" -- --skip the_public_api --skip every_row_survives
done
pk=(-p devlib-macros); hw=()
for fam in $ALL $PROTOCOLS; do pk+=(-p devlib-$fam); hw+=(devlib-$fam/test_hw); done
run "clippy families+macros" $C clippy "${pk[@]}" --all-targets -- -D warnings
run "clippy families test_hw" $C clippy "${pk[@]:2}" --all-targets --features "$(IFS=,; echo "${hw[*]}")" -- -D warnings
# The hardware lanes build; none is run.
run "test_hw builds, not run" $C test "${pk[@]:2}" --features "$(IFS=,; echo "${hw[*]}")" --no-run
# The hardware packages that join families: linted with their hardware features.
run "clippy hw packages" $C clippy -p gpu-vulkan -p wayland-vulkan -p gpu-nic -p spdk-rdma --all-targets --features gpu-vulkan/test_hw,wayland-vulkan/test_hw,gpu-nic/test_hw,spdk-rdma/test_hw -- -D warnings
for fam in $ALL; do
  run "alone build $fam" $C build -p devlib-$fam
  run "alone tests build $fam" $C test -p devlib-$fam --no-run
  refuses "aarch64 $fam" "another target needs its own layouts checked first" $C check -p devlib-$fam --target aarch64-unknown-linux-gnu
done
for fam in $PROTOCOLS; do
  run "alone build $fam" $C build -p devlib-$fam
  DEVLIB_NO_SKIP=1 run "test $fam" $C test -p devlib-$fam -- --nocapture
done
run "clippy doorbell" $C clippy -p devlib-doorbell --all-targets -- -D warnings
run "test doorbell" $C test -p devlib-doorbell
run "test macros" $C test -p devlib-macros
# The core's two platform refusals fire. Its root alone is compiled: for a target with no operating
# system (`core` is all it has), and for this one said to be static musl, whose `std` need not be
# installed. The same compile as this host sees neither refusal.
alone() { ( cd $ROOT && rustc --edition 2024 --crate-type lib --emit=metadata --out-dir $S/out "$@" crates/devlib/src/lib.rs ); }
MUSL=(-A explicit_builtin_cfgs_in_flags --cfg 'target_env="musl"')
elsewhere() { RUSTC_BOOTSTRAP=1 alone -Zcrate-attr=no_std --target thumbv7em-none-eabihf; }
refuses "core, another system" "^error: devlib supports a Linux host only" elsewhere
refuses "core, static musl" "^error: devlib needs the dynamic loader" alone "${MUSL[@]}" --cfg 'target_feature="crt-static"'
hosts() { ! alone "$@" 2>&1 | grep -E "^error: devlib (supports|needs)"; }
run "core, this host" hosts
run "core, dynamic musl" hosts "${MUSL[@]}"
# A family whose library is installed on this machine may not skip.
# bpf's end-to-end test needs DEVLIB_XDP_RUN (a privileged launcher), which this script does not
# set: its one skip is allowed, and no other.
unset DEVLIB_XDP_RUN
for fam in $TYPED $HERE; do
  if [ $fam = bpf ]; then
    run "test $fam" $C test -p devlib-$fam -- --nocapture
  else
    DEVLIB_NO_SKIP=1 run "test $fam" $C test -p devlib-$fam -- --nocapture
  fi
  f="$O/test_$fam.out"; lanes=$((lanes+1))
  other=$(grep -a "skipped:" "$f" | grep -v "^skipped: DEVLIB_XDP_RUN is not set")
  if [ -n "$other" ]; then echo "FAIL   no skip $fam   $(echo "$other" | head -1)"; fail=1; else echo "ok   no skip $fam"; fi
done
grep -ah "^load .*attach \|^ring buffer: \|^verifier log: \|^doors: " "$O/test_bpf.out"
grep -ah "^loopback: \|^blocks: \|^desc: \|^pairs: \|^reset: \|^queue: \|^doors: " "$O/test_spdk.out"
# The five whose library is not installed: each says so once, in its own crate.
for fam in doca nvshmem xrt opae efvi; do
  run "test $fam" $C test -p devlib-$fam -- --nocapture
  f="$O/test_$fam.out"; lanes=$((lanes+1))
  if [ "$(grep -ac '^skipped: .* is not on this host' "$f")" = 1 ]; then echo "ok   one skip $fam   $(grep -am1 '^skipped:' "$f")"; else echo "FAIL   one skip $fam"; fail=1; fi
done
# Each thin family's line of the status report, as its own test prints it.
for fam in $THIN; do grep -ah -m1 -A1 "^lib.*\(found\|absent\)" "$O/test_$fam.out" | grep -av "^test \|^skipped\|^lib[a-z_.0-9-]*: " ; done
# The set tests, with no LD_LIBRARY_PATH of the caller's.
run "sets, no LD_LIBRARY_PATH" env -u LD_LIBRARY_PATH $C test -p devlib --all-features --test sets --test set_origin --test pinned_static
run "spdk set, no LD_LIBRARY_PATH" env -u LD_LIBRARY_PATH DEVLIB_NO_SKIP=1 $C test -p devlib-spdk --test set
RUSTDOCFLAGS="-D warnings" run "doc" $C doc --workspace --all-features --no-deps
# The programs and the links of the README, the guide and the crates' READMEs.
run "clippy documents" $C clippy -p docs --all-targets -- -D warnings
run "documents" $C test -p docs
run "doc tests" $C test --workspace --all-features --doc
# Vulkan under the Khronos validation layer (llvmpipe and the A1000, the GPU cases included):
# any validation error or warning, synchronization hazards included, stops the test process
# (SIGTRAP), and the lane counts the messages too. The control lane shows the layer is loaded
# and that a reported message does stop a test: there every informational message is reported.
VKV=(env VK_LOADER_LAYERS_ENABLE='*validation*' VK_KHRONOS_VALIDATION_REPORT_FLAGS=warn,error VK_KHRONOS_VALIDATION_VALIDATE_SYNC=1 VK_KHRONOS_VALIDATION_DEBUG_ACTION=VK_DBG_LAYER_ACTION_LOG_MSG,VK_DBG_LAYER_ACTION_BREAK DEVLIB_NO_SKIP=1)
run "vulkan validated" "${VKV[@]}" $C test -p devlib-vulkan --features test_hw -- --nocapture
run "gpu-vulkan validated" "${VKV[@]}" $C test -p gpu-vulkan --features test_hw -- --nocapture
# Against the running compositor, with no window: the windowed example is a person's to start.
DEVLIB_NO_SKIP=1 run "wayland session, quiet" $C test -p devlib-wayland --features test_hw --test session_quiet -- --nocapture
run "wayland-vulkan validated" "${VKV[@]}" $C test -p wayland-vulkan --features test_hw --test quiet -- --nocapture
for f in "$O/vulkan_validated.out" "$O/gpu-vulkan_validated.out" "$O/wayland-vulkan_validated.out"; do lanes=$((lanes+1))
  n=$(grep -acE 'Validation (Error|Warning)' "$f"); s=$(grep -ac skipped: "$f")
  if [ "$n" = 0 ] && [ "$s" = 0 ]; then echo "ok   no validation message, no skip   $(basename $f)"; else echo "FAIL   $n validation message(s), $s skip(s)   $(basename $f)"; fail=1; fi
done
refuses "vulkan validation control" "SIGTRAP" env VK_LOADER_LAYERS_ENABLE='*validation*' VK_KHRONOS_VALIDATION_REPORT_FLAGS=info VK_KHRONOS_VALIDATION_DEBUG_ACTION=VK_DBG_LAYER_ACTION_LOG_MSG,VK_DBG_LAYER_ACTION_BREAK $C test -p devlib-vulkan --test devices
run "public api core" $C test -p devlib --all-features --test public_api
for fam in $ALL $PROTOCOLS; do run "public api $fam" $C test -p devlib-$fam --test public_api; done
run "linkers" $C test -p devlib --all-features --test linkers
# What the lease table and the catalogue's callback keys refuse, by error code and span.
run "compile-fail leases + callback keys" $C test -p devlib --all-features --test compile_fail -- cf_
# The lease table with every counter kept in a release build, and with none in a debug one.
run "leases, release + ledger" $C test -p devlib --release --features fixtures,ledger --test leases --test lease_stage --test leases_shared --test lease_owners --test lease_leaks --test counted_leaks
run "leases, release" $C test -p devlib --release --features fixtures --test leases --test lease_stage --test leases_shared --test lease_owners --test lease_leaks --test counted_leaks
# The shared table's interleavings: loom, in a crate of its own outside the workspace.
L() { ( cd $ROOT/crates/devlib/tests/loom && RUSTFLAGS="--cfg loom" CARGO_TARGET_DIR=$S/target-loom cargo test --release --offline ); }
run "loom shared leases" L
# The owners on the real libraries, each alone and unable to skip.
DEVLIB_NO_SKIP=1 run "ibverbs completions" $C test -p devlib-ibverbs --test completions -- --nocapture
DEVLIB_NO_SKIP=1 run "cuda host calls" $C test -p devlib-cuda --test host_calls -- --nocapture
DEVLIB_NO_SKIP=1 run "spdk owners" $C test -p devlib-spdk --test pairs --test reset --test block_queue --test unended -- --nocapture
# What a lease costs, release build: the figures are the line it prints.
DEVLIB_NO_SKIP=1 run "spdk cost release" $C test --release -p devlib-spdk --test cost -- --nocapture
grep -ah "^cost: \|^completions: \|^host calls: " "$O/spdk_cost_release.out" "$O/ibverbs_completions.out" "$O/cuda_host_calls.out"
# The source lane: each row's `dispatches:` against the installed SPDK source.
DEVLIB_NO_SKIP=1 run "doors (SPDK source)" $C test -p devlib-spdk --test doors -- --nocapture
SPDK_SOURCE=/nonexistent run "doors source absent" $C test -p devlib-spdk --test doors -- --nocapture
f="$O/doors_source_absent.out"; lanes=$((lanes+1))
if [ "$(grep -ac '^skipped: .*SPDK.s source is not at' "$f")" = 1 ]; then echo "ok   doors skip   $(grep -am1 '^skipped:' "$f" | cut -c1-100)"; else echo "FAIL   doors skip"; fail=1; fi
# ibverbs and dpdk: the same lane against the installed header and DPDK's source, and the skips.
DEVLIB_NO_SKIP=1 run "ibverbs doors (header)" $C test -p devlib-ibverbs --test doors -- --nocapture
IBVERBS_SOURCE=/nonexistent run "ibverbs doors source absent" $C test -p devlib-ibverbs --test doors -- --nocapture
f="$O/ibverbs_doors_source_absent.out"; lanes=$((lanes+1))
if [ "$(grep -ac '^skipped: .*source is not at' "$f")" = 1 ]; then echo "ok   ibverbs doors skip"; else echo "FAIL   ibverbs doors skip"; fail=1; fi
DEVLIB_NO_SKIP=1 run "dpdk doors (DPDK source)" $C test -p devlib-dpdk --test doors -- --nocapture
DPDK_SOURCE=/nonexistent run "dpdk doors source absent" $C test -p devlib-dpdk --test doors -- --nocapture
f="$O/dpdk_doors_source_absent.out"; lanes=$((lanes+1))
if [ "$(grep -ac '^skipped: .*source is not at' "$f")" = 1 ]; then echo "ok   dpdk doors skip"; else echo "FAIL   dpdk doors skip"; fail=1; fi
# bpf: the source lane against libbpf's source, and its skip; the fixtures rebuilt and compared;
# no path of this machine in a committed object; nothing left attached or pinned.
DEVLIB_NO_SKIP=1 run "bpf doors (libbpf source)" $C test -p devlib-bpf --test doors -- --nocapture
LIBBPF_SOURCE=/nonexistent run "bpf doors source absent" $C test -p devlib-bpf --test doors -- --nocapture
f="$O/bpf_doors_source_absent.out"; lanes=$((lanes+1))
if [ "$(grep -ac '^skipped: .*libbpf.s source is not at' "$f")" = 1 ]; then echo "ok   bpf doors skip   $(grep -am1 '^skipped:' "$f" | cut -c1-100)"; else echo "FAIL   bpf doors skip"; fail=1; fi
# Without the launcher the end-to-end test says it is skipped, once, and passes.
lanes=$((lanes+1))
( unset DEVLIB_XDP_RUN; $C test -p devlib-bpf --test steer -- --nocapture ) > "$O/bpf_steer_skip.out" 2>&1 < /dev/null
if [ "$(grep -ac '^skipped: DEVLIB_XDP_RUN is not set' "$O/bpf_steer_skip.out")" = 1 ] && grep -aq "^test result: ok. 1 passed" "$O/bpf_steer_skip.out"; then echo "ok   bpf steer skip"; else echo "FAIL   bpf steer skip"; fail=1; fi
FX=$ROOT/crates/devlib-bpf/tests/fixtures
DEVLIB_BPF_FIXTURE_TARGET=$S/fixture-target run "bpf fixtures rebuilt and compared" $FX/build.sh --check
f="$O/bpf_fixtures_rebuilt_and_compared.out"; lanes=$((lanes+1))
if [ "$(grep -ac 'matches its sources' "$f")" = 5 ]; then echo "ok   bpf fixtures: five objects match"; else echo "FAIL   bpf fixtures: not all five were rebuilt and matched"; fail=1; cat "$f"; fi
leaks() { local bad=0; for o in $FX/*.bpf.o; do $FX/build.sh --guard "$o" || bad=1; done; return $bad; }
run "bpf fixtures name no path" leaks
# The guard is an allow-list: a path nobody remapped, in a directory no list names, is refused.
printf 'x\0/rust/core/src/lib.rs\0Dual MIT/GPL\0at /dev/shm/fx/types/src/lib.rs:3\0' > $S/out/planted.o
refuses "bpf guard refuses a path dependency" "names a path that was not remapped" $FX/build.sh --guard $S/out/planted.o
# A compiler or Miri at work beside this names the same directory among its arguments: not a test left behind.
left() { [ "$(ip -o link | grep -c dwxdp)" = 0 ] && ! pgrep -u "$(id -u)" -af "devlib-bpf/.*/out/" | grep -qvE '^[0-9]+ ([^ ]*/)?(miri|rustc|clippy-driver|cargo[^ /]*|rustdoc)( |$)'; }
run "bpf leaves nothing attached" left
# Each fault the review planted, and each guard added since, planted again: every one is caught.
run "mutants" $ROOT/scripts/mutants.sh
grep -a "caught\|MISSED" "$O/mutants.out" | tr '\n' ' ' | cut -c1-400; echo
wait $miri
grep -v "^aside" "$O/miri_lanes.txt"
aside=$(grep "^aside" "$O/miri_lanes.txt")
[ -n "$aside" ] || { echo "FAIL   the interpreter's lanes did not finish"; aside="lanes=0 fail=1"; }
lanes=$((lanes + $(echo "$aside" | sed 's/.*lanes=\([0-9]*\).*/\1/')))
[ "${aside##*fail=}" = 0 ] || fail=1
echo "lanes=$lanes fail=$fail  tip=$(cd $ROOT && git rev-parse --short HEAD)  dirty=$(cd $ROOT && git status --short | wc -l)  worldports=$(grep -ao -m1 'serle/worldports#.\{8\}' $ROOT/Cargo.lock | cut -d# -f2)"
df -h $S | tail -1
exit $fail
