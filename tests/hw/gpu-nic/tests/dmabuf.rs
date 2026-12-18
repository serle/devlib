//! A GPU's memory, exported as a dma-buf and registered with an RDMA card, reached across a
//! cabled pair: one side of it. The same binary runs twice at once, once per port, and the two
//! processes meet over TCP.
//!
//! Left holds the GPU. It exports a range of device memory (`cuMemGetHandleForAddressRange`),
//! adopts the descriptor into the world as a `DmaBuf`, and registers it with its port's card
//! (`ibv_reg_dmabuf_mr`). Right registers host memory. Left writes its device memory into
//! right's host memory, then reads right's host memory into its device memory: the card
//! reaches the GPU directly both times, and every byte is checked where it lands. Last, left
//! times both directions and prints what they moved.
//!
//! What it does to the devices: it allocates device memory and host memory, makes a completion
//! queue, a queue pair and a registration on each port, and destroys them. It changes no
//! setting of a device, a port or a driver.
//!
//! The port comes from the environment, as for devlib-ibverbs' traffic test; that test's
//! script starts both sides (`crates/devlib-ibverbs/tests/traffic.sh gpu-nic dmabuf`):
//!
//! | variable | holds |
//! |---|---|
//! | `DEVLIB_PAIR_SIDE` | `left` (the GPU's side, listens) or `right` (connects) |
//! | `DEVLIB_PAIR_RDMA` | the RDMA device's name |
//! | `DEVLIB_PAIR_GID` | the index of the port's RoCE v2 GID |
//! | `DEVLIB_PAIR_ADDR`, `DEVLIB_PAIR_PEER_ADDR` | the port's IP address and the peer's |
//!
//! Without them, or where the left side has no GPU that exports a dma-buf, the test says so
//! and passes, on both sides.

#![cfg(feature = "test_hw")]

#[path = "../../../../crates/devlib-ibverbs/tests/common/mod.rs"]
mod common;

use core::ffi::c_int;
use core::ptr::{self, NonNull};
use std::env;
use std::os::fd::{AsFd, OwnedFd};
use std::time::{Duration, Instant};

use common::errno;
use common::peer::{Peer, Side};
use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_cuda::{Context, Location, VmmAllocation, VmmSpec, abi as cuda};
use devlib_ibverbs::abi::{self, ibv_access_flags as access};
use devlib_ibverbs::{ConnectSpec, Cq, CqSpec, Mr, MrSpec, Pd, Qp, QpSpec, Range};
use worldports::{FdOf, IntoOwnedFd, World};
use worldports_host::observed;

/// The card's entries, found by name. The floor is the node that brought dma-buf
/// registrations.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:dmabuf-mr" = devlib::Version::node("IBVERBS_1.12")))]
struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_query_gid: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_reg_mr: _,
    ibv_reg_mr_iova2: Option<_>,
    ibv_reg_dmabuf_mr: _,
    ibv_dereg_mr: _,
    ibv_create_cq: _,
    ibv_destroy_cq: _,
    ibv_create_qp: _,
    ibv_modify_qp: _,
    ibv_query_qp: _,
    ibv_destroy_qp: _,
}

/// The data path, read from the open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    poll_cq: _,
}

/// The GPU's entries. The floor is the export of a range as a dma-buf, CUDA 11.7.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:dmabuf" = devlib::Version::number(11070)))]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuMemGetAllocationGranularity: _,
    cuMemAddressReserve: _,
    cuMemAddressFree: _,
    cuMemCreate: _,
    cuMemRelease: _,
    cuMemMap: _,
    cuMemUnmap: _,
    cuMemSetAccess: _,
    cuMemcpyHtoD_v2: _,
    cuMemcpyDtoH_v2: _,
    cuMemGetHandleForAddressRange: _,
}

type VerbsOf<W> = devlib_ibverbs::Bound<W, &'static Verbs>;
type Path<W> = devlib_ibverbs::Bound<W, Ops>;
type GpuOf<W> = devlib_cuda::Bound<W, &'static Gpu>;

