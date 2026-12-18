#!/bin/sh
# Runs tests/drive.rs and then tests/drive_blocks.rs on a real NVMe drive, through SPDK's own
# driver for the PCI bus and then through its block-device layer over that driver. The tests
# WRITE TO THE DRIVE, inside the block ranges they are given and nowhere else; they need the
# feature `test_hw`, which this script turns on.
#
# The kernel's driver must let go of the drive first, and take it back afterwards. That is the
# machine's own rig's work, not this script's and not the test's; the script is told how to
# ask for it:
#
#   NVME_DRIVE_SERIAL   the drive's serial number, as the kernel reports it. The script
#                       refuses a drive that holds a mounted filesystem.
#   NVME_DRIVE_BIND     a command that hands that drive's controller to a user-space driver
#                       and prints, as its last line, the word to give it back with
#   NVME_DRIVE_UNBIND   a command run as `$NVME_DRIVE_UNBIND <word>` that gives the controller
#                       back to the kernel and waits for its block devices
#   NVME_DRIVE_RANGES   the range files the bind writes, separated by ':'; each is lines of
#                       `key: value` (label, serial, pci, nsid, lba_size, start_lba,
#                       lba_count). The test writes only inside them.
#   NVME_DRIVE_WITNESS  optional: a command whose output must be the same before the bind and
#                       after the unbind (hashes of what the test must not change, say)
#
#   NVME_DRIVE_SERIAL=S123 NVME_DRIVE_BIND="my-rig bind S123" NVME_DRIVE_UNBIND="my-rig unbind" \
#   NVME_DRIVE_RANGES=/run/my-rig/a.range:/run/my-rig/b.range tests/drive.sh
#
# CARGO is the cargo to build with (default `cargo`). NVME_DRIVE_LIMIT is how many seconds the
# two tests may take together (default 300), and NVME_DRIVE_UNBIND_LIMIT how many the unbind
# may take (default 120). NVME_DRIVE_ROOT is read in place of `/` for `/sys` and `/proc`: the
# script's own test (tests/drive_giveback.sh) sets it, and nothing else does.
#
# The drive is given back whenever this script ends: when the test fails, when it is stopped
# at its limit, and when the script is interrupted, also while the bind is still running (the
# bind then runs to its end first) and also when it is interrupted again during the give-back.
# Afterwards the kernel must show the same drive with the same partitions as before, or the
# run has failed. One run at a time has a drive: a second is refused while the first holds
# the lock file named for the serial. A script killed outright (SIGKILL) gives nothing back;
# its test is then sent SIGTERM, where `setpriv` is installed.
set -eu

: "${NVME_DRIVE_SERIAL:?the serial number of the drive to test (see the head of this file)}"
: "${NVME_DRIVE_BIND:?the command that hands the drive to a user-space driver}"
: "${NVME_DRIVE_UNBIND:?the command that gives it back, run with the word the bind printed}"
: "${NVME_DRIVE_RANGES:?the range files the bind writes, separated by ':'}"
cd "$(dirname "$0")/.."
root=${NVME_DRIVE_ROOT:-}

# The drive's block device, by its serial number: its name may differ from boot to boot.
drive() {
    for d in "$root"/sys/block/nvme*n*; do
        [ -r "$d/device/serial" ] || continue
        if [ "$(tr -d ' \n' <"$d/device/serial")" = "$NVME_DRIVE_SERIAL" ]; then
            basename "$d"
            return 0
        fi
    done
    return 1
}

# What the kernel says of the drive and its partitions: one line each.
table() {
    d=$root/sys/block/$1
    echo "drive: $(sed 's/ *$//' "$d/device/model"), $(cat "$d/size") sectors"
    for p in "$d/$1"p*; do
        [ -r "$p/start" ] || continue
        echo "partition $(cat "$p/partition"): $(sed -n 's/^PARTNAME=//p' "$p/uevent") from $(cat "$p/start"), $(cat "$p/size") sectors"
    done
}

