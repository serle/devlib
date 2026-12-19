//! A family's installed C headers, and what is checked against them with the host's C
//! compiler.

use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, io};

use crate::abi::{Callback, Prototype, Type, callbacks, facts, probe, prototypes};

/// Why a check against the headers did not run: no C compiler, or no header.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Skipped(pub String);

/// A family's installed headers, and how the host's C compiler is given them.
#[derive(Clone, Copy, Debug)]
pub struct Headers<'a> {
    /// The family, in lower case: the stem of each file a check writes.
    pub family: &'a str,
    /// Where a check writes its files: the test's `env!("CARGO_TARGET_TMPDIR")`.
    pub dir: &'a Path,
    /// Each header as in an `#include`: `<infiniband/verbs.h>`.
    pub headers: &'a [&'a str],
    /// The compiler's flags for them: none, or what the library's `pkg-config` file gives.
    pub flags: &'a [String],
}

/// A check's C file, removed when the check is done with it.
struct Source(PathBuf);

impl Drop for Source {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The compiler flags `pkg-config` gives for `package`.
///
/// # Errors
///
/// [`Skipped`] where there is no `pkg-config`, or it does not know the package: the headers
/// are not installed.
pub fn pkg_config(package: &str) -> Result<Vec<String>, Skipped> {
    let unknown = || {
        Skipped(format!(
            "pkg-config knows no {package}: the headers are not installed"
        ))
    };
    let said = Command::new("pkg-config")
        .args(["--cflags", package])
        .output()
        .map_err(|_| unknown())?;
    if !said.status.success() {
        return Err(unknown());
    }
    Ok(String::from_utf8_lossy(&said.stdout)
        .split_whitespace()
        .map(str::to_owned)
        .collect())
}

impl Headers<'_> {
    /// Runs the C compiler (`$CC`, or `cc`) with the family's flags and `args`.
    fn cc(&self, args: &[&dyn AsRef<std::ffi::OsStr>]) -> Result<Output, Skipped> {
        let cc = env::var("CC").unwrap_or_else(|_| "cc".to_owned());
        let mut command = Command::new(&cc);
        command.args(self.flags);
        for arg in args {
            command.arg(arg);
        }
        command
            .output()
            .map_err(|e: io::Error| Skipped(format!("no C compiler `{cc}`: {e}")))
    }

    /// Writes `source` as a C file whose name starts with `<family>_<name>`.
    fn written(&self, name: &str, source: &str) -> Source {
        // A file of this call's own. Tests run side by side, and one that met another's file
        // half written would compile nothing and take an absent header for an installed one.
        static WRITTEN: AtomicU64 = AtomicU64::new(0);
        let (process, nth) = (process::id(), WRITTEN.fetch_add(1, Ordering::Relaxed));
        let file = self
            .dir
            .join(format!("{}_{name}_{process}_{nth}.c", self.family));
        fs::write(&file, source).expect("a check's C file is written");
        Source(file)
    }

    /// Whether every header is found.
    ///
    /// # Errors
    ///
    /// [`Skipped`], naming the compiler that is absent or the headers it does not find.
    pub fn installed(&self) -> Result<(), Skipped> {
        let source: String = self
            .headers
            .iter()
            .map(|header| format!("#include {header}\n"))
            .collect();
        let file = self.written("installed", &source);
        let found = self.cc(&[&"-E", &"-o", &"/dev/null", &file.0])?;
        if found.status.success() {
            Ok(())
        } else {
            Err(Skipped(format!(
                "{} not installed",
                match self.headers {
                    [one] => format!("{one} is"),
                    many => format!("{} are", many.join(", ")),
                }
            )))
        }
    }

