#!/bin/sh
# Runs tests/fabrics.rs against SPDK's own NVMe-over-Fabrics target over RDMA, between the two
# ports of a cabled pair: the target behind the left port, serving a namespace backed by
# memory, and the test behind the right. The test sends NVMe commands over RDMA and changes no
# setting; it needs the feature `test_hw`, which this script turns on. No drive is touched:
# the target scans no PCI device.
#
# The machine's own launcher places each process where its port is reachable (a network
# namespace, as a rule), and tells it which port it has:
#
#   RDMA_PAIR_LAUNCH   a command run as `$RDMA_PAIR_LAUNCH <left|right> -- <command...>`
#   RDMA_PAIR_PREFIX   the prefix of the variables the launcher sets for the command:
#                      <prefix>_ADDR and <prefix>_PEER_ADDR (the port's IP address and the
#                      peer's)
#
#   RDMA_PAIR_LAUNCH="my-launcher pair-a" RDMA_PAIR_PREFIX=MY_PAIR tests/fabrics.sh
#
# CARGO is the cargo to build with (default `cargo`). SPDK_NVMF_TGT is the target program
# (default: `bin/nvmf_tgt` beside the SPDK libraries pkg-config knows). RDMA_PAIR_LIMIT is how
# many seconds the test may take (default 300). FABRICS_PORT is the target's port (default
# 44930).
#
# FABRICS_PACKAGE and FABRICS_TEST name another test to run the same way (default
# devlib-spdk's `fabrics`; spdk-rdma's `domain` is the other). FABRICS_BDEV, where set, is a
# block device the target serves through SPDK's AIO bdev in place of memory: a partition the
# caller has made its own (the test writes only near its end). DEVLIB_DOMAIN_CONTROL, non-empty,
# is passed to the test (spdk-rdma's `domain` then runs its control last).
#
# The test kills the target once, to see what a dead far end looks like, and then asks for
# another by making the file `again` in the run's folder; this script starts it. Whatever
# target is left at the end is stopped here, by its process id.
set -eu

: "${RDMA_PAIR_LAUNCH:?the command that runs one side on its port (see the head of this file)}"
: "${RDMA_PAIR_PREFIX:?the prefix of the variables that command sets}"
cd "$(dirname "$0")/.."

tgt=${SPDK_NVMF_TGT:-$(pkg-config --libs-only-L spdk_nvme | sed 's/^-L//; s/ .*//')/../bin/nvmf_tgt}
[ -x "$tgt" ] || { echo "fabrics.sh: no nvmf_tgt at $tgt (set SPDK_NVMF_TGT)" >&2; exit 1; }
port=${FABRICS_PORT:-44930}

# Built first, by the caller: neither side builds anything.
package=${FABRICS_PACKAGE:-devlib-spdk}
name=${FABRICS_TEST:-fabrics}
binary=$(${CARGO:-cargo} test -p "$package" --features test_hw --test "$name" --no-run \
    --message-format=json |
    sed -n "s/.*\"executable\":\"\([^\"]*\/$name-[^\"]*\)\".*/\1/p" | tail -n 1)
[ -x "$binary" ] || { echo "fabrics.sh: the test binary was not built" >&2; exit 1; }

dir=$(mktemp -d)

# The target's process id, where one of this run's is alive.
target_pid() {
    [ -s "$dir/target.pid" ] || return 1
    pid=$(cat "$dir/target.pid")
    [ "$(readlink "/proc/$pid/exe" 2>/dev/null)" = "$(readlink -f "$tgt")" ] || return 1
    echo "$pid"
}

stop_target() {
    if pid=$(target_pid); then
        kill "$pid" 2>/dev/null || true
        n=0
        while [ -d "/proc/$pid" ] && [ "$n" -lt 50 ]; do
            sleep 0.1
            n=$((n + 1))
        done
        [ ! -d "/proc/$pid" ] || kill -9 "$pid" 2>/dev/null || true
    fi
}

finish() {
    stop_target
    rm -rf "$dir"
}
trap finish EXIT

# Starts a target behind the left port: its configuration names the port's own address. It
# runs in a session of its own, so that no launcher stands between it and a signal, and
# writes its process id before it becomes the target.
if [ -n "${FABRICS_BDEV:-}" ]; then
    bdev_name=Aio0
    bdev='{ "method": "bdev_aio_create", "params": { "name": "Aio0", "filename": "'"$FABRICS_BDEV"'", "block_size": 512 } }'
