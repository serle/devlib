//! Test only, and empty. `tests/dmabuf.rs`: a GPU's memory exported as a dma-buf and registered
//! with an RDMA card. `tests/dpdk_extbuf.rs`: a probe of DPDK's `mlx5` driver given a pool of
//! external buffers in a GPU's memory, which it refuses. `tests/bpf_map_pin.rs`: a probe of the
//! GPU's and the card's pinning registrations of a BPF array map's page. They sit in a package of
//! their own because each needs two families or more, and no family depends on another.
