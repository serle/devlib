//! `links` needs a build script; this one does nothing else.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
}
