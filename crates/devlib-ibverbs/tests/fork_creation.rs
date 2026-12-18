//! A forked child makes nothing over its parent's objects: `Pd::new` through an inherited
//! device is refused `EPERM` before any call, on the real library and a real fork.
//!
//! Opens the first device the host lists; where the library or a device is absent, the test
//! says so and passes.

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::{Device, Pd, ibv_alloc_pd};
use worldports::Call;
use worldports_host::observed;

/// What a device and a domain take.
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
}

#[test]
fn a_forked_child_makes_nothing_through_an_inherited_device() {
    // The fork is made in a process of its own: one test, and its thread and libtest's.
    if !devlib::test_util::alone("a_forked_child_makes_nothing_through_an_inherited_device") {
        return;
    }
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Verbs::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let Some(name) = std::fs::read_dir("/sys/class/infiniband")
        .ok()
        .and_then(|mut dir| dir.next())
        .and_then(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
    else {
        return absent("this host lists no RDMA device");
    };
    let device = Device::open(&verbs, &name).expect("a listed device opens");
    let made = Pd::new(&verbs, &device).expect("the parent makes a domain");
    drop(made);
    let before = watch.of(ibv_alloc_pd::ENTRY).entered;

    // SAFETY: the child makes one refused constructor call (getpid, pidfd_open, statx, close,
    // no library call) and leaves with `_exit`, running no destructor of the parent's.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork");
    if pid == 0 {
        let code = match Pd::new(&verbs, &device) {
            Err(refused) if refused.error().raw_os_error() == Some(libc::EPERM) => {
                // The watch is the child's copy: the refusal reached no call.
                i32::from(watch.of(ibv_alloc_pd::ENTRY).entered != before)
            }
            _ => 2,
        };
        // SAFETY: the child ends here, without unwinding into the harness.
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    // SAFETY: `pid` is this process's child.
    assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
    assert!(libc::WIFEXITED(status), "the child exited");
    assert_eq!(
        libc::WEXITSTATUS(status),
        0,
        "1: the refusal called the library; 2: not refused EPERM"
    );
    Pd::new(&verbs, &device).expect("the parent still makes a domain");
}
