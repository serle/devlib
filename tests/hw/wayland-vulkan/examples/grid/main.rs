//! A grid of option quotes on the screen, and how long a quote takes to become light.
//!
//! It opens a window, so a person runs it:
//!
//! ```text
//! cargo run --release -p wayland-vulkan --features test_hw --example grid -- [seconds] [margin in ms] [steps]
//! ```
//!
//! With `steps` it sizes its own window: larger, smaller, maximised, back, and fitting again.
//!
//! The pointer or the arrow keys choose a strike, the wheel is counted, a press drags the window
//! or, near an edge, the edge, and Escape ends it.
//!
//! One thread does everything, and waits only until it is time to draw. A compositor draws
//! once for each refresh of the monitor, so a frame sent early only grows old: the grid is
//! drawn `margin` before the refresh it is for. Quotes come from a made-up stream.

mod hands;

use core::time::Duration;
use std::collections::VecDeque;
use std::error::Error;
use std::rc::Rc;

use devlib_wayland::{
    Compositor, CompositorSpec, Event, Fourcc, Frame, FrameId, Image, Mode, Rect, RequestError,
    Seat, Size, Window, WindowSpec,
};
use wayland_vulkan::{CELL, Card, Picture, Text, Tone, shown_as};
use worldports::{Clock, FdOf, SyncFile, Timestamp, World};
use worldports_host::Host;

use hands::Hands;

/// How many quotes come in a second.
const RATE: u32 = 20_000;
/// How long the window is left as it is between two steps.
const TRIAL: Duration = Duration::from_secs(2);
const STRIKES: u32 = 24;
/// The grid in cells: two rows of heads, then a row for each strike.
const COLUMNS: u32 = 55;
const ROWS: u32 = 2 + STRIKES;
/// Bid and ask of the call, then of the put.
const SIDES: u32 = 4;

/// A price in cents, which way it last moved, and when.
#[derive(Clone, Copy)]
struct Quote {
    cents: u32,
    up: bool,
    at: Timestamp,
}

/// The made-up market: each quote moves one price, at its own time.
struct Market {
    quotes: Vec<Quote>,
    seed: u64,
    /// When the next quote comes.
    next: Timestamp,
    count: u64,
}

impl Market {
    fn new(now: Timestamp) -> Self {
        let quotes = (0..STRIKES * SIDES).map(|n| Quote {
            cents: 2_000 + n * 65,
            up: true,
            at: now,
        });
        Self {
            quotes: quotes.collect(),
            seed: 0x9e37_79b9_7f4a_7c15,
            next: now,
            count: 0,
        }
    }

    /// Takes every quote that came by `now`; the time of the newest.
    fn take(&mut self, now: Timestamp) -> Option<Timestamp> {
        let mut newest = None;
        while self.next <= now {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            let [which, _, up, by, ..] = self.seed.to_le_bytes();
            let which = usize::from(which) % self.quotes.len();
            let (up, by) = (up & 1 == 0, 5 + u32::from(by % 10) * 5);
            let quote = &mut self.quotes[which];
            let cents = if up {
                quote.cents + by
            } else {
                quote.cents.saturating_sub(by).max(5)
            };
            *quote = Quote {
                cents,
                up,
                at: self.next,
            };
            newest = Some(self.next);
            self.next += Duration::from_secs(1) / RATE;
            self.count += 1;
        }
        newest
    }

    /// Writes the grid: a price is brighter the later it moved.
    fn write(&self, now: Timestamp, status: &str, text: &mut Text) {
        text.clear();
        text.put(1, 0, "SPX OPTIONS", Tone::Plain, 0);
        text.put(14, 0, status, Tone::Plain, 0);
        let heads = ["CALL BID", "CALL ASK", "STRIKE", "PUT BID", "PUT ASK"];
        for (column, head) in (0..).step_by(11).zip(heads) {
            text.put(1 + column, 1, &format!("{head:>9}"), Tone::Plain, 0);
        }
        for (row, quotes) in (0..).zip(self.quotes.chunks(SIDES as usize)) {
            let strike = format!("{:>9}", 5_600 + row * 25);
            text.put(1 + 22, 2 + row, &strike, Tone::Plain, 0);
            for (column, quote) in [0, 11, 33, 44].into_iter().zip(quotes) {
                let cents = quote.cents;
                let price = format!("{:>6}.{:02}", cents / 100, cents % 100);
                let age = (now - quote.at).as_millis().min(255);
                let heat = 255 - u8::try_from(age).unwrap_or(255);
                let tone = if quote.up { Tone::Up } else { Tone::Down };
                text.put(1 + column, 2 + row, &price, tone, heat);
            }
        }
    }
}