else
    bdev_name=Malloc0
    bdev='{ "method": "bdev_malloc_create", "params": { "name": "Malloc0", "num_blocks": 32768, "block_size": 512 } }'
fi

start_target() {
    p=$RDMA_PAIR_PREFIX
    rm -f "$dir/target.pid"
    # shellcheck disable=SC2086 # the launcher is a command and its arguments
    $RDMA_PAIR_LAUNCH left -- /bin/sh -c "
        addr=\$${p}_ADDR
        listen=\"{ \\\"trtype\\\": \\\"RDMA\\\", \\\"adrfam\\\": \\\"IPv4\\\", \\\"traddr\\\": \\\"\$addr\\\", \\\"trsvcid\\\": \\\"\$3\\\" }\"
        nqn=nqn.2016-06.io.spdk:devlib
        cat >\"\$1/target.json\" <<JSON
{ \"subsystems\": [
  { \"subsystem\": \"bdev\", \"config\": [
    \$4 ] },
  { \"subsystem\": \"nvmf\", \"config\": [
    { \"method\": \"nvmf_create_transport\", \"params\": { \"trtype\": \"RDMA\" } },
    { \"method\": \"nvmf_create_subsystem\", \"params\": { \"nqn\": \"\$nqn\", \"allow_any_host\": true, \"serial_number\": \"DEVLIB0001\", \"model_number\": \"devlib fabrics\" } },
    { \"method\": \"nvmf_subsystem_add_ns\", \"params\": { \"nqn\": \"\$nqn\", \"namespace\": { \"bdev_name\": \"\$5\", \"nsid\": 1 } } },
    { \"method\": \"nvmf_subsystem_add_listener\", \"params\": { \"nqn\": \"\$nqn\", \"listen_address\": \$listen } },
    { \"method\": \"nvmf_subsystem_add_listener\", \"params\": { \"nqn\": \"nqn.2014-08.org.nvmexpress.discovery\", \"listen_address\": \$listen } }
  ] } ] }
JSON
        setsid /bin/sh -c 'echo \$\$ >\"\$1/target.pid\"; exec \"\$2\" --no-huge -s 512 -u -m 0x2 --disable-cpumask-locks -r \"\$1/target.sock\" --json \"\$1/target.json\"' sh \"\$1\" \"\$2\" >>\"\$1/target.log\" 2>&1 </dev/null &
    " sh "$dir" "$tgt" "$port" "$bdev" "$bdev_name"
    n=0
    until target_pid >/dev/null; do
        n=$((n + 1))
        [ "$n" -lt 100 ] || { echo "fabrics.sh: the target did not start" >&2; cat "$dir/target.log" >&2; exit 1; }
        sleep 0.1
    done
}

start_target

p=$RDMA_PAIR_PREFIX
# shellcheck disable=SC2086 # the launcher is a command and its arguments
$RDMA_PAIR_LAUNCH right -- /bin/sh -c "
    DEVLIB_PAIR_ADDR=\$${p}_ADDR DEVLIB_PAIR_PEER_ADDR=\$${p}_PEER_ADDR \
    DEVLIB_FABRICS_DIR=\"\$1\" DEVLIB_FABRICS_PORT=\"\$2\" DEVLIB_DOMAIN_CONTROL=\"\$3\" \
    exec \"\$0\" --nocapture --test-threads=1" "$binary" "$dir" "$port" "${DEVLIB_DOMAIN_CONTROL:-}" >"$dir/test.out" 2>&1 &
test=$!

# The test has a limit, and each of its own waits has one. While it runs, a target it asks
# for is started.
limit=${RDMA_PAIR_LIMIT:-300}
started=$(date +%s)
failed=0
while kill -0 "$test" 2>/dev/null; do
    if [ -e "$dir/again" ]; then
        stop_target
        start_target
        rm -f "$dir/again"
    fi
    if [ $(($(date +%s) - started)) -ge "$limit" ]; then
        echo "fabrics.sh: $limit s passed: stopping the test" >&2
        kill "$test" 2>/dev/null || true
        failed=1
        break
    fi
    sleep 0.2
done
wait "$test" || failed=1

grep -av '^\[20\|^EAL: ' "$dir/test.out" | sed 's/^/test: /'
grep -aho 'fabrics: .*' "$dir/test.out" || failed=1
if grep -aq '^skipped: ' "$dir/test.out"; then
    echo "fabrics.sh: the test was given no port, or found no target" >&2
    failed=1
fi
if [ "$failed" = 1 ]; then
    sed 's/^/target: /' "$dir/target.log" | tail -n 40 >&2
fi
exit "$failed"
