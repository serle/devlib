//! A compositor's side of the protocol for the tests: it reads requests, answers them as a
//! plain compositor would, and keeps what it was told, for a test to look at.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test binary uses a part of the peer"
)]

use std::collections::{BTreeMap, VecDeque};

use devlib_wayland::wire::{
    ArgKind, HEADER, Header, Kind, NewId, ObjectId, Wire, wl_callback, wl_compositor, wl_display,
    wl_registry, wl_surface, wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
    wp_linux_drm_syncobj_manager_v1, wp_linux_drm_syncobj_surface_v1, wp_presentation,
    wp_presentation_feedback, wp_viewport, wp_viewporter, xdg_surface, xdg_toplevel, xdg_wm_base,
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_feedback_v1, zwp_linux_dmabuf_v1,
    zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1,
};
use devlib_wayland::{Fourcc, Modifier};

use super::hands::Hands;

/// The modifiers the peer's GPU takes with `XRGB8888`, best first.
pub const MODIFIERS: [Modifier; 2] = [Modifier(0x300_0000_0060_6014), Modifier::LINEAR];
/// One that only its monitor takes.
pub const SCANOUT_ONLY: Modifier = Modifier(0x77);
/// The device number of its GPU's node.
pub const DEVICE: u64 = 0xe280;
/// Tiled on all four sides.
const TILED: [u32; 4] = {
    use xdg_toplevel::state::{TILED_BOTTOM, TILED_LEFT, TILED_RIGHT, TILED_TOP};
    [TILED_LEFT, TILED_RIGHT, TILED_TOP, TILED_BOTTOM]
};
/// The time between two of its monitor's refreshes, in nanoseconds.
pub const REFRESH: u32 = 13_888_889;

/// The format table's file: rows of format and modifier.
pub fn table() -> Vec<u8> {
    [MODIFIERS[1], SCANOUT_ONLY, MODIFIERS[0]]
        .iter()
        .flat_map(|modifier| {
            let mut row = [0; 16];
            row[..4].copy_from_slice(&Fourcc::XRGB8888.0.to_ne_bytes());
            row[8..].copy_from_slice(&modifier.0.to_ne_bytes());
            row
        })
        .collect()
}

/// One commit with a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub surface: u32,
    pub buffer: u32,
    pub acquire: u64,
    pub release: u64,
    /// The objects the timelines are.
    pub timelines: [u32; 2],
    pub feedback: u32,
    pub draw_now: Option<u32>,
    pub damage: u32,
    pub acknowledged: Option<u32>,
    /// The part of the picture that is shown, in 256ths of a pixel: all of it where `None`.
    pub part: Option<[i32; 4]>,
    /// The size it is shown at.
    pub size: Option<(i32, i32)>,
}

/// What a surface has been told since its last commit.
#[derive(Clone, Copy, Debug, Default)]
struct Pending {
    frame: Frame,
    attached: Option<Option<u32>>,
}

/// One surface and the role it was given.
#[derive(Clone, Copy, Debug, Default)]
pub struct Window {
    pub surface: u32,
    pub xdg: u32,
    pub toplevel: u32,
    pub decoration: u32,
    pub viewport: u32,
    pub scale: u32,
    part: Option<[i32; 4]>,
    size: Option<(i32, i32)>,
    /// The least and most sizes its user may give it.
    pub limits: [(i32, i32); 2],
    configured: bool,
    pub mapped: bool,
}