/// A picture, and the compositor's hold on its image.
struct Slot {
    picture: Picture,
    image: Image<Host>,
}

/// The size of a window, in its own units, that holds the grid and half a cell round it. A dot is
/// as many whole pixels as come nearest to the monitor's scale.
fn fitting(scale: f64) -> Size {
    let zoom = scale.round().max(1.0);
    let side = |dots: u32| {
        let units = (f64::from(dots) * zoom / scale).ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a few thousand"
        )]
        let units = units as u32;
        units
    };
    Size::new(side((COLUMNS + 1) * CELL.0), side(ROWS * CELL.1 + CELL.0))
}

/// What the window is put through, one step every two seconds.
#[derive(Clone, Copy, Debug)]
enum Trial {
    Larger,
    Smaller,
    Maximised,
    Restored,
    Fitting,
}

impl Trial {
    const ALL: [Self; 5] = [
        Self::Larger,
        Self::Smaller,
        Self::Maximised,
        Self::Restored,
        Self::Fitting,
    ];

    fn ask(self, window: &Window<Host>) -> Result<(), RequestError> {
        let Size { width, height } = fitting(window.scale());
        match self {
            Self::Larger => window.set_size(Size::new(width * 2, height * 2)),
            Self::Smaller => window.set_size(Size::new(width * 2 / 3, height * 2 / 3)),
            Self::Maximised => window.set_mode(Mode::Maximised),
            Self::Restored => window.set_mode(Mode::Normal),
            Self::Fitting => window.set_size(Size::new(width, height)),
        }
    }
}

/// The size to make pictures for the window: the largest it may become, so that a resize makes
/// none.
fn room(window: &Window<Host>) -> Size {
    let now = window.pixels();
    window.most_pixels().map_or(now, |most| {
        Size::new(most.width.max(now.width), most.height.max(now.height))
    })
}

/// Three pictures of `size`: one on the screen, one on its way there, one to draw.
fn slots(
    comp: &Compositor<Host>,
    card: &Rc<Card>,
    size: Size,
) -> Result<Vec<Slot>, Box<dyn Error>> {
    let offered: Vec<u64> = comp
        .formats()
        .modifiers(Fourcc::XRGB8888)
        .map(|m| m.0)
        .collect();
    let made = (0..3).map(|_| {
        let picture = Picture::new(card, size.width, size.height, &offered);
        let spec = shown_as(picture.image());
        // SAFETY: the dma-buf holds the image of that layout. A picture is drawn only while
        // `Image::is_free` says the compositor is done with it.
        let image = unsafe { comp.import_by(&picture.dma_buf(), spec, soon()) }?;
        let image = image.ok_or("the compositor did not answer for an image")?;
        Ok(Slot { picture, image })
    });
    made.collect()
}

fn soon() -> Timestamp {
    Host.clock().now() + Duration::from_secs(5)
}

/// A frame on its way to the screen.
struct Sent {
    frame: FrameId,
    at: Timestamp,
    quote: Option<Timestamp>,
    /// The refresh it is for, once the monitor's rhythm is known.
    target: Option<Timestamp>,
    copied: Option<SyncFile<FdOf<Host>>>,
}

/// What was measured, in the order it came.
#[derive(Default)]
struct Seen {
    to_light: Vec<Duration>,
    quote_to_light: Vec<Duration>,
    to_send: Vec<Duration>,
    timed: usize,
    late: usize,
    skipped: usize,
    left_out: usize,
    zero_copy: usize,
}

impl Seen {
    fn shown(&mut self, of: &Sent, at: Timestamp, refresh: Option<Duration>) {
        self.to_light.push(at - of.at);
        self.quote_to_light.extend(of.quote.map(|quote| at - quote));
        if let (Some(target), Some(refresh)) = (of.target, refresh) {
            self.timed += 1;
            self.late += usize::from(at > target + refresh / 2);
        }
    }
}

/// What went on around the frame on its way, told only if it takes very long.
struct Story {
    looked: Timestamp,
    longest_gap: Duration,
    /// When its picture was first seen to be ready: late, and the GPU was busy; early, and the
    /// compositor was.
    ready: Option<Timestamp>,
    told: Vec<String>,
}

