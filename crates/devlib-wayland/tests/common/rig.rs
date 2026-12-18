//! A plain compositor on a real socket, for the tests of the I/O: a thread that reads requests
//! and answers them, with real timelines, and no screen.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test binary uses a part of the rig"
)]

use core::time::Duration;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use devlib::test_util::Watch;
use devlib_wayland::{
    Compositor, CompositorSpec, Fourcc, Image, ImageSpec, Modifier, Plane, Seat, Size, Window,
    WindowSpec,
};
use worldports::{
    AsDescriptor, Clock, DmaBuf, Env, FdOf, MemfdFlags, Net, Os, ReceivedFdOf, Scheduled, Threads,
    Timestamp, UnixStreamOf, World,
};
use worldports_host::{Host, observed};

use super::hands::LAYOUT;
use super::peer::{Frame, Peer, table};

pub const SIZE: Size = Size::new(64, 32);

/// The environment that names the rig's socket, or nothing.
#[derive(Clone)]
pub struct Named(pub Option<PathBuf>);

impl<T: Threads> Scheduled<T> for Named {}

impl Env for Named {
    fn args_os(&self) -> Vec<OsString> {
        Vec::new()
    }
    fn var_os(&self, key: &str) -> Option<OsString> {
        let path = self.0.as_ref()?;
        match key {
            "XDG_RUNTIME_DIR" => path.parent().map(OsString::from),
            "WAYLAND_DISPLAY" => path.file_name().map(OsString::from),
            _ => None,
        }
    }
    fn vars(&self) -> Vec<(OsString, OsString)> {
        Vec::new()
    }
}

/// A world whose environment names `socket`, told to `watch`.
pub fn world(watch: &Arc<Watch>, socket: Option<PathBuf>) -> impl World {
    observed! { observer: watch.clone(), env: Named(socket) }
}

/// A render node to make timelines on.
pub fn node() -> Option<PathBuf> {
    (128..136)
        .map(|n| PathBuf::from(format!("/dev/dri/renderD{n}")))
        .find(|node| Host.os().syncobj_create(node, false).is_ok())
}

pub fn soon(w: &impl World) -> Timestamp {
    w.clock().now() + Duration::from_secs(5)
}

/// A path no other test uses.
fn own_path(what: &str) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let name = format!("wayland-{what}-{}-{count}", std::process::id());
    std::env::temp_dir().join(name)
}

/// A file that holds `bytes`. Its path is its own each time: a file cut short while a client copies
/// it kills the client.
fn file(bytes: &[u8]) -> FdOf<Host> {
    let path = own_path("file");
    std::fs::write(&path, bytes).expect("a file of this test's own");
    let file = std::fs::File::open(&path).expect("it was written");
    std::fs::remove_file(&path).expect("it is there");
    Host.os().adopt_fd(file.into()).expect("a file")
}

/// The compositor, as the test and its thread share it.
pub struct Served {
    pub peer: Peer<FdOf<Host>>,
    received: Vec<ReceivedFdOf<Host>>,
    /// Whether it reads what was sent.
    pub reading: bool,
    /// Closes the connection, once all it wrote has gone.
    pub hang_up: bool,
    node: PathBuf,
}

impl Served {
    fn new(node: &Path) -> Self {
        let mut peer = Peer::new(|| file(&table()));
        peer.hands.layout = Some(Box::new(|| file(LAYOUT)));
        Self {
            peer,
            received: Vec::new(),
            reading: true,
            hang_up: false,
            node: node.to_owned(),
        }
    }

    /// Raises a frame's release point, as a compositor that is done with it.
    pub fn release(&self, frame: Frame) {
        let [_, releases] = frame.timelines;
        // The last: a number is used again once its timeline has gone.
        let at = self.peer.fds_named.iter().rposition(|of| *of == releases);
        let fd = &self.received[at.expect("it was imported")];
        let timeline = Host
            .os()
            .syncobj_import(&self.node, fd)
            .expect("a timeline");
        Host.os()
            .syncobj_signal(&timeline, frame.release)
            .expect("raised");
    }

