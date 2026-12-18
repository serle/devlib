use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let mut kept: Option<&mut W8> = None;
    let mut h = |_: u32, _: Status, w: &mut W8| { kept = Some(w); };
    let mut pair = Pair::new(&c, s, 64);
    pair.poll(0, &mut h); }
