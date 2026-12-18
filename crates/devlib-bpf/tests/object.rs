//! The committed BPF objects, opened by the installed libbpf: what each holds, what the
//! calls before a load answer, and what an [`Object`] that cannot be loaded hands back.
//!
//! Nothing here needs a right the test's user lacks: an object is parsed in the process, and
//! only its load asks the kernel. Where libbpf is absent, the test says so and passes.

mod common;

use core::ffi::CStr;
use core::ptr::null;

use common::{BAD, Bound, CROSS, STEER, bpf, errno};
use devlib::test_util::{Seen, Watch};
use devlib_bpf::{Object, ObjectSpec, abi, codes};
use worldports::World;
use worldports_host::{Host, observed};

/// What a map of an open object says of itself.
fn shape<W: World>(
    b: &Bound<W>,
    object: *mut abi::bpf_object,
    name: &CStr,
) -> (u32, u32, u32, u32) {
    // SAFETY: the object is open and the name a C string.
    let map = unsafe { b.bpf_object__find_map_by_name(object, name.as_ptr()) };
    assert!(!map.is_null(), "{name:?}");
    // SAFETY: the map was just found, and the call only reads it; so do the three after it.
    let kind = unsafe { b.bpf_map__type(map) }.0;
    // SAFETY: as above.
    let key_size = unsafe { b.bpf_map__key_size(map) };
    // SAFETY: as above.
    let value_size = unsafe { b.bpf_map__value_size(map) };
    // SAFETY: as above.
    let max_entries = unsafe { b.bpf_map__max_entries(map) };
    (kind, key_size, value_size, max_entries)
}

fn open<W: World>(b: &Bound<W>, bytes: &[u8]) -> *mut abi::bpf_object {
    // SAFETY: the bytes are a committed fixture, valid for the call; no options.
    unsafe { b.bpf_object__open_mem(bytes.as_ptr().cast(), bytes.len(), null()) }
}

#[test]
fn each_fixture_opens_and_holds_the_programs_and_maps_its_source_declares() {
    let Some(b) = bpf(&Host) else { return };
    let steer = open(&b, STEER);
    assert!(!steer.is_null(), "errno {}", errno());
    for name in [c"steer", c"notify", c"pass"] {
        // SAFETY: the object is open and the name a C string.
        let program = unsafe { b.bpf_object__find_program_by_name(steer, name.as_ptr()) };
        assert!(!program.is_null(), "{name:?}");
    }
    // A program is found by its function's name, never its section's.
    // SAFETY: as above.
    let none = unsafe { b.bpf_object__find_program_by_name(steer, c"xdp".as_ptr()) };
    assert!(none.is_null());
    assert_eq!(errno(), codes::ENOENT.get());
    // SAFETY: as above.
    let none = unsafe { b.bpf_object__find_map_by_name(steer, c"absent".as_ptr()) };
    assert!(none.is_null());
    assert_eq!(errno(), codes::ENOENT.get());

    let (xskmap, array, ringbuf) = (
        abi::bpf_map_type::XSKMAP.0,
        abi::bpf_map_type::ARRAY.0,
        abi::bpf_map_type::RINGBUF.0,
    );
    assert_eq!(shape(&b, steer, c"xsks"), (xskmap, 4, 4, 64));
    assert_eq!(shape(&b, steer, c"seen"), (array, 4, 8, 64));
    assert_eq!(shape(&b, steer, c"events"), (ringbuf, 0, 0, 4096));

    // Before the load a length may be set, a map has no descriptor, and a write finds no map.
    // SAFETY: the object is open and the name a C string.
    let xsks = unsafe { b.bpf_object__find_map_by_name(steer, c"xsks".as_ptr()) };
    // SAFETY: the map is the open object's.
    assert_eq!(unsafe { b.bpf_map__set_max_entries(xsks, 4) }, 0);
    assert_eq!(shape(&b, steer, c"xsks"), (xskmap, 4, 4, 4));
    // SAFETY: as above.
    assert_eq!(unsafe { b.bpf_map__fd(xsks) }, -1, "a bare -1: not created");
    let (key, value) = (0_u32.to_ne_bytes(), 3_u32.to_ne_bytes());
    // SAFETY: the map is the open object's, and both buffers are four bytes.
    let written = unsafe {
        b.bpf_map__update_elem(
            xsks,
            key.as_ptr().cast(),
            4,
            value.as_ptr().cast(),
            4,
            abi::BPF_ANY,
        )
    };
    assert_eq!(written, -codes::ENOENT.get());
    // SAFETY: the object is open, and nothing of it is used again.
    unsafe { b.bpf_object__close(steer) };

    // The object clang built holds the same steering program and the two maps it uses.
    let cross = open(&b, CROSS);
    assert!(!cross.is_null(), "errno {}", errno());
    assert_eq!(shape(&b, cross, c"xsks"), (xskmap, 4, 4, 64));
    assert_eq!(shape(&b, cross, c"seen"), (array, 4, 8, 64));
    // SAFETY: the object is open and the name a C string.
    assert!(!unsafe { b.bpf_object__find_program_by_name(cross, c"steer".as_ptr()) }.is_null());
    // SAFETY: the object is open, and nothing of it is used again.
    unsafe { b.bpf_object__close(cross) };

    let bad = open(&b, BAD);
    assert!(!bad.is_null(), "errno {}", errno());
    // SAFETY: the object is open and the name a C string.
    assert!(!unsafe { b.bpf_object__find_program_by_name(bad, c"bad".as_ptr()) }.is_null());
    // SAFETY: the object is open, and nothing of it is used again.
    unsafe { b.bpf_object__close(bad) };
    // SAFETY: null is allowed, and does nothing.
    unsafe { b.bpf_object__close(core::ptr::null_mut()) };
}

