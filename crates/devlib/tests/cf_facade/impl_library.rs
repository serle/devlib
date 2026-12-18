// A crate outside devlib cannot add a library by implementing `devlib::Library`: the only error
// is the sealed bound, which says where a library is added (docs/guide/05-add-a-driver.md).
struct Mine;

impl devlib::Library for Mine {}

fn main() {}