/// The compositor's side. `F` is a descriptor it sends.
pub struct Peer<F> {
    objects: BTreeMap<u32, Kind>,
    bytes: Vec<u8>,
    /// What to send, and each descriptor with the place of its message.
    pub out: Vec<u8>,
    pub out_fds: VecDeque<(usize, F)>,
    /// Makes the format table's file.
    table: Box<dyn FnMut() -> F + Send>,
    /// Globals to leave out, and one to offer lower.
    pub absent: Option<&'static str>,
    pub lower: Option<&'static str>,
    /// Whether the next image is refused.
    pub refuse_image: bool,
    /// Whether images are answered at once, or only by [`answer_images`](Self::answer_images).
    pub hold_images: bool,
    waiting: Vec<(u32, (i32, i32))>,
    /// The size of each picture.
    sizes: BTreeMap<u32, (i32, i32)>,
    pub windows: Vec<Window>,
    pending: BTreeMap<u32, Pending>,
    pub frames: Vec<Frame>,
    /// Every request, by its interface and name.
    pub requests: Vec<String>,
    /// For each descriptor the requests named, in order: the timeline it is, or 0 for a plane.
    pub fds_named: Vec<u32>,
    next_buffer: u32,
    next_serial: u32,
    /// The size the first `configure` says.
    pub first_size: (i32, i32),
    /// The scale its monitor has, in 120ths.
    pub scale: u32,
    /// Whether every window is called tiled on all sides, as cosmic-comp does where it rounds the
    /// corners itself.
    pub all_tiled: bool,
    /// Its seat.
    pub hands: Hands<F>,
}

impl<F> Peer<F> {
    pub fn new(table: impl FnMut() -> F + Send + 'static) -> Self {
        Self {
            objects: BTreeMap::from([(1, Kind::wl_display)]),
            bytes: Vec::new(),
            out: Vec::new(),
            out_fds: VecDeque::new(),
            table: Box::new(table),
            absent: None,
            lower: None,
            refuse_image: false,
            hold_images: false,
            waiting: Vec::new(),
            sizes: BTreeMap::new(),
            windows: Vec::new(),
            pending: BTreeMap::new(),
            frames: Vec::new(),
            requests: Vec::new(),
            fds_named: Vec::new(),
            next_buffer: ObjectId::SERVER,
            next_serial: 40,
            first_size: (0, 0),
            scale: 120,
            all_tiled: true,
            hands: Hands::default(),
        }
    }

    /// Writes an event about object `on`.
    pub fn tell(&mut self, on: u32, event: &impl Wire) {
        event.write(ObjectId::new(on).expect("an object"), &mut self.out);
    }

    /// The number of the object of that kind.
    pub fn object(&self, kind: Kind) -> u32 {
        let mut all = self.objects.iter().filter(|(_, of)| **of == kind);
        *all.next().expect("one was made").0
    }

    /// Takes everything written, with the descriptors.
    pub fn take(&mut self) -> (Vec<u8>, VecDeque<(usize, F)>) {
        (
            core::mem::take(&mut self.out),
            core::mem::take(&mut self.out_fds),
        )
    }

    /// Reads requests, and answers them.
    pub fn read(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        while let Some(header) = Header::read(&self.bytes).expect("a request") {
            if header.len > self.bytes.len() {
                break;
            }
            let message: Vec<_> = self.bytes.drain(..header.len).collect();
            let on = header.object.get();
            let kind = *self
                .objects
                .get(&on)
                .expect("a request about a live object");
            let declared = kind
                .interface()
                .requests
                .iter()
                .find(|r| r.opcode == header.opcode)
                .expect("a declared request");
            self.requests
                .push(format!("{}.{}", kind.interface().name, declared.name()));
            if declared.args.iter().any(|arg| arg.kind == ArgKind::Fd) {
                self.fds_named.push(0);
            }
            self.answer(on, kind, header.opcode, &message[HEADER..]);
            if ["destroy", "release"].contains(&declared.name()) {
                self.end(on);
            }
        }
    }

    /// Forgets an object of the client's, and says so.
    fn end(&mut self, on: u32) {
        self.objects.remove(&on);
        if on < ObjectId::SERVER {
            self.tell(1, &wl_display::Event::delete_id { id: on });
        }
    }

    pub(super) fn make(&mut self, id: NewId, kind: Kind) -> u32 {
        let id = id.0.get();
        assert!(self.objects.insert(id, kind).is_none(), "{id} is in use");
        id
    }