const OK: cuda::CUresult = cuda::CUresult::SUCCESS;

/// The TCP port the two sides meet on: not the traffic test's, so the two may share a pair.
const MEET: u16 = 47_213;
/// How long any one step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(20);
/// The bytes each side registers: the GPU's range on the left, host memory on the right.
const REGION: usize = 16 << 20;
/// What one timed request moves, how many go, and how many are out at once.
const CHUNK: usize = 1 << 20;
const CHUNKS: u32 = 1024;
const DEPTH: u32 = 16;
/// The reads out at once, each way: as many as the stream keeps out, which the card allows
/// (`max_qp_rd_atom` is 16 on a ConnectX-6 Lx).
const READS: u8 = 16;
const _: () = assert!(
    READS as u32 == DEPTH,
    "a read stream keeps `DEPTH` reads out"
);
/// The one-at-a-time requests timed for their latency, of `SMALL` bytes each.
const ONE_BY_ONE: u32 = 10_000;
const SMALL: usize = 64;

/// What one side tells the other before the queue pairs are connected.
#[derive(Debug, Clone, Copy)]
struct Hello {
    qp_num: u32,
    psn: u32,
    rkey: u32,
    /// The address the card knows the registration's first byte by.
    iova: u64,
    gid: [u8; 16],
}

impl Hello {
    fn to_bytes(self) -> [u8; 36] {
        let mut bytes = [0; 36];
        bytes[0..4].copy_from_slice(&self.qp_num.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.psn.to_be_bytes());
        bytes[8..12].copy_from_slice(&self.rkey.to_be_bytes());
        bytes[12..20].copy_from_slice(&self.iova.to_be_bytes());
        bytes[20..36].copy_from_slice(&self.gid);
        bytes
    }

    fn from_bytes(bytes: [u8; 36]) -> Self {
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        Self {
            qp_num: word(0),
            psn: word(4),
            rkey: word(8),
            iova: u64::from_be_bytes(bytes[12..20].try_into().expect("8 bytes")),
            gid: bytes[20..36].try_into().expect("16 bytes"),
        }
    }
}

/// A pattern of `len` bytes that says who wrote it and where each byte sits.
fn pattern(tag: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            let [low, high, top, ..] = i.to_le_bytes();
            tag ^ low ^ high.rotate_left(3) ^ top.rotate_left(5)
        })
        .collect()
}

/// The first byte where `got` differs from `want`, to name in a failure.
fn first_difference(got: &[u8], want: &[u8]) -> Option<usize> {
    got.iter().zip(want).position(|(g, w)| g != w)
}

/// One side's queue pair and completion queue, and its data path.
struct End<'a, W: World> {
    verbs: &'a VerbsOf<W>,
    ops: Path<W>,
    cq: &'a Cq<W>,
    qp: &'a Qp<W>,
}

