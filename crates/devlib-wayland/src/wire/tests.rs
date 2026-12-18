use super::{
    ArgKind, Bound, HEADER, Header, Kind, Malformed, NewId, ObjectId, Wire, wl_display,
    wl_registry, wl_surface, xdg_toplevel, zwp_linux_buffer_params_v1,
};

fn id(n: u32) -> ObjectId {
    ObjectId::new(n).expect("an object's number")
}

/// Writes `message`, reads it back, and answers its bytes.
fn round_trip<M: Wire + PartialEq + core::fmt::Debug>(object: u32, message: &M) -> Vec<u8> {
    let mut bytes = Vec::new();
    message.write(id(object), &mut bytes);
    assert_eq!(bytes.len(), message.size(), "the size it said");
    let header = Header::read(&bytes).expect("a header").expect("whole");
    assert_eq!((header.object, header.len), (id(object), bytes.len()));
    let read = M::read(header.opcode, &bytes[HEADER..]).expect("the message");
    assert_eq!(&read, message);
    bytes
}

#[test]
fn a_message_is_its_header_and_its_arguments() {
    let bytes = round_trip(
        7,
        &wl_surface::Request::attach {
            buffer: Some(id(9)),
            x: 0,
            y: -1,
        },
    );
    let (words, rest) = bytes.as_chunks::<4>();
    assert!(rest.is_empty());
    let words: Vec<_> = words.iter().map(|w| u32::from_ne_bytes(*w)).collect();
    assert_eq!(words, [7, 20 << 16 | 1, 9, 0, u32::MAX]);
}

#[test]
fn strings_and_arrays_are_padded_to_four() {
    for title in ["", "abc", "abcd", "SPX £4,000"] {
        round_trip(
            3,
            &xdg_toplevel::Request::set_title {
                title: title.into(),
            },
        );
    }
    for len in 0..9 {
        let states = vec![1u8; len].into();
        round_trip(
            3,
            &xdg_toplevel::Event::configure {
                width: 1,
                height: 2,
                states,
            },
        );
    }
    round_trip(
        2,
        &wl_registry::Request::bind {
            name: 4,
            id: Bound {
                interface: "wl_compositor".into(),
                version: 5,
                id: id(3),
            },
        },
    );
}

#[test]
fn a_descriptor_takes_no_bytes() {
    let add = zwp_linux_buffer_params_v1::Request::add {
        fd: super::Fd,
        plane_idx: 0,
        offset: 0,
        stride: 256,
        modifier_hi: 0,
        modifier_lo: 0,
    };
    assert_eq!(round_trip(5, &add).len(), HEADER + 20);
    let add = zwp_linux_buffer_params_v1::INTERFACE.requests[1];
    assert_eq!(
        (add.name(), add.fds(), add.args[0].kind),
        ("add", 1, ArgKind::Fd)
    );
}

#[test]
fn what_is_no_message_is_malformed() {
    type Event = wl_display::Event;
    let mut error = Vec::new();
    Event::error {
        object_id: id(1),
        code: 0,
        message: "x".into(),
    }
    .write(ObjectId::DISPLAY, &mut error);
    let body = &error[HEADER..];
    for cut in 0..body.len() {
        assert!(Event::read(0, &body[..cut]).is_err(), "cut at {cut}");
    }
    let longer = [body, &[0; 4]].concat();
    assert_eq!(
        Event::read(0, &longer),
        Err(Malformed("a message longer than its arguments"))
    );
    assert!(Event::read(2, body).is_err(), "no such opcode");
    // A string's last byte is its end, and the rest is UTF-8.
    let mut open = body.to_vec();
    open[13] = b'x';
    assert!(Event::read(0, &open).is_err());
    let mut other = body.to_vec();
    other[12] = 0xff;
    assert!(Event::read(0, &other).is_err());
    // A length that overflows when it is padded.
    let mut huge = body.to_vec();
    huge[8..12].copy_from_slice(&u32::MAX.to_ne_bytes());
    assert!(Event::read(0, &huge).is_err());
    assert!(Event::read(1, &0u32.to_ne_bytes()).is_ok());
    assert!(
        wl_surface::Event::read(0, &0u32.to_ne_bytes()).is_err(),
        "object 0"
    );
}

#[test]
fn a_header_has_a_length_of_whole_words() {
    let header = |object: u32, word: u32| {
        let bytes = [object.to_ne_bytes(), word.to_ne_bytes()].concat();
        Header::read(&bytes)
    };
    assert!(Header::read(&[0; 7]).expect("not yet").is_none());
    assert!(header(0, 8 << 16).is_err(), "object 0");
    assert!(header(1, 4 << 16).is_err(), "shorter than itself");
    assert!(header(1, 10 << 16).is_err(), "no multiple of four");
    assert_eq!(header(1, 8 << 16 | 1).expect("one").expect("whole").len, 8);
    assert_eq!(ObjectId::DISPLAY, NewId(id(1)).0);
}

#[test]
fn opcodes_rise_and_names_are_the_protocols() {
    for kind in Kind::ALL {
        let interface = kind.interface();
        for messages in [interface.requests, interface.events] {
            assert!(
                messages.is_sorted_by(|a, b| a.opcode < b.opcode),
                "{}",
                interface.name
            );
        }
    }
    let toplevel = Kind::xdg_toplevel.interface();
    assert!(toplevel.requests.iter().any(|r| r.name() == "move"));
}
