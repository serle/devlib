//! The union of rows under real linkers: `tests/linkers` holds two
//! consumer crates, `alpha` (row 1.1.0) and `beta` (row 1.3.0), and a binary that links alpha for
//! its table and beta for a function that never touches its table. Built in release with
//! `--gc-sections`, under rust-lld (rustc's default), GNU ld (bfd), the system's lld and mold,
//! with and without `-z start-stop-gc`, and with fat and thin LTO, every row must reach the fold;
//! without beta, only alpha's. Each build's `.comment` names the
//! linker that ran; a linker absent from the host is skipped, and says so.

use std::path::{Path, PathBuf};
use std::process::Command;

use devlib::__private::fixtures::harness;

/// The linker a build asks for, and how its output's `.comment` shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Linker {
    /// rustc's own rust-lld: `Linker: LLD` without a distribution's name.
    RustLld,
    /// GNU ld through `cc`: no `Linker:` line.
    Bfd,
    /// The system's `ld.lld` through `cc -fuse-ld=lld`.
    SystemLld,
    /// mold through `cc -fuse-ld=mold`: a `mold` line.
    Mold,
}

impl Linker {
    fn flags(self) -> &'static str {
        match self {
            Self::RustLld => "",
            Self::Bfd => "-C linker-features=-lld",
            Self::SystemLld => "-C linker-features=-lld -C link-arg=-fuse-ld=lld",
            Self::Mold => "-C linker-features=-lld -C link-arg=-fuse-ld=mold",
        }
    }

    /// The host program this linker needs, for the skip.
    fn program(self) -> Option<&'static str> {
        match self {
            Self::RustLld => None,
            Self::Bfd => Some("ld.bfd"),
            Self::SystemLld => Some("ld.lld"),
            Self::Mold => Some("mold"),
        }
    }

    /// Whether `comment`, the output's `.comment` section, shows this linker ran.
    fn ran(self, comment: &str) -> bool {
        let lld = comment
            .lines()
            .find(|l| l.contains("Linker: ") && l.contains("LLD"));
        let mold = comment.lines().any(|l| l.contains("mold "));
        match self {
            Self::Bfd => lld.is_none() && !mold,
            Self::Mold => mold,
            // rust-lld's line names LLVM's checkout; the system's names no checkout.
            Self::RustLld => lld.is_some_and(|l| l.contains("/llvm-project/")),
            Self::SystemLld => lld.is_some_and(|l| !l.contains("/llvm-project/")),
        }
    }
}

/// One build of the binary.
#[derive(Clone, Copy, Debug)]
struct Build {
    linker: Linker,
    start_stop_gc: bool,
    /// `CARGO_PROFILE_RELEASE_LTO`: `false`, `fat` or `thin`.
    lto: &'static str,
    beta: bool,
}

impl Build {
    fn name(self) -> String {
        format!(
            "{:?}{}{}{}",
            self.linker,
            if self.start_stop_gc {
                "-startstopgc"
            } else {
                ""
            },
            if self.lto == "false" {
                String::new()
            } else {
                format!("-{}lto", self.lto)
            },
            if self.beta { "-beta" } else { "" }
        )
    }