impl<W: World> End<'_, W> {
    /// Posts one signalled RDMA request moving `len` bytes between the local `(address, lkey)`
    /// and the remote `(address, rkey)`.
    fn post(&self, opcode: abi::ibv_wr_opcode, len: usize, local: (u64, u32), remote: (u64, u32)) {
        let mut sge = abi::ibv_sge {
            addr: local.0,
            length: u32::try_from(len).expect("one request is under 4 GiB"),
            lkey: local.1,
        };
        let mut wr = abi::ibv_send_wr {
            sg_list: &raw mut sge,
            num_sge: 1,
            opcode,
            send_flags: abi::ibv_send_flags::SIGNALED.bits(),
            ..Default::default()
        };
        wr.wr.rdma = abi::ibv_send_wr_rdma {
            remote_addr: remote.0,
            rkey: remote.1,
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the request is read during the
        // call, and both registrations it names outlive every request.
        let posted = unsafe {
            self.ops
                .post_send(self.qp.as_ptr(), &raw mut wr, &raw mut bad)
        };
        assert_eq!(posted, 0, "post_send");
    }

    /// The pair's state, as the library says it.
    fn state(&self) -> abi::ibv_qp_state {
        let mut now = abi::ibv_qp_attr::default();
        let mut with = abi::ibv_qp_init_attr::default();
        let which = abi::ibv_qp_attr_mask::STATE.bits().cast_signed();
        // SAFETY: the pair is live and both structures are valid for the write.
        let asked = unsafe {
            self.verbs
                .ibv_query_qp(self.qp.as_ptr(), &raw mut now, which, &raw mut with)
        };
        assert_eq!(asked, 0, "ibv_query_qp");
        now.qp_state
    }

    /// Polls until `count` completions have arrived, each a success.
    fn complete(&self, count: u32) {
        let start = Instant::now();
        let mut done = 0;
        let mut wcs = [abi::ibv_wc::default(); 16];
        while done < count {
            // Never more than are owed: a completion polled here and not counted would be lost
            // to the next call.
            let owed = c_int::try_from((count - done).min(16)).expect("at most 16");
            // SAFETY: the queue is live and of the table's device, and `wcs` has room for 16.
            let polled = unsafe { self.ops.poll_cq(self.cq.as_ptr(), owed, wcs.as_mut_ptr()) };
            assert!(polled >= 0, "poll_cq: {polled}");
            for wc in &wcs[..polled.unsigned_abs() as usize] {
                assert_eq!(wc.status, abi::ibv_wc_status::SUCCESS, "a request failed");
            }
            done += polled.unsigned_abs();
            assert!(
                start.elapsed() < PATIENCE,
                "{done} of {count} completions; the pair is {:?}",
                self.state()
            );
        }
    }

    /// Moves `count` requests of `len` bytes, `depth` out at once, walking through both
    /// regions; answers how long they took.
    fn stream(
        &self,
        opcode: abi::ibv_wr_opcode,
        (len, count, depth): (usize, u32, u32),
        local: (u64, u32),
        remote: (u64, u32),
    ) -> Duration {
        let slots = (REGION / len) as u64;
        let at = |i: u32| (u64::from(i) % slots) * len as u64;
        let start = Instant::now();
        let mut posted = 0;
        while posted < count.min(depth) {
            self.post(
                opcode,
                len,
                (local.0 + at(posted), local.1),
                (remote.0 + at(posted), remote.1),
            );
            posted += 1;
        }
        // One completion frees one slot: the queue never holds more than `depth`.
        for _ in 0..count {
            self.complete(1);
            if posted < count {
                self.post(
                    opcode,
                    len,
                    (local.0 + at(posted), local.1),
                    (remote.0 + at(posted), remote.1),
                );
                posted += 1;
            }
        }
        start.elapsed()
    }
}

/// Gb/s for `count` requests of `len` bytes in `took`.
fn rate(len: usize, count: u32, took: Duration) -> f64 {
    (len as f64 * f64::from(count) * 8.0) / took.as_secs_f64() / 1e9
}

