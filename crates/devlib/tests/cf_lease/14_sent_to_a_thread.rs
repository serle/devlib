use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn main() { let c: &'static Controller = Box::leak(Box::new(Controller::attach()));
    let pair = Pair::<u32, Inline<F8>, 8>::new(c, Leases::new(), 64);
    std::thread::spawn(move || drop(pair)); }
