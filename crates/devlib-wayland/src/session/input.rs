//! The keyboard and the pointer: their objects, and the events their messages become.

use core::time::Duration;
use std::collections::VecDeque;
use std::sync::Arc;

use worldports::Timestamp;

use super::objects::Object;
use super::{Session, Step};
use crate::error::{PollError, RequestError};
use crate::event::Event;
use crate::input::{
    Button, ButtonChange, Cursor, Edge, Key, KeyCode, Keys, Modifiers, Point, Pointer, Press, Seat,
};
use crate::types::SurfaceId;
use crate::wire::{
    Fixed, Malformed, NewId, ObjectId, wl_keyboard, wl_pointer, wl_seat, wp_cursor_shape_device_v1,
    wp_cursor_shape_manager_v1, xdg_toplevel,
};

/// How many unread input events are kept.
const QUEUE: usize = 256;

/// A key that is held.
#[derive(Clone, Copy, Debug)]
struct Holding {
    code: KeyCode,
    /// When it repeats next; `None` until the clock was read once since it went down.
    due: Option<Timestamp>,
}

/// How keys repeat.
#[derive(Clone, Copy, Debug)]
struct Repeat {
    delay: Duration,
    interval: Duration,
}

/// Everything about the user's hands.
#[derive(Debug, Default)]
pub(super) struct Input {
    pub(super) wanted: Seat,
    /// The seat, and the number its global goes by.
    pub(super) seat: Option<(ObjectId, u32)>,
    pub(super) shapes: Option<ObjectId>,
    /// What the seat has now, a set of `wl_seat::capability`.
    has: u32,
    keyboard: Option<ObjectId>,
    /// The pointer, and what sets its cursor.
    pointer: Option<(ObjectId, ObjectId)>,

    keymap: Option<Arc<str>>,
    focus: Option<SurfaceId>,
    modifiers: Modifiers,
    repeat: Option<Repeat>,
    holding: Option<Holding>,

    over: Option<SurfaceId>,
    at: Point,
    /// What has come of one moment, until the compositor says that was all.
    moment: Option<Pointer>,
    cursor: Cursor,
    /// The serial of the pointer's last arrival, while its cursor is still to be set.
    cursor_due: Option<u32>,
    arrived: u32,

    queue: VecDeque<Event>,
}

impl Input {
    pub(super) fn new(wanted: Seat) -> Self {
        Self {
            wanted,
            ..Self::default()
        }
    }

    /// Keeps `event` until it is read. With no room left a movement replaces the one before it;
    /// anything else would be a key or a button lost, so then all is let go, and said to be.
    fn keep(&mut self, event: Event) {
        if self.queue.len() < QUEUE {
            self.queue.push_back(event);
            return;
        }
        if let (Some(Event::Pointer(last)), Event::Pointer(new)) = (self.queue.back_mut(), &event)
            && last.surface == new.surface
            && last.only_moved()
            && new.only_moved()
        {
            *last = *new;
            return;
        }
        self.queue.clear();
        self.holding = None;
        self.queue.push_back(Event::InputLost {
            keyboard: self.focus,
            pointer: self.over,
        });
    }

    /// What is known of this moment, where the pointer is over a window.
    fn moment(&mut self) -> Option<&mut Pointer> {
        let surface = self.over?;
        let at = self.at;
        let moment = self.moment.get_or_insert(Pointer::over(surface, at));
        Some(moment)
    }

    fn end_moment(&mut self) {
        if let Some(moment) = self.moment.take() {
            self.keep(Event::Pointer(moment));
        }
    }

    fn unfocus(&mut self) {
        self.holding = None;
        if let Some(surface) = self.focus.take() {
            self.keep(Event::Unfocus { surface });
        }
    }

    fn leave(&mut self) {
        self.cursor_due = None;
        if let Some(moment) = self.moment() {
            moment.exited = true;
        }
        self.over = None;
    }

    /// A window is being closed: nothing more is told of it.
    pub(super) fn forget(&mut self, surface: SurfaceId) {
        if self.focus == Some(surface) {
            self.focus = None;
            self.holding = None;
        }
        if self.over == Some(surface) {
            self.over = None;
            self.moment = None;
        }
    }

