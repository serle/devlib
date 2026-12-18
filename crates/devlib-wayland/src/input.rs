//! The keyboard and the pointer: what a program asks for, and what its events hold.

use crate::types::SurfaceId;

/// Which input a connection asks for. The compositor is not bothered with the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Seat {
    /// None: no input event comes.
    #[default]
    None,
    /// The keyboard.
    Keyboard,
    /// The pointer.
    Pointer,
    /// Both.
    KeyboardAndPointer,
}

impl Seat {
    pub(crate) const fn keyboard(self) -> bool {
        matches!(self, Self::Keyboard | Self::KeyboardAndPointer)
    }

    pub(crate) const fn pointer(self) -> bool {
        matches!(self, Self::Pointer | Self::KeyboardAndPointer)
    }
}

/// A key by its place on the keyboard, as the kernel numbers them (`KEY_*` in
/// `linux/input-event-codes.h`).
///
/// It is a place, not a letter: what it types depends on the user's layout, which
/// [`Compositor::keymap`](crate::Compositor::keymap) has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyCode(pub u16);

impl KeyCode {
    /// Escape.
    pub const ESC: Self = Self(1);
    /// Backspace.
    pub const BACKSPACE: Self = Self(14);
    /// Tab.
    pub const TAB: Self = Self(15);
    /// Enter.
    pub const ENTER: Self = Self(28);
    /// The space bar.
    pub const SPACE: Self = Self(57);
    /// The arrow up.
    pub const UP: Self = Self(103);
    /// Page up.
    pub const PAGE_UP: Self = Self(104);
    /// The arrow to the left.
    pub const LEFT: Self = Self(105);
    /// The arrow to the right.
    pub const RIGHT: Self = Self(106);
    /// The arrow down.
    pub const DOWN: Self = Self(108);
    /// Page down.
    pub const PAGE_DOWN: Self = Self(109);

    /// Whether it changes what other keys do: such a key does not repeat.
    pub(crate) const fn modifies(self) -> bool {
        // Control, Shift and Alt on both sides, the three locks, the two logo keys, and Fn.
        matches!(
            self.0,
            29 | 42 | 54 | 56 | 58 | 69 | 70 | 97 | 100 | 125 | 126 | 464
        )
    }
}

/// Keys that were already down when a window got the keyboard: the first 16.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    codes: [KeyCode; 16],
    len: u8,
}

impl Keys {
    /// Reads the protocol's array of numbers.
    pub(crate) fn read(bytes: &[u8]) -> Self {
        let mut keys = Self::default();
        let words = bytes.as_chunks::<4>().0.iter();
        let codes = words.filter_map(|word| u16::try_from(u32::from_ne_bytes(*word)).ok());
        for (slot, code) in keys.codes.iter_mut().zip(codes) {
            *slot = KeyCode(code);
            keys.len += 1;
        }
        keys
    }

    /// The keys.
    #[must_use]
    pub fn as_slice(&self) -> &[KeyCode] {
        &self.codes[..usize::from(self.len)]
    }
}

/// Which modifiers hold, as the keyboard layout numbers them: a layout library takes the four
/// numbers as they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Those whose key is down.
    pub depressed: u32,
    /// Those that hold for the next key.
    pub latched: u32,
    /// Those that are locked.
    pub locked: u32,
    /// The active layout's number.
    pub layout: u32,
}

impl Modifiers {
    const fn holds(self, bit: u32) -> bool {
        (self.depressed | self.latched | self.locked) & 1 << bit != 0
    }

    /// Shift.
    #[must_use]
    pub const fn shift(self) -> bool {
        self.holds(0)
    }

    /// Caps Lock.
    #[must_use]
    pub const fn caps_lock(self) -> bool {
        self.holds(1)
    }

    /// Control.
    #[must_use]
    pub const fn control(self) -> bool {
        self.holds(2)
    }

    /// Alt, the left one on most layouts.
    #[must_use]
    pub const fn alt(self) -> bool {
        self.holds(3)
    }

    /// The key with a logo on it.
    #[must_use]
    pub const fn logo(self) -> bool {
        self.holds(6)
    }
}

/// A key went down or up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// The window that has the keyboard.
    pub surface: SurfaceId,
    /// Which key.
    pub code: KeyCode,
    /// Whether it is down; `true` for a repeat too.
    pub down: bool,
    /// Whether it was down already, and repeats because it is held.
    pub repeat: bool,
    /// The modifiers that held when it moved.
    pub modifiers: Modifiers,
}

/// A place in a window, from its upper left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// From the left.
    pub x: f32,
    /// From the top.
    pub y: f32,
}

/// A button of a mouse, as the kernel numbers them (`BTN_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Button(pub u16);

impl Button {
    /// The main one: the left, unless its user has swapped them.
    pub const LEFT: Self = Self(0x110);
    /// The other one.
    pub const RIGHT: Self = Self(0x111);
    /// The wheel, pressed.
    pub const MIDDLE: Self = Self(0x112);
}

