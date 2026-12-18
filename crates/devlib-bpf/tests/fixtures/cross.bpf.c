// The cross-check fixture: the steering program of `programs/src/steer.rs`, written in C and
// built by clang, so that the family is seen to load an object a C toolchain made as well as one
// the Rust toolchain made. Frames of ethertype 0x88B5, and IPv4/UDP frames to port 34997, go to
// the AF_XDP socket bound to the queue they arrived on; everything else goes on to the kernel's
// stack. `seen` counts the steered frames per queue.
#include <linux/bpf.h>
#include <linux/if_ether.h>
#include <linux/ip.h>
#include <linux/udp.h>
#include <linux/in.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_endian.h>

struct { __uint(type, BPF_MAP_TYPE_XSKMAP); __uint(max_entries, 64); __type(key, __u32); __type(value, __u32); } xsks SEC(".maps");
struct { __uint(type, BPF_MAP_TYPE_ARRAY); __uint(max_entries, 64); __type(key, __u32); __type(value, __u64); } seen SEC(".maps");

SEC("xdp")
int steer(struct xdp_md *ctx)
{
	void *data = (void *)(long)ctx->data, *end = (void *)(long)ctx->data_end;
	struct ethhdr *eth = data;
	if ((void *)(eth + 1) > end) return XDP_PASS;
	if (eth->h_proto == bpf_htons(ETH_P_IP)) {
		struct iphdr *ip = (void *)(eth + 1);
		if ((void *)(ip + 1) > end || ip->protocol != IPPROTO_UDP || ip->ihl != 5) return XDP_PASS;
		struct udphdr *udp = (void *)(ip + 1);
		if ((void *)(udp + 1) > end || udp->dest != bpf_htons(34997)) return XDP_PASS;
	} else if (eth->h_proto != bpf_htons(0x88B5)) {
		return XDP_PASS;
	}
	__u32 q = ctx->rx_queue_index;
	__u64 *n = bpf_map_lookup_elem(&seen, &q);
	if (n) __sync_fetch_and_add(n, 1);
	return bpf_redirect_map(&xsks, q, XDP_PASS);
}

SEC("xdp")
int pass(struct xdp_md *ctx) { return XDP_PASS; }

// This source is under the MIT licence (or Apache-2.0), which the kernel counts as compatible
// with its own under this name.
char _license[] SEC("license") = "Dual MIT/GPL";
