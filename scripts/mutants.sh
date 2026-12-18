#!/bin/sh
# Mutation checks: each plants one fault in a throwaway copy (of the repository, or of a
# library's source) and expects a named test to FAIL. A plant that passes is a hole.
#   mutants.sh [name]     run all, or the one named
# Prints one line per mutant: "caught" or "MISSED"; exits 1 if any was missed.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
S=${CHECKS_WORK:-$ROOT/target/checks}
REPO=$ROOT
WORK=${MUTANTS_WORK:-/dev/shm/devlib-mutants}
missed=0
rm -rf "$WORK"; mkdir -p "$WORK"
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$S/target-mutants"

ONLY=${1:-}
note() { # note <name> <rc: 0 means the test passed, i.e. the mutant was missed>
  if [ "$2" -eq 0 ]; then echo "MISSED  $1"; missed=1; else echo "caught  $1"; fi
}

# A copy of the repository.
tree() {
  rm -rf "$WORK/repo"; mkdir -p "$WORK/repo"
  (cd "$REPO" && git ls-files -co --exclude-standard -z | xargs -0 cp --parents -t "$WORK/repo")
}

# code <name> <file> <sed expression> <cargo test arguments..>
code() {
  if [ -n "$ONLY" ] && [ "$ONLY" != "$1" ]; then return; fi
  name=$1; file=$2; expr=$3; shift 3
  tree
  before=$(cksum < "$WORK/repo/$file")
  sed -i "$expr" "$WORK/repo/$file"
  if [ "$before" = "$(cksum < "$WORK/repo/$file")" ]; then echo "MISSED  $name (the plant changed nothing)"; missed=1; return; fi
  (cd "$WORK/repo" && cargo test -q "$@" >"$WORK/$name.log" 2>&1); note "$name" $?
}

# plant <name> <family> <variable> <source root> <scope dirs> <file> <line to append>
plant() {
  if [ -n "$ONLY" ] && [ "$ONLY" != "$1" ]; then return; fi
  name=$1; fam=$2; var=$3; root=$4; scope=$5; file=$6; line=$7
  if [ ! -d "$root" ]; then echo "skipped $name: no source at $root"; return; fi
  rm -rf "$WORK/src"; mkdir -p "$WORK/src"
  for d in $scope; do mkdir -p "$WORK/src/$(dirname "$d")"; cp -r "$root/$d" "$WORK/src/$d"; done
  printf '%s\n' "$line" >> "$WORK/src/$file"
  env "$var=$WORK/src" "$ROOT/scripts/cargo.sh" test -q -p "devlib-$fam" --test doors >"$WORK/$name.log" 2>&1; note "$name" $?
}

code generation-not-compared crates/devlib/src/lease/table.rs \
  's/is_some_and(|slot| slot.generation.get() == generation)/is_some()/' \
  -p devlib --all-features --test lease_owners
code dispatch-through-a-shared-door crates/devlib/src/lease/door.rs \
  's/pub fn dispatch<D, R>(&mut self, handler/pub fn dispatch<D, R>(\&self, handler/' \
  -p devlib --all-features --test compile_fail cf_lease
code unwind-leaves-the-door-open crates/devlib/src/lease/door.rs \
  '/^impl<T, S: Copy, const N: usize> Drop for Running/,/^}/ s/self.table.depth.set(self.depth);//' \
  -p devlib --all-features --test lease_owners
code sweep-leaves-the-slot-out crates/devlib/src/lease/shared.rs \
  's/            bump(&self.table.abandoned);/            slot.state.store(OUT, Ordering::Release);/' \
  -p devlib --all-features --test leases_shared
# A table moves into one door (DS3), so a forgotten owner forgets its table whole: the drop's
# held check guards the one other way a held table is dropped, a door dropped after its owner's
# end was refused inside a dispatch point (a raw copy's drop).
code leases-drop-sweeps-a-held-table crates/devlib/src/lease/table.rs \
  '/^impl<T, const N: usize, S: Copy> Drop for Leases/,/^}/ s/if self.table().held.get() {/if false {/' \
  -p devlib --all-features --test leases -- a_drop_inside_a_dispatch_point_is_refused
# Not planted: `take` on a held table. A `Leases` moves into one door by value, so no second
# owner can take it; the check is a debug assertion.
# Not planted: the depth reset in `Leases::take`. A table that is not held has depth 0 (an end
# is refused above it, and a held table is replaced), so no test can tell the reset is there.
code flush-ignores-the-pick crates/devlib/src/lease/door.rs \
  's/                \&\& pick(index)$/\&\& (pick(index) || true)/' \
  -p devlib --all-features --test lease_owners
code turn-never-reports-undeclared crates/devlib/src/lease/door.rs \
  '/pub fn turn</,/^    }/ s/self.undeclared("since its last dispatch point");//' \
  -p devlib --all-features --test leases --test lease_owners --test lease_stage
code at-destroy-never-not-checked crates/devlib-macros/src/catalogue/callbacks.rs \
  '0,/if d.at_destroy == "runs" {/ s/if d.at_destroy == "runs" {/if true {/' \
  -p devlib --all-features --test compile_fail cf_callbacks
