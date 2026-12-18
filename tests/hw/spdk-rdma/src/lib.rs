//! Test only, and empty: the test is `tests/domain.rs`, SPDK's NVMe RDMA transport handed a
//! memory domain whose memory devlib-ibverbs registered at an iova of its own. It sits in a
//! package of its own because it needs two families, and neither depends on the other.
