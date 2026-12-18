use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let pair = std::cell::RefCell::new(None);
    let mut h = |_: u32, _: Status, _: &mut W8| { pair.borrow_mut().take(); };
    *pair.borrow_mut() = Some(Pair::new(&c, s, 64));
    pair.borrow_mut().as_mut().unwrap().poll(0, &mut h); }
