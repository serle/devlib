use devlib::lease::*;

// An owner's dispatch point written with `&self`: the door itself asks for the exclusive
// borrow, so the owner cannot forward to it and stay reachable while callbacks run.
fn poll<D: Delivers<u32, Status, 8>>(door: &Door<u32, 8>, handler: &mut D::Handler) {
    door.dispatch::<D, _>(handler, |_| ());
}

fn main() {}
