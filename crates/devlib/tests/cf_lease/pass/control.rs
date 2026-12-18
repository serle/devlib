use devlib::__private::fixtures::lease::*;
use devlib::lease::*;
type W8<'a> = Within<'a, u32, 8>;
// The control: the right use, built by the same command. It must compile.
fn main() { let c = Controller::attach(); let s = Leases::<u32, 8>::new();
    let mut h = |_: u32, _: Status, w: &mut W8| { let _ = w.outstanding(); };
    let mut pair = Pair::new(&c, s, 64);
    let _ = pair.read(7, &mut h);
    pair.poll(0, &mut h);
    drop(pair); c.detach(); }
