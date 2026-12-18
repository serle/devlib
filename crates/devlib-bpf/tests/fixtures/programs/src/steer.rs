//! The steering fixture: three XDP programs and the three maps they use.
//!
//! `steer` sends frames of ethertype 0x88B5 (IEEE "local experimental"), and IPv4/UDP frames
//! to port 34997, to the `AF_XDP` socket that `xsks` holds for the queue they arrived on, and
//! counts them per queue in `seen`; every other frame goes on to the kernel's stack. `notify`
//! writes one record to the ring buffer `events` for each frame of that ethertype, and passes
//! every frame on. `pass` passes every frame on.
#![no_std]
#![no_main]
#![feature(core_intrinsics)]
#![allow(internal_features)]
#![allow(non_upper_case_globals, non_camel_case_types)]

use core::ffi::c_void;
use core::ptr::null;

// The kernel's numbers (include/uapi/linux/bpf.h).
const BPF_MAP_TYPE_ARRAY: usize = 2;
const BPF_MAP_TYPE_XSKMAP: usize = 17;
const BPF_MAP_TYPE_RINGBUF: usize = 27;
const XDP_PASS: u32 = 2;
const HELPER_MAP_LOOKUP_ELEM: usize = 1;
const HELPER_REDIRECT_MAP: usize = 51;
const HELPER_RINGBUF_OUTPUT: usize = 130;

/// The context an XDP program is given (`struct xdp_md`). The verifier rewrites each field read.
#[repr(C)]
pub struct xdp_md {
    data: u32,
    data_end: u32,
    data_meta: u32,
    ingress_ifindex: u32,
    rx_queue_index: u32,
    egress_ifindex: u32,
}

/// What `notify` writes to `events` for one frame.
#[repr(C)]
pub struct event {
    /// The queue the frame arrived on.
    queue: u32,
    /// The interface it arrived on.
    ifindex: u32,
    /// The eight bytes after the frame's Ethernet header, as they lie in memory.
    word: u64,
}

