//! Whose copy a file is, once a set has been opened: devlib's own are the
//! objects its set open really loaded, and no other. Against the `libfxset_*` fixtures. Every
//! test runs in a process of its own.

use std::sync::Arc;

use devlib::__private::fixtures::{self as fx, harness};
use devlib::{LoadError, Origin};
use worldports::Verdict;
use worldports_host::{Host, Observer, TypedCall, observed};

/// An observer that lets everything run: a world of its own over the process's loader.
struct Quiet;

impl Observer for Quiet {
    fn enter(&self, _: &TypedCall<'_>) -> Verdict {
        Verdict::Run
    }
}

devlib::library! {
    /// `libfxset_sum.so.1` as a library whose set needs `libfxpair_a.so.1`: a second set that
    /// shares a file with `FxSet`'s.
    name: SumSet,
    sonames: [{ soname: "libfxset_sum.so.1", witness: "fxset_sum" }],
    needs: ["libfxpair_a.so.1"],
    version: { pinned: "1.0" },
    compare: report,
    resolve: dlsym,
}

devlib::library! {
    /// The file `FxSetOptional` lists as optional, declared as a library of its own.
    name: Gone,
    sonames: [{ soname: "libfxset_gone.so.1", witness: "fxset_gone_value" }],
    version: { pinned: "1.0" },
    compare: report,
    resolve: dlsym,
}

/// Loads a file of the soname `libfxset_gone.so.1` as a third party would, by path: the
/// fixtures build none, so one is built here. Where the host has no C compiler the test says
/// so, and `false` is answered.
#[expect(
    clippy::disallowed_methods,
    reason = "the test is the third party: it loads a file beside devlib"
)]
fn a_third_party_loads_the_optional_file() -> bool {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("set_origin");
    std::fs::create_dir_all(&dir).expect("a folder of the test's own");
    let c = dir.join("gone.c");
    std::fs::write(&c, "int fxset_gone_value(void) { return 9; }\n").expect("written");
    let so = dir.join(format!("libfxset_gone-{}.so.1", std::process::id()));
    let built = std::process::Command::new("cc")
        .args(["-shared", "-fPIC", "-Wl,-soname,libfxset_gone.so.1", "-o"])
        .arg(&so)
        .arg(&c)
        .status();
    if !built.is_ok_and(|status| status.success()) {
        devlib::test_util::absent("no C compiler builds the third party's file");
        return false;
    }
    let path = std::ffi::CString::new(so.to_str().expect("a UTF-8 path")).expect("no NUL");
    // SAFETY: a file with one function and no initialiser.
    let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    let _ = std::fs::remove_file(&so);
    assert!(!handle.is_null(), "the third party's file loads");
    true
}

/// A needed file that was in the process before the set named it is not the set's: the
/// library that declares it is refused as any library partly in the process is.
#[test]
fn a_needed_file_another_party_loaded_before_the_set_is_not_the_sets() {
    if !harness::isolated(
        "a_needed_file_another_party_loaded_before_the_set_is_not_the_sets",
        &[],
    ) {
        return;
    }
    assert!(harness::load(&Host, c"libfxset_sum.so.1", false));
    let set = fx::FxSet::open(&Host).expect("the set opens over the file already there");
    assert_eq!(set.origin(), Origin::Opened);
    assert!(matches!(
        fx::FxSumPair::open(&Host),
        Err(LoadError::Mismatch {
            library: "FxSumPair",
            symbol: Some("libfxset_sum.so.1"),
            ..
        })
    ));
    assert!(!harness::mapped(&Host, c"libfxpair_b.so.1"));
}