    /// The seat has gone, and with it the keyboard and the pointer.
    pub(super) fn gone(&mut self, global: u32) {
        if self.seat.is_some_and(|(_, name)| name == global) {
            self.has = 0;
        }
    }

    fn key(&mut self, code: KeyCode, down: bool) {
        let Some(surface) = self.focus else {
            return;
        };
        if down && !code.modifies() {
            self.holding = Some(Holding { code, due: None });
        } else if !down && self.holding.is_some_and(|holding| holding.code == code) {
            self.holding = None;
        }
        self.keep(Event::Key(Key {
            surface,
            code,
            down,
            repeat: false,
            modifiers: self.modifiers,
        }));
    }

    fn button(&mut self, change: ButtonChange) {
        if self.moment().is_some_and(|moment| !moment.change(change)) {
            self.end_moment();
            if let Some(moment) = self.moment() {
                moment.change(change);
            }
        }
    }
}

/// A distance in a window.
#[expect(
    clippy::cast_precision_loss,
    reason = "exact to 1/256 up to 65,536 units, and finer than a pixel far past it"
)]
fn units(of: Fixed) -> f32 {
    of.0 as f32 / 256.0
}

fn point(x: Fixed, y: Fixed) -> Point {
    Point {
        x: units(x),
        y: units(y),
    }
}

/// An axis's place in a [`Scroll`](crate::Scroll)'s pairs: to the right, then down.
fn side(axis: u32) -> Option<usize> {
    match axis {
        wl_pointer::axis::HORIZONTAL_SCROLL => Some(0),
        wl_pointer::axis::VERTICAL_SCROLL => Some(1),
        _ => None,
    }
}

impl<I, O> Session<I, O> {
    /// The oldest thing the user did that was not read yet. Events are to be read first, and
    /// what came taken in: a flood of movements then delays nothing else.
    pub fn next_input(&mut self) -> Option<Event> {
        self.input.queue.pop_front()
    }

    /// Says what time it is: a key that is held repeats, at most once for each call, and not
    /// while other input is unread. To be called after [`step`](Self::step) while
    /// [`holds_key`](Self::holds_key).
    pub fn tick(&mut self, now: Timestamp) {
        let Input {
            repeat: Some(repeat),
            holding: Some(holding),
            focus: Some(surface),
            queue,
            ..
        } = &mut self.input
        else {
            return;
        };
        let Some(due) = holding.due else {
            holding.due = Some(now + repeat.delay);
            return;
        };
        if now < due || !queue.is_empty() {
            return;
        }
        // From now, not from when it was due: a program that stood still gets one, not many.
        holding.due = Some(now + repeat.interval);
        let key = Key {
            surface: *surface,
            code: holding.code,
            down: true,
            repeat: true,
            modifiers: self.input.modifiers,
        };
        self.input.keep(Event::Key(key));
    }

    /// Whether a key is held that repeats, so that the time matters.
    #[must_use]
    pub fn holds_key(&self) -> bool {
        self.input.holding.is_some() && self.input.repeat.is_some()
    }

    /// When the next [`tick`](Self::tick) has something to tell.
    #[must_use]
    pub fn next_repeat(&self) -> Option<Timestamp> {
        let holding = self.input.holding.filter(|_| self.input.queue.is_empty());
        holding?.due
    }

    /// The keyboard's layout, the text a layout library reads; `None` until it has come.
    #[must_use]
    pub fn keymap(&self) -> Option<&Arc<str>> {
        self.input.keymap.as_ref()
    }

    /// The bytes of the file of [`Step::Keymap`].
    pub fn set_keymap(&mut self, bytes: &[u8]) {
        let text = bytes.split(|byte| *byte == 0).next().unwrap_or_default();
        match str::from_utf8(text) {
            Ok(text) => self.input.keymap = Some(text.into()),
            Err(_) => self.fail(Malformed("a keyboard layout that is not UTF-8").into()),
        }
    }

