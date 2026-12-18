//! `Version`: the version of a library, one of the shapes its declaration reads.

use core::cmp::Ordering;
use core::fmt;

/// A library's version, or the version a requirement row requires.
///
/// One variant per shape, behind the constructors: a number (CUDA), a symbol version node
/// (libibverbs, libxdp), or a dotted release of up to four parts (DPDK, Onload's `8.0.1.39`).
/// Versions of one shape compare; two shapes are unordered (`partial_cmp` is `None`). Two nodes
/// compare numerically per component within one prefix (`IBVERBS_1.12` is above `IBVERBS_1.9`);
/// two prefixes are unordered, and a `PRIVATE` node is never ordered. A release keeps its parts'
/// zero padding for display (`26.27.0090`) and compares by value, a missing part as zero. The
/// constructors are `const fn`, because rows are statics.
#[derive(Clone, Copy, Debug)]
pub struct Version(Shape);

#[derive(Clone, Copy, Debug)]
enum Shape {
    Number(u32),
    Node(&'static str),
    Release(Release),
    /// `ef_vi`'s driver-interface hash, an md5 by value: compared for equality only.
    Digest([u8; 16]),
    /// A version function absent from the bound object, or one that read nothing: below the row
    /// that requires it, exact version unknown.
    Unknown,
}

/// Up to four dotted parts, each with the digit count it was written with.
#[derive(Clone, Copy, Debug)]
struct Release {
    parts: [u32; 4],
    widths: [u8; 4],
    len: u8,
}

impl Version {
    /// A version that is one integer (CUDA's `1000·major + 10·minor`, `12020`).
    #[must_use]
    pub const fn number(n: u32) -> Self {
        Self(Shape::Number(n))
    }

    /// A symbol version node (`IBVERBS_1.12`, `LIBXDP_1.2.0`).
    #[must_use]
    pub const fn node(name: &'static str) -> Self {
        Self(Shape::Node(name))
    }

    /// A dotted release of one to four parts, as the vendor writes it (`"25.11.0"`,
    /// `"8.0.1.39"`, `"26.27.0090"`).
    ///
    /// # Panics
    ///
    /// When `text` is not one to four dot-separated decimal parts; in a row, a build error.
    #[must_use]
    pub const fn release(text: &str) -> Self {
        match parse_release(text.as_bytes()) {
            Some(r) => Self(Shape::Release(r)),
            None => panic!("a release is one to four dot-separated decimal parts"),
        }
    }

    /// A release read at run time: `None` when `text` is not one to four dotted decimal parts.
    pub(crate) const fn parse_release(text: &str) -> Option<Self> {
        match parse_release(text.as_bytes()) {
            Some(r) => Some(Self(Shape::Release(r))),
            None => None,
        }
    }

    /// A release from its parts, each printed unpadded: what a library's own reader makes of
    /// the numbers its version function gave (a major, a minor and a patch). `None` for no
    /// part, and for more than four.
    #[must_use]
    pub fn from_parts(parts: &[u32]) -> Option<Self> {
        if parts.is_empty() || parts.len() > 4 {
            return None;
        }
        let mut r = Release {
            parts: [0; 4],
            widths: [0; 4],
            len: u8::try_from(parts.len()).ok()?,
        };
        for (i, &p) in parts.iter().enumerate() {
            r.parts[i] = p;
            r.widths[i] = 1;
        }
        Some(Self(Shape::Release(r)))
    }

    /// The release `major.minor`, the line a `Comparison::Line` binds.
    pub(crate) const fn line_of(major: u32, minor: u32) -> Self {
        Self(Shape::Release(Release {
            parts: [major, minor, 0, 0],
            widths: [1, 1, 0, 0],
            len: 2,
        }))
    }

    /// An interface digest, sixteen bytes by value (`ef_vi`'s driver-interface md5): printed
    /// as 32 hex digits, and compared for equality only.
    #[must_use]
    pub const fn digest(bytes: [u8; 16]) -> Self {
        Self(Shape::Digest(bytes))
    }

    /// The found version of an absent version function, or of one that read nothing.
    pub(crate) const fn unknown() -> Self {
        Self(Shape::Unknown)
    }

    /// Whether this is the unread version.
    pub(crate) const fn is_unknown(self) -> bool {
        matches!(self.0, Shape::Unknown)
    }

    /// Whether this is a node that orders: a prefix, then dotted digits after its last `_`, and
    /// not `PRIVATE`.
    pub(crate) const fn orderable_node(self) -> bool {
        match self.0 {
            Shape::Node(n) => node_cmp(n, n).is_some(),
            _ => false,
        }
    }