    fn answer(&mut self, on: u32, kind: Kind, op: u16, body: &[u8]) {
        match kind {
            Kind::wl_display => match Wire::read(op, body).expect("a request") {
                wl_display::Request::sync { callback } => {
                    let id = self.make(callback, Kind::wl_callback);
                    self.tell(id, &wl_callback::Event::done { callback_data: 0 });
                    self.end(id);
                }
                wl_display::Request::get_registry { registry } => {
                    let id = self.make(registry, Kind::wl_registry);
                    self.list(id);
                }
            },
            Kind::wl_registry => {
                let wl_registry::Request::bind { id, .. } = Wire::read(op, body).expect("bind");
                let kind = *Kind::ALL
                    .iter()
                    .find(|kind| kind.interface().name == &*id.interface)
                    .expect("a global it listed");
                assert_eq!(id.version, kind.interface().version, "{}", id.interface);
                let on = self.make(NewId(id.id), kind);
                if kind == Kind::wl_seat {
                    self.seat_has(on);
                }
                if kind == Kind::wp_presentation {
                    self.tell(on, &wp_presentation::Event::clock_id { clk_id: 1 });
                }
            }
            Kind::zwp_linux_dmabuf_v1 => match Wire::read(op, body).expect("a request") {
                zwp_linux_dmabuf_v1::Request::create_params { params_id } => {
                    self.make(params_id, Kind::zwp_linux_buffer_params_v1);
                }
                zwp_linux_dmabuf_v1::Request::get_default_feedback { id } => {
                    let id = self.make(id, Kind::zwp_linux_dmabuf_feedback_v1);
                    self.formats(id, true);
                }
                zwp_linux_dmabuf_v1::Request::destroy {} => {}
            },
            Kind::zwp_linux_buffer_params_v1 => {
                if let zwp_linux_buffer_params_v1::Request::create { width, height, .. } =
                    Wire::read(op, body).expect("a request")
                {
                    self.waiting.push((on, (width, height)));
                    if !self.hold_images {
                        self.answer_images();
                    }
                }
            }
            Kind::wl_compositor => {
                let wl_compositor::Request::create_surface { id } =
                    Wire::read(op, body).expect("a request");
                let surface = self.make(id, Kind::wl_surface);
                self.windows.push(Window {
                    surface,
                    ..Window::default()
                });
            }
            Kind::xdg_wm_base => {
                if let xdg_wm_base::Request::get_xdg_surface { id, surface } =
                    Wire::read(op, body).expect("a request")
                {
                    let xdg = self.make(id, Kind::xdg_surface);
                    self.window(|w| w.surface == surface.get()).xdg = xdg;
                }
            }
            Kind::xdg_surface => match Wire::read(op, body).expect("a request") {
                xdg_surface::Request::get_toplevel { id } => {
                    let toplevel = self.make(id, Kind::xdg_toplevel);
                    self.window(|w| w.xdg == on).toplevel = toplevel;
                }
                xdg_surface::Request::ack_configure { serial } => {
                    let surface = self.window(|w| w.xdg == on).surface;
                    let pending = self.pending.entry(surface).or_default();
                    pending.frame.acknowledged = Some(serial);
                }
                xdg_surface::Request::destroy {} => {
                    let window = self.window(|w| w.xdg == on);
                    assert_eq!(window.toplevel, 0, "the role goes before the surface of it");
                    window.xdg = 0;
                }
            },
            Kind::xdg_toplevel => {
                let window = self.window(|w| w.toplevel == on);
                let [least, most] = &mut window.limits;
                match Wire::read(op, body).expect("a request") {
                    xdg_toplevel::Request::set_min_size { width, height } => {
                        *least = (width, height);
                    }
                    xdg_toplevel::Request::set_max_size { width, height } => {
                        *most = (width, height);
                    }
                    xdg_toplevel::Request::destroy {} => {
                        assert_eq!(window.decoration, 0, "the title bar goes before the role");
                        window.toplevel = 0;
                    }
                    other => self.drag(&other),
                }
                let dead = || Window::default();
                let window = self.windows.iter().find(|w| w.toplevel == on);
                let [least, most] = window.copied().unwrap_or_else(dead).limits;
                assert!(most.0 == 0 || least.0 <= most.0, "invalid_size");
                assert!(most.1 == 0 || least.1 <= most.1, "invalid_size");
            }
            Kind::wp_viewporter => {
                if let wp_viewporter::Request::get_viewport { id, surface } =
                    Wire::read(op, body).expect("a request")
                {
                    let id = self.make(id, Kind::wp_viewport);
                    self.window(|w| w.surface == surface.get()).viewport = id;
                }
            }
            Kind::wp_viewport => {
                let window = self.window(|w| w.viewport == on);
                match Wire::read(op, body).expect("a request") {
                    wp_viewport::Request::set_source {
                        x,
                        y,
                        width,
                        height,
                    } => {
                        let part = [x.0, y.0, width.0, height.0];
                        window.part = (part != [-256; 4]).then_some(part);
                    }
                    wp_viewport::Request::set_destination { width, height } => {
                        assert!(width > 0 && height > 0, "bad_value");
                        window.size = Some((width, height));
                    }
                    wp_viewport::Request::destroy {} => window.viewport = 0,
                }
            }
            Kind::wp_fractional_scale_manager_v1 => {
                if let wp_fractional_scale_manager_v1::Request::get_fractional_scale {
                    id,
                    surface,
                } = Wire::read(op, body).expect("a request")
                {
                    let id = self.make(id, Kind::wp_fractional_scale_v1);
                    self.window(|w| w.surface == surface.get()).scale = id;
                    self.rescale(id);
                }
            }
            Kind::wp_fractional_scale_v1 => self.window(|w| w.scale == on).scale = 0,
            Kind::zxdg_decoration_manager_v1 => {
                if let zxdg_decoration_manager_v1::Request::get_toplevel_decoration {
                    id,
                    toplevel,
                } = Wire::read(op, body).expect("a request")
                {
                    let id = self.make(id, Kind::zxdg_toplevel_decoration_v1);
                    self.window(|w| w.toplevel == toplevel.get()).decoration = id;
                }
            }
            Kind::zxdg_toplevel_decoration_v1 => match Wire::read(op, body).expect("a request") {
                zxdg_toplevel_decoration_v1::Request::set_mode { mode } => {
                    self.tell(on, &zxdg_toplevel_decoration_v1::Event::configure { mode });
                }
                zxdg_toplevel_decoration_v1::Request::destroy {} => {
                    self.window(|w| w.decoration == on).decoration = 0;
                }
            },
            Kind::wp_linux_drm_syncobj_manager_v1 => match Wire::read(op, body).expect("one") {
                wp_linux_drm_syncobj_manager_v1::Request::get_surface { id, surface } => {
                    let id = self.make(id, Kind::wp_linux_drm_syncobj_surface_v1);
                    self.pending.entry(id).or_default().frame.surface = surface.get();
                }
                wp_linux_drm_syncobj_manager_v1::Request::import_timeline { id, .. } => {
                    let id = self.make(id, Kind::wp_linux_drm_syncobj_timeline_v1);
                    *self.fds_named.last_mut().expect("its descriptor") = id;
                }
                wp_linux_drm_syncobj_manager_v1::Request::destroy {} => {}
            },
            Kind::wp_linux_drm_syncobj_surface_v1 => {
                use wp_linux_drm_syncobj_surface_v1::Request;
                // The surface was kept under the object's own number.
                let surface = self.pending[&on].frame.surface;
                let pending = self.pending.entry(surface).or_default();
                let point = |hi: u32, lo: u32| u64::from(hi) << 32 | u64::from(lo);
                match Wire::read(op, body).expect("a request") {
                    Request::set_acquire_point {
                        timeline,
                        point_hi,
                        point_lo,
                    } => {
                        pending.frame.acquire = point(point_hi, point_lo);
                        pending.frame.timelines[0] = timeline.get();
                    }
                    Request::set_release_point {
                        timeline,
                        point_hi,
                        point_lo,
                    } => {
                        pending.frame.release = point(point_hi, point_lo);
                        pending.frame.timelines[1] = timeline.get();
                    }
                    Request::destroy {} => {
                        self.pending.remove(&on);
                    }
                }
            }
            Kind::wp_presentation => {
                if let wp_presentation::Request::feedback { surface, callback } =
                    Wire::read(op, body).expect("a request")
                {
                    let id = self.make(callback, Kind::wp_presentation_feedback);
                    self.pending
                        .entry(surface.get())
                        .or_default()
                        .frame
                        .feedback = id;
                }
            }
            Kind::wl_surface => self.surface(on, &Wire::read(op, body).expect("a request")),
            Kind::wl_seat
            | Kind::wl_keyboard
            | Kind::wl_pointer
            | Kind::wp_cursor_shape_manager_v1
            | Kind::wp_cursor_shape_device_v1 => self.hand(kind, op, body),
            Kind::wl_buffer | Kind::wp_linux_drm_syncobj_timeline_v1 => {}
            Kind::zwp_linux_dmabuf_feedback_v1
            | Kind::wl_callback
            | Kind::wp_presentation_feedback => panic!("no such request is sent"),
        }
    }

