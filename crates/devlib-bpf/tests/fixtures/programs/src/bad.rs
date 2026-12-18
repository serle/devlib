//! A program the verifier refuses: it reads the packet without checking its end.
#![no_std]
#![no_main]
#![allow(non_camel_case_types)]

#[repr(C)]
pub struct xdp_md {
    data: u32,
    data_end: u32,
}

// What the program tells the kernel of its licence: this source is under the MIT licence
// (or Apache-2.0), which the kernel counts as compatible with its own under this name.
#[unsafe(link_section = "license")]
#[unsafe(no_mangle)]
pub static _license: [u8; 13] = *b"Dual MIT/GPL\0";

#[unsafe(link_section = "xdp")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bad(ctx: *mut xdp_md) -> u32 {
    // SAFETY: none: this is the fault the verifier must catch (no comparison with `data_end`).
    let byte = unsafe { ((*ctx).data as usize as *const u8).add(100).read() };
    if byte != 0 { 2 } else { 1 }
}

#[panic_handler]
// The argument is named: the kernel refuses BTF with an unnamed function argument.
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}
