# devlib-wayland

Windows on a Wayland desktop that show images held in a GPU's memory, with no copy on the way.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.
This crate opens no library: it speaks the desktop's protocol, Wayland, itself.

A program draws with Vulkan or CUDA into memory that Vulkan exports as a dma-buf. It hands the
descriptor to the compositor, the process that owns the monitor, and says with a timeline when the
picture is ready; it learns when each frame was shown. The crate draws nothing and has no widgets.

The crate's documentation opens with a whole program. In short:

| type | what it is |
|---|---|
| `Compositor` | the connection: what is offered, the formats its GPU can show, `poll` and `poll_by` |
| `Image` | a dma-buf the compositor has taken; `is_free` says when it may be drawn again |
| `Window` | `show(&image, Frame)`, size in its own units and in the monitor's pixels, title, closing |
| `Seat`, `Key`, `Pointer`, `Cursor` | the user's input, asked for at connect; `start_move` and `start_resize` let the user drag the window |
| `Session`, `wire` | the protocol with no I/O, for a program with a loop of its own |

## What it asks of the host

A compositor with `wl_compositor` 5, `xdg_wm_base` 7, `zwp_linux_dmabuf_v1` 6,
`wp_linux_drm_syncobj_manager_v1` 1, `wp_presentation` 2, `zxdg_decoration_manager_v1` 1,
`wp_viewporter` 1 and `wp_fractional_scale_manager_v1` 1; for input also `wl_seat` 9, and for the
pointer `wp_cursor_shape_manager_v1` 2. Each is bound at exactly
that version; a lower or missing one is refused at connect,
by name.

## What has run

Against cosmic-comp: the connection, the versions and the format table, and a window that showed a
grid of quotes at every refresh, on a scaled monitor, at sizes of its own choosing, maximised and
restored. Input, frames, releases, refusals and the end of a connection: against a compositor of
the tests' own, over a real Unix socket and real kernel timelines. The declarations are compared with the protocols' XML,
kept in `tests/protocols/`; their licences are in `NOTICE` and at the head of each file.
