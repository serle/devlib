//! The header's arithmetic on a packet made of plain memory.

use core::ffi::c_void;

use super::{
    RTE_MBUF_F_EXTERNAL, rte_mbuf, rte_mbuf_dynfield, rte_mbuf_dynflag, rte_mbuf_ext_shared_info,
};

/// A packet whose data buffer is `buffer`, with `off` bytes of headroom and `len` of data.
fn packet(buffer: &mut [u8], off: u16, len: u16) -> rte_mbuf {
    // SAFETY: a C structure of integers and pointers, for which all zeros is a value.
    let mut m: rte_mbuf = unsafe { core::mem::zeroed() };
    m.buf_addr = buffer.as_mut_ptr().cast();
    m.buf_len = u16::try_from(buffer.len()).expect("a short buffer");
    (m.data_off, m.data_len, m.pkt_len) = (off, len, u32::from(len));
    m
}

#[test]
fn the_data_is_the_buffer_past_the_headroom() {
    let mut buffer: Vec<u8> = (0..=255).collect();
    let mut m = packet(&mut buffer, 16, 8);
    // SAFETY: (each call below) the packet's pointers are the buffer's.
    assert_eq!(unsafe { m.data() }, &[16, 17, 18, 19, 20, 21, 22, 23][..]);
    assert_eq!((m.headroom(), m.tailroom()), (16, 256 - 16 - 8));
    // SAFETY: as above.
    let data = unsafe { m.data_mut() };
    data[0] = 99;
    assert_eq!(
        // SAFETY: as above.
        unsafe { m.data_ptr() },
        buffer.as_mut_ptr().wrapping_add(16)
    );
    assert_eq!(buffer[16], 99);
}

#[test]
fn a_dynamic_field_is_read_at_its_offset_whatever_its_alignment() {
    let mut buffer = [0_u8; 8];
    let mut m = packet(&mut buffer, 0, 0);
    m.dynfield1[1] = 0x0403_0201;
    m.dynfield1[2] = 0x0807_0605;
    let offset = core::mem::offset_of!(rte_mbuf, dynfield1) + 4;
    assert_eq!(
        // SAFETY: eight bytes of the header lie at the offset.
        unsafe { m.dynfield::<u64>(offset) },
        u64::from_le_bytes([1, 2, 3, 4, 5, 6, 7, 8])
    );
    assert_eq!(
        // SAFETY: two bytes lie one byte further on, at an odd address.
        unsafe { m.dynfield::<u16>(offset + 1) },
        u16::from_le_bytes([2, 3])
    );
}

#[test]
fn an_attached_buffer_replaces_the_packets_own() {
    let mut own = [0_u8; 64];
    let mut lent = [7_u8; 32];
    let mut shared = rte_mbuf_ext_shared_info {
        free_cb: None,
        fcb_opaque: core::ptr::null_mut(),
        refcnt: 1,
    };
    let mut m = packet(&mut own, 16, 8);
    let at: *mut c_void = lent.as_mut_ptr().cast();
    // SAFETY: the packet is this test's, and the buffer and `shared` outlive it.
    unsafe { m.attach_extbuf(at, 0x4000, 32, &raw mut shared) };
    assert_eq!((m.buf_addr, m.buf_iova, m.buf_len), (at, 0x4000, 32));
    assert_eq!(
        (m.data_off, m.data_len),
        (0, 0),
        "the caller sets the data's place and length"
    );
    assert_ne!(m.ol_flags & RTE_MBUF_F_EXTERNAL, 0);
    assert_eq!(m.shinfo, &raw mut shared);
    assert_eq!(m.tailroom(), 32);
}

#[test]
fn a_name_is_copied_with_its_zero_byte() {
    const FIELD: rte_mbuf_dynfield = rte_mbuf_dynfield::new(c"devlib.field", 8, 4);
    assert_eq!((FIELD.size, FIELD.align, FIELD.flags), (8, 4, 0));
    let name: Vec<u8> = FIELD.name.iter().map(|c| c.cast_unsigned()).collect();
    assert_eq!(&name[..13], b"devlib.field\0");
    assert!(name[13..].iter().all(|b| *b == 0));
    let flag = rte_mbuf_dynflag::new(c"f");
    assert_eq!(
        (flag.name[0].cast_unsigned(), flag.name[1], flag.flags),
        (b'f', 0, 0)
    );
}