    /// Chooses the cursor over this connection's windows. It is sent at once where the pointer is
    /// over one, and again each time it comes.
    pub fn set_cursor(&mut self, cursor: Cursor) {
        let input = &mut self.input;
        if core::mem::replace(&mut input.cursor, cursor) != cursor && input.over.is_some() {
            input.cursor_due = Some(input.arrived);
            self.settle();
        }
    }

    /// Lets the user drag the window with the pointer, from the `press` on.
    ///
    /// # Errors
    ///
    /// `Full`, `Closed` and `Broken` as [`frame`](Self::frame); `OtherConnection` where this one
    /// asked for no pointer. Nothing was sent.
    pub fn start_move(&mut self, surface: SurfaceId, press: Press) -> Result<(), RequestError> {
        let (seat, _) = self.input.seat.ok_or(RequestError::OtherConnection)?;
        let serial = press.serial;
        let request = xdg_toplevel::Request::r#move { seat, serial };
        self.toplevel(surface, 16, [request])
    }

    /// Lets the user drag an edge of the window, from the `press` on.
    ///
    /// # Errors
    ///
    /// As [`start_move`](Self::start_move).
    pub fn start_resize(
        &mut self,
        surface: SurfaceId,
        press: Press,
        edge: Edge,
    ) -> Result<(), RequestError> {
        let (seat, _) = self.input.seat.ok_or(RequestError::OtherConnection)?;
        let request = xdg_toplevel::Request::resize {
            seat,
            serial: press.serial,
            edges: edge as u32,
        };
        self.toplevel(surface, 20, [request])
    }

    /// Takes in what the seat has.
    pub(super) fn seat(&mut self, event: &wl_seat::Event) {
        match *event {
            wl_seat::Event::capabilities { capabilities } => self.input.has = capabilities,
            wl_seat::Event::name { .. } => {}
        }
    }

    /// The window an event names; `None` for one that is gone or being closed.
    fn window_of(&mut self, surface: ObjectId) -> Option<SurfaceId> {
        let Object::Surface(id) = self.objects.get(surface)?.object else {
            return None;
        };
        self.open_window(id).is_ok().then_some(id)
    }

