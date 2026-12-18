//! Each world keeps its own bindings and tables (`Host` has one set for the process): two worlds over
//! `TableLoader`s and `Host`, in one process, bind one library three times, independently, and
//! each reports only the tables resolved in it.

use core::ffi::{c_int, c_void};
use core::ptr;
use std::sync::{Condvar, Mutex};
use std::thread;

use devlib::__private::fixtures::{self as fx, harness};
use devlib::test_util::TableLoader;
use devlib::{LoadError, Origin, Version};
use worldports::Cells;
use worldports::conformance::{LoaderProbe, loader_coherence};
use worldports::{LoadFlags, Loader, World};
use worldports_host::{Host, parts};

/// `int fxtick_version(int*)` of a world whose libfxtick is 10200.
unsafe extern "C" fn version_10200(out: *mut c_int) -> c_int {
    // SAFETY: devlib's reader passes a live `int` to write.
    unsafe { out.write(10200) };
    0
}

/// `int fxtick_version(int*)` of a world whose libfxtick is 9000.
unsafe extern "C" fn version_9000(out: *mut c_int) -> c_int {
    // SAFETY: as above.
    unsafe { out.write(9000) };
    0
}

/// `int fxtick_count(void)`: 7 in every world that offers it.
unsafe extern "C" fn count() -> c_int {
    7
}

/// The one table: libfxtick's counter, at or above 9500.
#[devlib::table(library = fx::FxTick, requires("fx:count" = Version::number(9500)))]
struct Count {
    fxtick_count: unsafe extern "C" fn() -> c_int,
}

/// A world of `Host`'s parts with a loader whose libfxtick answers `version`, and a cache of its
/// own.
fn world(version: unsafe extern "C" fn(*mut c_int) -> c_int) -> impl World {
    parts! { loader: fxtick(version, count) }
}

/// A loader whose libfxtick answers `version`, and `count` for its counter.
fn fxtick(
    version: unsafe extern "C" fn(*mut c_int) -> c_int,
    count: unsafe extern "C" fn() -> c_int,
) -> TableLoader {
    // SAFETY: each function has the signature libfxtick's declaration and `Count` give its name.
    unsafe {
        TableLoader::new().library(
            c"libfxtick.so.1",
            &[
                (c"fxtick_version", version as *const c_void),
                (c"fxtick_count", count as *const c_void),
            ],
        )
    }
}

#[test]
fn each_world_binds_and_resolves_on_its_own() {
    let a = world(version_10200);
    let b = world(version_9000);

    // World A: bound, opened, and its table resolves to A's function.
    let in_a = fx::FxTick::open(&a).expect("A's libfxtick binds");
    assert_eq!(
        (in_a.version(), in_a.origin()),
        (Version::number(10200), Origin::Opened)
    );
    let table = Count::resolve(&a).expect("A meets 9500");
    // SAFETY: `count` takes no argument.
    assert_eq!(unsafe { (table.fxtick_count)() }, 7);

    // World B: the same library, bound in B on its own: below the union's floor, the table's
    // 9500 row, so the binding and the table are refused, with B's version.
    let too_old = |r: Result<(), LoadError>| matches!(r, Err(LoadError::DriverTooOld { found, .. }) if found == Version::number(9000));
    assert!(too_old(fx::FxTick::open(&b).map(|_| ())));
    assert!(too_old(Count::resolve(&b).map(|_| ())));

    // Host: the process's own loader, over the real fixture library cargo's search path finds
    // (libfxtick.so.1, 10200): a third binding, of the real object, not A's synthetic one.
    let on_host = fx::FxTick::open_by(&Host, harness::soon(&Host))
        .expect("the fixture library binds on the host");
    assert!(!ptr::eq(on_host, in_a), "one binding per world");
    assert_eq!(on_host.version(), Version::number(10200));

    // Each world reports only what resolved in it.
    assert_eq!(
        devlib::__private::resolved::<fx::FxTick>(&a),
        [env!("CARGO_PKG_NAME")]
    );
    assert!(devlib::__private::resolved::<fx::FxTick>(&b).is_empty());
    assert!(devlib::__private::resolved::<fx::FxTick>(&Host).is_empty());

    // And a second call in a world answers what the first bound.
    assert!(ptr::eq(fx::FxTick::open(&a).expect("bound"), in_a));
    assert!(ptr::eq(Count::resolve(&a).expect("resolved"), table));
}

/// A table of its own for the race below: its cell is no other test's.
#[devlib::table(library = fx::FxTick, requires("fx:count-raced" = Version::number(9500)))]
struct Raced {
    fxtick_count: unsafe extern "C" fn() -> c_int,
}

/// How far the first call of [`version_held`] has got: entered, and let go.
static HELD: (Mutex<(bool, bool)>, Condvar) = (Mutex::new((false, false)), Condvar::new());

/// `int fxtick_version(int*)` whose first call waits to be let go, and whose later calls answer
/// at once: a bind held in the middle.
unsafe extern "C" fn version_held(out: *mut c_int) -> c_int {
    let (state, moved) = &HELD;
    let mut at = state.lock().expect("no test panics holding it");
    if !at.0 {
        at.0 = true;
        moved.notify_all();
        while !at.1 {
            at = moved.wait(at).expect("no test panics holding it");
        }
    }
    drop(at);
    // SAFETY: devlib's reader passes a live `int` to write.
    unsafe { out.write(10200) };
    0
}

