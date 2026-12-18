//! The family end to end, on a veth pair: an object loaded, a program attached, frames
//! steered to an `AF_XDP` socket that `worldports` made, a map read, and a ring buffer read
//! by a handler.
//!
//! The run needs the right to load and attach programs and to open `AF_XDP` sockets
//! (`CAP_BPF`, `CAP_NET_ADMIN`, `CAP_NET_RAW`), and the two ends of a link nothing else
//! uses. It runs when `DEVLIB_XDP_IF` and `DEVLIB_XDP_PEER` name the two ends. Without them,
//! `DEVLIB_XDP_RUN` is a command that runs its arguments with the rights and the two
//! variables set, and the test runs itself again under it; with neither, it says it is
//! skipped. It is one test: libbpf's printer is one setting for the process, and the
//! interface holds one program.

mod common;

use core::cell::{Cell, RefCell};
use core::ops::ControlFlow;
use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use common::{BAD, Bound, CROSS, ETHERTYPE, STEER, bpf, ifindex, listen, pair, warnings};
use devlib::lease::{Completes, Dispatches, Inline};
use devlib::test_util::{Seen, Watch};
use devlib_bpf::{
    Link, LinkSpec, MapError, Object, ObjectSpec, RingBuffer, RingBufferSpec, ShareXdpSockets,
    XskMap, abi, attached, codes,
};
use worldports::prelude::*;
use worldports::{Frames, Outgoing, Received, World, XdpBind, XdpRxOf, XdpTxOf, XdpUmemConfig};
use worldports_host::{Host, LibcXdpRx, LibcXdpTx, LibcXdpUmem, observed};

