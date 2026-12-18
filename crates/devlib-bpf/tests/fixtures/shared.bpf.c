// The shared-memory fixture: an array the process maps (`BPF_F_MMAPABLE`), an arena, and an
// array that is not mappable. `bump` adds 1 to `stats[0]` on every run, so a program's write is
// seen through the process's mapping. Built twice: with `-DARENA_FAULTS` (faults.bpf.o) the arena
// is one whose missing pages fault (`BPF_F_SEGV_ON_FAULT`), and there is no program: a map alone
// needs no right over the network.
#include <linux/bpf.h>
#include <bpf/bpf_helpers.h>

struct { __uint(type, BPF_MAP_TYPE_ARRAY); __uint(map_flags, BPF_F_MMAPABLE); __uint(max_entries, 16); __type(key, __u32); __type(value, __u64); } stats SEC(".maps");
#ifdef ARENA_FAULTS
#define ARENA_FLAGS (BPF_F_MMAPABLE | BPF_F_SEGV_ON_FAULT)
#else
#define ARENA_FLAGS BPF_F_MMAPABLE
#endif

struct { __uint(type, BPF_MAP_TYPE_ARENA); __uint(map_flags, ARENA_FLAGS); __uint(max_entries, 4); } arena SEC(".maps");
struct { __uint(type, BPF_MAP_TYPE_ARRAY); __uint(max_entries, 4); __type(key, __u32); __type(value, __u64); } plain SEC(".maps");

#ifndef ARENA_FAULTS
SEC("xdp")
int bump(struct xdp_md *ctx)
{
	__u32 zero = 0;
	__u64 *n = bpf_map_lookup_elem(&stats, &zero);
	if (n) __sync_fetch_and_add(n, 1);
	return XDP_PASS;
}
#endif

// This source is under the MIT licence (or Apache-2.0), which the kernel counts as compatible
// with its own under this name.
char _license[] SEC("license") = "Dual MIT/GPL";
