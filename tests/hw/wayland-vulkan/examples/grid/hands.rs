//! What the user does to the grid: the pointer or the arrow keys choose a strike, a press drags the
//! window or its edge, Escape ends it.

use devlib_wayland::{Compositor, Cursor, Edge, Event, KeyCode, Pointer, RequestError, Window};
use wayland_vulkan::{CELL, Text, Tone};
use worldports_host::Host;

/// How near an edge a press takes hold of it, in the window's units.
const GRIP: f32 = 8.0;

/// The chosen strike, and what came.
#[derive(Debug, Default)]
pub(crate) struct Hands {
    chosen: Option<u32>,
    last: String,
    keys: usize,
    repeats: usize,
    moments: usize,
    buttons: usize,
    scrolled: [f32; 2],
    lost: usize,
}

impl Hands {
    /// Takes one event; `false` when the user is done. `rows` strikes begin at row `first`.
    pub(crate) fn take(
        &mut self,
        event: &Event,
        comp: &Compositor<Host>,
        window: &Window<Host>,
        text: &Text,
        (first, rows): (u32, u32),
    ) -> Result<bool, RequestError> {
        match event {
            Event::Key(key) if key.down => {
                self.keys += 1;
                self.repeats += usize::from(key.repeat);
                self.last = format!("KEY {}", key.code.0);
                let chosen = self.chosen.unwrap_or(0);
                match key.code {
                    KeyCode::ESC => return Ok(false),
                    KeyCode::DOWN => self.chosen = Some((chosen + 1).min(rows - 1)),
                    KeyCode::UP => self.chosen = Some(chosen.saturating_sub(1)),
                    _ => {}
                }
            }
            Event::Pointer(pointer) => {
                self.moments += 1;
                self.buttons += pointer.buttons().count();
                for (all, now) in self.scrolled.iter_mut().zip(pointer.scroll.distance) {
                    *all += now;
                }
                let edge = edge(pointer, window);
                comp.set_cursor(edge.map_or(Cursor::Crosshair, cursor))?;
                for change in pointer.buttons() {
                    self.last = format!("BUTTON {:X}", change.button.0);
                    match (change.press, edge) {
                        (Some(press), Some(edge)) => window.start_resize(press, edge)?,
                        (Some(press), None) => window.start_move(press)?,
                        (None, _) => {}
                    }
                }
                let at = window.to_pixels(pointer.at);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a place on a monitor; below zero is zero"
                )]
                let down = (at.y as u32).checked_sub(text.corner().1);
                let row = down.map(|down| down / (CELL.1 * text.zoom()));
                let strike = row.and_then(|row| row.checked_sub(first));
                self.chosen = strike.filter(|row| *row < rows).or(self.chosen);
            }
            Event::InputLost { .. } => self.lost += 1,
            _ => {}
        }
        Ok(true)
    }

    /// Marks the chosen strike, and says what came last.
    pub(crate) fn write(&self, first: u32, text: &mut Text) {
        text.put(40, 0, &self.last, Tone::Plain, 0);
        if let Some(chosen) = self.chosen {
            text.put(0, first + chosen, ">", Tone::Up, 255);
            text.put(54, first + chosen, "<", Tone::Up, 255);
        }
    }

    /// What came in all.
    pub(crate) fn tell(&self) {
        println!(
            "input: {} keys, {} of them repeats; {} moments of the pointer, {} buttons, scrolled {:?}; \
             lost {} times; the chosen row: {:?}",
            self.keys,
            self.repeats,
            self.moments,
            self.buttons,
            self.scrolled,
            self.lost,
            self.chosen
        );
    }
}

/// The edge or corner the pointer is near.
fn edge(pointer: &Pointer, window: &Window<Host>) -> Option<Edge> {
    #[expect(clippy::cast_precision_loss, reason = "a few thousand")]
    let (width, height) = (window.size().width as f32, window.size().height as f32);
    let (left, right) = (pointer.at.x < GRIP, pointer.at.x >= width - GRIP);
    let (top, bottom) = (pointer.at.y < GRIP, pointer.at.y >= height - GRIP);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => Edge::TopLeft,
        (true, _, _, true) => Edge::BottomLeft,
        (_, true, true, _) => Edge::TopRight,
        (_, true, _, true) => Edge::BottomRight,
        (true, ..) => Edge::Left,
        (_, true, ..) => Edge::Right,
        (_, _, true, _) => Edge::Top,
        (.., true) => Edge::Bottom,
        _ => return None,
    })
}

fn cursor(edge: Edge) -> Cursor {
    match edge {
        Edge::Top | Edge::Bottom => Cursor::NsResize,
        Edge::Left | Edge::Right => Cursor::EwResize,
        Edge::TopLeft | Edge::BottomRight => Cursor::NwseResize,
        Edge::TopRight | Edge::BottomLeft => Cursor::NeswResize,
    }
}