    fn window(&mut self, which: impl Fn(&Window) -> bool) -> &mut Window {
        self.windows
            .iter_mut()
            .find(|w| which(w))
            .expect("a window")
    }

    fn surface(&mut self, on: u32, request: &wl_surface::Request) {
        let pending = self.pending.entry(on).or_default();
        match request {
            wl_surface::Request::attach { buffer, .. } => {
                pending.attached = Some(buffer.map(ObjectId::get));
            }
            wl_surface::Request::damage_buffer { .. } => pending.frame.damage += 1,
            wl_surface::Request::frame { callback } => {
                pending.frame.draw_now = Some(callback.0.get());
                self.make(*callback, Kind::wl_callback);
            }
            wl_surface::Request::commit {} => {
                let Pending { frame, attached } = self.pending.remove(&on).unwrap_or_default();
                let picture = attached.flatten();
                let points = [frame.acquire, frame.release].map(|point| point != 0);
                assert_eq!(points, [picture.is_some(); 2], "points with a picture only");
                if let Some(buffer) = picture {
                    let Window { part, size, .. } = *self.window(|w| w.surface == on);
                    let (width, height) = self.sizes[&buffer];
                    if let Some([x, y, across, down]) = part {
                        assert!(x >= 0 && y >= 0 && across > 0 && down > 0, "bad_value");
                        let inside = x + across <= width * 256 && y + down <= height * 256;
                        assert!(inside, "out_of_buffer");
                    }
                    self.frames.push(Frame {
                        surface: on,
                        buffer,
                        part,
                        size,
                        ..frame
                    });
                }
                let window = *self.window(|w| w.surface == on);
                assert!(window.configured || picture.is_none(), "a size comes first");
                if let Some(picture) = attached {
                    self.window(|w| w.surface == on).mapped = picture.is_some();
                } else if !window.configured {
                    self.window(|w| w.surface == on).configured = true;
                    self.configure(window, self.first_size, &[]);
                }
            }
            wl_surface::Request::destroy {} => {
                let window = self.window(|w| w.surface == on);
                assert_eq!(window.xdg, 0, "the role goes before the surface");
                assert_eq!((window.viewport, window.scale), (0, 0), "all of it goes");
                self.windows.retain(|w| w.surface != on);
            }
        }
    }

