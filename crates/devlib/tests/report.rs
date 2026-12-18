//! The status report: `report::<L>(&w)` binds each library `L` names, and
//! `status::<L>(&w)` one; `Status`'s `Display` is the doctor's line. The
//! fixture declarations pin the line's form; the real libraries on this host are printed, each
//! absent one reported, never skipped.

use std::ffi::CString;
use std::fs;
use std::io::Write as _;

use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};
use devlib::{Library, LoadError, Requirement, Status, Version};
use devlib_bpf::Bpf;
use devlib_cuda::Cuda;
use devlib_doca::Doca;
use devlib_dpdk::Dpdk;
use devlib_efvi::Efvi;
use devlib_ibverbs::Ibverbs;
use devlib_mlx5dv::Mlx5dv;
use devlib_nvml::Nvml;
use devlib_nvshmem::Nvshmem;
use devlib_opae::Opae;
use devlib_vulkan::Vulkan;
use devlib_xrt::Xrt;

/// The real libraries: twelve families, each from its own crate.
type Real = (
    Bpf,
    Cuda,
    Doca,
    Dpdk,
    Efvi,
    Ibverbs,
    Mlx5dv,
    Nvml,
    Nvshmem,
    Opae,
    Vulkan,
    Xrt,
);

/// A few of the fixtures' declarations, three of them over one soname.
type Fixtures = (fx::Glibc, fx::FxTick, fx::FxAbsent, fx::FxUnion, fx::FxOld);

const fn row(
    library: &'static str,
    capability: &'static str,
    consumer: &'static str,
    required: Version,
) -> Requirement {
    Requirement {
        library,
        capability,
        consumer,
        required,
    }
}

#[used]
#[unsafe(link_section = "devlib_rows")]
static ROWS: [Requirement; 9] = [
    row("Glibc", "libc:old", "gamma", Version::release("2.17")),
    row("Glibc", "libc:newer", "delta", Version::release("2.28")),
    row(
        "Glibc",
        "libc:newer-too",
        "epsilon",
        Version::release("2.28.0"),
    ),
    row("FxNode", "fx:a", "net", Version::node("FXNODE_1.1")),
    row("FxNode", "fx:b", "net", Version::node("FXNODE_1.9")),
    row("FxNode", "fx:gpu", "net", Version::release("20")),
    row("FxLine", "line:x", "alloc", Version::release("1.1")),
    row("FxReport", "report:x", "alloc", Version::number(10900)),
    row("FxAbsent", "absent:x", "net", Version::number(100)),
];

/// Two tables of one consumer over glibc: the report names the consumer once.
#[devlib::table(library = devlib::__private::fixtures::Glibc)]
struct Pid {
    getpid: unsafe extern "C" fn() -> i32,
}

#[devlib::table(library = devlib::__private::fixtures::Glibc)]
struct Ppid {
    getppid: unsafe extern "C" fn() -> i32,
}

/// `L`'s status on this machine.
fn status<L: Library>() -> Status {
    devlib::status::<L>(&Host)
}

