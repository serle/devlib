//! SPDK's own NVMe-over-Fabrics target as a helper process: `nvmf_tgt`, serving one
//! namespace backed by memory to a listener on 127.0.0.1, with no huge pages and no PCI bus.
//! It is stopped, by its pid, when its guard drops: at the test's end, and when it panics.

use std::fs;
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The discovery subsystem's name, which every target has.
pub const DISCOVERY: &str = "nqn.2014-08.org.nvmexpress.discovery";
/// The subsystem the target serves.
pub const NQN: &str = "nqn.2016-06.io.spdk:devlib";
/// The serial number it answers with.
pub const SERIAL: &str = "DEVLIB0001";
/// How many 512-byte blocks its one namespace has.
pub const BLOCKS: u64 = 32_768;

/// A running target, stopped when dropped.
pub struct Target {
    child: Child,
    /// The TCP port it listens on, on 127.0.0.1.
    pub port: u16,
    /// Where its output goes.
    pub log: PathBuf,
    /// Its RPC socket, a file of its own: the default one is one path for every target on the
    /// machine, and a second target that finds it held does not start.
    socket: PathBuf,
}

/// `nvmf_tgt` beside the SPDK libraries this process has loaded: `<prefix>/bin/nvmf_tgt` for
/// `<prefix>/lib/libspdk_nvme.so`. `None` where the libraries are installed without it.
pub fn program() -> Option<PathBuf> {
    let maps = fs::read_to_string("/proc/self/maps").expect("the process's own map");
    let library = maps
        .lines()
        .filter_map(|line| line.split_whitespace().nth(5))
        .find(|file| file.contains("libspdk_nvme.so"))?;
    let program = Path::new(library).parent()?.parent()?.join("bin/nvmf_tgt");
    program.is_file().then_some(program)
}

/// A port of 127.0.0.1 nothing listens on now.
fn free_port() -> u16 {
    let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a loopback port");
    probe.local_addr().expect("its address").port()
}

impl Target {
    /// Starts `program` with a configuration of its own under `dir`, and waits until its
    /// listener answers, for at most `patience`.
    ///
    /// # Panics
    ///
    /// The target does not start, exits, or does not listen in time: its log is in the
    /// message.
    pub fn start(program: &Path, dir: &Path, patience: Duration) -> Self {
        let port = free_port();
        let config = dir.join(format!("spdk-target-{port}.json"));
        let log = dir.join(format!("spdk-target-{port}.log"));
        // A socket's path is at most 107 bytes: under `dir` where that fits, else in the
        // system's temporary folder, named for this process and port either way.
        let name = format!("spdk-target-{}-{port}.sock", std::process::id());
        let socket = Some(dir.join(&name))
            .filter(|path| path.as_os_str().len() < 100)
            .unwrap_or_else(|| std::env::temp_dir().join(&name));
        let listen = format!(
            r#"{{ "trtype": "TCP", "adrfam": "IPv4", "traddr": "127.0.0.1", "trsvcid": "{port}" }}"#
        );
        let json = format!(
            r#"{{ "subsystems": [
  {{ "subsystem": "bdev", "config": [
    {{ "method": "bdev_malloc_create", "params": {{ "name": "Malloc0", "num_blocks": {BLOCKS}, "block_size": 512 }} }} ] }},
  {{ "subsystem": "nvmf", "config": [
    {{ "method": "nvmf_create_transport", "params": {{ "trtype": "TCP" }} }},
    {{ "method": "nvmf_create_subsystem", "params": {{ "nqn": "{NQN}", "allow_any_host": true, "serial_number": "{SERIAL}", "model_number": "devlib loopback" }} }},
    {{ "method": "nvmf_subsystem_add_ns", "params": {{ "nqn": "{NQN}", "namespace": {{ "bdev_name": "Malloc0", "nsid": 1 }} }} }},
    {{ "method": "nvmf_subsystem_add_listener", "params": {{ "nqn": "{NQN}", "listen_address": {listen} }} }},
    {{ "method": "nvmf_subsystem_add_listener", "params": {{ "nqn": "{DISCOVERY}", "listen_address": {listen} }} }}
  ] }} ] }}
"#
        );
        fs::write(&config, json).expect("the target's configuration is written");
        let output = fs::File::create(&log).expect("the target's log is made");
        // The second CPU where there is one: the test's own thread is pinned to the first.
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        let mask = if cpus > 1 { "0x2" } else { "0x1" };
        let mut command = Command::new(program);
        command
            .args(["--no-huge", "-s", "512", "-u", "-m", mask])
            .arg("--disable-cpumask-locks")
            .arg("-r")
            .arg(&socket)
            .arg("--json")
            .arg(&config)
            .stdin(Stdio::null())
            .stdout(output.try_clone().expect("the log, twice"))
            .stderr(output);
        // The signal is tied to the thread that starts the child, not to the process: a test
        // file here is one test, whose thread lives as long as the target is wanted.
        let dies_with_us = || {
            // SAFETY: one system call, which is safe between fork and exec: the child is
            // killed when this process dies, however it dies.
            unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) };
            Ok(())
        };
        // SAFETY: the closure runs in the child between fork and exec, and does only what is
        // safe there.
        unsafe { command.pre_exec(dies_with_us) };
        let child = command.spawn().expect("nvmf_tgt starts");
        let mut target = Self {
            child,
            port,
            log,
            socket,
        };
        let until = Instant::now() + patience;
        loop {
            let answered = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).is_ok();
            let gone = target.child.try_wait().expect("the child is ours");
            // The port was free a moment before the child started, and no longer held: a
            // listener there is the child's only while the child lives.
            if answered && gone.is_none() {
                return target;
            }
            assert!(
                gone.is_none() && Instant::now() < until,
                "nvmf_tgt did not listen on 127.0.0.1:{port} within {patience:?} (exited: {gone:?}):\n{}",
                target.said()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The target's pid.
    pub fn pid(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.child.id()).expect("a pid")
    }

    /// What the target has written so far.
    pub fn said(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// Stops the target at once, as a machine that loses power would, and waits for it.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Whether the target has exited.
    pub fn exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.kill();
        // A killed target leaves its socket and the socket's lock behind.
        let _ = fs::remove_file(&self.socket);
        let mut lock = self.socket.clone().into_os_string();
        lock.push(".lock");
        let _ = fs::remove_file(lock);
    }
}
