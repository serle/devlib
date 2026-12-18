use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn drain<P: Yields<()>>(p: &mut P) { while p.next().is_some() {} }
fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let mut pair = Pair::<u32, Inline<F8>, 8>::new(&c, s, 64);
    drain(&mut pair); }