    /// One exchange over the connection; `false` once it is over.
    fn exchange(&mut self, stream: &UnixStreamOf<Host>) -> bool {
        let mut bytes = [0; 16 * 1024];
        let mut fds = Vec::with_capacity(28);
        while self.reading {
            match Host
                .net()
                .unix_stream_recv_fds(stream, &mut bytes, &mut fds)
            {
                Ok(Some(0)) | Err(_) => return false,
                Ok(Some(count)) => {
                    self.received.append(&mut fds);
                    self.peer.read(&bytes[..count]);
                }
                Ok(None) => break,
            }
        }
        let (out, mut with) = self.peer.take();
        let mut at = 0;
        while at < out.len() {
            // Each descriptor goes with its own message's first byte.
            let fd = with.pop_front_if(|(of, _)| *of == at);
            let end = with.front().map_or(out.len(), |(of, _)| *of);
            let fds: Vec<&(dyn AsDescriptor<_> + Sync)> = fd
                .iter()
                .map(|(_, fd)| fd as &(dyn AsDescriptor<_> + Sync))
                .collect();
            let sent = if fds.is_empty() {
                Host.net().send(stream, &out[at..end])
            } else {
                Host.net().unix_stream_send_fds(stream, &fds, &out[at..end])
            };
            match sent {
                Ok(sent) => at += sent.expect("a client that reads"),
                Err(_) => return false,
            }
        }
        !self.hang_up
    }
}

/// The compositor and its thread.
pub struct Rig {
    served: Arc<Mutex<Served>>,
    pub socket: PathBuf,
    pub node: PathBuf,
    over: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Rig {
    /// `None` where this host has no render node to make timelines on.
    pub fn start() -> Option<Self> {
        let node = node()?;
        let socket = own_path("test");
        let listener = Host
            .net()
            .unix_stream_listen(&socket, 4, &[])
            .expect("a socket of this test's own");
        let served = Arc::new(Mutex::new(Served::new(&node)));
        let over = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let (served, over, node) = (Arc::clone(&served), Arc::clone(&over), node.clone());
            move || {
                let pause = Duration::from_micros(20);
                let on = || !over.load(Ordering::Relaxed);
                while on() {
                    let Some((stream, _)) = Host.net().unix_stream_accept(&listener).expect("one")
                    else {
                        std::thread::sleep(pause);
                        continue;
                    };
                    while on() && lock(&served).exchange(&stream) {
                        std::thread::sleep(pause);
                    }
                    let served = &mut *lock(&served);
                    if !served.hang_up {
                        *served = Served::new(&node);
                    }
                }
            }
        });
        Some(Self {
            served,
            socket,
            node,
            over,
            thread: Some(thread),
        })
    }

    pub fn served(&self) -> MutexGuard<'_, Served> {
        lock(&self.served)
    }

    /// Waits until the compositor has seen what `seen` looks for.
    pub fn until<T>(&self, mut seen: impl FnMut(&mut Served) -> Option<T>) -> T {
        for _ in 0..50_000 {
            if let Some(answer) = seen(&mut self.served()) {
                return answer;
            }
            std::thread::sleep(Duration::from_micros(50));
        }
        panic!("the compositor never saw it");
    }

    pub fn frame(&self, n: usize) -> Frame {
        self.until(|served| served.peer.frames.get(n - 1).copied())
    }

    pub fn spec(&self) -> CompositorSpec {
        CompositorSpec {
            node: Some(self.node.clone()),
            seat: Seat::KeyboardAndPointer,
        }
    }

    pub fn connect<W: World>(&self, w: &W) -> Compositor<W> {
        Compositor::connect_by(w, self.spec(), soon(w))
            .expect("a plain compositor")
            .expect("in time")
    }
}

fn lock(served: &Mutex<Served>) -> MutexGuard<'_, Served> {
    served.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        let ended = self.thread.take().map(JoinHandle::join);
        let _ = std::fs::remove_file(&self.socket);
        if !std::thread::panicking() {
            ended.expect("started").expect("the compositor's thread");
        }
    }
}

/// Memory the compositor is told is an image: it never looks.
pub fn memory<W: World>(w: &W) -> DmaBuf<FdOf<W>> {
    let file = w
        .os()
        .memfd_create(c"picture", MemfdFlags::CLOEXEC)
        .expect("a memfd");
    DmaBuf::from_exported(file, 4 * 64 * 32)
}

pub const PICTURE: ImageSpec = ImageSpec {
    size: SIZE,
    format: Fourcc::XRGB8888,
    modifier: Modifier::LINEAR,
    planes: [
        Some(Plane {
            offset: 0,
            pitch: 256,
        }),
        None,
        None,
        None,
    ],
};

pub fn image<W: World>(w: &W, comp: &Compositor<W>) -> Image<W> {
    // SAFETY: the rig's compositor reads no image's memory, and nothing writes it.
    unsafe { comp.import_by(&memory(w), PICTURE, soon(w)) }
        .expect("a plain image")
        .expect("in time")
}

pub fn window<W: World>(w: &W, comp: &Compositor<W>) -> Window<W> {
    Window::open_by(comp, WindowSpec::new("grid", "SPX options", SIZE), soon(w))
        .expect("a plain window")
        .expect("in time")
}