blk=$(drive) || { echo "drive.sh: the kernel has no NVMe drive with serial $NVME_DRIVE_SERIAL" >&2; exit 1; }
if grep -q "^/dev/$blk" "$root/proc/mounts" || grep -q "^/dev/$blk" "$root/proc/swaps"; then
    echo "drive.sh: $blk holds a mounted filesystem or swap: not a drive to test on" >&2
    exit 1
fi
# A holder of the whole drive (a device-mapper or md device over it) or of a partition.
for holder in "$root"/sys/block/"$blk"/holders/* "$root"/sys/block/"$blk"/"$blk"p*/holders/*; do
    [ -e "$holder" ] || continue
    echo "drive.sh: $blk or a partition of it is held by $(basename "$holder"): not a drive to test on" >&2
    exit 1
done
model=$(sed 's/ *$//' "$root/sys/block/$blk/device/model")
bytes=$(($(cat "$root/sys/block/$blk/size") * 512))

# One run at a time has the drive. The lock is this script's descriptor 9, which no command
# it starts is given.
lock=${TMPDIR:-/tmp}/devlib-drive-$NVME_DRIVE_SERIAL.lock
exec 9>"$lock"
flock -n 9 || { echo "drive.sh: another run has the drive (it holds $lock)" >&2; exit 1; }

# Built first: nothing is built while the kernel is without the drive. Two tests, each a
# process of its own, since the env layer starts once in a process: the NVMe driver itself,
# then the same drive through the block-device layer.
built() {
    ${CARGO:-cargo} test -p devlib-spdk --features test_hw --test "$1" --no-run \
        --message-format=json 9>&- |
        sed -n 's/.*"executable":"\([^"]*\/'"$1"'-[^"]*\)".*/\1/p' | tail -n 1
}
driver=$(built drive)
blocks=$(built drive_blocks)
[ -x "$driver" ] && [ -x "$blocks" ] || { echo "drive.sh: the test binaries were not built" >&2; exit 1; }

dir=$(mktemp -d)
table "$blk" >"$dir/table.before"
if [ -n "${NVME_DRIVE_WITNESS:-}" ]; then
    # shellcheck disable=SC2086 # a command and its arguments
    $NVME_DRIVE_WITNESS >"$dir/witness.before" 9>&- || { echo "drive.sh: the witness failed" >&2; rm -rf "$dir"; exit 1; }
fi

word=""
test=""
failed=0

# Gives the drive back, and checks that the kernel has it again as it was. The word is never
# printed. A signal that arrives from here on is ignored: the give-back runs to its end.
finish() {
    trap - EXIT
    trap '' INT TERM HUP
    set +e
    # A signal during the bind ends the script before the word is read: the bind left it in
    # its file when it succeeded, and only then.
    if [ -z "$word" ] && [ -s "$dir/word" ]; then
        word=$(tail -n 1 "$dir/word")
    fi
    if [ -n "$test" ] && kill -0 "$test" 2>/dev/null; then
        kill "$test" 2>/dev/null || true
        n=0
        while kill -0 "$test" 2>/dev/null && [ "$n" -lt 100 ]; do
            sleep 0.1
            n=$((n + 1))
        done
        kill -9 "$test" 2>/dev/null || true
        wait "$test" 2>/dev/null || true
    fi
    if [ -n "$word" ]; then
        # shellcheck disable=SC2086 # a command and its arguments
        if timeout "${NVME_DRIVE_UNBIND_LIMIT:-120}" $NVME_DRIVE_UNBIND "$word" >"$dir/unbind.out" 2>&1 9>&-; then
            echo "drive.sh: the drive was given back"
        else
            sed 's/^/unbind: /' "$dir/unbind.out" >&2
            echo "drive.sh: THE DRIVE WAS NOT GIVEN BACK: run the unbind by hand" >&2
            failed=1
        fi
        n=0
        until back=$(drive); do
            n=$((n + 1))
            [ "$n" -lt 300 ] || break
            sleep 0.1
        done
        if [ -n "${back:-}" ]; then
            table "$back" >"$dir/table.after"
            if cmp -s "$dir/table.before" "$dir/table.after"; then
                echo "drive.sh: the kernel has $back again, with the partitions it had:"
                sed 's/^/  /' "$dir/table.after"
            else
                echo "drive.sh: THE KERNEL'S VIEW OF THE DRIVE CHANGED:" >&2
                diff "$dir/table.before" "$dir/table.after" >&2 || true
                failed=1
            fi
        else
            echo "drive.sh: THE KERNEL DOES NOT SHOW THE DRIVE AGAIN" >&2
            failed=1
        fi
        if [ -n "${NVME_DRIVE_WITNESS:-}" ] && [ -n "${back:-}" ]; then
            # shellcheck disable=SC2086 # a command and its arguments
            $NVME_DRIVE_WITNESS >"$dir/witness.after" 9>&- || failed=1
            if cmp -s "$dir/witness.before" "$dir/witness.after"; then
                echo "drive.sh: the witness is unchanged:"
                sed 's/^/  /' "$dir/witness.after"
            else
                echo "drive.sh: THE WITNESS CHANGED:" >&2
                diff "$dir/witness.before" "$dir/witness.after" >&2 || true
                failed=1
            fi
        fi
    fi
    rm -rf "$dir"
    exit "$failed"
}
trap finish EXIT
trap 'failed=1; exit 1' INT TERM HUP