    /// Builds and runs the binary: its output, and the `.comment` of the executable.
    #[expect(
        clippy::print_stderr,
        reason = "a test says what it skipped, and what it found"
    )]
    fn run(self) -> Option<(String, String)> {
        if let Some(program) = self.linker.program()
            && Command::new(program).arg("--version").output().is_err()
        {
            eprintln!(
                "skipped: {} needs {program}, which this host lacks",
                self.name()
            );
            return None;
        }
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/linkers");
        let target =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("linkers-{}", self.name()));
        let mut flags = format!("{} -C link-arg=-Wl,--gc-sections", self.linker.flags());
        if self.start_stop_gc {
            flags.push_str(" -C link-arg=-Wl,-z,start-stop-gc");
        }
        let mut cargo = Command::new(option_env!("CARGO").unwrap_or("cargo"));
        cargo
            .args([
                "build",
                "--release",
                "--offline",
                "--quiet",
                "--manifest-path",
            ])
            .arg(project.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(&target)
            .env("RUSTFLAGS", flags.trim())
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env("CARGO_PROFILE_RELEASE_LTO", self.lto);
        if self.beta {
            cargo.args(["--features", "app/beta"]);
        }
        let out = cargo.output().expect("cargo runs");
        assert!(
            out.status.success(),
            "{}: the build failed:\n{}",
            self.name(),
            String::from_utf8_lossy(&out.stderr)
        );
        let app = target.join("release/app");
        let run = Command::new(&app)
            .env("LD_LIBRARY_PATH", harness::dir())
            .output()
            .expect("the binary runs");
        assert!(run.status.success(), "{}: the binary failed", self.name());
        let comment = Command::new("readelf")
            .args(["-p", ".comment"])
            .arg(&app)
            .output()
            .expect("readelf runs");
        Some((
            String::from_utf8_lossy(&run.stdout).into_owned(),
            String::from_utf8_lossy(&comment.stdout).into_owned(),
        ))
    }
}

const WITH_BETA: &str = "\
beta other 7
row alpha tick:count 10100
row beta tick:twice 10300
open FxUnion: found 10200, required 10300, set by tick:twice (beta)
alpha FxUnion: found 10200, required 10300, set by tick:twice (beta)
";

const WITHOUT_BETA: &str = "\
row alpha tick:count 10100
open ok, floor alpha
alpha ok 1
";

#[test]
fn every_row_survives_gc_sections_and_lto_under_each_linker() {
    let mut ran = Vec::new();
    for linker in [
        Linker::RustLld,
        Linker::Bfd,
        Linker::SystemLld,
        Linker::Mold,
    ] {
        let modes = [
            (false, "false"),
            (true, "false"),
            (false, "fat"),
            (false, "thin"),
        ];
        for (start_stop_gc, lto) in modes {
            for beta in [true, false] {
                let build = Build {
                    linker,
                    start_stop_gc,
                    lto,
                    beta,
                };
                let Some((out, comment)) = build.run() else {
                    continue;
                };
                assert!(
                    linker.ran(&comment),
                    "{}: another linker ran:\n{comment}",
                    build.name()
                );
                let expected = if beta { WITH_BETA } else { WITHOUT_BETA };
                assert_eq!(out, expected, "{}", build.name());
                ran.push(build.name());
            }
        }
    }
    eprintln!("linked and checked: {}", ran.join(", "));
    assert!(!ran.is_empty());
}

/// A non-PIE executable that takes a witness's address (`tests/linkers/nopie`) holds a canonical
/// PLT entry for it, an undefined symbol of its own, which the process's lookup answers in place
/// of the library's definition. That entry is no copy: the library
/// the executable links is bound in place, never refused as a second copy.
#[test]
fn a_non_pie_executables_plt_entry_for_the_witness_is_no_copy() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/linkers");
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("linkers-nopie");
    // The host's triple, named so that the flags reach the program and not the proc-macro.
    let triple = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    let flags = format!(
        "-C relocation-model=static -L native={}",
        harness::dir().display()
    );
    let out = Command::new(option_env!("CARGO").unwrap_or("cargo"))
        .args(["build", "--release", "--offline", "--quiet", "-p", "nopie"])
        .args(["--target", &triple, "--manifest-path"])
        .arg(project.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .env("RUSTFLAGS", flags)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "the build failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let program = target.join(&triple).join("release/nopie");
    let header = Command::new("readelf")
        .arg("-h")
        .arg(&program)
        .output()
        .expect("readelf runs");
    assert!(
        String::from_utf8_lossy(&header.stdout).contains("EXEC (Executable file)"),
        "a non-PIE executable"
    );
    let run = Command::new(&program)
        .env("LD_LIBRARY_PATH", harness::dir())
        .output()
        .expect("the program runs");
    assert!(run.status.success(), "the program failed");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "taken in executable true\nfound in executable true\nopen InProcess 10200\n"
    );
}