/// A button going down: what [`Window::start_move`](crate::Window::start_move) and
/// [`Window::start_resize`](crate::Window::start_resize) want as proof that the user began the
/// drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub(crate) serial: u32,
}

/// What happened to one button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonChange {
    /// Which.
    pub button: Button,
    /// The press, where it went down; `None` where it went up.
    pub press: Option<Press>,
}

impl ButtonChange {
    /// Whether it went down.
    #[must_use]
    pub const fn is_down(self) -> bool {
        self.press.is_some()
    }
}

/// How far the wheel or a finger scrolled: to the right first, then down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    /// In the window's own units.
    pub distance: [f32; 2],
    /// In steps of a wheel, 120 for each; 0 where no wheel turned.
    pub steps120: [i32; 2],
    /// Whether the scrolling has ended: a finger was lifted.
    pub ended: [bool; 2],
    /// Whether a finger did it, so that the program may let it glide on.
    pub finger: bool,
}

/// What the pointer did, all at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// The window it is over, or was until now.
    pub surface: SurfaceId,
    /// Where it is, in the window's own units.
    pub at: Point,
    /// Whether it has just come over the window.
    pub entered: bool,
    /// Whether it has just left it. Every button is up then, as far as the window is told.
    pub exited: bool,
    /// How far it scrolled.
    pub scroll: Scroll,
    changes: [Option<ButtonChange>; 4],
}

impl Pointer {
    pub(crate) fn over(surface: SurfaceId, at: Point) -> Self {
        Self {
            surface,
            at,
            entered: false,
            exited: false,
            scroll: Scroll::default(),
            changes: [None; 4],
        }
    }

    /// The buttons that went down or up, in order.
    pub fn buttons(&self) -> impl Iterator<Item = ButtonChange> + use<> {
        self.changes.into_iter().flatten()
    }

    /// Adds a change; `false` where four are there already.
    pub(crate) fn change(&mut self, change: ButtonChange) -> bool {
        let free = self.changes.iter_mut().find(|slot| slot.is_none());
        free.map(|slot| *slot = Some(change)).is_some()
    }

    /// Whether it only moved.
    pub(crate) fn only_moved(&self) -> bool {
        *self == Self::over(self.surface, self.at)
    }
}

/// An edge or a corner of a window, to drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The top.
    Top = 1,
    /// The bottom.
    Bottom = 2,
    /// The left.
    Left = 4,
    /// The top left corner.
    TopLeft = 5,
    /// The bottom left corner.
    BottomLeft = 6,
    /// The right.
    Right = 8,
    /// The top right corner.
    TopRight = 9,
    /// The bottom right corner.
    BottomRight = 10,
}

/// The pointer's picture, by what it means: the compositor draws it as the user's theme has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cursor {
    /// The ordinary arrow.
    #[default]
    Default = 1,
    /// A menu belongs to what is under the pointer.
    ContextMenu = 2,
    /// Help is to be had.
    Help = 3,
    /// A link, or another thing to press.
    Pointer = 4,
    /// The program is busy, and still answers.
    Progress = 5,
    /// The program is busy; wait.
    Wait = 6,
    /// Cells of a table can be chosen.
    Cell = 7,
    /// A plain cross.
    Crosshair = 8,
    /// Text can be selected.
    Text = 9,
    /// Vertical text can be selected.
    VerticalText = 10,
    /// Dropping makes a shortcut.
    Alias = 11,
    /// Dropping makes a copy.
    Copy = 12,
    /// Dropping moves it.
    Move = 13,
    /// It cannot be dropped here.
    NoDrop = 14,
    /// What is asked is not done.
    NotAllowed = 15,
    /// It can be grabbed.
    Grab = 16,
    /// It is grabbed.
    Grabbing = 17,
    /// The right edge moves.
    EResize = 18,
    /// The top edge moves.
    NResize = 19,
    /// The top right corner moves.
    NeResize = 20,
    /// The top left corner moves.
    NwResize = 21,
    /// The bottom edge moves.
    SResize = 22,
    /// The bottom right corner moves.
    SeResize = 23,
    /// The bottom left corner moves.
    SwResize = 24,
    /// The left edge moves.
    WResize = 25,
    /// The left or right edge moves.
    EwResize = 26,
    /// The top or bottom edge moves.
    NsResize = 27,
    /// The top right or bottom left corner moves.
    NeswResize = 28,
    /// The top left or bottom right corner moves.
    NwseResize = 29,
    /// A column grows or shrinks.
    ColResize = 30,
    /// A row grows or shrinks.
    RowResize = 31,
    /// It scrolls every way.
    AllScroll = 32,
    /// It can be enlarged.
    ZoomIn = 33,
    /// It can be made smaller.
    ZoomOut = 34,
    /// Dropping asks what to do.
    DndAsk = 35,
    /// It moves or changes size every way.
    AllResize = 36,
}
