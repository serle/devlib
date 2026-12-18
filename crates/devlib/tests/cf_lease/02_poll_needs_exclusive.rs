use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let mut h = |_: u32, _: Status, _: &mut W8| {};
    let mut pair = Pair::new(&c, s, 64);
    let seen = &pair;           // a callback's way to the pair
    pair.poll(0, &mut h);       // refused: only `&mut self` makes this an error
    let _ = seen.outstanding(); }
