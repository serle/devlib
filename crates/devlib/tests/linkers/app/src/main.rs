//! Prints the union for FxUnion and what binding it gives: one line per row, sorted, then the
//! bind's outcome and alpha's table's.

use devlib::__private::fixtures::FxUnion;
use worldports_host::Host;

fn main() {
    let alpha = alpha::resolve(&Host);
    #[cfg(feature = "beta")]
    println!("beta other {}", beta::other());
    let mut rows: Vec<String> = devlib::__private::union::<FxUnion>()
        .iter()
        .map(|r| format!("row {} {} {}", r.consumer, r.capability, r.required))
        .collect();
    rows.sort();
    for row in rows {
        println!("{row}");
    }
    match FxUnion::open(&Host) {
        Ok(b) => println!("open ok, floor {}", b.floor().map_or("none", |r| r.consumer)),
        Err(e) => println!("open {e}"),
    }
    match alpha {
        Ok(n) => println!("alpha ok {n}"),
        Err(e) => println!("alpha {e}"),
    }
}