/// Says a line past the test harness's capture.
fn say(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// The code of a map's failure.
fn code(e: &MapError) -> Option<i32> {
    e.error().and_then(std::io::Error::raw_os_error)
}

/// Two `AF_XDP` sockets of `worldports`' making, one on each end of the link, over one UMEM:
/// frames sent on the far end arrive at the near end's interface.
struct Wire {
    umem: LibcXdpUmem,
    rx: LibcXdpRx,
    tx: LibcXdpTx,
    spare: Frames<64>,
    /// The halves not used: a socket lives while either half does.
    _rest: (LibcXdpTx, LibcXdpRx),
    sent: u64,
}

impl Wire {
    fn new(near: u32, far: u32) -> Self {
        let net = Host.net();
        let umem = net.xdp_umem(&XdpUmemConfig::default()).expect("a UMEM");
        let bind = |ifindex| loop {
            match net.xdp_bind(&umem, &XdpBind::new(ifindex, 0)) {
                Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                answer => break answer.expect("a bound socket"),
            }
        };
        let ((rx, near_tx), (far_rx, tx)) = (bind(near), bind(far));
        let mut spare = Frames::<64>::new(&umem);
        assert_eq!(umem.issue(&mut spare), 64);
        Self {
            umem,
            rx,
            tx,
            spare,
            _rest: (near_tx, far_rx),
            sent: 0,
        }
    }

    /// Gives the near socket `count` chunks to receive into.
    fn expect(&mut self, count: usize) {
        let mut fill = Frames::<64>::new(&self.umem);
        for _ in 0..count {
            fill.push(self.spare.pop().expect("a chunk")).expect("room");
        }
        assert_eq!(self.rx.fill(&mut fill), count);
    }

    /// Sends `count` frames of the steered ethertype from the far end, each with the next
    /// number after its header.
    fn send(&mut self, count: usize) {
        let net = Host.net();
        let mut out = Outgoing::<64>::new(&self.umem);
        for _ in 0..count {
            let mut frame = self.spare.pop().expect("a chunk");
            let bytes = self.umem.bytes_mut(&mut frame);
            bytes[..64].fill(0);
            bytes[..6].fill(0xff);
            bytes[6..12].copy_from_slice(&[0x02, 0, 0, 0, 0, 0x01]);
            bytes[12..14].copy_from_slice(&ETHERTYPE);
            self.sent += 1;
            bytes[14..22].copy_from_slice(&self.sent.to_ne_bytes());
            out.push(frame, 0, 64).expect("room");
        }
        assert_eq!(self.tx.transmit(&mut out), count);
        if self.tx.needs_kick() {
            net.xdp_kick_tx(&self.tx).expect("kicked");
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut done = 0;
        while done < count {
            done += self.tx.complete(&mut self.spare);
            assert!(Instant::now() < deadline, "the frames were sent");
        }
    }

    /// The numbers of the frames that arrive at the near socket within `wait`, up to `most`.
    fn received(&mut self, most: usize, wait: Duration) -> Vec<u64> {
        let net = Host.net();
        let mut got = Received::<64>::new(&self.umem);
        let mut numbers = Vec::new();
        let deadline = Instant::now() + wait;
        while numbers.len() < most && Instant::now() < deadline {
            if self.rx.receive(&mut got) == 0 && self.rx.needs_kick() {
                net.xdp_kick_rx(&self.rx).expect("kicked");
            }
            while let Some(frame) = got.pop() {
                let bytes = frame.bytes(&self.umem);
                assert_eq!(bytes.len(), 64);
                assert_eq!(bytes[12..14], ETHERTYPE);
                numbers.push(u64::from_ne_bytes(
                    bytes[14..22].try_into().expect("eight bytes"),
                ));
                self.spare.push(frame.into_frame()).expect("room");
            }
        }
        numbers
    }
}

/// The count `steer` keeps for queue 0.
fn seen<W: World>(b: &Bound<W>, object: &Object<W>) -> u64 {
    let map = object.map(b, c"seen").expect("the map");
    let mut value = [0_u8; 8];
    assert!(
        map.lookup(b, &0_u32.to_ne_bytes(), &mut value)
            .expect("read")
    );
    u64::from_ne_bytes(value)
}

/// A program the verifier refuses: the load fails with `EACCES`, the reasons are in the
/// spec's buffer, and a buffer too small for them is `ENOSPC`.
fn the_verifier_refuses<W: World>(b: &Bound<W>, watch: &Watch) {
    watch.reset();
    let mut log = vec![0_u8; 16 * 1024];
    let spec = ObjectSpec {
        bytes: BAD,
        name: Some(c"bad"),
        sizes: &[],
        log: Some(&mut log),
    };
    // SAFETY: a committed fixture.
    let e = unsafe { Object::new(b, spec) }.expect_err("the verifier refuses it");
    assert_eq!(e.entry(), "bpf.bpf_object__load");
    assert_eq!(e.error().raw_os_error(), Some(codes::EACCES.get()));
    assert_eq!(watch.of("bpf.bpf_object__close"), Seen::ONCE);
    let (spec, _) = e.into_parts();
    let text = core::ffi::CStr::from_bytes_until_nul(spec.log.expect("the buffer"))
        .expect("a C string")
        .to_string_lossy()
        .into_owned();
    assert!(text.contains("invalid access to packet"), "{text}");
    say(&format!(
        "verifier log: {} bytes, {} lines",
        text.len(),
        text.lines().count()
    ));

    let mut small = [0_u8; 16];
    let spec = ObjectSpec {
        bytes: BAD,
        name: Some(c"bad"),
        sizes: &[],
        log: Some(&mut small),
    };
    // SAFETY: a committed fixture.
    let e = unsafe { Object::new(b, spec) }.expect_err("no room for the reasons");
    assert_eq!(e.error().raw_os_error(), Some(codes::ENOSPC.get()));
    assert!(
        !warnings().is_empty(),
        "libbpf says a refused load at the warning level"
    );
}

/// Puts the world's own sockets in their slots, in code that knows no more of the world.
fn fill_slot<W: ShareXdpSockets>(
    b: &Bound<W>,
    xsks: &XskMap<'_>,
    queue: u32,
    (rx, tx): (&XdpRxOf<W>, &XdpTxOf<W>),
) -> Result<(), MapError> {
    xsks.set(b, queue, tx)?;
    xsks.set(b, queue, rx)
}

/// What a map refuses, each with the code its row documents.
fn the_maps_refuse_misuse<W: World>(b: &Bound<W>, object: &Object<W>) {
    let wrong = object.xsk_map(b, c"seen").expect_err("an array");
    assert!(matches!(
        wrong,
        MapError::NotSocketMap { kind, key_size: 4, value_size: 8 } if kind == abi::bpf_map_type::ARRAY
    ));
    let absent = object.xsk_map(b, c"absent").expect_err("no such map");
    assert_eq!(code(&absent), Some(codes::ENOENT.get()));
    assert_eq!(
        object
            .program(b, c"absent")
            .expect_err("no such program")
            .error()
            .raw_os_error(),
        Some(codes::ENOENT.get())
    );

    let xsks = object.xsk_map(b, c"xsks").expect("the socket map");
    assert_eq!(xsks.as_map().max_entries(), 4, "the length the spec set");
    let (zero, mut word) = (0_u32.to_ne_bytes(), [0_u8; 4]);
    let unreadable = xsks.as_map().lookup(b, &zero, &mut word).expect_err("no");
    assert_eq!(code(&unreadable), Some(codes::EOPNOTSUPP.get()));
    // A socket that is no AF_XDP socket, and a descriptor that is no socket.
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").expect("a socket");
    let e = xsks.set(b, 0, &udp).expect_err("no AF_XDP socket");
    assert_eq!(code(&e), Some(codes::EOPNOTSUPP.get()));
    let file = std::fs::File::open("/dev/null").expect("a file");
    let e = xsks.set(b, 0, &file).expect_err("no socket");
    assert_eq!(code(&e), Some(libc::ENOTSOCK));
    xsks.clear(b, 0).expect("an empty slot clears");
    let e = xsks.clear(b, 4).expect_err("past the end");
    assert_eq!(code(&e), Some(codes::EINVAL.get()));

    let seen = object.map(b, c"seen").expect("the array");
    assert_eq!(
        (seen.kind(), seen.key_size(), seen.value_size()),
        (abi::bpf_map_type::ARRAY, 4, 8)
    );
    let mut value = [0x5a_u8; 8];
    assert!(
        !seen
            .lookup(b, &64_u32.to_ne_bytes(), &mut value)
            .expect("past the end is no key")
    );
    assert_eq!(value, [0x5a; 8], "a failed read stores nothing");
    let e = seen
        .lookup(b, &zero, &mut [0_u8; 4])
        .expect_err("a short value");
    assert_eq!(code(&e), Some(codes::EINVAL.get()));
    let e = seen
        .update(b, &zero, &[0; 8], abi::BPF_NOEXIST)
        .expect_err("every slot of an array exists");
    assert_eq!(code(&e), Some(codes::EEXIST.get()));
    let e = seen
        .update(b, &64_u32.to_ne_bytes(), &[0; 8], abi::BPF_ANY)
        .expect_err("past the end");
    assert_eq!(code(&e), Some(codes::E2BIG.get()));
    let e = seen.delete(b, &zero).expect_err("an array's slots stay");
    assert_eq!(code(&e), Some(codes::EINVAL.get()));
    // A write and a read back, on a slot the program does not count in.
    let (seven, number) = (7_u32.to_ne_bytes(), 0x0123_4567_89ab_cdef_u64);
    seen.update(b, &seven, &number.to_ne_bytes(), abi::BPF_EXIST)
        .expect("written");
    assert!(seen.lookup(b, &seven, &mut value).expect("read"));
    assert_eq!(u64::from_ne_bytes(value), number);
}

/// How the handler of the ring-buffer walk answers the next record.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    GoOn,
    Stop,
    Panic,
}

/// A ring buffer read by a handler: records in order, a stop, a panic, and the trait.
fn a_reader_hands_each_record_to_its_handler<W: World>(
    b: &Bound<W>,
    object: &Object<W>,
    wire: &mut Wire,
    near: u32,
) {
    let notify = object.program(b, c"notify").expect("the program");
    let spec = LinkSpec {
        program: notify,
        ifindex: near,
    };
    // SAFETY: the interface is the near end of the pair this run was given.
    let link = unsafe { Link::new(b, spec) }.expect("attached");

    // A map that is no ring buffer is refused by libbpf, and the spec comes back.
    let array = RingBufferSpec {
        map: object.map(b, c"seen").expect("the array"),
    };
    let refused = RingBuffer::<_, Inline<fn(&[u8]) -> ControlFlow<()>>>::new(b, array)
        .expect_err("no ring buffer");
    assert_eq!(refused.entry(), "bpf.ring_buffer__new");
    assert_eq!(refused.error().raw_os_error(), Some(codes::EINVAL.get()));
    assert_eq!(refused.into_spec().map.kind(), abi::bpf_map_type::ARRAY);

    let events = object.map(b, c"events").expect("the ring buffer");
    assert_eq!(
        (events.kind(), events.max_entries()),
        (abi::bpf_map_type::RINGBUF, 4096)
    );
    let records = RefCell::new(Vec::new());
    let answer = Cell::new(Answer::GoOn);
    let mut handler = |record: &[u8]| {
        assert_eq!(record.len(), 16, "queue, interface and the frame's number");
        let field = |at: usize| u32::from_ne_bytes(record[at..at + 4].try_into().expect("four"));
        let number = u64::from_ne_bytes(record[8..].try_into().expect("eight"));
        records.borrow_mut().push((field(0), field(4), number));
        match answer.get() {
            Answer::GoOn => ControlFlow::Continue(()),
            Answer::Stop => ControlFlow::Break(()),
            Answer::Panic => panic!("the handler's own panic"),
        }
    };
    let mut reader = RingBuffer::new(b, RingBufferSpec { map: events }).expect("a reader");
    assert_eq!(reader.outstanding(), 0);
    assert_eq!(reader.consume(b, &mut handler).expect("empty"), 0);
    assert_eq!(reader.poll(b, 0, &mut handler).expect("empty"), 0);

    // Five frames: five records, in order, each naming queue 0 of the near interface.
    let first = wire.sent + 1;
    wire.send(5);
    let started = Instant::now();
    let mut given = 0;
    while given < 5 && started.elapsed() < Duration::from_secs(2) {
        given += reader.poll(b, 100, &mut handler).expect("polled");
    }
    assert_eq!(given, 5);
    let expected: Vec<_> = (first..first + 5).map(|n| (0, near, n)).collect();
    assert_eq!(*records.borrow(), expected);
    say(&format!(
        "ring buffer: 5 records in {:?} after the send",
        started.elapsed()
    ));

    // A handler that stops is given one record; the rest wait for the next round.
    records.borrow_mut().clear();
    wire.send(3);
    std::thread::sleep(Duration::from_millis(50));
    answer.set(Answer::Stop);
    assert_eq!(reader.consume(b, &mut handler).expect("stopped"), 1);
    answer.set(Answer::GoOn);
    // SAFETY: the reader is live and this thread's; the handler is sound to run now.
    assert_eq!(unsafe { reader.dispatch(b, &mut handler) }, 2);
    assert_eq!(records.borrow().len(), 3);

    // A handler that panics: the panic comes out of the poll, the record it was given is
    // consumed, and the reader goes on.
    records.borrow_mut().clear();
    wire.send(2);
    std::thread::sleep(Duration::from_millis(50));
    answer.set(Answer::Panic);
    let panicked = catch_unwind(AssertUnwindSafe(|| reader.consume(b, &mut handler)))
        .expect_err("the handler's panic");
    assert_eq!(
        panicked.downcast_ref::<&str>().copied(),
        Some("the handler's own panic")
    );
    answer.set(Answer::GoOn);
    assert_eq!(reader.consume(b, &mut handler).expect("the other"), 1);
    assert_eq!(records.borrow().len(), 2);
    assert_eq!(reader.consume(b, &mut handler).expect("empty"), 0);

    drop(reader);
    link.detach().expect("detached");
}

#[test]
fn a_program_steers_frames_to_a_worldports_socket_and_tells_a_reader() {
    const TEST: &str = "a_program_steers_frames_to_a_worldports_socket_and_tells_a_reader";
    let Some((near_name, far_name)) = pair(TEST) else {
        return;
    };
    let (near, far) = (ifindex(&near_name), ifindex(&far_name));
    let watch = Watch::family("bpf");
    let w = observed! { observer: watch.clone() };
    let Some(b) = bpf(&w) else { return };
    listen(&b);
    the_verifier_refuses(&b, &watch);

    // The load: every map made, every program through the verifier, and not one warning.
    listen(&b);
    let spec = ObjectSpec {
        bytes: STEER,
        name: Some(c"steer"),
        sizes: &[(c"xsks", 4)],
        log: None,
    };
    let started = Instant::now();
    // SAFETY: a committed fixture.
    let object = unsafe { Object::new(&b, spec) }.expect("loaded");
    let load = started.elapsed();
    assert_eq!(warnings(), [""; 0], "libbpf warned at the load");
    let spec = ObjectSpec {
        bytes: CROSS,
        name: Some(c"cross"),
        sizes: &[],
        log: None,
    };
    // SAFETY: a committed fixture.
    let cross = unsafe { Object::new(&b, spec) }.expect("clang's object loads too");
    assert_eq!(warnings(), [""; 0], "libbpf warned at the load");
    assert!(cross.xsk_map(&b, c"xsks").is_ok());
    drop(cross);

    the_maps_refuse_misuse(&b, &object);

    // The hand-over: a socket worldports made, in the slot of its queue.
    let mut wire = Wire::new(near, far);
    assert!(!attached(&b, near).expect("asked").any());
    let steer = object.program(&b, c"steer").expect("the program");
    let spec = LinkSpec {
        program: steer,
        ifindex: near,
    };
    let started = Instant::now();
    // SAFETY: the interface is the near end of the pair this run was given.
    let link = unsafe { Link::new(&b, spec) }.expect("attached");
    let attach = started.elapsed();
    let state = attached(&b, near).expect("asked");
    assert!(state.any() && (state.driver_program != 0 || state.generic_program != 0));
    assert!(!attached(&b, far).expect("asked").any());
    // One program per interface and mode: a second attach is refused, and the spec comes back.
    // SAFETY: as above.
    let busy = unsafe { Link::new(&b, spec) }.expect_err("already attached");
    assert_eq!(busy.error().raw_os_error(), Some(codes::EBUSY.get()));
    assert_eq!(busy.into_spec().ifindex, near);

    // No socket in the slot yet: the program counts the frame and passes it on.
    wire.send(1);
    assert_eq!(wire.received(1, Duration::from_millis(100)), [0_u64; 0]);
    let xsks = object.xsk_map(&b, c"xsks").expect("the socket map");
    // The sockets are the plain host's, so the table they are given through is too.
    let plain = bpf(&Host).expect("bound above");
    fill_slot(&plain, &xsks, 0, (&wire.rx, &wire._rest.0)).expect("the socket is in its slot");
    let e = xsks.set(&b, 4, &wire.rx).expect_err("past the end");
    assert_eq!(code(&e), Some(codes::E2BIG.get()));
    let first = wire.sent + 1;
    let started = Instant::now();
    let mut steered = Vec::new();
    for _ in 0..8 {
        wire.expect(32);
        wire.send(32);
        steered.extend(wire.received(32, Duration::from_secs(2)));
    }
    let took = started.elapsed();
    assert_eq!(steered, (first..first + 256).collect::<Vec<_>>());
    assert_eq!(seen(&b, &object), 257, "one passed on, 256 steered");

    // The slot cleared: frames are counted and passed on again, and none arrives.
    xsks.clear(&b, 0).expect("cleared");
    wire.send(4);
    assert_eq!(wire.received(1, Duration::from_millis(100)), [0_u64; 0]);
    assert_eq!(seen(&b, &object), 261);

    // The detach, at a point the caller chose.
    let started = Instant::now();
    link.detach().expect("detached");
    let detach = started.elapsed();
    assert!(!attached(&b, near).expect("asked").any());
    say(&format!(
        "load {load:?}; attach {attach:?} (mode {}, features {:#x}, zero-copy segments {}); \
         256 frames steered in {took:?}; detach {detach:?}",
        state.mode, state.features, state.zero_copy_segments
    ));

    a_reader_hands_each_record_to_its_handler(&b, &object, &mut wire, near);

    // A link outlives its object: the kernel keeps the program for it.
    let pass = object.program(&b, c"pass").expect("the program");
    // SAFETY: as above.
    let link = unsafe {
        Link::new(
            &b,
            LinkSpec {
                program: pass,
                ifindex: near,
            },
        )
    }
    .expect("attached");
    watch.reset();
    drop(object);
    assert_eq!(watch.of("bpf.bpf_object__close"), Seen::ONCE);
    assert!(attached(&b, near).expect("asked").any(), "still attached");
    drop(link);
    assert_eq!(watch.of("bpf.bpf_link__destroy"), Seen::ONCE);
    assert!(
        !attached(&b, near).expect("asked").any(),
        "nothing is left attached"
    );
}
