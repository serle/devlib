use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let mut h1 = |_: u32, _: Status, _: &mut W8| {};
    let mut h2 = |_: u32, _: Status, _: &mut W8| {};
    let mut pair = Pair::new(&c, s, 64);
    let _ = pair.read(1, &mut h1);
    pair.poll(0, &mut h2); }      // the callback the library holds was compiled for h1