    /// Whether `self` and `other` have the same shape (and, for nodes, the same prefix).
    pub(crate) const fn same_shape(self, other: Self) -> bool {
        match (self.0, other.0) {
            (Shape::Number(_), Shape::Number(_))
            | (Shape::Release(_), Shape::Release(_))
            | (Shape::Digest(_), Shape::Digest(_)) => true,
            (Shape::Node(a), Shape::Node(b)) => bytes_eq(a, b) || node_cmp(a, b).is_some(),
            _ => false,
        }
    }

    /// `partial_cmp`, usable in a constant.
    pub(crate) const fn cmp_const(self, other: Self) -> Option<Ordering> {
        match (self.0, other.0) {
            (Shape::Number(a), Shape::Number(b)) => Some(cmp_u64(a as u64, b as u64)),
            (Shape::Release(a), Shape::Release(b)) => {
                let mut i = 0;
                while i < 4 {
                    match cmp_u64(a.parts[i] as u64, b.parts[i] as u64) {
                        Ordering::Equal => i += 1,
                        other => return Some(other),
                    }
                }
                Some(Ordering::Equal)
            }
            // One node equals itself, whatever its name (so `Eq` holds); two orderable nodes of
            // one prefix compare by number.
            (Shape::Node(a), Shape::Node(b)) if bytes_eq(a, b) => Some(Ordering::Equal),
            (Shape::Node(a), Shape::Node(b)) => node_cmp(a, b),
            (Shape::Digest(a), Shape::Digest(b)) => {
                let mut i = 0;
                while i < 16 {
                    if a[i] != b[i] {
                        return None;
                    }
                    i += 1;
                }
                Some(Ordering::Equal)
            }
            // The unread version equals itself (so `Eq` holds) and is unordered against the rest.
            (Shape::Unknown, Shape::Unknown) => Some(Ordering::Equal),
            _ => None,
        }
    }

    /// Whether `self` is at or above `floor`, both of one shape: `false` when they are unordered,
    /// and always `false` for the unread version.
    pub(crate) const fn meets(self, floor: Self) -> bool {
        !self.is_unknown()
            && matches!(
                self.cmp_const(floor),
                Some(Ordering::Greater | Ordering::Equal)
            )
    }

    /// Whether `self`, a table's floor, covers an entry at `node`: as a node at or above it,
    /// or, where the library declares that its nodes are named by release (`by_release`:
    /// `LIBBPF_0.8.0`), as a release at or above the one the node's name ends in. `false`
    /// when the two are unordered. The second reading is the library's to ask for: most
    /// libraries number their nodes apart from their releases (`GLIBC_2.34`, `IBVERBS_1.13`).
    pub(crate) const fn covers_node(self, node: &'static str, by_release: bool) -> bool {
        if self.meets(Self::node(node)) {
            return true;
        }
        if !by_release {
            return false;
        }
        let bytes = node.as_bytes();
        let mut start = bytes.len();
        while start > 0 && bytes[start - 1] != b'_' {
            start -= 1;
        }
        // No underscore: the name carries no release.
        if start == 0 || !matches!(self.0, Shape::Release(_)) {
            return false;
        }
        let (_, tail) = bytes.split_at(start);
        match parse_release(tail) {
            Some(r) => self.meets(Self(Shape::Release(r))),
            None => false,
        }
    }

    /// The node's name, for a node.
    pub(crate) const fn as_node(self) -> Option<&'static str> {
        match self.0 {
            Shape::Node(n) => Some(n),
            _ => None,
        }
    }

    /// The integer, for a number: what a getter that takes a version is asked at.
    #[must_use]
    pub const fn as_number(self) -> Option<u32> {
        match self.0 {
            Shape::Number(n) => Some(n),
            _ => None,
        }
    }

    /// The number of dotted parts of a release, as written.
    pub(crate) const fn release_parts(self) -> Option<u8> {
        match self.0 {
            Shape::Release(r) => Some(r.len),
            _ => None,
        }
    }

    /// The (major, minor) of a release.
    pub(crate) const fn line(self) -> Option<(u32, u32)> {
        match self.0 {
            Shape::Release(r) => Some((r.parts[0], r.parts[1])),
            _ => None,
        }
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp_const(*other) == Some(Ordering::Equal)
    }
}