    /// Builds `source` as the C program `<family>_<name>` with the family's flags, runs it,
    /// and answers what it printed.
    ///
    /// # Errors
    ///
    /// [`Skipped`] where the compiler or a header is absent.
    ///
    /// # Panics
    ///
    /// Where the program does not build, with the compiler's message, or does not run.
    pub fn run(&self, name: &str, source: &str) -> Result<String, Skipped> {
        self.installed()?;
        let file = self.written(name, source);
        // The process's own name: two test runs on one target directory never write and run
        // one file.
        let binary = self
            .dir
            .join(format!("{}_{name}_{}", self.family, process::id()));
        let built = self.cc(&[&"-o", &binary, &file.0])?;
        assert!(
            built.status.success(),
            "the probe does not build: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let said = Command::new(&binary).output().expect("the probe runs");
        let _ = fs::remove_file(&binary);
        Ok(String::from_utf8(said.stdout).expect("the probe prints text"))
    }

    /// Compares every type of `types` with the headers: a probe per group prints each size,
    /// alignment, field offset and constant as C has it, and each line is what Rust has. It
    /// answers how many lines were compared.
    ///
    /// # Errors
    ///
    /// [`Skipped`] where the compiler or a header is absent.
    ///
    /// # Panics
    ///
    /// At the first line that differs, showing both.
    pub fn layouts(&self, types: &[&[Type]]) -> Result<usize, Skipped> {
        self.installed()?;
        let mut lines = 0;
        for (group, types) in types.iter().enumerate() {
            let c = self.run(&format!("abi_{group}"), &probe(self.headers, types))?;
            let rust = facts(types);
            for (ours, theirs) in rust.lines().zip(c.lines()) {
                assert_eq!(ours, theirs, "Rust on the left, the headers on the right");
            }
            assert_eq!(rust.lines().count(), c.lines().count());
            lines += rust.lines().count();
        }
        Ok(lines)
    }

    /// Compiles [`prototypes`] of `rows` against the headers, and answers how many rows were
    /// compared.
    ///
    /// # Errors
    ///
    /// [`Skipped`] where the compiler or a header is absent.
    ///
    /// # Panics
    ///
    /// Where the compiler refuses a row: the row's signature is not the header's prototype.
    /// The message is the compiler's, which shows the row's line.
    pub fn prototypes(
        &self,
        types: &[&[Type]],
        spelled: &[(&str, &str)],
        rows: &[Prototype],
    ) -> Result<usize, Skipped> {
        self.installed()?;
        let types: Vec<Type> = types
            .iter()
            .flat_map(|group| group.iter().copied())
            .collect();
        let source = prototypes(self.headers, &types, spelled, rows);
        let file = self.written("prototypes", &source);
        let checked = self.cc(&[
            &"-fsyntax-only",
            &"-Werror=incompatible-pointer-types",
            &"-Werror=int-conversion",
            &"-Werror=implicit-function-declaration",
            &file.0,
        ])?;
        assert!(
            checked.status.success(),
            "a row's signature is not the header's prototype:\n{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        Ok(rows.len())
    }

    /// Compiles [`callbacks`] of `called` against the headers, and answers how many function
    /// types were compared.
    ///
    /// # Errors
    ///
    /// [`Skipped`] where the compiler or a header is absent.
    ///
    /// # Panics
    ///
    /// Where the compiler refuses a type: the Rust alias is not the header's `typedef`. The
    /// message is the compiler's, which shows the type's line.
    pub fn callbacks(
        &self,
        types: &[&[Type]],
        spelled: &[(&str, &str)],
        called: &[&[Callback]],
    ) -> Result<usize, Skipped> {
        self.installed()?;
        let types: Vec<Type> = types
            .iter()
            .flat_map(|group| group.iter().copied())
            .collect();
        let called: Vec<Callback> = called
            .iter()
            .flat_map(|group| group.iter().copied())
            .collect();
        let source = callbacks(self.headers, &types, spelled, &called);
        let file = self.written("callbacks", &source);
        let checked = self.cc(&[
            &"-fsyntax-only",
            &"-Werror=incompatible-pointer-types",
            &"-Werror=int-conversion",
            &file.0,
        ])?;
        assert!(
            checked.status.success(),
            "a function type is not the header's:\n{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        Ok(called.len())
    }
}