    fn list(&mut self, registry: u32) {
        let globals = [
            Kind::wl_compositor,
            Kind::xdg_wm_base,
            Kind::zwp_linux_dmabuf_v1,
            Kind::wp_linux_drm_syncobj_manager_v1,
            Kind::wp_presentation,
            Kind::zxdg_decoration_manager_v1,
            Kind::wp_viewporter,
            Kind::wp_fractional_scale_manager_v1,
            Kind::wl_seat,
            Kind::wp_cursor_shape_manager_v1,
        ];
        for (name, kind) in (1..).zip(globals) {
            let interface = kind.interface();
            if self.absent == Some(interface.name) {
                continue;
            }
            // A compositor may offer more than is spoken here.
            let version = if self.lower == Some(interface.name) {
                interface.version - 1
            } else {
                interface.version + 1
            };
            self.tell(
                registry,
                &wl_registry::Event::global {
                    name,
                    interface: interface.name.into(),
                    version,
                },
            );
        }
    }

    /// Sends the formats: first what the monitor reads directly, then what the GPU takes.
    pub fn formats(&mut self, on: u32, with_table: bool) {
        use zwp_linux_dmabuf_feedback_v1::{Event, tranche_flags};
        let indices = |of: &[u16]| of.iter().flat_map(|i| i.to_ne_bytes()).collect();
        if with_table {
            let file = (self.table)();
            self.out_fds.push_back((self.out.len(), file));
            let size = u32::try_from(table().len()).expect("small");
            self.tell(
                on,
                &Event::format_table {
                    fd: devlib_wayland::wire::Fd,
                    size,
                },
            );
        }
        let device = || DEVICE.to_ne_bytes().into();
        for event in [
            Event::tranche_target_device { device: device() },
            Event::tranche_flags {
                flags: tranche_flags::SCANOUT,
            },
            Event::tranche_formats {
                indices: indices(&[1, 2]),
            },
            Event::tranche_done {},
            Event::tranche_target_device { device: device() },
            Event::tranche_flags {
                flags: tranche_flags::SAMPLING,
            },
            Event::tranche_formats {
                indices: indices(&[0, 2]),
            },
            Event::tranche_done {},
            Event::done {},
        ] {
            self.tell(on, &event);
        }
    }

