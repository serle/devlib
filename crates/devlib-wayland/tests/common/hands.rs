//! The peer's seat: its keyboard and its pointer, moved by the tests.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test binary uses a part of the seat"
)]

use devlib_wayland::wire::{
    self, Fixed, Kind, ObjectId, Wire, wl_keyboard, wl_pointer, wl_seat, wp_cursor_shape_device_v1,
    wp_cursor_shape_manager_v1, xdg_toplevel,
};

use super::peer::Peer;

/// The number of the seat's global.
pub const SEAT: u32 = 9;
/// The keyboard's layout, as its file holds it.
pub const LAYOUT: &[u8] = b"xkb_keymap { };\0";
/// How many times a second a held key repeats, and after how many milliseconds.
pub const REPEAT: (i32, i32) = (25, 600);

/// What the seat has, and what it was told.
pub struct Hands<F> {
    /// A set of `wl_seat::capability`.
    pub has: u32,
    /// Makes the layout's file; none is sent without.
    pub layout: Option<Box<dyn FnMut() -> F + Send>>,
    /// Each cursor that was set: the serial and the shape.
    pub cursors: Vec<(u32, u32)>,
    /// Each drag that was asked for: the serial and the edges, 0 for the whole window.
    pub drags: Vec<(u32, u32)>,
}

impl<F> Default for Hands<F> {
    fn default() -> Self {
        Self {
            has: wl_seat::capability::POINTER | wl_seat::capability::KEYBOARD,
            layout: None,
            cursors: Vec::new(),
            drags: Vec::new(),
        }
    }
}

pub fn fixed((x, y): (f32, f32)) -> (Fixed, Fixed) {
    #[expect(clippy::cast_possible_truncation, reason = "a few hundred")]
    let fixed = |side: f32| Fixed((side * 256.0) as i32);
    (fixed(x), fixed(y))
}

impl<F> Peer<F> {
    /// Says what the seat has.
    pub fn seat_has(&mut self, seat: u32) {
        let capabilities = self.hands.has;
        self.tell(seat, &wl_seat::Event::capabilities { capabilities });
    }

    pub(super) fn drag(&mut self, request: &xdg_toplevel::Request) {
        let drag = match *request {
            xdg_toplevel::Request::r#move { serial, .. } => (serial, 0),
            xdg_toplevel::Request::resize { serial, edges, .. } => (serial, edges),
            _ => return,
        };
        self.hands.drags.push(drag);
    }

    pub(super) fn hand(&mut self, kind: Kind, op: u16, body: &[u8]) {
        match kind {
            Kind::wl_seat => match Wire::read(op, body).expect("a request") {
                wl_seat::Request::get_keyboard { id } => {
                    let id = self.make(id, Kind::wl_keyboard);
                    let (rate, delay) = REPEAT;
                    self.tell(id, &wl_keyboard::Event::repeat_info { rate, delay });
                    self.send_layout(id);
                }
                wl_seat::Request::get_pointer { id } => {
                    self.make(id, Kind::wl_pointer);
                }
                wl_seat::Request::release {} => {}
            },
            Kind::wp_cursor_shape_manager_v1 => {
                if let wp_cursor_shape_manager_v1::Request::get_pointer {
                    cursor_shape_device,
                    ..
                } = Wire::read(op, body).expect("a request")
                {
                    self.make(cursor_shape_device, Kind::wp_cursor_shape_device_v1);
                }
            }
            Kind::wp_cursor_shape_device_v1 => {
                if let wp_cursor_shape_device_v1::Request::set_shape { serial, shape } =
                    Wire::read(op, body).expect("a request")
                {
                    self.hands.cursors.push((serial, shape));
                }
            }
            _ => {}
        }
    }

    /// Sends the layout's file, if there is one.
    pub fn send_layout(&mut self, keyboard: u32) {
        let Some(layout) = &mut self.hands.layout else {
            return;
        };
        self.out_fds.push_back((self.out.len(), layout()));
        let event = wl_keyboard::Event::keymap {
            format: wl_keyboard::keymap_format::XKB_V1,
            fd: wire::Fd,
            size: u32::try_from(LAYOUT.len()).expect("short"),
        };
        self.tell(keyboard, &event);
    }

    /// Says what the keyboard did.
    pub fn keyboard(&mut self, event: &wl_keyboard::Event) {
        self.tell(self.object(Kind::wl_keyboard), event);
    }

    /// Gives a window the keyboard, with these keys down.
    pub fn focus(&mut self, surface: u32, keys: &[u32]) {
        self.keyboard(&wl_keyboard::Event::enter {
            serial: 1,
            surface: ObjectId::new(surface).expect("a surface"),
            keys: keys.iter().flat_map(|key| key.to_ne_bytes()).collect(),
        });
    }

    pub fn key(&mut self, key: u32, down: bool) {
        self.keyboard(&wl_keyboard::Event::key {
            serial: 2,
            time: 0,
            key,
            state: u32::from(down),
        });
    }

    /// Says what the pointer did, without ending the moment.
    pub fn pointer(&mut self, event: &wl_pointer::Event) {
        self.tell(self.object(Kind::wl_pointer), event);
    }

    /// Ends a moment of the pointer.
    pub fn moment(&mut self) {
        self.pointer(&wl_pointer::Event::frame {});
    }

    pub fn come(&mut self, surface: u32, serial: u32, at: (f32, f32)) {
        let (surface_x, surface_y) = fixed(at);
        self.pointer(&wl_pointer::Event::enter {
            serial,
            surface: ObjectId::new(surface).expect("a surface"),
            surface_x,
            surface_y,
        });
    }

    pub fn go(&mut self, surface: u32) {
        self.pointer(&wl_pointer::Event::leave {
            serial: 3,
            surface: ObjectId::new(surface).expect("a surface"),
        });
    }

    pub fn motion(&mut self, at: (f32, f32)) {
        let (surface_x, surface_y) = fixed(at);
        self.pointer(&wl_pointer::Event::motion {
            time: 0,
            surface_x,
            surface_y,
        });
    }

    pub fn button(&mut self, serial: u32, button: u32, down: bool) {
        self.pointer(&wl_pointer::Event::button {
            serial,
            time: 0,
            button,
            state: u32::from(down),
        });
    }
}