code timeout-door-omitted crates/devlib-spdk/src/catalogue/commands.rs \
  's/dispatches: \[QueuePair, Controller\],/dispatches: QueuePair,/' \
  -p devlib-spdk --test doors

# The counted IOVA map: a release that drops every kept count when any share goes (a library's
# unmap under a reach that still uses the range), and a join on EEXIST that asks for no maker.
code iova-release-drops-early crates/devlib-dpdk/src/iova.rs \
  's/        if entry.sharers() > 0 {/        if false {/' \
  -p devlib-dpdk --lib iova
code iova-claim-order-drops crates/devlib-dpdk/src/iova.rs \
  's/kept.into_iter().partition(|k| k.after_others());/(Vec::new(), kept);/' \
  -p devlib-dpdk --lib iova
code iova-end-beside-a-parked-count crates/devlib-dpdk/src/iova.rs \
  's/(!h.released || h.kept.is_some())/!h.released/' \
  -p devlib-dpdk --lib iova
code split-ignores-the-queue-s-own-offer crates/devlib-dpdk/src/split.rs \
  's/let split_per_queue = .*/let split_per_queue = true;/' \
  -p devlib-dpdk --lib split
code last-detach-under-a-shared-range crates/devlib-spdk/src/pcie.rs \
  's/if self.attached == 1 {/if false {/' \
  -p devlib-spdk --lib pcie
code first-attach-under-a-shared-range crates/devlib-spdk/src/pcie.rs \
  's/if !self.settled() {/if false {/' \
  -p devlib-spdk --lib pcie
code first-attach-leaves-the-ranges-closed crates/devlib-spdk/src/pcie.rs \
  's/if self.closed \&\& !edge {/if false {/' \
  -p devlib-spdk --lib pcie
code iova-join-of-a-closed-record crates/devlib-dpdk/src/iova.rs \
  's/Some(entry) if entry.closed =>/Some(entry) if false \&\& entry.closed =>/' \
  -p devlib-dpdk --lib iova
code domain-asked-in-a-child crates/devlib-spdk/src/memory_domain.rs \
  's/if !self.creator().is_current(lib.world()) {/if false {/' \
  -p devlib-spdk --test pairs
# Caught only on hardware: each is planted by hand in a throwaway copy, and its lane run on the
# rig there (the lane's header says how).
#   Kept::after_others answering false                  devlib-spdk  tests/double_map.sh
#   Started::close answering true                       devlib-spdk  tests/double_map.sh
#   Env::pcie_arrives never refusing                    devlib-spdk  tests/double_map.sh
#   port-wide offloads added per queue (port.rs)        devlib-dpdk  tests/split.sh
#   asked() without the admin queue's failure reason    tests/hw/spdk-rdma  domain
SPDK=${SPDK_SOURCE:-$HOME/.local/src/spdk-26.01/src}
BPF=${LIBBPF_SOURCE:-$HOME/.local/src/libbpf-1.6.3/libbpf-1.6.3}
SS="lib/nvme lib/bdev lib/thread lib/init"
plant spdk-listed-file        spdk SPDK_SOURCE "$SPDK" "$SS" lib/nvme/nvme_qpair.c     'static void planted(struct nvme_request *req) { nvme_complete_request(req->cb_fn, req->cb_arg, req->qpair, req, NULL); }'
plant spdk-unlisted-file      spdk SPDK_SOURCE "$SPDK" "$SS" lib/nvme/nvme_transport.c 'static void planted(struct nvme_request *req) { nvme_complete_request(req->cb_fn, req->cb_arg, req->qpair, req, NULL); }'
plant spdk-second-wait-entry  spdk SPDK_SOURCE "$SPDK" "$SS" lib/bdev/bdev.c           'static void planted(struct spdk_bdev_io_wait_entry *entry) { entry->cb_fn(entry->cb_arg); }'
plant spdk-direct-field-call  spdk SPDK_SOURCE "$SPDK" "$SS" lib/nvme/nvme_qpair.c     'static void planted(struct nvme_request *req) { req->cb_fn(req->cb_arg, NULL); }'
plant spdk-second-timeout     spdk SPDK_SOURCE "$SPDK" "$SS" lib/nvme/nvme.c           'static void planted(struct spdk_nvme_ctrlr_process *p) { p->timeout_cb_fn(p->timeout_cb_arg, NULL, NULL, 0); }'
plant bpf-listed-file         bpf  LIBBPF_SOURCE "$BPF" "src" src/ringbuf.c            'static void planted(struct ring *r) { r->sample_cb(r->ctx, NULL, 0); }'
plant bpf-unlisted-file       bpf  LIBBPF_SOURCE "$BPF" "src" src/btf.c                'static void planted(struct ring *r) { r->sample_cb(r->ctx, NULL, 0); }'
plant bpf-second-print        bpf  LIBBPF_SOURCE "$BPF" "src" src/btf.c                'static void planted(void) { print_fn(level, format, args); }'

rm -rf "$WORK"
exit $missed