/// An optional member that was left out was not brought: a file of that soname which
/// another party loads later is that party's.
#[test]
fn an_optional_member_left_out_and_loaded_later_by_another_is_not_the_sets() {
    if !harness::isolated(
        "an_optional_member_left_out_and_loaded_later_by_another_is_not_the_sets",
        &[],
    ) {
        return;
    }
    let set = fx::FxSetOptional::open(&Host).expect("opens without the optional member");
    assert_eq!(set.origin(), Origin::Opened);
    assert!(!harness::mapped(&Host, c"libfxset_gone.so.1"), "left out");
    if !a_third_party_loads_the_optional_file() {
        return;
    }
    let gone = Gone::open(&Host).expect("found in the process");
    assert_eq!(gone.origin(), Origin::InProcess);
}

/// A set that failed to open brought nothing: its needed file, loaded afterwards by another
/// party, is that party's.
#[test]
fn a_set_that_failed_to_open_brought_nothing() {
    if !harness::isolated("a_set_that_failed_to_open_brought_nothing", &[]) {
        return;
    }
    assert!(fx::FxSetMissing::open(&Host).is_err(), "a member is absent");
    assert!(!harness::mapped(&Host, c"libfxset_sum.so.1"));
    assert!(harness::load(&Host, c"libfxset_sum.so.1", false));
    assert!(matches!(
        fx::FxSumPair::open(&Host),
        Err(LoadError::Mismatch {
            library: "FxSumPair",
            symbol: Some("libfxset_sum.so.1"),
            ..
        })
    ));
}

/// What a set open loaded is in the link map of every world of the process, so every world
/// is answered alike: a set opened through one world serves a library bound in another.
#[test]
fn a_set_opened_in_one_world_is_devlibs_own_in_every_world() {
    if !harness::isolated(
        "a_set_opened_in_one_world_is_devlibs_own_in_every_world",
        &[],
    ) {
        return;
    }
    let a = observed! { observer: Arc::new(Quiet) };
    let b = observed! { observer: Arc::new(Quiet) };
    let set = fx::FxSet::open(&a).expect("the set opens");
    assert_eq!(set.origin(), Origin::Opened);
    let in_b = fx::FxSumPair::open(&b).expect("the set's file serves it in another world");
    assert_eq!(in_b.origin(), Origin::Opened);
    let in_a = fx::FxSumPair::open(&a).expect("and in the world that opened the set");
    assert_eq!(in_a.origin(), Origin::Opened);
    let set_in_b = fx::FxSet::open(&b).expect("found in place");
    assert_eq!(
        set_in_b.origin(),
        Origin::Opened,
        "the same set, the same answer"
    );
    assert_eq!(
        fx::FxSumPair::open(&Host).map(|p| p.origin()),
        Ok(Origin::Opened)
    );
}

/// The other order: the declaring library first, in one world, then the set in another. The
/// set opens over the file already there and brings only its own two.
#[test]
fn a_library_bound_in_one_world_then_the_set_in_another() {
    if !harness::isolated("a_library_bound_in_one_world_then_the_set_in_another", &[]) {
        return;
    }
    let a = observed! { observer: Arc::new(Quiet) };
    let b = observed! { observer: Arc::new(Quiet) };
    let pair = fx::FxSumPair::open(&a).expect("both files open, each alone");
    assert_eq!(pair.origin(), Origin::Opened);
    let set = fx::FxSet::open(&b).expect("the set opens over the file already there");
    assert_eq!(set.origin(), Origin::Opened);
    assert_eq!(fx::FxSet::open(&a).map(|s| s.origin()), Ok(Origin::Opened));
    // The pair's files were opened one by one through world `a`: they are devlib's own in
    // world `b` too.
    let pair_in_b = fx::FxSumPair::open(&b).expect("both files are in the process");
    assert_eq!(pair_in_b.origin(), Origin::Opened);
}

