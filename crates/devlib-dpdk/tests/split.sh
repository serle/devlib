#!/bin/sh
# Runs tests/split.rs: the receiving side behind the left port of a cabled pair (its namespace,
# with the capabilities DPDK's mlx5 driver needs), and frames sent to it from the right port.
#
#   SPLIT_PAIR_LAUNCH   the command that runs a program behind one port of a cabled pair, given
#                       `<pair> <left|right> --caps <caps> --env NAME=<fact>... --wait <s> -- <cmd>`
#   SPLIT_PAIR          the pair (default `a`)
#   SPLIT_VFIO_PCI      where DPDK drives the receiving port itself, the port's PCI address, its
#                       device arguments after it (`0000:21:00.1,ddp_pkg_file=..`): the right
#                       port, on vfio-pci already and this user's. The left one then sends.
#   SPLIT_VFIO_MAC      that port's MAC address
#
# CARGO is the cargo to build with (default `cargo`). The facts named in `--env` are the
# launcher's: the left port's PCI address; the right port's interface and both MAC addresses.
set -eu
: "${SPLIT_PAIR_LAUNCH:?the command that runs a program behind one port of a cabled pair}"
pair=${SPLIT_PAIR:-a}
cd "$(dirname "$0")/.."

binary=$(${CARGO:-cargo} test -p devlib-dpdk --features test_hw --test split --no-run \
    --message-format=json | sed -n 's/.*"executable":"\([^"]*\/split-[^"]*\)".*/\1/p' | tail -n 1)
[ -x "$binary" ] || { echo "split.sh: the test binary was not built" >&2; exit 1; }

# A UDP frame of 606 bytes to the peer, 20 a second for 30 seconds; its payload starts
# 0, 1, 2, … (tests/split.rs checks the split falls between payload bytes 21 and 22).
sender='
import os, socket, struct, time
iface, src, dst = os.environ["SPLIT_IF"], os.environ["SPLIT_MAC"], os.environ["SPLIT_PEER_MAC"]
mac = lambda m: bytes(int(x, 16) for x in m.split(":"))
payload = bytes(range(256)) * 2 + bytes(52)
udp = struct.pack("!HHHH", 9000, 9000, 8 + len(payload), 0) + payload
ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(udp), 0, 0, 64, 17, 0,
                 bytes([10, 99, 0, 2]), bytes([10, 99, 0, 1])) + udp
frame = mac(dst) + mac(src) + b"\x08\x00" + ip
s = socket.socket(socket.AF_PACKET, socket.SOCK_RAW)
s.bind((iface, 0))
for _ in range(600):
    try:
        s.send(frame)
    except OSError:
        pass # no carrier until the receiving port is started
    time.sleep(0.05)
'

if [ -n "${SPLIT_VFIO_PCI:-}" ]; then
    : "${SPLIT_VFIO_MAC:?the MAC address of the port on vfio-pci}"
    DEVLIB_SPLIT_PCI=$SPLIT_VFIO_PCI "$binary" --nocapture --test-threads=1 &
    receiver=$! from=left
else
    # shellcheck disable=SC2086 # a command and its arguments
    $SPLIT_PAIR_LAUNCH "$pair" left --caps net_raw,net_admin --env DEVLIB_SPLIT_PCI=pci --wait 300 \
        -- "$binary" --nocapture --test-threads=1 &
    receiver=$! from=right
fi
sleep 3
# The address the launcher names for a port on vfio-pci is not asked for: it is given.
ask='--env SPLIT_PEER_MAC=peer-mac' peer=
[ -z "${SPLIT_VFIO_MAC:-}" ] || { ask='' peer="env SPLIT_PEER_MAC=$SPLIT_VFIO_MAC"; }
# shellcheck disable=SC2086 # a command and its arguments
$SPLIT_PAIR_LAUNCH "$pair" "$from" --caps net_raw --env SPLIT_IF=ifname --env SPLIT_MAC=mac \
    $ask --wait 300 -- $peer python3 -c "$sender" &
sending=$!
status=0
wait "$receiver" || status=$?
kill "$sending" 2>/dev/null || true
wait "$sending" 2>/dev/null || true
exit "$status"
