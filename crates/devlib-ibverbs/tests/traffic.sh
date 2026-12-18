#!/bin/sh
# Runs tests/traffic.rs on both ports of a cabled pair at once, one process per port, and
# says what each printed. The test sends RDMA traffic between the two ports and changes no
# setting; it needs the feature `test_hw`, which this script turns on.
#
# Another two-sided test of the workspace runs the same way, named by its package and test
# target: `tests/traffic.sh <package> <test>`. Its package has the feature `test_hw` too.
#
# The machine's own launcher places each process where its port is reachable (a network
# namespace, as a rule), and tells it which port it has:
#
#   RDMA_PAIR_LAUNCH   a command run as `$RDMA_PAIR_LAUNCH <left|right> -- <command...>`
#   RDMA_PAIR_PREFIX   the prefix of the variables the launcher sets for the command:
#                      <prefix>_SIDE (left or right), <prefix>_RDMA (the device's name),
#                      <prefix>_GID (the index of the port's RoCE v2 GID), <prefix>_ADDR and
#                      <prefix>_PEER_ADDR (the port's IP address and the peer's)
#
#   RDMA_PAIR_LAUNCH="my-launcher pair-a" RDMA_PAIR_PREFIX=MY_PAIR tests/traffic.sh
#
# CARGO is the cargo to build with (default `cargo`). RDMA_PAIR_LIMIT is how many seconds the
# two sides may take together (default 300).
set -eu

: "${RDMA_PAIR_LAUNCH:?the command that runs one side on its port (see the head of this file)}"
: "${RDMA_PAIR_PREFIX:?the prefix of the variables that command sets}"
package=${1:-devlib-ibverbs}
target=${2:-traffic}
cd "$(dirname "$0")/.."

# Built first, by the caller: neither side builds anything.
binary=$(${CARGO:-cargo} test -p "$package" --features test_hw --test "$target" --no-run \
    --message-format=json |
    sed -n "s/.*\"executable\":\"\([^\"]*\/$target-[^\"]*\)\".*/\1/p" | tail -n 1)
[ -x "$binary" ] || { echo "traffic.sh: the test binary was not built" >&2; exit 1; }

out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

# One side: the launcher's variables under the names the test reads, then the test.
side() {
    p=$RDMA_PAIR_PREFIX
    # shellcheck disable=SC2086 # the launcher is a command and its arguments
    $RDMA_PAIR_LAUNCH "$1" -- /bin/sh -c "
        DEVLIB_PAIR_SIDE=\$${p}_SIDE DEVLIB_PAIR_RDMA=\$${p}_RDMA DEVLIB_PAIR_GID=\$${p}_GID \
        DEVLIB_PAIR_ADDR=\$${p}_ADDR DEVLIB_PAIR_PEER_ADDR=\$${p}_PEER_ADDR \
        exec \"\$0\" --nocapture --test-threads=1" "$binary" >"$out/$1" 2>&1
}

side left &
left=$!
side right &
right=$!
# Neither side is waited for once the other has failed, and the two have a limit together
# (RDMA_PAIR_LIMIT seconds). Each side also ends by itself: every wait in the test has a
# limit, the meeting included. A launcher that runs as another user may not take the signal;
# the test's own limits then end it.
limit=${RDMA_PAIR_LIMIT:-300}
started=$(date +%s)
failed=0
left_ended=0
right_ended=0
while [ "$left_ended" = 0 ] || [ "$right_ended" = 0 ]; do
    if [ "$left_ended" = 0 ] && ! kill -0 "$left" 2>/dev/null; then
        wait "$left" || failed=1
        left_ended=1
    fi
    if [ "$right_ended" = 0 ] && ! kill -0 "$right" 2>/dev/null; then
        wait "$right" || failed=1
        right_ended=1
    fi
    if [ "$failed" = 1 ] || [ $(($(date +%s) - started)) -ge "$limit" ]; then
        if [ "$left_ended" = 0 ] || [ "$right_ended" = 0 ]; then
            echo "traffic.sh: a side failed, or $limit s passed: stopping the other" >&2
            failed=1
            [ "$left_ended" = 1 ] || kill "$left" 2>/dev/null || true
            [ "$right_ended" = 1 ] || kill "$right" 2>/dev/null || true
        fi
        break
    fi
    sleep 0.2
done

for s in left right; do
    sed "s/^/$s: /" "$out/$s"
done
grep -ho 'traffic: .*' "$out/left" "$out/right" || failed=1
if grep -q '^skipped: ' "$out/left" "$out/right"; then
    echo "traffic.sh: a side was given no port" >&2
    failed=1
fi
exit "$failed"