/// Two sets that share a file, in both orders: whichever opens first brings the file, the
/// other opens or binds over it, and a third library that declares the file is served.
#[test]
fn two_sets_that_share_a_file_serve_a_third_library_in_either_order() {
    for order in ["set_first", "sum_first"] {
        if !harness::isolated(
            "two_sets_that_share_a_file_serve_a_third_library_in_either_order",
            &[("SET_ORIGIN_ORDER", order)],
        ) {
            continue;
        }
        let order = std::env::var("SET_ORIGIN_ORDER").expect("set by the caller");
        if order == "set_first" {
            // `FxSet` brings the shared file as a needed one; `SumSet` finds its only soname
            // there, devlib's own.
            assert_eq!(
                fx::FxSet::open(&Host).map(|s| s.origin()),
                Ok(Origin::Opened)
            );
            assert!(
                !harness::mapped(&Host, c"libfxpair_a.so.1"),
                "`FxSet` does not need it"
            );
            assert_eq!(SumSet::open(&Host).map(|s| s.origin()), Ok(Origin::Opened));
            assert!(
                harness::mapped(&Host, c"libfxpair_a.so.1"),
                "a soname another set brought is bound with this library's own needed file"
            );
        } else {
            // `SumSet` brings the shared file as its soname; `FxSet` opens over it.
            assert_eq!(SumSet::open(&Host).map(|s| s.origin()), Ok(Origin::Opened));
            assert!(
                harness::mapped(&Host, c"libfxpair_a.so.1"),
                "its needed file"
            );
            assert_eq!(
                fx::FxSet::open(&Host).map(|s| s.origin()),
                Ok(Origin::Opened)
            );
        }
        let pair = fx::FxSumPair::open(&Host).expect("the shared file is devlib's own");
        assert_eq!(pair.origin(), Origin::Opened, "{order}");
        return;
    }
}

devlib::library! {
    /// `libfxset_sum.so.1` as a library that must have a file no machine has.
    name: SumGone,
    sonames: [{ soname: "libfxset_sum.so.1", witness: "fxset_sum" }],
    needs: ["libfxset_gone.so.1"],
    version: { pinned: "1.0" },
    compare: report,
    resolve: dlsym,
}

/// A library whose soname another set brought, and whose own needed file is nowhere, is
/// refused, and its status line says which file: it is not bound without it.
#[test]
fn a_library_whose_file_another_set_brought_is_refused_without_its_own_needs() {
    if !harness::isolated(
        "a_library_whose_file_another_set_brought_is_refused_without_its_own_needs",
        &[],
    ) {
        return;
    }
    assert_eq!(
        fx::FxSet::open(&Host).map(|s| s.origin()),
        Ok(Origin::Opened)
    );
    assert!(harness::mapped(&Host, c"libfxset_sum.so.1"));
    assert!(matches!(
        SumGone::open(&Host),
        Err(LoadError::NotOffered {
            library: "SumGone",
            ..
        })
    ));
    let line = devlib::status::<SumGone>(&Host).to_string();
    assert!(
        line.contains("needs: libfxset_gone.so.1 (not installed)"),
        "{line}"
    );
}

/// A forked child has the parent's link map and the parent's record of it.
#[test]
fn a_forked_child_knows_what_the_parents_set_brought() {
    if !harness::isolated("a_forked_child_knows_what_the_parents_set_brought", &[]) {
        return;
    }
    assert_eq!(
        fx::FxSet::open(&Host).map(|s| s.origin()),
        Ok(Origin::Opened)
    );
    // SAFETY: the test process has one thread, and the child calls only what a bind calls
    // before it exits.
    let child = unsafe { libc::fork() };
    assert!(child >= 0, "fork");
    if child == 0 {
        let ours = fx::FxSumPair::open(&Host).map(|p| p.origin()) == Ok(Origin::Opened);
        // SAFETY: the child ends here, without running the parent's exit handlers.
        unsafe { libc::_exit(i32::from(!ours)) };
    }
    let mut status = 0;
    // SAFETY: `child` is this process's child and `status` is valid for the write.
    assert_eq!(unsafe { libc::waitpid(child, &raw mut status, 0) }, child);
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "the child bound the library as opened by devlib: {status}"
    );
    // And the parent is as it was: it binds the same library the same way.
    assert_eq!(
        fx::FxSumPair::open(&Host).map(|p| p.origin()),
        Ok(Origin::Opened)
    );
}
