//! The declarations: one block holds every interface this crate speaks, transcribed from the
//! protocols' XML, and each becomes a module with its `Request`, its `Event` and its constants.

#![expect(
    non_camel_case_types,
    reason = "each message keeps its protocol name, so the XML reads across"
)]
#![expect(
    missing_docs,
    reason = "each message, argument and constant keeps the protocol's name, and its meaning is the protocol's"
)]

/// The Rust type of each kind of argument, under the name a row writes.
mod types {
    pub type int = i32;
    pub type uint = u32;
    pub type string = Box<str>;
    pub type array = Box<[u8]>;
    pub type object = crate::wire::ObjectId;
    pub type object_or_null = Option<crate::wire::ObjectId>;
    pub use crate::wire::{Bound as bound, Fd as fd, Fixed as fixed, NewId as new_id};
}

/// One direction's messages of an interface.
macro_rules! messages {
    ($what:ident, $doc:literal, { $($name:ident: { opcode: $opcode:literal, args: { $($arg:ident: $kind:ident),* } }),* $(,)? }) => {
        #[doc = $doc]
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum $what {
            $($name { $($arg: $crate::wire::protocol::types::$kind),* }),*
        }

        impl $crate::wire::Wire for $what {
            const INTERFACE: &'static $crate::wire::Interface = &INTERFACE;

            fn read(opcode: u16, body: &[u8]) -> Result<Self, $crate::wire::Malformed> {
                let from = &mut $crate::wire::Reader::new(body);
                $(if opcode == $opcode {
                    let message = Self::$name { $($arg: $crate::wire::Argument::read(from)?),* };
                    return from.finish().map(|()| message);
                })*
                let _ = (opcode, from);
                Err($crate::wire::Malformed("a message its interface does not have"))
            }

            fn write(&self, object: $crate::wire::ObjectId, to: &mut Vec<u8>) {
                let _ = (object, &to);
                match *self {
                    $(Self::$name { $(ref $arg),* } => {
                        let at = $crate::wire::begin(object, $opcode, to);
                        $($crate::wire::Argument::write($arg, to);)*
                        $crate::wire::end(at, to);
                    })*
                }
            }

            fn size(&self) -> usize {
                match *self {
                    $(Self::$name { $(ref $arg),* } => $crate::wire::HEADER $(+ $crate::wire::Argument::size($arg))*,)*
                }
            }
        }
    };
}

/// One direction's messages as values.
macro_rules! rows {
    ($($name:ident: { opcode: $opcode:literal, args: { $($arg:ident: $kind:ident),* } }),* $(,)?) => {
        &[$($crate::wire::Message {
            ident: stringify!($name),
            opcode: $opcode,
            args: &[$($crate::wire::Arg {
                name: stringify!($arg),
                kind: <$crate::wire::protocol::types::$kind as $crate::wire::Argument>::KIND,
            }),*],
        }),*]
    };
}

/// Every interface, each `name: { version, file, requests, events, constants }`.
macro_rules! protocol {
    ($(
        $(#[$doc:meta])*
        $interface:ident: {
            version: $version:literal, file: $file:literal,
            requests: $requests:tt,
            events: $events:tt,
            constants: { $($constants:ident: { $($constant:ident: $value:literal),* $(,)? }),* $(,)? } $(,)?
        }
    )*) => {
        $(
            $(#[$doc])*
            pub mod $interface {
                /// The interface's declaration.
                pub const INTERFACE: $crate::wire::Interface = $crate::wire::Interface {
                    name: stringify!($interface),
                    version: $version,
                    file: $file,
                    requests: rows! $requests,
                    events: rows! $events,
                    constants: &[$($crate::wire::Constants {
                        name: stringify!($constants),
                        values: &[$((stringify!($constant), $value)),*],
                    }),*],
                };

                messages!(Request, "What a client sends.", $requests);
                messages!(Event, "What a compositor sends.", $events);

                $(
                    /// The values of one enumeration.
                    pub mod $constants {
                        $(pub const $constant: u32 = $value;)*
                    }
                )*
            }
        )*

        /// Every interface, by name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Kind {
            $($interface),*
        }

        impl Kind {
            /// Every one.
            pub const ALL: &'static [Self] = &[$(Self::$interface),*];

            /// Its declaration.
            #[must_use]
            pub const fn interface(self) -> &'static super::Interface {
                match self {
                    $(Self::$interface => &$interface::INTERFACE),*
                }
            }
        }
    };
}