impl Story {
    /// Longer than this is worth a story.
    const LONG: Duration = Duration::from_millis(100);

    fn new(now: Timestamp) -> Self {
        Self {
            looked: now,
            longest_gap: Duration::ZERO,
            ready: None,
            told: Vec::new(),
        }
    }

    fn look(&mut self, copied: Option<&SyncFile<FdOf<Host>>>) {
        let now = Host.clock().now();
        self.longest_gap = self.longest_gap.max(now - self.looked);
        self.looked = now;
        if self.ready.is_none() && copied.is_none_or(|f| f.signalled(Host.os()).unwrap_or(false)) {
            self.ready = Some(now);
        }
    }

    fn tell(&self, of: &Sent, at: Timestamp, window: &Window<Host>) {
        let ready = self.ready.map(|ready| ready - of.at);
        println!(
            "frame {} took {:?}: its picture was seen ready after {ready:?}; the longest time between \
             two looks was {:?}; the window is {:?}; meanwhile: {}",
            of.frame.get(),
            at - of.at,
            self.longest_gap,
            window.states(),
            self.told.join(", "),
        );
    }
}

/// The monitor's rhythm: when it last refreshed, and how often it does.
#[derive(Clone, Copy)]
struct Rhythm {
    at: Timestamp,
    refresh: Duration,
}