/// Declares a BTF-defined map, as libbpf's `__uint(name, N)` and `__type(name, T)` macros spell
/// one in C: `__uint(type, 17)` is the member `int (*type)[17]` (a pointer to an array whose
/// LENGTH carries the number), and `__type(key, __u32)` is the member `__u32 *key`. libbpf reads
/// the member types from the object's BTF; the static's value is never read.
///
/// Each map gets its own struct, named `<map>_def`: the kernel refuses BTF whose struct names
/// are not C identifiers, so one generic `MapDef<17, 64, u32, u32>` cannot be used.
macro_rules! map {
    ($name:ident, $def:ident: { type: $ty:expr, max_entries: $max:expr, key: $k:ty, value: $v:ty }) => {
        #[repr(C)]
        pub struct $def {
            r#type: *const [i32; $ty],
            max_entries: *const [i32; $max],
            key: *const $k,
            value: *const $v,
        }
        // SAFETY: the pointers are null and never read; the static exists for its type and address.
        unsafe impl Sync for $def {}
        #[unsafe(link_section = ".maps")]
        #[unsafe(no_mangle)]
        pub static $name: $def = $def { r#type: null(), max_entries: null(), key: null(), value: null() };
    };
    // A ring buffer has no key and no value: its length is its size in bytes.
    ($name:ident, $def:ident: { type: $ty:expr, max_entries: $max:expr }) => {
        #[repr(C)]
        pub struct $def {
            r#type: *const [i32; $ty],
            max_entries: *const [i32; $max],
        }
        // SAFETY: the pointers are null and never read; the static exists for its type and address.
        unsafe impl Sync for $def {}
        #[unsafe(link_section = ".maps")]
        #[unsafe(no_mangle)]
        pub static $name: $def = $def { r#type: null(), max_entries: null() };
    };
}

map!(xsks, xsks_def: { type: BPF_MAP_TYPE_XSKMAP, max_entries: 64, key: u32, value: u32 });
map!(seen, seen_def: { type: BPF_MAP_TYPE_ARRAY, max_entries: 64, key: u32, value: u64 });
map!(events, events_def: { type: BPF_MAP_TYPE_RINGBUF, max_entries: 4096 });

// What the program tells the kernel of its licence: this source is under the MIT licence
// (or Apache-2.0), which the kernel counts as compatible with its own under this name.
#[unsafe(link_section = "license")]
#[unsafe(no_mangle)]
pub static _license: [u8; 13] = *b"Dual MIT/GPL\0";

/// Reads a `T` at `off` bytes into the packet, or `None` if that would pass the packet's end.
/// The comparison is the bounds check the verifier looks for before any packet read.
#[inline(always)]
unsafe fn at<T>(ctx: *const xdp_md, off: usize) -> Option<*const T> {
    // SAFETY: the kernel passes a valid context.
    let (data, end) = unsafe { ((*ctx).data as usize, (*ctx).data_end as usize) };
    if data + off + size_of::<T>() > end { None } else { Some((data + off) as *const T) }
}

#[inline(always)]
unsafe fn steered(ctx: *const xdp_md) -> Option<()> {
    // SAFETY: every read below is of a pointer `at` checked against the packet's end.
    unsafe {
        let proto = at::<[u8; 2]>(ctx, 12)?.read();
        if proto == [0x08, 0x00] {
            // IPv4: version 4 and header length 5 (no options), protocol 17 (UDP), port 34997.
            let ip = at::<[u8; 20]>(ctx, 14)?;
            if (*ip)[9] != 17 || (*ip)[0] & 0x0f != 5 {
                return None;
            }
            let dport = at::<[u8; 2]>(ctx, 14 + 20 + 2)?.read();
            // the whole UDP header must be in the packet
            at::<[u8; 8]>(ctx, 14 + 20)?;
            (dport == 34997u16.to_be_bytes()).then_some(())
        } else {
            (proto == [0x88, 0xB5]).then_some(())
        }
    }
}

#[unsafe(link_section = "xdp")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn steer(ctx: *mut xdp_md) -> u32 {
    // SAFETY: helpers are called by number: the "address" is the helper's id, which the kernel
    // replaces with the real function when it loads the program.
    unsafe {
        let map_lookup_elem: unsafe extern "C" fn(*const c_void, *const c_void) -> *mut c_void =
            core::mem::transmute(HELPER_MAP_LOOKUP_ELEM);
        let redirect_map: unsafe extern "C" fn(*const c_void, u64, u64) -> i64 =
            core::mem::transmute(HELPER_REDIRECT_MAP);
        if steered(ctx).is_none() {
            return XDP_PASS;
        }
        let q: u32 = (*ctx).rx_queue_index;
        let n = map_lookup_elem((&raw const seen).cast(), (&raw const q).cast()).cast::<u64>();
        if !n.is_null() {
            core::intrinsics::atomic_xadd::<u64, u64, { core::intrinsics::AtomicOrdering::SeqCst }>(n, 1);
        }
        redirect_map((&raw const xsks).cast(), q as u64, XDP_PASS as u64) as u32
    }
}

#[unsafe(link_section = "xdp")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn notify(ctx: *mut xdp_md) -> u32 {
    // SAFETY: the packet reads are checked by `at`; the helper is called by number, as above,
    // with a record that lives on this program's stack for the call.
    unsafe {
        let ringbuf_output: unsafe extern "C" fn(*const c_void, *const c_void, u64, u64) -> i64 =
            core::mem::transmute(HELPER_RINGBUF_OUTPUT);
        let Some(proto) = at::<[u8; 2]>(ctx, 12) else { return XDP_PASS };
        if proto.read() != [0x88, 0xB5] {
            return XDP_PASS;
        }
        let Some(word) = at::<u64>(ctx, 14) else { return XDP_PASS };
        let record = event {
            queue: (*ctx).rx_queue_index,
            ifindex: (*ctx).ingress_ifindex,
            word: word.read_unaligned(),
        };
        // A full ring drops the record: the frame still goes on.
        ringbuf_output((&raw const events).cast(), (&raw const record).cast(), size_of::<event>() as u64, 0);
        XDP_PASS
    }
}

#[unsafe(link_section = "xdp")]
#[unsafe(no_mangle)]
pub extern "C" fn pass(_ctx: *mut xdp_md) -> u32 {
    XDP_PASS
}

#[panic_handler]
// The argument is named: the kernel refuses BTF with an unnamed function argument.
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}