protocol! {
    /// The connection: object 1.
    wl_display: {
        version: 1, file: "wayland.xml",
        requests: {
            sync: { opcode: 0, args: { callback: new_id } },
            get_registry: { opcode: 1, args: { registry: new_id } },
        },
        events: {
            error: { opcode: 0, args: { object_id: object, code: uint, message: string } },
            delete_id: { opcode: 1, args: { id: uint } },
        },
        constants: {
            error: { INVALID_OBJECT: 0, INVALID_METHOD: 1, NO_MEMORY: 2, IMPLEMENTATION: 3 },
        },
    }

    /// The list of globals.
    wl_registry: {
        version: 1, file: "wayland.xml",
        requests: {
            bind: { opcode: 0, args: { name: uint, id: bound } },
        },
        events: {
            global: { opcode: 0, args: { name: uint, interface: string, version: uint } },
            global_remove: { opcode: 1, args: { name: uint } },
        },
        constants: {},
    }

    /// Told once: a round trip has ended, or a new picture would be seen.
    wl_callback: {
        version: 1, file: "wayland.xml",
        requests: {},
        events: {
            done: { opcode: 0, args: { callback_data: uint } },
        },
        constants: {},
    }

    /// Makes surfaces.
    wl_compositor: {
        version: 5, file: "wayland.xml",
        requests: {
            create_surface: { opcode: 0, args: { id: new_id } },
        },
        events: {},
        constants: {},
    }

