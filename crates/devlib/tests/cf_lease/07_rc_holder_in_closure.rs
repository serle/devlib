use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
#[allow(unused)] type W8<'a> = Within<'a, u32, 8>;
#[allow(unused)] type F8 = fn(u32, Status, &mut W8);

fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let holder = std::rc::Rc::new(std::cell::RefCell::new(None));
    let inside = holder.clone();
    let mut h = move |_: u32, _: Status, _: &mut W8| { drop(inside.borrow_mut().take()); };
    *holder.borrow_mut() = Some(Pair::new(&c, s, 64));
    holder.borrow_mut().as_mut().unwrap().poll(0, &mut h); }
