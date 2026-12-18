//! What the tests on the real library share beside the core's test kit: a table of every
//! entry, the committed BPF objects, and the interfaces a privileged run is given.

#![allow(
    dead_code,
    reason = "each test binary uses the helpers its own walk needs"
)]

use core::ffi::{CStr, VaList, c_char, c_int};
use std::sync::Mutex;

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_bpf::abi;
use worldports::World;

/// Every function of the family, each field under its entry's C name.
#[expect(non_snake_case, reason = "libbpf's names have a double underscore")]
#[devlib::table(library = devlib_bpf::Bpf)]
pub struct All {
    libbpf_set_print: _,
    bpf_object__open_mem: _,
    bpf_object__load: _,
    bpf_object__close: _,
    bpf_object__find_program_by_name: _,
    bpf_object__find_map_by_name: _,
    bpf_map__set_max_entries: _,
    bpf_map__fd: _,
    bpf_map__type: _,
    bpf_map__map_flags: _,
    bpf_map__initial_value: _,
    bpf_map__key_size: _,
    bpf_map__value_size: _,
    bpf_map__max_entries: _,
    bpf_map__update_elem: _,
    bpf_map__lookup_elem: _,
    bpf_map__delete_elem: _,
    bpf_program__attach_xdp: _,
    bpf_link__destroy: _,
    bpf_xdp_query: _,
    ring_buffer__new: _,
    ring_buffer__free: _,
    ring_buffer__poll: _,
    ring_buffer__consume: _,
}

/// The table with a world.
pub type Bound<W> = devlib_bpf::Bound<W, &'static All>;

/// The table in `w`; `None`, said once, where this machine has no libbpf 1.x.
pub fn bpf<W: World>(w: &W) -> Option<Bound<W>> {
    loop {
        match All::resolve(w) {
            Ok(bpf) => return Some(bpf),
            // Another test's thread is binding the library in the same world: ask again.
            Err(LoadError::NotYet { .. }) => std::thread::yield_now(),
            Err(LoadError::NotOffered { symbol: None, .. }) => {
                absent(&format!(
                    "libbpf.so.1 is not installed: {}",
                    devlib_bpf::status(w)
                ));
                return None;
            }
            Err(other) => panic!("libbpf is installed and did not resolve: {other}"),
        }
    }
}

/// The steering fixture, built from `fixtures/programs/src/steer.rs` by the Rust toolchain:
/// programs `steer`, `notify` and `pass`; maps `xsks`, `seen` and `events`.
pub const STEER: &[u8] = include_bytes!("../fixtures/steer.bpf.o");
/// A program the verifier refuses, from `fixtures/programs/src/bad.rs`: program `bad`.
pub const BAD: &[u8] = include_bytes!("../fixtures/bad.bpf.o");
/// The steering program again, built from `fixtures/cross.bpf.c` by clang: programs `steer`
/// and `pass`; maps `xsks` and `seen`.
pub const CROSS: &[u8] = include_bytes!("../fixtures/cross.bpf.o");
/// The shared-memory fixture, from `fixtures/shared.bpf.c`: program `bump`; maps `stats` (a
/// mappable array of 16 `u64`), `arena` (4 pages) and `plain` (an array not mappable).
pub const SHARED: &[u8] = include_bytes!("../fixtures/shared.bpf.o");
/// The same maps, the arena declared `BPF_F_SEGV_ON_FAULT`, and no program.
pub const FAULTS: &[u8] = include_bytes!("../fixtures/faults.bpf.o");

/// The ethertype the fixtures steer: IEEE "local experimental".
pub const ETHERTYPE: [u8; 2] = [0x88, 0xB5];

/// An address no call is ever given a chance to read.
pub fn never<T>() -> *mut T {
    core::ptr::without_provenance_mut(0x5a5a_5a5a_5a5a_5a50)
}

/// The calling thread's `errno`, or 0.
pub fn errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// The two ends of a link this run was given, by name, where the process may load and attach
/// programs and open `AF_XDP` sockets: `DEVLIB_XDP_IF` and `DEVLIB_XDP_PEER`.
///
/// Without them, `DEVLIB_XDP_RUN` is a command that runs its arguments with those rights and
/// the two variables set (in a network namespace with a veth pair, say): the test `test` of
/// this binary is run again under it, and its outcome is this one's. With neither, the test
/// says it is skipped. `None` in both cases: the caller has nothing more to do.
pub fn pair(test: &str) -> Option<(String, String)> {
    if let (Ok(near), Ok(far)) = (
        std::env::var("DEVLIB_XDP_IF"),
        std::env::var("DEVLIB_XDP_PEER"),
    ) {
        return Some((near, far));
    }
    let Ok(run) = std::env::var("DEVLIB_XDP_RUN") else {
        absent(
            "DEVLIB_XDP_RUN is not set, nor DEVLIB_XDP_IF and DEVLIB_XDP_PEER: no link to \
             attach to, and no right to load a program",
        );
        return None;
    };
    let mut words = run.split_whitespace();
    let status = std::process::Command::new(words.next().expect("a command"))
        .args(words)
        .arg(std::env::current_exe().expect("this test binary"))
        .args(["--exact", test, "--nocapture", "--test-threads", "1"])
        .env_remove("DEVLIB_XDP_RUN")
        .status()
        .expect("the command starts");
    assert!(status.success(), "{test} under `{run}`: {status}");
    None
}

/// The index of the interface of that name.
pub fn ifindex(name: &str) -> u32 {
    let name = std::ffi::CString::new(name).expect("an interface name");
    // SAFETY: a C string.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    assert_ne!(index, 0, "the interface exists");
    index
}

/// What libbpf said through the printer since [`listen`], each line with its level.
pub static SAID: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());

unsafe extern "C" {
    fn vsnprintf(
        buffer: *mut c_char,
        size: usize,
        format: *const c_char,
        args: VaList<'_>,
    ) -> c_int;
}

/// The printer the tests set: it keeps every line, with its level.
///
/// # Safety
///
/// As libbpf calls it: `format` is a `printf` format and `args` its arguments.
pub unsafe extern "C" fn keep(
    level: abi::libbpf_print_level,
    format: *const c_char,
    args: VaList<'_>,
) -> c_int {
    let mut line = [0 as c_char; 1024];
    // SAFETY: the buffer is 1024 bytes, and the format and arguments are libbpf's own.
    let written = unsafe { vsnprintf(line.as_mut_ptr(), line.len(), format, args) };
    // SAFETY: `vsnprintf` ends what it writes with a NUL, within the size given.
    let text = unsafe { CStr::from_ptr(line.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    if let Ok(mut said) = SAID.lock() {
        said.push((level.0, text));
    }
    written
}

/// Sets [`keep`] as libbpf's printer and forgets what was said before.
pub fn listen<W: World>(bpf: &Bound<W>) {
    SAID.lock().expect("no test panics holding it").clear();
    // SAFETY: the printer is sound to call from any thread for the rest of the process, and
    // does not unwind; the test binary's tests that load are one test, so no other thread is
    // inside libbpf.
    let _ = unsafe { bpf.libbpf_set_print(Some(keep)) };
}

/// The lines libbpf said at the warning level since [`listen`].
pub fn warnings() -> Vec<String> {
    SAID.lock()
        .expect("no test panics holding it")
        .iter()
        .filter(|(level, _)| *level == abi::libbpf_print_level::WARN.0)
        .map(|(_, line)| line.clone())
        .collect()
}
