//! What the walks over an open device share: every device the host lists, opened in turn, and
//! a step undone when its guard drops.

#![allow(
    dead_code,
    reason = "each test binary uses the helpers its own walk needs"
)]

pub mod peer;

use core::ffi::{CStr, c_int};
use core::ptr::NonNull;
use std::io;

use devlib::Binds;
use devlib_ibverbs::{
    Bound, abi, ibv_free_device_list, ibv_get_device_list, ibv_get_device_name, ibv_open_device,
};
use worldports::World;

/// An address no call is ever given a chance to read.
pub fn untouched<T>() -> *mut T {
    core::ptr::without_provenance_mut(0x5a5a_5a5a_5a5a_5a50)
}

/// Runs its closure when dropped: what undoes a step of a walk, whatever stops the walk.
pub struct Undo<F: FnMut()>(pub F);

impl<F: FnMut()> Drop for Undo<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// The calling thread's `errno`, or 0.
pub fn errno() -> c_int {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Makes a file's reads answer at once where nothing waits.
pub fn set_nonblocking(fd: c_int) {
    // SAFETY: the descriptor is open, and the two commands take and answer integers.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    assert!(flags >= 0, "F_GETFL");
    // SAFETY: as above.
    let set = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    assert_eq!(set, 0, "F_SETFL");
}

/// Waits until `fd` is readable, at most `ms` milliseconds; whether it became so.
pub fn readable(fd: c_int, ms: c_int) -> bool {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one live `pollfd`.
    let ready = unsafe { libc::poll(&raw mut poll, 1, ms) };
    ready == 1 && poll.revents & libc::POLLIN != 0
}

/// Calls `each` with every device the host lists and its name, until it answers `false`.
fn each_device<W: World, T>(
    verbs: &Bound<W, T>,
    mut each: impl FnMut(*mut abi::ibv_device, &str) -> bool,
) where
    T: Binds<ibv_get_device_list> + Binds<ibv_free_device_list> + Binds<ibv_get_device_name>,
{
    // SAFETY: no count is asked for; the list is freed once, below.
    let list = unsafe { verbs.always().ibv_get_device_list(core::ptr::null_mut()) };
    assert!(!list.is_null(), "ibv_get_device_list: errno {}", errno());
    for i in 0.. {
        // SAFETY: the list is null-terminated, and `i` is at most the null's index.
        let element = unsafe { list.add(i) };
        // SAFETY: every element up to the null is readable.
        let device = unsafe { element.read() };
        if device.is_null() {
            break;
        }
        // SAFETY: the device is of the list, which is not yet freed.
        let name = unsafe { verbs.ibv_get_device_name(device) };
        // SAFETY: the library answers a C string the device owns.
        let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
        if !each(device, &name) {
            break;
        }
    }
    // SAFETY: the list came from the call above; no device of it is used after this.
    unsafe { verbs.always().ibv_free_device_list(list) };
}

/// The names of the devices the host lists; empty where it lists none, and where
/// `DEVLIB_NO_DEVICES` is set: a hosted runner's own card is not one these tests were written for.
pub fn devices<W: World, T>(verbs: &Bound<W, T>) -> Vec<String>
where
    T: Binds<ibv_get_device_list> + Binds<ibv_free_device_list> + Binds<ibv_get_device_name>,
{
    let mut names = Vec::new();
    if std::env::var_os("DEVLIB_NO_DEVICES").is_some() {
        return names;
    }
    each_device(verbs, |_, name| {
        names.push(name.to_owned());
        true
    });
    names
}

/// The names of the devices the kernel lists, sorted, with no call of the library; empty as
/// [`devices`] is.
pub fn listed() -> Vec<String> {
    if std::env::var_os("DEVLIB_NO_DEVICES").is_some() {
        return Vec::new();
    }
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/infiniband")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Opens the device called `name` through `verbs`, by a call a test may refuse. `Err` holds
/// the `errno` of a failed open.
///
/// The caller closes the context once.
pub fn open<W: World, T>(
    verbs: &Bound<W, T>,
    name: &str,
) -> Result<NonNull<abi::ibv_context>, c_int>
where
    T: Binds<ibv_get_device_list>
        + Binds<ibv_free_device_list>
        + Binds<ibv_get_device_name>
        + Binds<ibv_open_device>,
{
    let mut context = Err(libc::ENODEV);
    each_device(verbs, |device, listed| {
        if listed != name {
            return true;
        }
        // SAFETY: the device is of the list, not yet freed; the caller closes the context.
        let opened = unsafe { verbs.ibv_open_device(device) };
        context = NonNull::new(opened).ok_or_else(errno);
        false
    });
    context
}