    /// Takes in what the keyboard did.
    pub(super) fn keyboard(
        &mut self,
        event: wl_keyboard::Event,
        fd: Option<I>,
    ) -> Result<Step<I>, PollError> {
        use wl_keyboard::Event as Told;
        match event {
            Told::keymap { format, size, .. } => {
                if format == wl_keyboard::keymap_format::XKB_V1 {
                    let fd = fd.ok_or(Malformed("a message without its descriptor"))?;
                    return Ok(Step::Keymap { fd, size });
                }
                self.input.keymap = None;
            }
            Told::enter { surface, keys, .. } => {
                let window = self.window_of(surface);
                self.input.unfocus();
                self.input.focus = window;
                if let Some(surface) = window {
                    let keys = Keys::read(&keys);
                    self.input.keep(Event::Focus { surface, keys });
                }
            }
            Told::leave { .. } => self.input.unfocus(),
            Told::key { key, state, .. } => {
                if let Ok(code) = u16::try_from(key) {
                    let down = state == wl_keyboard::key_state::PRESSED;
                    self.input.key(KeyCode(code), down);
                }
            }
            Told::modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                self.input.modifiers = Modifiers {
                    depressed: mods_depressed,
                    latched: mods_latched,
                    locked: mods_locked,
                    layout: group,
                };
            }
            Told::repeat_info { rate, delay } => {
                let rate = u32::try_from(rate).ok().filter(|rate| *rate > 0);
                self.input.repeat = rate.map(|rate| Repeat {
                    delay: Duration::from_millis(u64::try_from(delay).unwrap_or(0)),
                    interval: Duration::from_secs(1) / rate,
                });
            }
        }
        Ok(Step::Idle)
    }

    /// Takes in what the pointer did.
    pub(super) fn pointer(&mut self, event: &wl_pointer::Event) {
        use wl_pointer::Event as Told;
        match *event {
            Told::enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                let window = self.window_of(surface);
                let input = &mut self.input;
                // One moment may leave a window and enter another: each is told of its part.
                input.end_moment();
                input.over = window;
                input.at = point(surface_x, surface_y);
                input.arrived = serial;
                input.cursor_due = window.map(|_| serial);
                if let Some(moment) = input.moment() {
                    moment.entered = true;
                }
            }
            Told::leave { .. } => self.input.leave(),
            Told::motion {
                surface_x,
                surface_y,
                ..
            } => {
                self.input.at = point(surface_x, surface_y);
                let at = self.input.at;
                if let Some(moment) = self.input.moment() {
                    moment.at = at;
                }
            }
            Told::button {
                serial,
                button,
                state,
                ..
            } => {
                if let Ok(button) = u16::try_from(button) {
                    let down = state == wl_pointer::button_state::PRESSED;
                    self.input.button(ButtonChange {
                        button: Button(button),
                        press: down.then_some(Press { serial }),
                    });
                }
            }
            Told::frame {} => self.input.end_moment(),
            Told::axis { axis, value, .. } => {
                if let (Some(side), Some(moment)) = (side(axis), self.input.moment()) {
                    moment.scroll.distance[side] += units(value);
                }
            }
            Told::axis_value120 { axis, value120 } => {
                if let (Some(side), Some(moment)) = (side(axis), self.input.moment()) {
                    moment.scroll.steps120[side] =
                        moment.scroll.steps120[side].saturating_add(value120);
                }
            }
            Told::axis_stop { axis, .. } => {
                if let (Some(side), Some(moment)) = (side(axis), self.input.moment()) {
                    moment.scroll.ended[side] = true;
                }
            }
            Told::axis_source { axis_source } => {
                if let Some(moment) = self.input.moment() {
                    moment.scroll.finger = axis_source == wl_pointer::axis_source::FINGER;
                }
            }
            // The first is not sent at this version, where the steps come in 120ths.
            Told::axis_discrete { .. } | Told::axis_relative_direction { .. } => {}
        }
    }

    /// Makes the keyboard and the pointer the seat has, lets go of those it has no more, and sets
    /// the cursor, as far as there is room.
    pub(super) fn settle_input(&mut self) {
        let Self {
            input,
            objects,
            out,
            ..
        } = self;
        let Some((seat, _)) = input.seat else {
            return;
        };
        let has = |what| input.has & what != 0;
        let keyboard = input.wanted.keyboard() && has(wl_seat::capability::KEYBOARD);
        let pointer = input.wanted.pointer() && has(wl_seat::capability::POINTER);
        match input.keyboard {
            None if keyboard && out.has_room(12, 0) && objects.free() >= 1 => {
                let id = objects.add(Object::Keyboard);
                let id_ = NewId(id);
                out.write(seat, &wl_seat::Request::get_keyboard { id: id_ });
                input.keyboard = Some(id);
            }
            Some(id) if !keyboard && out.has_room(8, 0) => {
                out.write(id, &wl_keyboard::Request::release {});
                objects.end(id);
                input.keyboard = None;
                input.unfocus();
            }
            _ => {}
        }
        match (input.pointer, input.shapes) {
            (None, Some(shapes)) if pointer && out.has_room(28, 0) && objects.free() >= 2 => {
                let id = objects.add(Object::Pointer);
                out.write(seat, &wl_seat::Request::get_pointer { id: NewId(id) });
                let shape = objects.add(Object::CursorShape);
                let request = wp_cursor_shape_manager_v1::Request::get_pointer {
                    cursor_shape_device: NewId(shape),
                    pointer: id,
                };
                out.write(shapes, &request);
                input.pointer = Some((id, shape));
            }
            (Some((id, shape)), _) if !pointer && out.has_room(16, 0) => {
                out.write(shape, &wp_cursor_shape_device_v1::Request::destroy {});
                out.write(id, &wl_pointer::Request::release {});
                objects.end(shape);
                objects.end(id);
                input.pointer = None;
                input.leave();
                input.end_moment();
            }
            _ => {}
        }
        if let (Some(serial), Some((_, shape))) = (input.cursor_due, input.pointer)
            && out.has_room(16, 0)
        {
            let request = wp_cursor_shape_device_v1::Request::set_shape {
                serial,
                shape: input.cursor as u32,
            };
            out.write(shape, &request);
            input.cursor_due = None;
        }
    }
}
