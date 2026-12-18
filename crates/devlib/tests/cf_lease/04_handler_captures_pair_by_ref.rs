use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);
fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let mut slot: Option<Pair<u32, Inline<F8>, 8>> = None;
    let mut h: F8 = |_, _, _| {};
    let mut drops_it = || { slot = None; };          // what a callback would do
    slot = Some(Pair::new(&c, s, 64));
    slot.as_mut().unwrap().poll(0, &mut h);
    drops_it(); }
