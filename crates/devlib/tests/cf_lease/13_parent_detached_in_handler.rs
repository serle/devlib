use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);
fn main() { let mut c = Some(Controller::attach()); let s = Leases::<u32, 8>::new();
    let mut pair = Pair::new(c.as_ref().unwrap(), s, 64);
    let mut h = |_: u32, _: Status, _: &mut W8| { if let Some(c) = c.take() { c.detach() } };
    pair.poll(0, &mut h); }
