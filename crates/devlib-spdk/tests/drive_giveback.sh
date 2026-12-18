#!/bin/sh
# The give-back of tests/drive.sh, run against a made-up machine: a folder in place of `/sys`
# and `/proc`, and harmless commands in place of the rig and of cargo. Nothing here touches a
# drive, and no test binary is started.
#
#   a signal during the bind    the bind runs to its end, and the drive is given back with
#                               the word the bind printed
#   a second signal             one that arrives during the give-back does not stop it
#   a bind that fails           nothing is given back, and nothing is passed to the unbind
#   a second run                refused while the first holds the drive's lock
#   a holder of the whole drive refused
set -eu
here=$(cd "$(dirname "$0")" && pwd)
fake=$(mktemp -d)
trap 'rm -rf "$fake"' EXIT
serial=GIVEBACK$$
blk=$fake/root/sys/block/nvme9n1
mkdir -p "$blk/device" "$blk/holders" "$fake/root/proc" "$fake/bin" "$fake/tmp"
echo "$serial" >"$blk/device/serial"
echo "a made-up drive" >"$blk/device/model"
echo 1000 >"$blk/size"
: >"$fake/root/proc/mounts"
: >"$fake/root/proc/swaps"
# In place of cargo: it names a test binary that is never run.
cat >"$fake/bin/cargo" <<SH
#!/bin/sh
while [ "\$1" != --test ]; do shift; done
printf '{"executable":"%s/bin/%s-0000"}\n' "$fake" "\$2"
SH
printf '#!/bin/sh\nsleep 30\n' >"$fake/bin/drive-0000"
cp "$fake/bin/drive-0000" "$fake/bin/drive_blocks-0000"
# The rig: a bind that takes a while and prints its word last, and an unbind that takes a
# while and records the word it was given.
printf '#!/bin/sh\nsleep "${BIND_TAKES:-1}"\necho bound\n[ -z "${BIND_FAILS:-}" ] || exit 3\necho THE-WORD\n' >"$fake/bin/bind"
printf '#!/bin/sh\nsleep "${UNBIND_TAKES:-0}"\necho "$1" >>"%s/given-back"\n' "$fake" >"$fake/bin/unbind"
chmod +x "$fake"/bin/*

# Starts the script in the background, in a session of its own; its pid is in $run.
start() {
    rm -f "$fake/given-back"
    TMPDIR=$fake/tmp NVME_DRIVE_ROOT=$fake/root NVME_DRIVE_SERIAL=$serial CARGO=$fake/bin/cargo \
        NVME_DRIVE_BIND=$fake/bin/bind NVME_DRIVE_UNBIND=$fake/bin/unbind \
        NVME_DRIVE_RANGES=$fake/none.range setsid sh "$here/drive.sh" >"$fake/out" 2>&1 &
    run=$!
}
ended() {
    code=0
    wait "$run" || code=$?
}
fail() {
    echo "drive_giveback.sh: $1" >&2
    sed 's/^/  drive.sh: /' "$fake/out" >&2
    exit 1
}
given() {
    [ -f "$fake/given-back" ] && [ "$(cat "$fake/given-back")" = "$1" ]
}

# A signal while the bind runs.
BIND_TAKES=1 start
sleep 0.4
kill -TERM "$run"
ended
[ "$code" = 1 ] || fail "interrupted during the bind, the script ended $code and not 1"
given THE-WORD || fail "interrupted during the bind, the drive was not given back with the bind's word"

# The same, and a second signal while the unbind runs.
export UNBIND_TAKES=1
BIND_TAKES=1 start
sleep 0.4
kill -TERM "$run"
sleep 1.1
kill -TERM "$run" 2>/dev/null || true
kill -INT "$run" 2>/dev/null || true
ended
given THE-WORD || fail "a second signal during the give-back stopped it"
unset UNBIND_TAKES

# A bind that fails hands nothing over: its last line is no word, and the unbind is not run.
BIND_FAILS=1 BIND_TAKES=0 start
ended
[ "$code" = 1 ] || fail "after a failed bind the script ended $code and not 1"
[ ! -e "$fake/given-back" ] || fail "after a failed bind the unbind was run"

# A second run while the first has the drive.
BIND_TAKES=2 start
first=$run
sleep 0.5
start
ended
grep -q "another run has the drive" "$fake/out" || fail "a second run was not refused"
[ ! -e "$fake/given-back" ] || fail "the refused run gave the drive back"
run=$first
kill -TERM "$run"
ended

# A holder of the whole drive.
: >"$blk/holders/dm-0"
start
ended
grep -q "is held by dm-0" "$fake/out" || fail "a drive held as a whole was not refused"
rm "$blk/holders/dm-0"

echo "drive_giveback.sh: given back after a signal during the bind, and through a second signal; nothing given back after a failed bind; a second run and a held drive refused"