/// The GPU side's memory: one allocation the card may reach, filled with a pattern, exported
/// whole as a dma-buf and adopted into the world. Answers `None`, having said why, where the GPU
/// exports none.
///
/// The world must give its descriptor up (`FdOf<W>: IntoOwnedFd`): the registration borrows a
/// plain descriptor, not the world's.
fn gpu_range<W: World>(gpu: &GpuOf<W>, context: &Context<W>) -> Option<(VmmAllocation<W>, OwnedFd)>
where
    FdOf<W>: IntoOwnedFd,
{
    let mut exports: c_int = 0;
    let attribute = cuda::CUdevice_attribute::DMA_BUF_SUPPORTED;
    // SAFETY: `exports` is valid for the write, and the device is the driver's.
    let asked = unsafe { gpu.cuDeviceGetAttribute(&raw mut exports, attribute, context.device()) };
    if asked != OK || exports == 0 {
        absent("the GPU exports no dma-buf: NVIDIA's open kernel module does");
        return None;
    }
    let spec = VmmSpec {
        size: REGION,
        location: Location::Device,
        exportable: false,
        rdma: true,
    };
    let memory = VmmAllocation::new(gpu, context, spec).expect("an allocation the card reaches");
    assert_eq!(memory.len(), REGION, "a whole number of granules");
    let filled = pattern(0xA5, REGION);
    // SAFETY: `filled` holds `REGION` bytes, and the allocation as many; the context is
    // current on this thread for the whole side.
    let copied = unsafe { gpu.cuMemcpyHtoD_v2(memory.ptr(), filled.as_ptr().cast(), REGION) };
    assert_eq!(copied, OK);
    let dma_buf = memory
        .export_dma_buf(gpu)
        .expect("the GPU says it exports dma-bufs");
    assert_eq!(dma_buf.size(), REGION);
    let fd = dma_buf
        .into_owned_fd()
        .unwrap_or_else(|_| panic!("a world over the kernel gives it up"));
    Some((memory, fd))
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one side's whole run, in the order it happens"
)]
fn a_gpu_range_registered_as_a_dma_buf_is_written_and_read_by_the_peer_port() {
    let var = |name: &str| env::var(format!("DEVLIB_PAIR_{name}")).ok();
    let (Some(side), Some(device), Some(gid), Some(own), Some(peer)) = (
        var("SIDE"),
        var("RDMA"),
        var("GID"),
        var("ADDR"),
        var("PEER_ADDR"),
    ) else {
        return absent(
            "no port of a cabled pair is named: start both sides with \
             crates/devlib-ibverbs/tests/traffic.sh gpu-nic dmabuf",
        );
    };
    let side = match side.as_str() {
        "left" => Side::Left,
        "right" => Side::Right,
        other => panic!("DEVLIB_PAIR_SIDE is `left` or `right`, not `{other}`"),
    };
    let gid_index: u8 = gid.parse().expect("DEVLIB_PAIR_GID is a small number");

    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = Verbs::resolve(&w).expect("libibverbs resolves, with dma-buf registrations");

    // The GPU first: left tells right whether there is one, once they meet.
    let gpu = if side == Side::Left {
        match Gpu::resolve(&w) {
            Ok(gpu) => Some(gpu),
            Err(LoadError::NotOffered { symbol: None, .. }) => {
                absent("libcuda.so.1 is not installed");
                None
            }
            Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
        }
    } else {
        None
    };
    let context = gpu.as_ref().and_then(|gpu| match Context::primary(gpu, 0) {
        Ok(context) => Some(context),
        Err(e) => {
            absent(&format!("no GPU context: {e}"));
            None
        }
    });
    // Current for the whole side: the copies below need it.
    let _current = context
        .as_ref()
        .map(|context| context.current().expect("the context is made current"));
    let mut gpu_parts = match (&gpu, &context) {
        (Some(gpu), Some(context)) => gpu_range(gpu, context),
        _ => None,
    };

    let mut peer_process = Peer::meet(side, &own, &peer, MEET, PATIENCE);
    let go = if side == Side::Left {
        let mine = if gpu_parts.is_some() { b'g' } else { b'n' };
        peer_process.swap([mine])[0] == b'?' && mine == b'g'
    } else {
        peer_process.swap(*b"?")[0] == b'g'
    };
    if !go {
        return absent("the left side has no GPU that exports a dma-buf");
    }

    let pd = Pd::open(&verbs, &device).unwrap_or_else(|e| panic!("{device}: {e}"));
    let ctx = pd.device().context().as_ptr();
    // SAFETY: the context is open (the domain holds a count of it), and the table is used only
    // while it is.
    let ops = unsafe { verbs.resolve_for::<Ops>(ctx) }.expect("a provider has every slot");
    let mut own_gid = abi::ibv_gid { raw: [0; 16] };
    // SAFETY: the context is open and `own_gid` is valid for the write.
    let asked = unsafe { verbs.ibv_query_gid(ctx, 1, c_int::from(gid_index), &raw mut own_gid) };
    assert_eq!(asked, 0, "ibv_query_gid: errno {}", errno());
    let rights = access::LOCAL_WRITE | access::REMOTE_WRITE | access::REMOTE_READ;

    // Left registers the GPU's range by its dma-buf, at iova 0; right registers host memory.
    let (gpu_mr, host_mr) = match gpu_parts.take() {
        Some((memory, fd)) => {
            let spec = MrSpec {
                pd: &pd,
                range: Range::Dmabuf {
                    fd: fd.as_fd(),
                    offset: 0,
                    len: REGION,
                },
                access: rights,
                iova: None,
            };
            // SAFETY: the allocation is freed only after the registration is gone, below.
            let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }
                .unwrap_or_else(|e| panic!("ibv_reg_dmabuf_mr: {e}"));
            drop(fd);
            (Some((memory, mr)), None)
        }
        None => {
            let memory = vec![0_u64; REGION / 8].into_boxed_slice();
            let spec = MrSpec {
                pd: &pd,
                range: Range::Host {
                    addr: NonNull::from(&*memory).cast(),
                    len: REGION,
                },
                access: rights,
                iova: None,
            };
            // SAFETY: `memory` is kept beside the registration and dropped after it, below.
            let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }.expect("host memory registers");
            (None, Some((mr, memory)))
        }
    };
    let (rkey, iova) = match (&gpu_mr, &host_mr) {
        (Some((_, mr)), _) => (mr.rkey(), mr.iova()),
        (_, Some((mr, _))) => (mr.rkey(), mr.iova()),
        (None, None) => unreachable!("one side or the other registered"),
    };

    let spec = CqSpec {
        device: pd.device(),
        cqe: 64,
        channel: None,
        comp_vector: 0,
        cq_context: ptr::null_mut(),
    };
    let cq = Cq::new(&verbs, spec).expect("a completion queue");
    let spec = QpSpec {
        pd: &pd,
        send_cq: &cq,
        recv_cq: &cq,
        srq: None,
        cap: abi::ibv_qp_cap {
            max_send_wr: DEPTH * 2,
            max_recv_wr: 1,
            max_send_sge: 1,
            max_recv_sge: 1,
            max_inline_data: 0,
        },
        qp_type: abi::ibv_qp_type::RC,
        sq_sig_all: false,
        qp_context: ptr::null_mut(),
    };
    let qp = Qp::new(&verbs, spec).expect("a queue pair");

    // SAFETY: every bit pattern is 16 bytes.
    let gid = unsafe { own_gid.raw };
    let mine = Hello {
        qp_num: qp.qp_num(),
        psn: 0x2000 + qp.qp_num() % 0x1000,
        rkey,
        iova,
        gid,
    };
    let theirs = Hello::from_bytes(peer_process.swap(mine.to_bytes()));
    let connect = ConnectSpec {
        gid_index,
        peer_qp_num: theirs.qp_num,
        peer_psn: theirs.psn,
        peer_gid: theirs.gid,
        psn: mine.psn,
        max_rd_atomic: READS,
        max_dest_rd_atomic: READS,
        ..ConnectSpec::default()
    };
    qp.connect(&verbs, &connect)
        .unwrap_or_else(|e| panic!("{e}: {:?}", e.error()));
    peer_process.tell(b'c');
    peer_process.hear(b'c');
    let end = End {
        verbs: &verbs,
        ops,
        cq: &cq,
        qp: &qp,
    };

    let written = pattern(0xA5, REGION);
    let answer = pattern(0x3C, REGION);
    if let Some((memory, gpu_mr)) = &gpu_mr {
        let gpu = gpu.as_ref().expect("the left side has the GPU");
        let local = (gpu_mr.iova(), gpu_mr.lkey());
        let remote = (theirs.iova, theirs.rkey);
        // The GPU's bytes into the peer's host memory.
        end.post(abi::ibv_wr_opcode::RDMA_WRITE, REGION, local, remote);
        end.complete(1);
        peer_process.tell(b'w');
        peer_process.hear(b'r');
        // The peer's host bytes into the GPU's memory.
        end.post(abi::ibv_wr_opcode::RDMA_READ, REGION, local, remote);
        end.complete(1);
        let mut landed = vec![0_u8; REGION];
        // SAFETY: `landed` holds `REGION` bytes, and the allocation as many; the read has
        // completed.
        let copied =
            unsafe { gpu.cuMemcpyDtoH_v2(landed.as_mut_ptr().cast(), memory.ptr(), REGION) };
        assert_eq!(copied, OK);
        assert!(
            landed == answer,
            "the GPU's memory differs from what the peer put there, from byte {:?}",
            first_difference(&landed, &answer)
        );

        let bulk = (CHUNK, CHUNKS, DEPTH);
        let wrote = end.stream(abi::ibv_wr_opcode::RDMA_WRITE, bulk, local, remote);
        let read = end.stream(abi::ibv_wr_opcode::RDMA_READ, bulk, local, remote);
        let small = (SMALL, ONE_BY_ONE, 1);
        let wrote_one = end.stream(abi::ibv_wr_opcode::RDMA_WRITE, small, local, remote);
        let read_one = end.stream(abi::ibv_wr_opcode::RDMA_READ, small, local, remote);
        let mean = |took: Duration| took.as_secs_f64() * 1e6 / f64::from(ONE_BY_ONE);
        eprintln!(
            "dmabuf: GPU range of {} MiB registered on {device} by dma-buf (rkey {rkey:#x}); \
             {CHUNKS} requests of {} KiB, {DEPTH} out: write GPU to host {:.2} Gb/s, read host \
             to GPU {:.2} Gb/s; {ONE_BY_ONE} of {SMALL} B one at a time, post to completion: \
             write {:.2} us, read {:.2} us",
            REGION >> 20,
            CHUNK >> 10,
            rate(CHUNK, CHUNKS, wrote),
            rate(CHUNK, CHUNKS, read),
            mean(wrote_one),
            mean(read_one),
        );
        peer_process.tell(b'z');
        peer_process.hear(b'z');
    } else if let Some((_, memory)) = &host_mr {
        let host = memory.as_ptr().cast::<u8>().cast_mut();
        peer_process.hear(b'w');
        let mut landed = vec![0_u8; REGION];
        // SAFETY: the registration holds `REGION` bytes from `addr`, and the peer's write has
        // completed before it said so; nothing writes them now.
        unsafe { ptr::copy_nonoverlapping(host, landed.as_mut_ptr(), REGION) };
        assert!(
            landed == written,
            "the host memory differs from the GPU's, from byte {:?}",
            first_difference(&landed, &written)
        );
        // SAFETY: as above; the peer reads them only once told.
        unsafe { ptr::copy_nonoverlapping(answer.as_ptr(), host, REGION) };
        peer_process.tell(b'r');
        // The peer's requests are the card's to serve: none completes on this side.
        peer_process.hear(b'z');
        peer_process.tell(b'z');
        eprintln!(
            "dmabuf: host memory of {} MiB on {device}, written and read by the GPU's side",
            REGION >> 20
        );
    }

    drop(qp);
    drop(cq);
    let count = |entry: &str| watch.of(&format!("ibverbs.{entry}")).succeeded;
    if let Some((memory, mr)) = gpu_mr {
        mr.deregister()
            .unwrap_or_else(|e| panic!("ibv_dereg_mr: {}", e.error()));
        memory
            .free()
            .expect("no registration names the allocation any more");
        assert_eq!((count("ibv_reg_dmabuf_mr"), count("ibv_reg_mr")), (1, 0));
    } else if let Some((mr, memory)) = host_mr {
        mr.deregister()
            .unwrap_or_else(|e| panic!("ibv_dereg_mr: {}", e.error()));
        assert_eq!(memory.len(), REGION / 8);
        assert_eq!((count("ibv_reg_dmabuf_mr"), count("ibv_reg_mr")), (0, 1));
    }
    assert_eq!(count("ibv_dereg_mr"), 1);
    assert_eq!(watch.refused(), 0);
}