# The bind runs with the signals ignored, so it runs to its end, and its output becomes the
# word's file only when it succeeded: whenever the script is interrupted, `finish` finds the
# word exactly when the drive was handed over.
(
    trap '' INT TERM HUP
    # shellcheck disable=SC2086 # a command and its arguments
    $NVME_DRIVE_BIND >"$dir/bind.out" 2>"$dir/bind.err" 9>&- && mv "$dir/bind.out" "$dir/word"
) || true
if [ -s "$dir/word" ]; then
    word=$(tail -n 1 "$dir/word")
fi
if [ -z "$word" ]; then
    sed 's/^/bind: /' "$dir/bind.err" >&2
    echo "drive.sh: the drive was not handed over" >&2
    failed=1
    exit 1
fi
echo "drive.sh: $blk ($model, serial $NVME_DRIVE_SERIAL) was handed over"

# Runs one test binary, for at most what is left of the limit, and prints what it said.
limit=${NVME_DRIVE_LIMIT:-300}
started=$(date +%s)
# The test is sent SIGTERM when this script dies, however it dies.
leash=""
if command -v setpriv >/dev/null 2>&1; then
    leash="setpriv --pdeathsig TERM"
fi
run() {
    # shellcheck disable=SC2086 # a command and its arguments, or nothing
    DEVLIB_DRIVE_RANGES=$NVME_DRIVE_RANGES DEVLIB_DRIVE_MODEL=$model \
        DEVLIB_DRIVE_SERIAL=$NVME_DRIVE_SERIAL DEVLIB_DRIVE_BYTES=$bytes \
        $leash "$1" --nocapture --test-threads=1 >"$dir/test.out" 2>&1 </dev/null 9>&- &
    test=$!
    while kill -0 "$test" 2>/dev/null; do
        if [ $(($(date +%s) - started)) -ge "$limit" ]; then
            echo "drive.sh: $limit s passed: stopping the test" >&2
            failed=1
            return
        fi
        sleep 0.2
    done
    wait "$test" || failed=1
    test=""
    grep -av '^\[20\|^EAL: \|^TELEMETRY: ' "$dir/test.out" | sed 's/^/test: /'
    grep -aho 'drive: .*' "$dir/test.out" || failed=1
    if grep -aq '^skipped: ' "$dir/test.out"; then
        echo "drive.sh: the test did not run" >&2
        failed=1
    fi
    [ "$failed" = 0 ] || grep -a '^\[20\|^EAL: ' "$dir/test.out" | tail -n 40 | sed 's/^/driver: /' >&2
}

run "$driver"
[ "$failed" != 0 ] || run "$blocks"
exit "$failed"
