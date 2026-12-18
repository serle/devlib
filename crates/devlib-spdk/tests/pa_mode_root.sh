#!/bin/sh
# Runs tests/pa_mode.rs with the privilege to read physical addresses, so the EAL starts in
# physical-address mode and both owners' rules are checked there. Everything is done as the
# user (the build, the binds, the give-backs) except one command: the pa_mode test binary,
# run under `sudo`, the one prompt. Root builds nothing and runs nothing else.
#
#   DM_PORT, DM_PORT_BIND, DM_PORT_UNBIND                 as tests/double_map.sh takes them
#   NVME_DRIVE_BIND, NVME_DRIVE_UNBIND, NVME_DRIVE_RANGES as tests/drive.sh takes them
#   PA_MODE_OUT        where the run's output is written (default `pa-mode-run.txt` here)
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
out=${PA_MODE_OUT:-$PWD/pa-mode-run.txt}
cd "$(dirname "$0")/.."

pa=$(${CARGO:-cargo} test -p devlib-spdk --features test_hw --test pa_mode --no-run \
    --message-format=json | sed -n 's/.*"executable":"\([^"]*\/pa_mode-[^"]*\)".*/\1/p' | tail -n 1)
[ -x "$pa" ] || { echo "pa_mode_root.sh: the test binary was not built" >&2; exit 1; }

dir=$(mktemp -d)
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
            echo "pa_mode_root.sh: the drive was given back" ||
            { echo "pa_mode_root.sh: THE DRIVE WAS NOT GIVEN BACK" >&2; failed=1; }
    fi
    if [ -n "$port_word" ]; then
        # shellcheck disable=SC2086 # a command and its arguments
        timeout 120 $DM_PORT_UNBIND "$port_word" "$DM_PORT" >/dev/null 2>&1 &&
            echo "pa_mode_root.sh: the port was given back" ||
            { echo "pa_mode_root.sh: THE PORT WAS NOT GIVEN BACK" >&2; failed=1; }
    fi
    rm -rf "$dir"
    exit "$failed"
}
trap finish EXIT
trap 'failed=1; exit' INT TERM HUP

# shellcheck disable=SC2086 # a command and its arguments
port_word=$($DM_PORT_BIND "$DM_PORT" | tail -n 1)
# shellcheck disable=SC2086 # a command and its arguments
drive_word=$($NVME_DRIVE_BIND | tail -n 1)

# The one privileged command: the test binary, given its two variables and nothing else.
{
    sudo env DEVLIB_DM_PORT="$DM_PORT" NVME_DRIVE_RANGES="$NVME_DRIVE_RANGES" \
        "$pa" --nocapture --test-threads=1 2>&1
    echo $? >"$dir/status"
} | tee "$out"
[ "$(cat "$dir/status")" = 0 ] || failed=1
echo "pa_mode_root.sh: the output is in $out"
