use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn main() { let c = Controller::attach(); let s = Leases::<Vec<u8>, 8>::new();
    let mut h = |_: Vec<u8>, _: Status, _: &mut Within<Vec<u8>, 8>| {};
    let mut pair = Pair::new(&c, s, 64);
    let buffer = vec![0u8; 4096];
    let _ = pair.read(buffer, &mut h);
    println!("{}", buffer[0]); }    // the device has it
