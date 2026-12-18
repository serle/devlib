// devlib exports no raw lookup: a symbol is reached through a table only.
fn main() {
    let f = devlib::dlsym(c"cuMemCreate");
}
