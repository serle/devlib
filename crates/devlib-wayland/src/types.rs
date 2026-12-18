//! What a program says and reads: sizes, formats, the specs of a window and an image, and the
//! numbers a window, an image and a frame go by.

/// A width and a height: of a window in its own units, of an image in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size {
    /// Across.
    pub width: u32,
    /// Down.
    pub height: u32,
}

impl Size {
    /// `width` by `height`.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// Both as the protocol's `int`s; `None` for a side of zero or past `i32::MAX`.
    pub(crate) fn signed(self) -> Option<(i32, i32)> {
        let side = |n: u32| i32::try_from(n).ok().filter(|n| *n > 0);
        Some((side(self.width)?, side(self.height)?))
    }

    /// Whether it fits inside `other`, side by side.
    pub(crate) const fn fits(self, other: Self) -> bool {
        self.width <= other.width && self.height <= other.height
    }
}

/// A part of an image, in its pixels, from its upper left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rect {
    /// From the left.
    pub x: u32,
    /// From the top.
    pub y: u32,
    /// Across.
    pub width: u32,
    /// Down.
    pub height: u32,
}

impl Rect {
    /// Whether it is a part of an image of `size`, and not an empty one.
    pub(crate) fn is_in(self, size: Size) -> bool {
        let side = |at: u32, length: u32, of: u32| {
            length > 0 && at.checked_add(length).is_some_and(|end| end <= of)
        };
        side(self.x, self.width, size.width) && side(self.y, self.height, size.height)
    }
}

/// What to show of a picture, and what is new in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameSpec<'a> {
    /// The part of the image to show; `None` for all of it. It fills the window.
    pub part: Option<Rect>,
    /// The parts of the image that differ from the window's last picture; `None` for all of it.
    /// More than 64 are taken for all.
    pub changed: Option<&'a [Rect]>,
    /// Whether to be told when a picture after this one would be seen.
    pub ask_draw: bool,
}

/// A pixel format as DRM numbers them: four characters (`drm_fourcc.h`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fourcc(pub u32);

impl Fourcc {
    /// 8 bits each of blue, green, red and alpha, from the lowest byte up; the colours already
    /// multiplied by alpha.
    pub const ARGB8888: Self = Self(u32::from_le_bytes(*b"AR24"));
    /// The same with the fourth byte ignored: no part of the image is seen through.
    pub const XRGB8888: Self = Self(u32::from_le_bytes(*b"XR24"));
    /// 8 bits each of red, green, blue and alpha, from the lowest byte up.
    pub const ABGR8888: Self = Self(u32::from_le_bytes(*b"AB24"));
    /// The same with the fourth byte ignored.
    pub const XBGR8888: Self = Self(u32::from_le_bytes(*b"XB24"));
}

impl core::fmt::Debug for Fourcc {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for byte in self.0.to_le_bytes() {
            write!(f, "{}", byte.escape_ascii())?;
        }
        Ok(())
    }
}

impl core::fmt::Display for Fourcc {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}

/// How an image's pixels are laid out in memory, as DRM numbers them: row by row, or in the
/// tiles of one maker's GPUs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Modifier(pub u64);

impl Modifier {
    /// Row by row.
    pub const LINEAR: Self = Self(0);
}

impl core::fmt::Debug for Modifier {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

/// Where one plane of an image begins in its memory, and how far apart its rows are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    /// The plane's first byte.
    pub offset: u32,
    /// Bytes from one row to the next.
    pub pitch: u32,
}

/// What an image in a dma-buf is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageSpec {
    /// Its size in pixels.
    pub size: Size,
    /// Its pixel format.
    pub format: Fourcc,
    /// Its layout.
    pub modifier: Modifier,
    /// Its planes, the first ones filled. All are in the one dma-buf.
    pub planes: [Option<Plane>; 4],
}

/// Which sizes a window may be given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Limits {
    /// Any.
    #[default]
    Free,
    /// Only the size it has, unless it is maximised.
    Fixed,
    /// From the first to the second.
    Between(Size, Size),
}

/// Who draws a window's title bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bar {
    /// The compositor.
    #[default]
    Theirs,
    /// The program, or nobody.
    Yours,
}

/// What a window may be asked to become.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A window among others.
    Normal,
    /// All of the desktop.
    Maximised,
    /// All of the monitor.
    Fullscreen,
    /// Out of sight, until its user brings it back.
    Minimised,
}

/// What a window is opened as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowSpec {
    /// The program's name, by which a desktop finds its icon.
    pub app: String,
    /// The title. The protocol carries the first 1,024 bytes of it, up to a NUL.
    pub title: String,
    /// The size it would like, in the window's own units.
    pub size: Size,
    /// The sizes it may be given.
    pub limits: Limits,
    /// Who it would have draw its title bar; the compositor decides.
    pub bar: Bar,
}

impl WindowSpec {
    /// A window of any size, to begin with `size`, whose title bar the compositor draws.
    #[must_use]
    pub fn new(app: impl Into<String>, title: impl Into<String>, size: Size) -> Self {
        Self {
            app: app.into(),
            title: title.into(),
            size,
            limits: Limits::Free,
            bar: Bar::Theirs,
        }
    }

    /// The same, of those sizes.
    #[must_use]
    pub fn limits(self, limits: Limits) -> Self {
        Self { limits, ..self }
    }

    /// The same, with its title bar drawn by `bar`.
    #[must_use]
    pub fn bar(self, bar: Bar) -> Self {
        Self { bar, ..self }
    }
}

/// What the compositor says a window is now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the states are independent of each other"
)]
pub struct States {
    /// It fills the desktop, and must have the size it was given.
    pub maximised: bool,
    /// It fills the monitor, and must be no larger than the size it was given.
    pub fullscreen: bool,
    /// Its user is dragging an edge; it must be no larger than the size it was given.
    pub resizing: bool,
    /// It has its user's attention: its title bar is drawn so.
    pub active: bool,
    /// Whether an edge of it touches another window or the monitor's edge, so that it wants square
    /// corners and no shadow there. It says nothing of who chooses its size: a compositor that
    /// rounds every window's corners itself calls all of them tiled.
    pub tiled: bool,
    /// Nothing of it can be seen, so a new picture would be wasted.
    pub suspended: bool,
}

impl States {
    /// Whether the compositor says the window's size, and the program may not.
    pub(crate) const fn rule_size(self) -> bool {
        self.maximised || self.fullscreen || self.resizing
    }
}

/// A window, by a number that is never used again on its connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(pub(crate) u32);

/// An image, by a number that is never used again on its connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageId(pub(crate) u32);

/// One showing of a picture: its place in its window's count, from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameId(pub(crate) u64);

impl FrameId {
    /// The count.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}