impl Rhythm {
    /// The first refresh that is `margin` away or more, and later than `last`.
    fn next(self, now: Timestamp, margin: Duration, last: Option<Timestamp>) -> Timestamp {
        let mut target = self.at + self.refresh;
        let half = self.refresh / 2;
        while target < now + margin || last.is_some_and(|last| target < last + half) {
            target += self.refresh;
        }
        target
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let seconds = arguments.next().map_or(Ok(20), |text| text.parse())?;
    let margin = arguments.next().map_or(Ok(4.0), |text| text.parse())?;
    let margin = Duration::try_from_secs_f64(margin / 1e3)?;
    let mut trials = match arguments.next().as_deref() {
        None => [].iter(),
        Some("steps") => Trial::ALL.iter(),
        Some(other) => return Err(format!("no such argument: {other}").into()),
    };

    let spec = CompositorSpec {
        seat: Seat::KeyboardAndPointer,
        ..CompositorSpec::default()
    };
    let comp = Compositor::connect_by(&Host, spec, soon())?.ok_or("no compositor answered")?;
    let card =
        Card::on(&comp.facts().node).ok_or("CUDA and Vulkan do not have the compositor's GPU")?;
    let wanted = WindowSpec::new("grid", "SPX options", fitting(1.0));
    let window = Window::open_by(&comp, wanted, soon())?.ok_or("no window in time")?;
    // The scale is known only now.
    window.set_size(fitting(window.scale()))?;

    let mut slots_ = slots(&comp, &card, room(&window))?;
    let cells = |of: Size| Text::fitted((of.width, of.height), COLUMNS, ROWS);
    let mut text = cells(window.pixels());
    let start = Host.clock().now();
    let mut market = Market::new(start);
    let (mut seen, mut sent) = (Seen::default(), VecDeque::<Sent>::new());
    let mut rhythm: Option<Rhythm> = None;
    let (mut turn, mut last, mut newest) = (0, None, None);
    let mut status = String::new();
    let mut hands = Hands::default();
    let mut story = Story::new(start);
    let (mut resizes, mut remade) = (0, 0);
    let end = start + Duration::from_secs(seconds);
    let mut next_trial = start + TRIAL;
    'frames: while Host.clock().now() < end {
        if Host.clock().now() >= next_trial
            && let Some(trial) = trials.next()
        {
            next_trial += TRIAL;
            println!("until now {}; now {trial:?}", told(&window, &text));
            trial.ask(&window)?;
        }
        // Until the rhythm is known a frame goes as soon as the last one is seen.
        let target = rhythm.map(|rhythm| rhythm.next(Host.clock().now(), margin, last));
        let moment = target.map_or_else(soon, |target| target - margin);
        while target.is_some() || !sent.is_empty() {
            let event = comp.poll_by(moment)?;
            story.look(sent.front().and_then(|of| of.copied.as_ref()));
            let Some(event) = event else {
                break;
            };
            if !matches!(event, Event::Presented { .. } | Event::Pointer(_)) && !sent.is_empty() {
                story
                    .told
                    .push(format!("{event:?} at {:?}", story.looked - start));
            }
            match event {
                Event::Presented {
                    frame,
                    at,
                    refresh,
                    zero_copy,
                    ..
                } => {
                    while let Some(of) = sent.pop_front_if(|of| of.frame <= frame) {
                        if let (true, Some(at)) = (of.frame == frame, at) {
                            seen.shown(&of, at, refresh);
                            if at - of.at > Story::LONG {
                                story.tell(&of, at, &window);
                            }
                            let quote = (at - of.quote.unwrap_or(of.at)).as_secs_f64() * 1e3;
                            status = format!("QUOTE TO LIGHT {quote:>5.2} MS");
                        }
                    }
                    seen.zero_copy += usize::from(zero_copy);
                    rhythm = at.zip(refresh).map(|(at, refresh)| Rhythm { at, refresh });
                }
                Event::Skipped { frame, .. } => {
                    sent.retain(|of| of.frame != frame);
                    seen.skipped += 1;
                }
                Event::CloseAsked { .. } => break 'frames,
                other => {
                    if !hands.take(&other, &comp, &window, &text, (2, STRIKES))? {
                        break 'frames;
                    }
                }
            }
        }
        let pixels = window.pixels();
        if text.size() != (pixels.width, pixels.height) {
            text = cells(pixels);
            resizes += 1;
            let has = slots_[0].image.size();
            if pixels.width > has.width || pixels.height > has.height {
                // The compositor keeps what it shows; the old images go once it lets them.
                slots_ = slots(&comp, &card, room(&window))?;
                remade += 1;
                continue;
            }
        }
        last = target;
        // A frame still on its way stands in the queue: one more would stand behind it, and every
        // frame after that too. Leaving this refresh out empties the queue.
        let free = slots_.iter_mut().find(|slot| slot.image.is_free());
        let (Some(slot), true) = (free, sent.is_empty()) else {
            seen.left_out += 1;
            continue;
        };
        let began = Host.clock().now();
        newest = market.take(began).or(newest);
        market.write(began, &status, &mut text);
        hands.write(2, &mut text);
        turn += 1;
        // SAFETY: the compositor is done with the image, or never had it.
        let copied = unsafe { slot.picture.draw(turn, &text) };
        let frame = copied.as_ref().map_or_else(Frame::ready, Frame::ready_at);
        let (width, height) = text.size();
        let frame = frame.part(Rect {
            x: 0,
            y: 0,
            width,
            height,
        });
        let at = Host.clock().now();
        let frame = window.show(&slot.image, frame)?;
        story = Story::new(at);
        seen.to_send.push(Host.clock().now() - began);
        sent.push_back(Sent {
            frame,
            at,
            quote: newest,
            target,
            copied,
        });
    }
    println!(
        "grid: {} quotes, {turn} frames of {}x{} with {:#x}, sent {margin:?} before a refresh, one each {:?}",
        market.count,
        window.pixels().width,
        window.pixels().height,
        slots_[0].picture.image().modifier(),
        rhythm.map_or(Duration::ZERO, |rhythm| rhythm.refresh),
    );
    println!(
        "the window is {}, resized {resizes} times; images of {}x{}, made again \
         {remade} times; the most pixels it may have: {}",
        told(&window, &text),
        slots_[0].image.size().width,
        slots_[0].image.size().height,
        window.most_pixels().map_or_else(
            || "not said".into(),
            |most| format!("{}x{}", most.width, most.height)
        ),
    );
    println!(
        "late: {} of {}; refreshes left out: {}; never shown: {}; shown with no copy: {}",
        seen.late, seen.timed, seen.left_out, seen.skipped, seen.zero_copy
    );
    hands.tell();
    tell("commit to light", seen.to_light);
    tell("newest quote to light", seen.quote_to_light);
    tell("drawing and sending, on the processor", seen.to_send);
    Ok(())
}

/// The window's size, and the dot's.
fn told(window: &Window<Host>, text: &Text) -> String {
    let (size, pixels) = (window.size(), window.pixels());
    format!(
        "{}x{} of its own units, {}x{} pixels, a dot {} wide",
        size.width,
        size.height,
        pixels.width,
        pixels.height,
        text.zoom()
    )
}

fn tell(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let Some(&max) = times.last() else {
        return println!("{what}: nothing to tell");
    };
    let at = |share: usize| times[(times.len() - 1) * share / 100];
    println!("{what}: p50 {:?}, p99 {:?}, max {max:?}", at(50), at(99));
}