    /// A rectangle the compositor draws for a client.
    wl_surface: {
        version: 5, file: "wayland.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            attach: { opcode: 1, args: { buffer: object_or_null, x: int, y: int } },
            frame: { opcode: 3, args: { callback: new_id } },
            commit: { opcode: 6, args: {} },
            damage_buffer: { opcode: 9, args: { x: int, y: int, width: int, height: int } },
        },
        events: {
            enter: { opcode: 0, args: { output: object } },
            leave: { opcode: 1, args: { output: object } },
        },
        constants: {},
    }

    /// One picture.
    wl_buffer: {
        version: 1, file: "wayland.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
        },
        events: {
            release: { opcode: 0, args: {} },
        },
        constants: {},
    }

    /// Makes windows of surfaces.
    xdg_wm_base: {
        version: 7, file: "xdg-shell.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            get_xdg_surface: { opcode: 2, args: { id: new_id, surface: object } },
            pong: { opcode: 3, args: { serial: uint } },
        },
        events: {
            ping: { opcode: 0, args: { serial: uint } },
        },
        constants: {
            error: { ROLE: 0, DEFUNCT_SURFACES: 1, NOT_THE_TOPMOST_POPUP: 2, INVALID_POPUP_PARENT: 3, INVALID_SURFACE_STATE: 4, INVALID_POSITIONER: 5, UNRESPONSIVE: 6 },
        },
    }

    /// A surface with a role on the desktop.
    xdg_surface: {
        version: 7, file: "xdg-shell.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            get_toplevel: { opcode: 1, args: { id: new_id } },
            ack_configure: { opcode: 4, args: { serial: uint } },
        },
        events: {
            configure: { opcode: 0, args: { serial: uint } },
        },
        constants: {
            error: { NOT_CONSTRUCTED: 1, ALREADY_CONSTRUCTED: 2, UNCONFIGURED_BUFFER: 3, INVALID_SERIAL: 4, INVALID_SIZE: 5, DEFUNCT_ROLE_OBJECT: 6 },
        },
    }

    /// An ordinary window.
    xdg_toplevel: {
        version: 7, file: "xdg-shell.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            set_title: { opcode: 2, args: { title: string } },
            set_app_id: { opcode: 3, args: { app_id: string } },
            r#move: { opcode: 5, args: { seat: object, serial: uint } },
            resize: { opcode: 6, args: { seat: object, serial: uint, edges: uint } },
            set_max_size: { opcode: 7, args: { width: int, height: int } },
            set_min_size: { opcode: 8, args: { width: int, height: int } },
            set_maximized: { opcode: 9, args: {} },
            unset_maximized: { opcode: 10, args: {} },
            set_fullscreen: { opcode: 11, args: { output: object_or_null } },
            unset_fullscreen: { opcode: 12, args: {} },
            set_minimized: { opcode: 13, args: {} },
        },
        events: {
            configure: { opcode: 0, args: { width: int, height: int, states: array } },
            close: { opcode: 1, args: {} },
            configure_bounds: { opcode: 2, args: { width: int, height: int } },
            wm_capabilities: { opcode: 3, args: { capabilities: array } },
        },
        constants: {
            error: { INVALID_RESIZE_EDGE: 0, INVALID_PARENT: 1, INVALID_SIZE: 2 },
            resize_edge: { NONE: 0, TOP: 1, BOTTOM: 2, LEFT: 4, TOP_LEFT: 5, BOTTOM_LEFT: 6, RIGHT: 8, TOP_RIGHT: 9, BOTTOM_RIGHT: 10 },
            state: { MAXIMIZED: 1, FULLSCREEN: 2, RESIZING: 3, ACTIVATED: 4, TILED_LEFT: 5, TILED_RIGHT: 6, TILED_TOP: 7, TILED_BOTTOM: 8, SUSPENDED: 9, CONSTRAINED_LEFT: 10, CONSTRAINED_RIGHT: 11, CONSTRAINED_TOP: 12, CONSTRAINED_BOTTOM: 13 },
        },
    }

    /// Says who draws a title bar.
    zxdg_decoration_manager_v1: {
        version: 1, file: "xdg-decoration-unstable-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            get_toplevel_decoration: { opcode: 1, args: { id: new_id, toplevel: object } },
        },
        events: {},
        constants: {},
    }

    /// One window's title bar.
    zxdg_toplevel_decoration_v1: {
        version: 1, file: "xdg-decoration-unstable-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            set_mode: { opcode: 1, args: { mode: uint } },
        },
        events: {
            configure: { opcode: 0, args: { mode: uint } },
        },
        constants: {
            mode: { CLIENT_SIDE: 1, SERVER_SIDE: 2 },
        },
    }

    /// Makes buffers of dma-bufs.
    zwp_linux_dmabuf_v1: {
        version: 6, file: "linux-dmabuf-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            create_params: { opcode: 1, args: { params_id: new_id } },
            get_default_feedback: { opcode: 2, args: { id: new_id } },
        },
        events: {
            format: { opcode: 0, args: { format: uint } },
            modifier: { opcode: 1, args: { format: uint, modifier_hi: uint, modifier_lo: uint } },
        },
        constants: {},
    }

    /// One buffer in the making.
    zwp_linux_buffer_params_v1: {
        version: 6, file: "linux-dmabuf-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            add: { opcode: 1, args: { fd: fd, plane_idx: uint, offset: uint, stride: uint, modifier_hi: uint, modifier_lo: uint } },
            create: { opcode: 2, args: { width: int, height: int, format: uint, flags: uint } },
        },
        events: {
            created: { opcode: 0, args: { buffer: new_id } },
            failed: { opcode: 1, args: {} },
        },
        constants: {
            error: { ALREADY_USED: 0, PLANE_IDX: 1, PLANE_SET: 2, INCOMPLETE: 3, INVALID_FORMAT: 4, INVALID_DIMENSIONS: 5, OUT_OF_BOUNDS: 6, INVALID_WL_BUFFER: 7, INVALID_DEV_T_SIZE: 8 },
        },
    }

    /// Which formats and modifiers the compositor takes, best first.
    zwp_linux_dmabuf_feedback_v1: {
        version: 6, file: "linux-dmabuf-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
        },
        events: {
            done: { opcode: 0, args: {} },
            format_table: { opcode: 1, args: { fd: fd, size: uint } },
            main_device: { opcode: 2, args: { device: array } },
            tranche_done: { opcode: 3, args: {} },
            tranche_target_device: { opcode: 4, args: { device: array } },
            tranche_formats: { opcode: 5, args: { indices: array } },
            tranche_flags: { opcode: 6, args: { flags: uint } },
        },
        constants: {
            tranche_flags: { SCANOUT: 1, SAMPLING: 2 },
        },
    }

    /// Explicit sync.
    wp_linux_drm_syncobj_manager_v1: {
        version: 1, file: "linux-drm-syncobj-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            get_surface: { opcode: 1, args: { id: new_id, surface: object } },
            import_timeline: { opcode: 2, args: { id: new_id, fd: fd } },
        },
        events: {},
        constants: {},
    }

    /// A timeline of points, a DRM syncobj.
    wp_linux_drm_syncobj_timeline_v1: {
        version: 1, file: "linux-drm-syncobj-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
        },
        events: {},
        constants: {},
    }

    /// One surface's points.
    wp_linux_drm_syncobj_surface_v1: {
        version: 1, file: "linux-drm-syncobj-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            set_acquire_point: { opcode: 1, args: { timeline: object, point_hi: uint, point_lo: uint } },
            set_release_point: { opcode: 2, args: { timeline: object, point_hi: uint, point_lo: uint } },
        },
        events: {},
        constants: {
            error: { NO_SURFACE: 1, UNSUPPORTED_BUFFER: 2, NO_BUFFER: 3, NO_ACQUIRE_POINT: 4, NO_RELEASE_POINT: 5, CONFLICTING_POINTS: 6 },
        },
    }

    /// Tells when a frame was shown.
    wp_presentation: {
        version: 2, file: "presentation-time.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            feedback: { opcode: 1, args: { surface: object, callback: new_id } },
        },
        events: {
            clock_id: { opcode: 0, args: { clk_id: uint } },
        },
        constants: {},
    }

    /// One frame's answer.
    wp_presentation_feedback: {
        version: 2, file: "presentation-time.xml",
        requests: {},
        events: {
            sync_output: { opcode: 0, args: { output: object } },
            presented: { opcode: 1, args: { tv_sec_hi: uint, tv_sec_lo: uint, tv_nsec: uint, refresh: uint, seq_hi: uint, seq_lo: uint, flags: uint } },
            discarded: { opcode: 2, args: {} },
        },
        constants: {
            kind: { VSYNC: 1, HW_CLOCK: 2, HW_COMPLETION: 4, ZERO_COPY: 8 },
        },
    }

    /// Makes viewports.
    wp_viewporter: {
        version: 1, file: "viewporter.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            get_viewport: { opcode: 1, args: { id: new_id, surface: object } },
        },
        events: {},
        constants: {},
    }

    /// Which part of its picture a surface shows, and at what size.
    wp_viewport: {
        version: 1, file: "viewporter.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            set_source: { opcode: 1, args: { x: fixed, y: fixed, width: fixed, height: fixed } },
            set_destination: { opcode: 2, args: { width: int, height: int } },
        },
        events: {},
        constants: {
            error: { BAD_VALUE: 0, BAD_SIZE: 1, OUT_OF_BUFFER: 2, NO_SURFACE: 3 },
        },
    }

    /// Tells surfaces their scale.
    wp_fractional_scale_manager_v1: {
        version: 1, file: "fractional-scale-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            get_fractional_scale: { opcode: 1, args: { id: new_id, surface: object } },
        },
        events: {},
        constants: {},
    }

    /// One surface's scale.
    wp_fractional_scale_v1: {
        version: 1, file: "fractional-scale-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
        },
        events: {
            preferred_scale: { opcode: 0, args: { scale: uint } },
        },
        constants: {},
    }

    /// A user's keyboard and pointer.
    wl_seat: {
        version: 9, file: "wayland.xml",
        requests: {
            get_pointer: { opcode: 0, args: { id: new_id } },
            get_keyboard: { opcode: 1, args: { id: new_id } },
            release: { opcode: 3, args: {} },
        },
        events: {
            capabilities: { opcode: 0, args: { capabilities: uint } },
            name: { opcode: 1, args: { name: string } },
        },
        constants: {
            capability: { POINTER: 1, KEYBOARD: 2, TOUCH: 4 },
        },
    }

    /// The pointer.
    wl_pointer: {
        version: 9, file: "wayland.xml",
        requests: {
            release: { opcode: 1, args: {} },
        },
        events: {
            enter: { opcode: 0, args: { serial: uint, surface: object, surface_x: fixed, surface_y: fixed } },
            leave: { opcode: 1, args: { serial: uint, surface: object } },
            motion: { opcode: 2, args: { time: uint, surface_x: fixed, surface_y: fixed } },
            button: { opcode: 3, args: { serial: uint, time: uint, button: uint, state: uint } },
            axis: { opcode: 4, args: { time: uint, axis: uint, value: fixed } },
            frame: { opcode: 5, args: {} },
            axis_source: { opcode: 6, args: { axis_source: uint } },
            axis_stop: { opcode: 7, args: { time: uint, axis: uint } },
            axis_discrete: { opcode: 8, args: { axis: uint, discrete: int } },
            axis_value120: { opcode: 9, args: { axis: uint, value120: int } },
            axis_relative_direction: { opcode: 10, args: { axis: uint, direction: uint } },
        },
        constants: {
            button_state: { RELEASED: 0, PRESSED: 1 },
            axis: { VERTICAL_SCROLL: 0, HORIZONTAL_SCROLL: 1 },
            axis_source: { WHEEL: 0, FINGER: 1, CONTINUOUS: 2, WHEEL_TILT: 3 },
        },
    }

    /// The keyboard.
    wl_keyboard: {
        version: 9, file: "wayland.xml",
        requests: {
            release: { opcode: 0, args: {} },
        },
        events: {
            keymap: { opcode: 0, args: { format: uint, fd: fd, size: uint } },
            enter: { opcode: 1, args: { serial: uint, surface: object, keys: array } },
            leave: { opcode: 2, args: { serial: uint, surface: object } },
            key: { opcode: 3, args: { serial: uint, time: uint, key: uint, state: uint } },
            modifiers: { opcode: 4, args: { serial: uint, mods_depressed: uint, mods_latched: uint, mods_locked: uint, group: uint } },
            repeat_info: { opcode: 5, args: { rate: int, delay: int } },
        },
        constants: {
            keymap_format: { NO_KEYMAP: 0, XKB_V1: 1 },
            key_state: { RELEASED: 0, PRESSED: 1 },
        },
    }

    /// Makes cursors of named shapes.
    wp_cursor_shape_manager_v1: {
        version: 2, file: "cursor-shape-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            get_pointer: { opcode: 1, args: { cursor_shape_device: new_id, pointer: object } },
        },
        events: {},
        constants: {},
    }

    /// One pointer's cursor.
    wp_cursor_shape_device_v1: {
        version: 2, file: "cursor-shape-v1.xml",
        requests: {
            destroy: { opcode: 0, args: {} },
            set_shape: { opcode: 1, args: { serial: uint, shape: uint } },
        },
        events: {},
        constants: {
            shape: { DEFAULT: 1, CONTEXT_MENU: 2, HELP: 3, POINTER: 4, PROGRESS: 5, WAIT: 6, CELL: 7, CROSSHAIR: 8, TEXT: 9, VERTICAL_TEXT: 10, ALIAS: 11, COPY: 12, MOVE: 13, NO_DROP: 14, NOT_ALLOWED: 15, GRAB: 16, GRABBING: 17, E_RESIZE: 18, N_RESIZE: 19, NE_RESIZE: 20, NW_RESIZE: 21, S_RESIZE: 22, SE_RESIZE: 23, SW_RESIZE: 24, W_RESIZE: 25, EW_RESIZE: 26, NS_RESIZE: 27, NESW_RESIZE: 28, NWSE_RESIZE: 29, COL_RESIZE: 30, ROW_RESIZE: 31, ALL_SCROLL: 32, ZOOM_IN: 33, ZOOM_OUT: 34, DND_ASK: 35, ALL_RESIZE: 36 },
        },
    }
}