/// A table keeps what its resolution answers, so it never keeps "not yet": while another thread
/// is in the middle of binding the library, the table's thread binds it too, and both threads
/// end with the one binding the world kept.
#[test]
fn a_table_resolved_while_its_library_is_being_bound_binds_it_too() {
    let w: &'static _ = Box::leak(Box::new(world(version_held)));
    let opening = thread::spawn(move || fx::FxTick::open(w));
    let (state, moved) = &HELD;
    let mut at = state.lock().expect("no test panics holding it");
    while !at.0 {
        at = moved.wait(at).expect("no test panics holding it");
    }
    drop(at);

    // The other thread is inside the version function: an `open` here would not wait for it.
    assert_eq!(
        fx::FxTick::open(w).err(),
        Some(LoadError::NotYet { library: "FxTick" })
    );
    let table = Raced::resolve(w).expect("resolved, with a binding of this thread's making");
    // SAFETY: `count` takes no argument.
    assert_eq!(unsafe { (table.fxtick_count)() }, 7);
    let kept = fx::FxTick::open(w).expect("published by the table's bind");

    state.lock().expect("no test panics holding it").1 = true;
    moved.notify_all();
    let opened = opening
        .join()
        .expect("the opening thread ends")
        .expect("bound");
    assert!(
        ptr::eq(opened, kept),
        "the thread whose bind lost answers the binding the world kept"
    );
}

/// The double keeps the loader contract's coherence rules, checked as any world's loader is,
/// and answers as a process does: a library is in the process, in the link map and has a file
/// only once opened.
#[test]
fn the_table_loader_is_a_coherent_loader() {
    let loader = fxtick(version_10200, count);
    loader_coherence(&loader, None).expect("coherent with no library opened");
    assert_eq!(
        loader.issuer(),
        loader.main_program().issuer(),
        "the cheap issuer is the tokens' issuer"
    );
    assert_eq!(loader.in_process(c"libfxtick.so.1"), None, "not yet opened");
    assert_eq!(loader.link_map().len(), 1, "the main program alone");
    #[expect(
        clippy::disallowed_methods,
        reason = "the probe's library, opened as the check needs"
    )]
    // SAFETY: the double opens nothing; its library is a table of Rust functions.
    let library = unsafe { loader.open(c"libfxtick.so.1", LoadFlags::standard()) }.expect("listed");
    assert_eq!(loader.in_process(c"libfxtick.so.1"), Some(library));
    assert_eq!(loader.in_process(c"libfxtick.so.2"), None);
    let object = loader.object_of(library);
    assert_eq!(
        loader.link_map(),
        [loader.object_of(loader.main_program()), object]
    );
    assert_eq!(loader.file_of(object), Some("libfxtick.so.1".into()));
    let probe = LoaderProbe {
        library,
        defined: c"fxtick_count",
        version: None,
        soname: Some(c"libfxtick.so.1"),
    };
    loader_coherence(&loader, Some(probe)).expect("coherent over its library");
}

/// `int fxtick_count(void)` of a test's own libfxtick: not the real library's answer.
unsafe extern "C" fn fake_count() -> c_int {
    99
}

/// The refusal a world sharing another's cache is given, naming `what` was asked for.
const fn other_loader(what: &'static str) -> LoadError {
    LoadError::OtherLoader { library: what }
}

/// A world that substitutes the loader but shares the process's cache breaches
/// `World::cached`: its table would reach `Host`'s callers. The issuer kept beside the table
/// refuses `Host` on the cache hit.
#[test]
fn a_table_cached_by_another_worlds_loader_is_refused_on_a_hit() {
    if !harness::isolated(
        "a_table_cached_by_another_worlds_loader_is_refused_on_a_hit",
        &[],
    ) {
        return;
    }
    let w = parts! { loader: fxtick(version_10200, fake_count), cells: Cells::PROCESS };
    let fake = Count::resolve(&w).expect("the test's world meets 9500");
    // SAFETY: `fake_count` takes no argument.
    assert_eq!(unsafe { (fake.fxtick_count)() }, 99);
    assert_eq!(
        Count::resolve_by(&Host, harness::soon(&Host)).err(),
        Some(other_loader("Count"))
    );
}

/// The other way: a test world over the process's cache, after `Host` resolved, is refused
/// rather than handed the real table its own loader would refuse.
#[test]
fn a_hosts_table_is_refused_to_a_world_sharing_its_cache() {
    if !harness::isolated("a_hosts_table_is_refused_to_a_world_sharing_its_cache", &[]) {
        return;
    }
    Count::resolve_by(&Host, harness::soon(&Host)).expect("the real libfxtick meets 9500");
    let w = parts! { loader: fxtick(version_9000, count), cells: Cells::PROCESS };
    assert_eq!(Count::resolve(&w).err(), Some(other_loader("Count")));
}

/// A refusal is kept with its issuer too: a test world's refusal is never `Host`'s answer.
#[test]
fn a_refusal_cached_by_another_worlds_loader_is_refused() {
    if !harness::isolated("a_refusal_cached_by_another_worlds_loader_is_refused", &[]) {
        return;
    }
    let w = parts! { loader: fxtick(version_9000, count), cells: Cells::PROCESS };
    assert!(matches!(
        fx::FxTick::open(&w),
        Err(LoadError::DriverTooOld { .. })
    ));
    assert_eq!(
        fx::FxTick::open_by(&Host, harness::soon(&Host)).err(),
        Some(other_loader("FxTick"))
    );
}