#[test]
fn bytes_that_are_no_object_are_refused_with_the_librarys_own_code() {
    let Some(b) = bpf(&Host) else { return };
    assert!(
        open(
            &b,
            b"not an ELF file, and long enough to be read as one's header........"
        )
        .is_null()
    );
    assert_eq!(errno(), codes::FORMAT.get(), "libbpf's own code, in errno");
    assert!(open(&b, &[]).is_null());
    assert_eq!(errno(), codes::EINVAL.get());
    // Options whose size says more than the library knows, with a byte set past its end.
    let mut wide = [0_u8; 4096];
    let size = 4096_usize.to_ne_bytes();
    wide[..8].copy_from_slice(&size);
    wide[4095] = 1;
    // SAFETY: the bytes and the options are valid for the call.
    let refused =
        unsafe { b.bpf_object__open_mem(STEER.as_ptr().cast(), STEER.len(), wide.as_ptr().cast()) };
    assert!(refused.is_null());
    assert_eq!(errno(), codes::EINVAL.get());
}

/// What the world saw of one entry.
fn told(watch: &Watch, entry: &str) -> (u32, u32) {
    let seen = watch.of(entry);
    (seen.entered, seen.refused)
}

#[test]
fn an_object_that_cannot_be_made_closes_what_it_opened_and_hands_the_spec_back() {
    let watch = Watch::family("bpf");
    let w = observed! { observer: watch.clone() };
    let Some(b) = bpf(&w) else { return };

    // Bytes that are no object: nothing was opened, so nothing is closed.
    watch.reset();
    let spec = ObjectSpec {
        bytes: b"not an ELF file, and long enough to be read as one's header........",
        name: Some(c"garbage"),
        sizes: &[],
        log: None,
    };
    // SAFETY: libbpf refuses the bytes before it parses them as an object.
    let e = unsafe { Object::new(&b, spec) }.expect_err("no object");
    assert_eq!(e.entry(), "bpf.bpf_object__open_mem");
    assert_eq!(e.to_string(), "bpf.bpf_object__open_mem failed");
    assert_eq!(e.error().raw_os_error(), Some(codes::FORMAT.get()));
    assert_eq!(e.into_spec().name, Some(c"garbage"));
    assert_eq!(told(&watch, "bpf.bpf_object__open_mem"), (1, 0));
    assert_eq!(watch.all().len(), 1, "{:?}", watch.all());

    // No memory for the object, asked of the world: the same, and libbpf is not called.
    watch.reset();
    watch.refuse("bpf.bpf_object__open_mem", "ENOMEM");
    let spec = ObjectSpec {
        bytes: STEER,
        name: None,
        sizes: &[],
        log: None,
    };
    // SAFETY: a committed fixture.
    let e = unsafe { Object::new(&b, spec) }.expect_err("refused");
    assert_eq!(e.error().raw_os_error(), Some(codes::ENOMEM.get()));
    assert_eq!(watch.of("bpf.bpf_object__open_mem"), Seen::REFUSED);
    assert_eq!(watch.all().len(), 1, "{:?}", watch.all());

    // A length for a map the object lacks: found out after the open, so the object is closed.
    watch.reset();
    let spec = ObjectSpec {
        bytes: STEER,
        name: Some(c"steer"),
        sizes: &[(c"xsks", 4), (c"absent", 1)],
        log: None,
    };
    // SAFETY: a committed fixture.
    let e = unsafe { Object::new(&b, spec) }.expect_err("no such map");
    assert_eq!(e.entry(), "bpf.bpf_object__find_map_by_name");
    assert_eq!(e.error().raw_os_error(), Some(codes::ENOENT.get()));
    assert_eq!(told(&watch, "bpf.bpf_object__find_map_by_name"), (2, 0));
    assert_eq!(told(&watch, "bpf.bpf_map__set_max_entries"), (1, 0));
    assert_eq!(
        told(&watch, "bpf.bpf_object__load"),
        (0, 0),
        "never reached"
    );
    assert_eq!(watch.of("bpf.bpf_object__close"), Seen::ONCE);

    // The verifier's refusal, asked of the world: the load is not made, the object is closed,
    // and the spec comes back with its log buffer.
    watch.reset();
    watch.refuse("bpf.bpf_object__load", "EACCES");
    let mut log = [0x5a_u8; 64];
    let spec = ObjectSpec {
        bytes: STEER,
        name: Some(c"steer"),
        sizes: &[(c"xsks", 4)],
        log: Some(&mut log),
    };
    // SAFETY: a committed fixture.
    let e = unsafe { Object::new(&b, spec) }.expect_err("refused");
    assert_eq!(e.entry(), "bpf.bpf_object__load");
    assert_eq!(e.error().raw_os_error(), Some(codes::EACCES.get()));
    assert_eq!(e.error().kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(watch.of("bpf.bpf_object__load"), Seen::REFUSED);
    assert_eq!(watch.of("bpf.bpf_object__close"), Seen::ONCE);
    let (spec, _) = e.into_parts();
    assert_eq!(spec.log.map(|log| log.len()), Some(64));
    assert_eq!(log, [0x5a; 64], "a load that was not made writes no log");
}

/// Without the right to load a program, the kernel's refusal is `EPERM`, from the load.
#[test]
fn a_load_without_the_right_is_refused_by_the_kernel_and_nothing_is_left() {
    if std::env::var_os("DEVLIB_XDP_IF").is_some() {
        // A run that was given interfaces was given the right too: `steer.rs` loads there.
        return;
    }
    let watch = Watch::family("bpf");
    let w = observed! { observer: watch.clone() };
    let Some(b) = bpf(&w) else { return };
    watch.reset();
    let spec = ObjectSpec {
        bytes: STEER,
        name: Some(c"steer"),
        sizes: &[],
        log: None,
    };
    // SAFETY: a committed fixture.
    match unsafe { Object::new(&b, spec) } {
        Err(e) => {
            assert_eq!(e.entry(), "bpf.bpf_object__load");
            assert_eq!(e.error().raw_os_error(), Some(codes::EPERM.get()));
            let seen = watch.of("bpf.bpf_object__load");
            assert_eq!((seen.entered, seen.failed), (1, 1));
        }
        // A user who may load programs (root, or one given the capability): it loaded.
        Ok(object) => drop(object),
    }
    assert_eq!(watch.of("bpf.bpf_object__close"), Seen::ONCE);
}