impl Eq for Version {}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.cmp_const(*other)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Shape::Number(n) => write!(f, "{n}"),
            Shape::Node(n) => f.write_str(n),
            Shape::Release(r) => {
                for i in 0..usize::from(r.len) {
                    if i > 0 {
                        f.write_str(".")?;
                    }
                    let width = usize::from(r.widths[i]);
                    write!(f, "{:0width$}", r.parts[i])?;
                }
                Ok(())
            }
            Shape::Digest(d) => d.iter().try_for_each(|b| write!(f, "{b:02x}")),
            Shape::Unknown => f.write_str("unknown"),
        }
    }
}

/// One to four dot-separated decimal parts, each at most nine digits.
const fn parse_release(s: &[u8]) -> Option<Release> {
    let mut r = Release {
        parts: [0; 4],
        widths: [0; 4],
        len: 1,
    };
    let mut i = 0;
    let mut part = 0;
    while i < s.len() {
        let c = s[i];
        if c == b'.' {
            if r.widths[part] == 0 || part == 3 {
                return None;
            }
            part += 1;
            r.len += 1;
        } else if c.is_ascii_digit() && r.widths[part] < 9 {
            r.parts[part] = r.parts[part] * 10 + (c - b'0') as u32;
            r.widths[part] += 1;
        } else {
            return None;
        }
        i += 1;
    }
    if r.widths[part] == 0 {
        return None;
    }
    Some(r)
}