/// The status's line, without the preload lines a caller's environment or host may add.
fn shown(s: &Status) -> String {
    s.to_string()
        .lines()
        .filter(|l| !l.starts_with("  LD_PRELOAD: ") && !l.starts_with("  /etc/ld.so.preload: "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_report_lists_each_library_it_is_given_once_and_no_other() {
    // A tuple may hold tuples, and a library named twice is one line.
    let report = devlib::report::<(Real, Fixtures, Cuda, fx::Glibc)>(&Host);
    let names: Vec<&str> = report.iter().map(Status::library).collect();
    let mut given = vec![
        "Bpf", "Cuda", "Doca", "Dpdk", "Efvi", "Ibverbs", "Mlx5dv", "Nvml", "Nvshmem", "Opae",
        "Vulkan", "Xrt", "Glibc", "FxTick", "FxAbsent", "FxUnion", "FxOld",
    ];
    for library in &given {
        assert_eq!(
            names.iter().filter(|n| n == &library).count(),
            1,
            "{library} in {names:?}"
        );
    }
    // `FxNode` is declared and linked in, and another test here binds it: a report covers what
    // it is given, not what the build holds.
    given.sort_unstable();
    let mut listed = names.clone();
    listed.sort_unstable();
    assert_eq!(listed, given);
}

#[test]
fn a_report_of_one_library_is_its_status() {
    let report = devlib::report::<fx::FxNode>(&Host);
    assert_eq!(report.len(), 1);
    assert_eq!(shown(&report[0]), shown(&status::<fx::FxNode>()));
    assert!(devlib::report::<()>(&Host).is_empty());
}

#[test]
fn a_line_marks_the_row_that_sets_the_floor_and_lists_the_union_under_it() {
    let (pid, ppid) = (
        Pid::resolve_by(&Host, harness::soon(&Host)).expect("glibc"),
        Ppid::resolve_by(&Host, harness::soon(&Host)).expect("glibc"),
    );
    // SAFETY: getpid takes nothing and cannot fail.
    let _ = unsafe { (pid.getpid)() };
    // SAFETY: getppid takes nothing and cannot fail.
    let _ = unsafe { (ppid.getppid)() };
    let s = status::<fx::Glibc>();
    let floor = s.floor().expect("rows name glibc");
    assert_eq!((floor.consumer, floor.capability), ("delta", "libc:newer"));
    assert_eq!(s.rows().len(), 3);
    assert_eq!(s.resolved(), ["devlib"]);
    assert_eq!(s.outcome(), Ok(()));
    let version = devlib::__private::fixtures::Glibc::open_by(&Host, harness::soon(&Host))
        .expect("glibc")
        .version();
    let head = format!("libc.so.6         found {version} (in process)   floor 2.28   ok");
    assert_eq!(
        shown(&s),
        [
            head.as_str(),
            "  delta     libc:newer             2.28    \u{25c4} sets the floor",
            "  gamma     libc:old               2.17",
            "  epsilon   libc:newer-too         2.28.0",
            "  resolved: devlib",
        ]
        .join("\n")
    );
}

#[test]
fn a_release_read_beside_the_nodes_has_its_own_floor_and_mark() {
    let s = status::<fx::FxNode>();
    assert_eq!(
        s.floor().map(|r| r.capability),
        Some("fx:b"),
        "floor() is the version's shape"
    );
    assert_eq!(
        shown(&s),
        [
            "libfxnode.so.1    found FXNODE_1.12, release 27 (opened)   floor FXNODE_1.9, release 20   ok",
            "  net       fx:b                   FXNODE_1.9 \u{25c4} sets the floor",
            "  net       fx:gpu                 20      \u{25c4} sets the release floor",
            "  net       fx:a                   FXNODE_1.1",
        ]
        .join("\n")
    );
}

#[test]
fn a_line_library_prints_its_line_and_a_report_only_one_no_floor() {
    // Bound first, in a process of its own, so libfxtick is the copy devlib opened.
    if !harness::isolated(
        "a_line_library_prints_its_line_and_a_report_only_one_no_floor",
        &[],
    ) {
        return;
    }
    let _ = fx::FxLine::open_by(&Host, harness::soon(&Host));
    let s = status::<fx::FxLine>();
    assert_eq!(
        shown(&s),
        [
            "libfxtick.so.1    found 1.2.0030 (opened)   floor 1.1 (line 1.2)   ok",
            "  alloc     line:x                 1.1     \u{25c4} sets the floor",
        ]
        .join("\n")
    );
    let s = status::<fx::FxReport>();
    assert_eq!(s.floor(), None, "a report-only library has no floor");
    assert_eq!(s.rows().len(), 1, "its union is still listed");
    assert_eq!(
        shown(&s),
        "libfxtick.so.1    found 10200 (opened)   report only\n  alloc     report:x               10900"
    );
}

#[test]
fn an_absent_library_names_the_soname_that_failed() {
    // FxPairBroken bound before FxPair, in a process of its own: its first soname is opened,
    // not found in place (which would be the mixed case: refused).
    if !harness::isolated("an_absent_library_names_the_soname_that_failed", &[]) {
        return;
    }
    let _ = fx::FxPairBroken::open_by(&Host, harness::soon(&Host));
    let s = status::<fx::FxAbsent>();
    assert_eq!(
        s.outcome(),
        Err(LoadError::NotOffered {
            library: "FxAbsent",
            symbol: None
        })
    );
    assert_eq!(
        shown(&s),
        "libfxabsent.so.1  absent   floor 100   not offered\n  net       absent:x               100     \u{25c4} sets the floor"
    );
    // A second soname that fails to open after the first opened.
    let s = status::<fx::FxPairBroken>();
    assert_eq!(
        shown(&s),
        "libfxabsent_b.so.1  absent (libfxpair_a.so.1 found)   not offered"
    );
}

#[test]
fn a_library_that_fails_to_load_says_why_in_the_loaders_words() {
    let s = status::<fx::FxBroken>();
    assert_eq!(
        s.outcome(),
        Err(LoadError::NotOffered {
            library: "FxBroken",
            symbol: None
        }),
        "the refusal is the absent library's: the device cannot be used"
    );
    assert_eq!(
        shown(&s),
        "libfxbroken.so.1  failed to load   not offered\n  loader: libfxgone.so.1: cannot open shared object file: No such file or directory"
    );
}

#[test]
fn the_report_is_sorted_by_soname() {
    let heads: Vec<String> = devlib::report::<(Fixtures, Real)>(&Host)
        .iter()
        .map(|s| {
            let line = s.to_string();
            line.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let mut sorted = heads.clone();
    sorted.sort();
    assert_eq!(heads, sorted);
}

#[test]
fn a_refusal_prints_what_was_found_and_why() {
    let s = status::<fx::FxOld>();
    let line = shown(&s);
    assert!(
        line.starts_with(
            "libfxold.so.1     found unknown   floor 20000   found unknown, required 20000, set by fxold:version-call (devlib)"
        ),
        "{line}"
    );
}

static UNSEEN: [Requirement; 1] = [row(
    "FxTick",
    "tick:unseen",
    "tables",
    Version::number(10100),
)];

#[test]
fn a_union_a_table_found_incomplete_is_marked() {
    if !harness::isolated("a_union_a_table_found_incomplete_is_marked", &[]) {
        return;
    }
    let flag = Box::leak(Box::new(worldports::WorldCell::new()));
    let r = harness::resolve::<fx::FxTick>(&Host, &UNSEEN, None, &[("fxtick", &[])], flag);
    assert!(r.is_ok());
    let line = shown(&status::<fx::FxTick>());
    assert!(line.ends_with("\n  rows incomplete"), "{line}");
}

/// Each preload is named under each library, and one the loader could not map is marked: the
/// link map says which loaded, not only what `LD_PRELOAD` asks for.
#[test]
fn a_process_with_a_preload_says_so_under_each_library() {
    if !harness::isolated(
        "a_process_with_a_preload_says_so_under_each_library",
        &[(
            "LD_PRELOAD",
            "libfxtick.so.1 /nonexistent/libdevlib-none.so",
        )],
    ) {
        return;
    }
    let line = status::<fx::Glibc>().to_string();
    assert!(
        line.ends_with(
            "\n  LD_PRELOAD: libfxtick.so.1 /nonexistent/libdevlib-none.so (not mapped)"
        ),
        "{line}"
    );
}

/// A second file of one soname in the process is listed under the library: the link map holds
/// both, the copy a third party loaded by its path and the one the binding opened.
#[test]
fn two_files_of_one_soname_are_listed_as_copies() {
    if !harness::isolated("two_files_of_one_soname_are_listed_as_copies", &[]) {
        return;
    }
    fx::FxTick::open_by(&Host, harness::soon(&Host)).expect("the fixture binds");
    let dir = std::env::temp_dir().join(format!("devlib-copies-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("a scratch directory");
    let copy = dir.join("libfxtick.so.1");
    fs::copy(harness::dir().join("libfxtick.so.1"), &copy).expect("a copy of the fixture");
    let path = CString::new(copy.to_str().expect("a UTF-8 path")).expect("no NUL");
    assert!(
        harness::load(&Host, &path, false),
        "the copy loads beside the bound one"
    );
    let line = shown(&status::<fx::FxTick>());
    let copies = line
        .lines()
        .find_map(|l| l.strip_prefix("  copies: "))
        .unwrap_or_else(|| panic!("no copies line:\n{line}"));
    let files: Vec<&str> = copies.split(", ").collect();
    assert_eq!(files.len(), 2, "{line}");
    assert!(files[0].ends_with("/libfxtick.so.1"), "{line}");
    assert_eq!(
        files[1],
        copy.to_str().expect("UTF-8"),
        "loaded second: {line}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The report of the real libraries on this host, printed for the doctor's view.
#[test]
fn the_real_libraries_report_on_this_host() {
    if !harness::isolated("the_real_libraries_report_on_this_host", &[]) {
        return;
    }
    let mut out = String::new();
    for s in devlib::report::<Real>(&Host) {
        out.push_str(&format!("{s}\n"));
        match s.library() {
            "Opae" | "Efvi" => {
                assert_eq!(s.floor(), None, "report only");
                let line = s.to_string();
                let first = line.lines().next().unwrap_or_default();
                assert!(first.ends_with("   report only"), "{line}");
            }
            "Dpdk" if s.outcome().is_ok() => {
                assert!(s.to_string().contains(
                    "\n  devlib    dpdk:abi               25.11.0 \u{25c4} sets the floor"
                ))
            }
            "Bpf" if s.outcome().is_ok() => {
                assert!(s.to_string().contains(
                    "\n  devlib    bpf:abi                1.0     \u{25c4} sets the floor"
                ))
            }
            _ => {}
        }
    }
    let _ = writeln!(std::io::stderr(), "{out}");
}
