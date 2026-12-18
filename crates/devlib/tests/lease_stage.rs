//! A layer above carries its device's delivery shape and chooses nothing. Three consumers:
//! the native shape, code generic over both shapes, and the adapter, asked for by name.

use std::cell::Cell;

use devlib::__private::fixtures::lease::{Blocks, Controller, Pair, Within};
use devlib::lease::{Completes, Inline, Leases, Polled, Status, Turns};

/// Written once for both shapes: `sink` hears every completion.
fn turn_until_idle<K, P: Turns<(), K>>(device: &mut P, sink: &mut K) -> i32 {
    let mut seen = 0;
    while device.outstanding() > 0 {
        // SAFETY: the mock asks nothing of its caller.
        seen += unsafe { device.turn(&(), sink) };
    }
    seen
}

/// Code that says which shape it needs, in its bound.
fn shape_name<P: Completes<Delivery = Polled>>(_: &P) -> &'static str {
    "polled"
}

type Never = fn(u32, Status, &mut Within<'_, u32, 8>);

#[test]
fn a_native_inline_consumer() {
    let ctrlr = Controller::attach();
    let sum = Cell::new(0);
    let mut on_done = |tag: u32, _: Status, _: &mut Within<'_, u32, 8>| sum.set(sum.get() + tag);
    // The stage's type is `Blocks<Pair<.., Inline<_>, ..>, Inline<_>>`: nobody chose it.
    let mut blocks = Blocks::new(Pair::new(&ctrlr, Leases::<u32, 8>::new(), 64));
    for tag in 1..=4 {
        blocks.write(tag, &mut on_done).unwrap();
    }
    assert_eq!(blocks.in_flight(), 4);
    assert_eq!(blocks.turn(&mut on_done), 4); // the handler ran inside this call
    assert_eq!((sum.get(), blocks.turns()), (10, 1));
}

#[test]
fn one_function_over_both_shapes() {
    let ctrlr = Controller::attach();

    let sum = Cell::new(0);
    let mut inline_sink =
        |tag: u32, _: Status, _: &mut Within<'_, u32, 8>| sum.set(sum.get() + tag);
    let mut pair = Pair::new(&ctrlr, Leases::<u32, 8>::new(), 64);
    for tag in 1..=4 {
        pair.read(tag, &mut inline_sink).unwrap();
    }
    assert_eq!(turn_until_idle(&mut pair, &mut inline_sink), 4);
    assert_eq!(sum.get(), 10);
    drop(pair);

    let sum = Cell::new(0);
    let mut polled_sink = |tag: u32, _: Status| sum.set(sum.get() + tag);
    let mut pair =
        Pair::<_, Inline<Never>, 8>::new(&ctrlr, Leases::<u32, 8>::new(), 64).into_polled();
    for tag in 1..=4 {
        pair.read(tag).unwrap();
    }
    assert_eq!(turn_until_idle(&mut pair, &mut polled_sink), 4);
    assert_eq!(sum.get(), 10);
}

#[test]
fn the_adapter_is_asked_for_and_the_type_says_so() {
    let ctrlr = Controller::attach();
    // `into_polled()` is written by the consumer; the result is a different type.
    let polled =
        Pair::<_, Inline<Never>, 8>::new(&ctrlr, Leases::<u32, 8>::new(), 64).into_polled();
    assert_eq!(shape_name(&polled), "polled");
    let mut blocks = Blocks::new(polled);
    for tag in 1..=4 {
        blocks.write(tag).unwrap(); // no handler: this is the polled stage
    }
    assert_eq!(blocks.turn(), 4); // the device was polled; no consumer code ran
    let mut sum = 0;
    while let Some((tag, _)) = blocks.next() {
        sum += tag; // the consumer's drain, when it chooses
    }
    assert_eq!(sum, 10);
}
