//! `MemFs`: a files part held in memory, for the unit tests that read sysfs and `/proc`.
//!
//! It answers the four calls devlib makes of a world's files (`read`, `read_to_string`,
//! `metadata` and `read_link`) over a tree of files, directories and links; a link is followed
//! in every component but a `read_link`'s last, as the kernel does. Every other call is the
//! contract's default, `Unsupported`. Its resources are no descriptors: `Host`'s system calls
//! given one answer `EBADF`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use worldports::{
    AsDescriptor, Descriptors, FileId, FileKind, Fs, Leak, LibraryFd, Metadata, Reach, Scheduled,
    Threads,
};
use worldports_host::foreign_part;

/// One path's entry.
#[derive(Clone, Debug)]
enum Node {
    File(Vec<u8>),
    Dir,
    Link(PathBuf),
}

/// The files of a test: built once, then read.
#[derive(Clone, Debug, Default)]
pub(crate) struct MemFs {
    nodes: Arc<BTreeMap<PathBuf, Node>>,
}

impl MemFs {
    /// Adds the file `path` holding `text`, and its directories.
    #[must_use]
    pub(crate) fn file(self, path: &str, text: &str) -> Self {
        self.with(path, Node::File(text.as_bytes().to_vec()))
    }

    /// Adds the link `path` to `target`, an absolute path, and its directories.
    #[must_use]
    pub(crate) fn link(self, path: &str, target: &str) -> Self {
        self.with(path, Node::Link(PathBuf::from(target)))
    }

    fn with(mut self, path: &str, node: Node) -> Self {
        let nodes = Arc::make_mut(&mut self.nodes);
        for dir in Path::new(path).ancestors().skip(1) {
            nodes.entry(dir.to_path_buf()).or_insert(Node::Dir);
        }
        nodes.insert(PathBuf::from(path), node);
        self
    }

    /// `path` with every link in it followed; its last component's too when `last` is set.
    fn resolve(&self, path: &Path, last: bool) -> io::Result<PathBuf> {
        let components: Vec<Component<'_>> = path.components().collect();
        let mut at = PathBuf::new();
        for (i, c) in components.iter().enumerate() {
            // `..` leaves the directory reached so far, its links already followed.
            if *c == Component::ParentDir {
                at.pop();
                continue;
            }
            at.push(c);
            let follow = last || i + 1 < components.len();
            // A loop of links ends when the hops pass the tree's size.
            for _ in 0..=self.nodes.len() {
                match self.nodes.get(&at) {
                    Some(Node::Link(target)) if follow => at.clone_from(target),
                    Some(_) => break,
                    None => return Err(io::ErrorKind::NotFound.into()),
                }
            }
        }
        Ok(at)
    }

    fn node(&self, path: &Path, last: bool) -> io::Result<(&Node, PathBuf)> {
        let at = self.resolve(path, last)?;
        let node = self.nodes.get(&at).ok_or(io::ErrorKind::NotFound)?;
        Ok((node, at))
    }
}

impl Descriptors for MemFs {
    type Descriptor<'a> = ();

    fn library_descriptor(_: &LibraryFd<'_>) {}
}

// No call of a `MemFs` waits, so any threads part schedules it.
impl<T: Threads> Scheduled<T> for MemFs {}

/// An open file of a [`MemFs`]: none exists, since `open` is unsupported. The contract's bounds
/// are met by matching on no value.
#[derive(Debug)]
pub(crate) enum MemFile {}

/// An open directory of a [`MemFs`]: none exists either.
#[derive(Debug)]
pub(crate) enum MemDir {}

impl Leak for MemFile {}
impl Leak for MemDir {}

impl AsDescriptor<MemFs> for MemFile {
    fn as_descriptor(&self) {}
}

impl AsDescriptor<MemFs> for MemDir {
    fn as_descriptor(&self) {}
}

foreign_part! { part: MemFs, resources: [MemFile, MemDir] }

impl Fs for MemFs {
    type File = MemFile;
    type Dir = MemDir;

    fn reach(&self) -> Reach {
        // SAFETY: every call is answered from the tree in memory; none reaches a device.
        unsafe { Reach::simulated_by::<Self>() }
    }

    fn read(&self, path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
        match self.node(path.as_ref(), true)? {
            (Node::File(bytes), _) => Ok(bytes.clone()),
            _ => Err(io::ErrorKind::IsADirectory.into()),
        }
    }

    fn metadata(&self, path: impl AsRef<Path>) -> io::Result<Metadata> {
        let (node, at) = self.node(path.as_ref(), true)?;
        let (len, kind) = match node {
            Node::File(bytes) => (bytes.len() as u64, FileKind::File),
            _ => (0, FileKind::Dir),
        };
        let ino = self.nodes.keys().position(|k| *k == at).unwrap_or(0) as u64;
        Ok(Metadata::new(len, kind, FileId::new(0, ino)))
    }

    fn read_link(&self, path: impl AsRef<Path>) -> io::Result<PathBuf> {
        match self.node(path.as_ref(), false)? {
            (Node::Link(target), _) => Ok(target.clone()),
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use worldports::{FileKind, Fs};

    use super::MemFs;

    #[test]
    fn a_link_is_followed_in_every_component_but_read_links_last() {
        let fs = MemFs::default()
            .file("/sys/devices/pci0/0000:01:00.0/vendor", "0x15b3\n")
            .link(
                "/sys/devices/pci0/0000:01:00.0/driver",
                "/sys/bus/pci/drivers/mlx5_core",
            )
            .file("/sys/bus/pci/drivers/mlx5_core/module", "")
            .link(
                "/sys/class/net/ens1/device",
                "/sys/devices/pci0/0000:01:00.0",
            );
        assert_eq!(
            fs.read_to_string("/sys/class/net/ens1/device/vendor")
                .ok()
                .as_deref(),
            Some("0x15b3\n")
        );
        assert_eq!(
            fs.read_link("/sys/class/net/ens1/device/driver").ok(),
            Some("/sys/bus/pci/drivers/mlx5_core".into())
        );
        assert!(fs.metadata("/sys/class/net/ens1").is_ok());
        assert!(fs.metadata("/sys/class/net/ens2").is_err());
        assert_eq!(
            fs.read_to_string("/sys/class/net/ens1/device/../0000:01:00.0/vendor")
                .ok()
                .as_deref(),
            Some("0x15b3\n"),
            "`..` leaves the link's target, as the kernel's walk does"
        );
    }

    #[test]
    fn a_files_metadata_is_its_length_and_kind() {
        let fs = MemFs::default()
            .file("/proc/driver/onload/version", "onload_version: 9.1.0.24\n")
            .file("/proc/driver/onload/other", "");
        let file = fs.metadata("/proc/driver/onload/version").expect("a file");
        assert_eq!(file.len, 25);
        assert_eq!(file.kind, FileKind::File);
        let dir = fs.metadata("/proc/driver/onload").expect("its directory");
        assert_eq!(dir.kind, FileKind::Dir);
        assert_ne!(
            file.id,
            fs.metadata("/proc/driver/onload/other").expect("a file").id,
            "two paths, two files"
        );
    }
}
