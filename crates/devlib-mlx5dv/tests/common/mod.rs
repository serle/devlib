//! What the tests over a real card share: a ConnectX, opened, and pairs of queue pairs
//! connected to each other through the card's own port. What one sends, the card carries to the
//! other; nothing leaves the port.

#![allow(
    dead_code,
    reason = "each test binary uses the parts its own cases need"
)]

use core::ffi::CStr;
use core::ptr::{self, NonNull};

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_ibverbs::abi::{self, ibv_access_flags as access};
use devlib_ibverbs::{
    _ibv_query_gid_ex, CompChannel, ConnectSpec, Cq, CqSpec, Mr, MrSpec, Pd, Qp, QpSpec, Range,
};
use worldports::World;

/// The calls into verbs.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:rig" = devlib::Version::node("IBVERBS_1.1")))]
pub struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_reg_mr: _,
    ibv_reg_mr_iova2: Option<_>,
    ibv_reg_dmabuf_mr: Option<_>,
    ibv_dereg_mr: _,
    ibv_create_comp_channel: _,
    ibv_destroy_comp_channel: _,
    ibv_create_cq: _,
    ibv_destroy_cq: _,
    ibv_get_cq_event: _,
    ibv_ack_cq_events: _,
    ibv_create_qp: _,
    ibv_modify_qp: _,
    ibv_query_qp: _,
    ibv_destroy_qp: _,
    ibv_create_srq: _,
    ibv_destroy_srq: _,
    ibv_query_port: _,
    _ibv_query_gid_ex: Option<_>,
}

/// The calls into libmlx5.
#[devlib::table(library = devlib_mlx5dv::Mlx5dv, requires("rdma:rig" = devlib::Version::node("MLX5_1.8")))]
pub struct Direct {
    mlx5dv_is_supported: _,
    mlx5dv_init_obj: _,
}

/// verbs' own data path, read from the open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
pub struct Path {
    post_send: _,
    post_recv: _,
    poll_cq: _,
}

/// How many sends and receives a pair takes, and how many bytes a request may copy.
pub const DEPTH: u32 = 64;
/// As [`DEPTH`].
pub const INLINE: u32 = 220;
/// How many bytes of memory a [`Rig`] registers.
pub const BYTES: usize = 8192;

/// A card, open, with a domain and registered memory.
pub struct Rig<W: World> {
    pub verbs: devlib_ibverbs::Bound<W, &'static Verbs>,
    pub direct: devlib_mlx5dv::Bound<W, &'static Direct>,
    pub path: devlib_ibverbs::Bound<W, Path>,
    /// The card's RoCE v2 address: its index and its bytes.
    pub gid: (u8, [u8; 16]),
    pub mr: Mr<W>,
    pub pd: Pd<W>,
    /// The registered memory, which is left to the process.
    memory: NonNull<[u64]>,
}

impl<W: World> Rig<W> {
    /// The first ConnectX the host lists that has a RoCE v2 address; `None`, said once, where
    /// there is none or a library is not installed.
    pub fn open(w: &W) -> Option<Self> {
        let verbs = installed(|| Verbs::resolve(w))?;
        let direct = installed(|| Direct::resolve(w))?;
        let Some(name) = cards(&verbs, &direct).into_iter().next() else {
            absent("no ConnectX is listed");
            return None;
        };
        Self::on(verbs, direct, &name, None)
    }

    /// The card called `name`, with the address at `gid`, or its first of RoCE v2.
    pub fn named(w: &W, name: &str, gid: Option<u8>) -> Option<Self> {
        let verbs = installed(|| Verbs::resolve(w))?;
        let direct = installed(|| Direct::resolve(w))?;
        Self::on(verbs, direct, name, gid)
    }