    /// Answers every image that waits.
    pub fn answer_images(&mut self) {
        for (on, size) in core::mem::take(&mut self.waiting) {
            let event = if core::mem::take(&mut self.refuse_image) {
                zwp_linux_buffer_params_v1::Event::failed {}
            } else {
                let buffer = ObjectId::new(self.next_buffer).expect("a number");
                self.next_buffer += 1;
                self.make(NewId(buffer), Kind::wl_buffer);
                self.sizes.insert(buffer.get(), size);
                zwp_linux_buffer_params_v1::Event::created {
                    buffer: NewId(buffer),
                }
            };
            self.tell(on, &event);
        }
    }

    /// Gives a window a size and states, and answers the serial.
    pub fn configure(&mut self, window: Window, size: (i32, i32), states: &[u32]) -> u32 {
        self.next_serial += 1;
        let serial = self.next_serial;
        let tiled = if self.all_tiled { &TILED[..] } else { &[] };
        self.tell(
            window.toplevel,
            &xdg_toplevel::Event::configure {
                width: size.0,
                height: size.1,
                states: (states.iter().chain(tiled))
                    .flat_map(|s| s.to_ne_bytes())
                    .collect(),
            },
        );
        self.tell(window.xdg, &xdg_surface::Event::configure { serial });
        serial
    }

    /// Tells a window's scale object the scale of the monitor.
    pub fn rescale(&mut self, on: u32) {
        let scale = self.scale;
        self.tell(
            on,
            &wp_fractional_scale_v1::Event::preferred_scale { scale },
        );
    }

    /// Says when a frame was shown.
    pub fn present(&mut self, frame: Frame, at: u64) {
        let event = wp_presentation_feedback::Event::presented {
            tv_sec_hi: 0,
            tv_sec_lo: u32::try_from(at / 1_000_000_000).expect("small"),
            tv_nsec: u32::try_from(at % 1_000_000_000).expect("small"),
            refresh: REFRESH,
            seq_hi: 0,
            seq_lo: 0,
            flags: wp_presentation_feedback::kind::VSYNC
                | wp_presentation_feedback::kind::ZERO_COPY,
        };
        self.tell(frame.feedback, &event);
        self.end(frame.feedback);
    }

    /// Says that a frame was never shown.
    pub fn skip(&mut self, frame: Frame) {
        self.tell(
            frame.feedback,
            &wp_presentation_feedback::Event::discarded {},
        );
        self.end(frame.feedback);
    }

    /// Says that a new picture would be seen now.
    pub fn draw_now(&mut self, frame: Frame) {
        let on = frame.draw_now.expect("it was asked");
        self.tell(on, &wl_callback::Event::done { callback_data: 0 });
        self.end(on);
    }
}
