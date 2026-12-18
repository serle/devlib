#!/bin/sh
# Runs tests/double_map.rs and tests/pa_mode.rs: a port and a drive, both handed to vfio-pci, in one process, the
# range of the program's own mapped for both. The drive is only read, inside its first range.
#
#   DM_PORT            the port's PCI address
#   DM_PORT_BIND       the command that hands the port to vfio-pci, run with the address; its
#                      last line of output is the word that gives it back
#   DM_PORT_UNBIND     the command that gives it back, run with the word and the address
#   NVME_DRIVE_BIND, NVME_DRIVE_UNBIND, NVME_DRIVE_RANGES   as tests/drive.sh takes them
#
# CARGO is the cargo to build with (default `cargo`). Whatever was bound is given back here,
# whatever the test does.
set -eu
: "${DM_PORT:?the port's PCI address}"
: "${DM_PORT_BIND:?the command that hands the port to vfio-pci}"
: "${DM_PORT_UNBIND:?the command that gives it back}"
: "${NVME_DRIVE_BIND:?the command that hands the drive to a user-space driver}"
: "${NVME_DRIVE_UNBIND:?the command that gives it back}"
: "${NVME_DRIVE_RANGES:?the range files the drive's bind writes}"
cd "$(dirname "$0")/.."

# Two tests, each a process of its own (the EAL starts once in a process): the double map, and
# the EAL asked for physical-address mode.
built() {
    ${CARGO:-cargo} test -p devlib-spdk --features test_hw --test "$1" --no-run \
        --message-format=json | sed -n 's/.*"executable":"\([^"]*\/'"$1"'-[^"]*\)".*/\1/p' | tail -n 1
}
binary=$(built double_map)
pa=$(built pa_mode)
[ -x "$binary" ] && [ -x "$pa" ] || { echo "double_map.sh: the test binaries were not built" >&2; exit 1; }

port_word=""
drive_word=""
failed=0
finish() {
    trap - EXIT
    trap '' INT TERM HUP
    set +e
    if [ -n "$drive_word" ]; then
        # shellcheck disable=SC2086 # a command and its arguments
        timeout 120 $NVME_DRIVE_UNBIND "$drive_word" >/dev/null 2>&1 &&
            echo "double_map.sh: the drive was given back" ||
            { echo "double_map.sh: THE DRIVE WAS NOT GIVEN BACK" >&2; failed=1; }
    fi
    if [ -n "$port_word" ]; then
        # shellcheck disable=SC2086 # a command and its arguments
        timeout 120 $DM_PORT_UNBIND "$port_word" "$DM_PORT" >/dev/null 2>&1 &&
            echo "double_map.sh: the port was given back" ||
            { echo "double_map.sh: THE PORT WAS NOT GIVEN BACK" >&2; failed=1; }
    fi
    exit "$failed"
}
trap finish EXIT
trap 'failed=1; exit' INT TERM HUP

# shellcheck disable=SC2086 # a command and its arguments
port_word=$($DM_PORT_BIND "$DM_PORT" | tail -n 1)
# shellcheck disable=SC2086 # a command and its arguments
drive_word=$($NVME_DRIVE_BIND | tail -n 1)
for test in "$binary" "$pa"; do
    DEVLIB_DM_PORT=$DM_PORT NVME_DRIVE_RANGES=$NVME_DRIVE_RANGES "$test" --nocapture --test-threads=1 || failed=1
done