const fn bytes_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const fn cmp_u64(a: u64, b: u64) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a > b {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// Where a node's numbers start: after its last `_`. `None` for a name with no `_`.
const fn split(node: &[u8]) -> Option<usize> {
    let mut i = node.len();
    while i > 0 {
        i -= 1;
        if node[i] == b'_' {
            return Some(i);
        }
    }
    None
}

/// Whether `node[at..]` contains `needle`.
const fn contains(node: &[u8], needle: &[u8]) -> bool {
    let mut i = 0;
    while i + needle.len() <= node.len() {
        let mut j = 0;
        while j < needle.len() && node[i + j] == needle[j] {
            j += 1;
        }
        if j == needle.len() {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether `s` is one or more dot-separated runs of one to nine digits.
const fn dotted_digits(s: &[u8], from: usize) -> bool {
    let mut i = from;
    let mut run = 0;
    if i >= s.len() {
        return false;
    }
    while i < s.len() {
        if s[i] == b'.' {
            if run == 0 {
                return false;
            }
            run = 0;
        } else if s[i].is_ascii_digit() && run < 9 {
            run += 1;
        } else {
            return false;
        }
        i += 1;
    }
    run > 0
}

/// Two nodes in one prefix compare by numeric component; two prefixes, a `PRIVATE` node, and a
/// node whose suffix is not dotted digits are unordered.
const fn node_cmp(a: &str, b: &str) -> Option<Ordering> {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (Some(sa), Some(sb)) = (split(a), split(b)) else {
        return None;
    };
    if sa != sb || contains(a, b"PRIVATE") || contains(b, b"PRIVATE") {
        return None;
    }
    if !dotted_digits(a, sa + 1) || !dotted_digits(b, sb + 1) {
        return None;
    }
    let mut i = 0;
    while i < sa {
        if a[i] != b[i] {
            return None;
        }
        i += 1;
    }
    let (mut i, mut j) = (sa + 1, sb + 1);
    while i < a.len() || j < b.len() {
        let (mut x, mut y) = (0u64, 0u64);
        while i < a.len() && a[i] != b'.' {
            x = x * 10 + (a[i] - b'0') as u64;
            i += 1;
        }
        while j < b.len() && b[j] != b'.' {
            y = y * 10 + (b[j] - b'0') as u64;
            j += 1;
        }
        match cmp_u64(x, y) {
            Ordering::Equal => {}
            other => return Some(other),
        }
        i += 1;
        j += 1;
    }
    Some(Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::Version;

    #[test]
    fn a_release_floor_covers_a_node_named_for_an_older_release() {
        let floor = Version::release("1.0");
        assert!(floor.covers_node("LIBBPF_0.8.0", true));
        assert!(floor.covers_node("LIBBPF_1.0.0", true));
        assert!(!floor.covers_node("LIBBPF_1.5.0", true), "a newer node");
        assert!(
            !floor.covers_node("NOUNDERSCORE", true),
            "no release in the name"
        );
        assert!(
            !floor.covers_node("LIBBPF_1.x", true),
            "no release in the name"
        );
        // The reading is the library's to ask for: without it a name is only a node.
        assert!(!floor.covers_node("LIBBPF_0.8.0", false));
        assert!(!Version::release("26.1").covers_node("GLIBC_2.34", false));
        // A node floor is compared as a node, and never as a release.
        assert!(Version::node("IBVERBS_1.12").covers_node("IBVERBS_1.9", false));
        assert!(!Version::node("IBVERBS_1.1").covers_node("IBVERBS_1.9", false));
        assert!(!Version::node("IBVERBS_1.12").covers_node("LIBBPF_0.8.0", false));
        assert!(!Version::number(12020).covers_node("LIBBPF_0.8.0", false));
    }

    #[test]
    fn nodes_compare_numerically_within_one_prefix() {
        assert!(Version::node("IBVERBS_1.12") > Version::node("IBVERBS_1.9"));
        assert!(Version::node("LIBXDP_1.2.0") > Version::node("LIBXDP_1.0.0"));
        assert!(Version::node("LIBXDP_1.2") == Version::node("LIBXDP_1.2.0"));
        assert_eq!(
            Version::node("IBVERBS_1.1").partial_cmp(&Version::node("LIBXDP_1.2.0")),
            None
        );
        assert_eq!(
            Version::number(12020).partial_cmp(&Version::release("12.2.0")),
            None
        );
    }

    #[test]
    fn private_and_malformed_nodes_are_never_ordered() {
        let private = Version::node("IBVERBS_PRIVATE_59");
        assert_eq!(private, private, "Eq is reflexive");
        assert!(!private.orderable_node());
        assert_eq!(
            private.partial_cmp(&Version::node("IBVERBS_PRIVATE_60")),
            None
        );
        assert_eq!(private.partial_cmp(&Version::node("IBVERBS_1.1")), None);
        assert!(!private.same_shape(Version::node("IBVERBS_1.1")));
        let odd = Version::node("IBVERBS_1.x");
        assert_eq!(odd.partial_cmp(&Version::node("IBVERBS_1.1")), None);
        let bare = Version::node("NOUNDERSCORE");
        assert_eq!(bare, bare, "Eq is reflexive for a node without `_`");
        assert!(!bare.orderable_node());
        assert_eq!(bare.partial_cmp(&Version::node("NOUNDERSCOR")), None);
        assert!(Version::node("IBVERBS_1.12").orderable_node());
        assert_eq!(
            Version::node("A_1..2").partial_cmp(&Version::node("A_1.2")),
            None
        );
    }

    #[test]
    fn releases_keep_their_padding_and_compare_by_value() {
        assert_eq!(Version::release("26.27.0090").to_string(), "26.27.0090");
        assert_eq!(Version::release("8.0.1.39").to_string(), "8.0.1.39");
        assert!(Version::release("8.0.1.39") > Version::release("8.0.1"));
        assert_eq!(Version::release("25.11"), Version::release("25.11.0"));
        assert!(Version::release("26.38.1002") > Version::release("26.27.0090"));
        assert_eq!(Version::release("0090"), Version::release("90"));
        assert_eq!(Version::parse_release("1.2.3.4.5"), None);
        assert_eq!(Version::parse_release("1..2"), None);
        assert_eq!(Version::parse_release(""), None);
        assert_eq!(Version::parse_release("1.2."), None);
        assert_eq!(Version::parse_release("1234567890"), None);
        assert_eq!(
            Version::from_parts(&[2, 11, 0])
                .map(|v| v.to_string())
                .as_deref(),
            Some("2.11.0")
        );
        assert_eq!(Version::from_parts(&[]), None);
        assert_eq!(Version::line_of(3, 6), Version::release("3.6"));
    }

    #[test]
    fn the_unread_version_meets_nothing() {
        let unknown = Version::unknown();
        assert_eq!(unknown.to_string(), "unknown");
        assert_eq!(unknown.partial_cmp(&Version::release("2.16")), None);
        assert_eq!(unknown, Version::unknown());
        assert!(!unknown.meets(Version::number(0)));
        assert!(!unknown.meets(unknown));
        assert!(Version::number(12020).meets(Version::number(12020)));
        assert!(!Version::number(12010).meets(Version::number(12020)));
        assert!(!Version::number(12020).meets(Version::release("1")));
    }

    #[test]
    fn digests_compare_for_equality_only() {
        let a = Version::digest([0xab; 16]);
        assert_eq!(a.to_string(), "abababababababababababababababab");
        assert_eq!(a, Version::digest([0xab; 16]));
        assert_eq!(a.partial_cmp(&Version::digest([0xac; 16])), None);
    }
}