    fn on(
        verbs: devlib_ibverbs::Bound<W, &'static Verbs>,
        direct: devlib_mlx5dv::Bound<W, &'static Direct>,
        name: &str,
        index: Option<u8>,
    ) -> Option<Self> {
        let pd = Pd::open(&verbs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let context = pd.device().context().as_ptr();
        let Some(gid) = roce_v2(&verbs, context, index) else {
            absent(&format!("{name}: port 1 has no RoCE v2 address"));
            return None;
        };
        // SAFETY: the context is open, and the rig keeps it so.
        let path = unsafe { verbs.resolve_for::<Path>(context) }.expect("every slot");
        let memory = NonNull::from(Box::leak(vec![0_u64; BYTES / 8].into_boxed_slice()));
        let spec = MrSpec {
            pd: &pd,
            range: Range::Host {
                addr: memory.cast(),
                len: BYTES,
            },
            access: access::LOCAL_WRITE
                | access::REMOTE_WRITE
                | access::REMOTE_READ
                | access::REMOTE_ATOMIC,
            iova: None,
        };
        // SAFETY: the memory is never freed.
        let mr = unsafe { Mr::register(&verbs, spec) }.expect("the memory registers");
        Some(Self {
            verbs,
            direct,
            path,
            gid,
            mr,
            pd,
            memory,
        })
    }

    pub fn cq(&self, cqe: u32, channel: Option<&CompChannel<W>>) -> Cq<W> {
        let spec = CqSpec {
            device: self.pd.device(),
            cqe,
            channel,
            comp_vector: 0,
            cq_context: ptr::null_mut(),
        };
        Cq::new(&self.verbs, spec).expect("a completion queue")
    }

    /// What makes a reliable connection of the usual size.
    pub fn spec<'a>(&'a self, sends: &'a Cq<W>, receives: &'a Cq<W>) -> QpSpec<'a, W> {
        QpSpec {
            pd: &self.pd,
            send_cq: sends,
            recv_cq: receives,
            srq: None,
            cap: abi::ibv_qp_cap {
                max_send_wr: DEPTH,
                max_recv_wr: DEPTH,
                max_send_sge: 1,
                max_recv_sge: 1,
                max_inline_data: INLINE,
            },
            qp_type: abi::ibv_qp_type::RC,
            sq_sig_all: false,
            qp_context: ptr::null_mut(),
        }
    }

    pub fn qp(&self, spec: QpSpec<'_, W>) -> Qp<W> {
        Qp::new(&self.verbs, spec).expect("a queue pair")
    }

    /// Connects `from` to the pair `to` of the same port.
    pub fn connect(&self, from: &Qp<W>, to: &Qp<W>) {
        self.reach(from, to.qp_num(), self.gid.1);
    }

    /// Connects `from` to pair `number` at address `peer`.
    pub fn reach(&self, from: &Qp<W>, number: u32, peer: [u8; 16]) {
        let spec = ConnectSpec {
            gid_index: self.gid.0,
            peer_qp_num: number,
            peer_gid: peer,
            access: access::REMOTE_WRITE | access::REMOTE_READ | access::REMOTE_ATOMIC,
            ..ConnectSpec::default()
        };
        from.connect(&self.verbs, &spec)
            .unwrap_or_else(|e| panic!("{e}: {:?}", e.error()));
    }

    /// Two pairs connected to each other, each with a completion queue for its sends alone, and
    /// one for both's receives.
    pub fn link(&self, change: impl Fn(&mut QpSpec<'_, W>)) -> Link<W> {
        let receives = self.cq(2 * DEPTH, None);
        let make = || {
            let sends = self.cq(1023, None);
            let mut spec = self.spec(&sends, &receives);
            change(&mut spec);
            (self.qp(spec), sends)
        };
        let (near, far) = (make(), make());
        self.connect(&near.0, &far.0);
        self.connect(&far.0, &near.0);
        Link {
            near,
            far,
            receives,
        }
    }

    /// Where word `index` of the registered memory is.
    pub fn word(&self, index: usize) -> *const u64 {
        assert!(index < BYTES / 8);
        self.memory.cast::<u64>().as_ptr().wrapping_add(index)
    }

    /// Where byte `at` of the registered memory is.
    fn address(&self, at: usize) -> *mut u8 {
        self.memory.cast::<u8>().as_ptr().wrapping_add(at)
    }

    /// Writes `bytes` into the registered memory at `at`.
    pub fn fill(&self, at: usize, bytes: &[u8]) {
        assert!(at + bytes.len() <= BYTES);
        let to = self.address(at);
        // SAFETY: inside the memory, which is never freed; the test gives the card no request
        // over it meanwhile.
        unsafe { to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    }

    /// The `len` bytes of the registered memory at `at`.
    pub fn read(&self, at: usize, len: usize) -> Vec<u8> {
        assert!(at + len <= BYTES);
        let from = self.address(at);
        // SAFETY: (each) as `fill`; volatile, for the card wrote it.
        (0..len)
            .map(|i| unsafe { from.wrapping_add(i).read_volatile() })
            .collect()
    }
}

/// Two pairs of one port, connected to each other.
pub struct Link<W: World> {
    pub near: (Qp<W>, Cq<W>),
    pub far: (Qp<W>, Cq<W>),
    pub receives: Cq<W>,
}

/// The table, or `None`, said once, where its library is not installed.
fn installed<T>(resolve: impl Fn() -> Result<T, LoadError>) -> Option<T> {
    loop {
        match resolve() {
            Ok(bound) => return Some(bound),
            // Another test's thread is binding the library in the same world: asked again.
            Err(LoadError::NotYet { .. }) => std::thread::yield_now(),
            Err(e @ LoadError::NotOffered { symbol: None, .. }) => {
                absent(&e.to_string());
                return None;
            }
            Err(other) => panic!("the library is installed and did not resolve: {other}"),
        }
    }
}

/// The names of the ConnectX cards the host lists; none where `DEVLIB_NO_DEVICES` is set.
fn cards<W: World>(
    verbs: &devlib_ibverbs::Bound<W, &'static Verbs>,
    direct: &devlib_mlx5dv::Bound<W, &'static Direct>,
) -> Vec<String> {
    if std::env::var_os("DEVLIB_NO_DEVICES").is_some() {
        return Vec::new();
    }
    // SAFETY: no count is asked for; the list is freed once, below.
    let list = unsafe { verbs.always().ibv_get_device_list(ptr::null_mut()) };
    assert!(!list.is_null(), "ibv_get_device_list");
    let mut names = Vec::new();
    for i in 0.. {
        // SAFETY: the list ends with a null, and `i` is at most its index.
        let device = unsafe { list.wrapping_add(i).read() };
        if device.is_null() {
            break;
        }
        // SAFETY: the device is of the list, which is not yet freed.
        if unsafe { direct.mlx5dv_is_supported(device) } {
            // SAFETY: as above.
            let name = unsafe { verbs.ibv_get_device_name(device) };
            // SAFETY: a C string the device owns.
            let name = unsafe { CStr::from_ptr(name) };
            names.push(name.to_string_lossy().into_owned());
        }
    }
    // SAFETY: the list came from the call above; no device of it is used after this.
    unsafe { verbs.always().ibv_free_device_list(list) };
    names
}

/// The address of port 1 at `index`, or its first of RoCE v2.
fn roce_v2<W: World>(
    verbs: &devlib_ibverbs::Bound<W, &'static Verbs>,
    context: *mut abi::ibv_context,
    index: Option<u8>,
) -> Option<(u8, [u8; 16])> {
    let newer = verbs.offered::<_ibv_query_gid_ex>()?;
    let tried = index.map_or(0..16, |index| index..index + 1);
    tried.into_iter().find_map(|index| {
        let mut entry = abi::ibv_gid_entry::default();
        let (to, size) = (&raw mut entry, size_of::<abi::ibv_gid_entry>());
        // SAFETY: the context is open and `entry` is valid for a write of its size.
        let asked = unsafe { newer._ibv_query_gid_ex(context, 1, index.into(), to, 0, size) };
        // SAFETY: every bit pattern is 16 bytes.
        let raw = unsafe { entry.gid.raw };
        let v2 = asked == 0 && entry.gid_type == abi::ibv_gid_type::ROCE_V2.0 && raw != [0; 16];
        v2.then_some((index, raw))
    })
}
