//! The source lane's two checks, for every family: a family's `tests/doors.txt` against its
//! catalogue, and against the library's source where that is installed.
//!
//! The list has four kinds of line, and `#` comments:
//!
//! ```text
//! scope <directory> [<directory> ..]
//! door  <owner> | <row> | <file>:<line> | <text on that line>
//! calls <callback type> | <pattern> [| <pattern> ..]
//! sites <pattern> | <file> | <every line of the file that holds the pattern>
//! ```
//!
//! `scope` names the directories of the library's source the lane searches, every `.c` and
//! `.h` file under them. A `door` says a row can run an owner's callbacks because its code
//! reaches that line. `calls` gives, for a callback type the catalogue declares, every
//! spelling by which the library calls a function of that type. `sites` pins, for one pattern
//! and one file, the lines that hold it: **every file in scope that holds a pattern has its
//! `sites` line**, so a call site added in a file nobody listed fails as one added in a file
//! somebody did.
//!
//! What the lane cannot see: a callback copied into a local variable or another field and
//! called under that name, a call a macro writes, and whether a pinned place is reachable
//! from a row. It forces a person to read every place a known spelling appears; a compiler's
//! view of the source (every call whose callee has the callback's type) is what would find
//! the rest.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::abi::{Callback, Prototype};
use crate::callbacks::Dispatcher;

struct Door<'a> {
    owner: &'a str,
    row: &'a str,
    file: &'a str,
    line: usize,
    text: &'a str,
}

/// A family's parsed `doors.txt`.
pub struct Doors<'a> {
    scope: Vec<&'a str>,
    doors: Vec<Door<'a>>,
    /// Per callback type, the spellings it is called by.
    calls: BTreeMap<&'a str, Vec<&'a str>>,
    /// Per pattern, per file, the pinned lines.
    sites: BTreeMap<&'a str, BTreeMap<&'a str, BTreeSet<usize>>>,
}

fn parts<'a>(rest: &'a str, n: usize, line: &str) -> Vec<&'a str> {
    let got: Vec<&str> = rest.splitn(n, " | ").map(str::trim).collect();
    assert_eq!(got.len(), n, "doors.txt: {n} parts in `{line}`");
    got
}

impl<'a> Doors<'a> {
    /// Reads a list.
    ///
    /// # Panics
    ///
    /// Where a line is none of the four kinds, or is malformed.
    #[must_use]
    pub fn parse(list: &'a str) -> Self {
        let mut this = Self {
            scope: Vec::new(),
            doors: Vec::new(),
            calls: BTreeMap::new(),
            sites: BTreeMap::new(),
        };
        for line in list.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("scope ") {
                this.scope.extend(rest.split_whitespace());
            } else if let Some(rest) = line.strip_prefix("door ") {
                let p = parts(rest, 4, line);
                let (file, at) = p[2].rsplit_once(':').expect("file:line");
                this.doors.push(Door {
                    owner: p[0],
                    row: p[1],
                    file,
                    line: at.parse().expect("a line number"),
                    text: p[3],
                });
            } else if let Some(rest) = line.strip_prefix("calls ") {
                let mut p = rest.split(" | ").map(str::trim);
                let name = p.next().expect("a callback type");
                let patterns: Vec<&str> = p.collect();
                assert!(!patterns.is_empty(), "doors.txt: no pattern in `{line}`");
                assert!(
                    this.calls.insert(name, patterns).is_none(),
                    "doors.txt: two `calls` lines for {name}"
                );
            } else if let Some(rest) = line.strip_prefix("sites ") {
                let p = parts(rest, 3, line);
                let lines = p[2]
                    .split_whitespace()
                    .map(|n| n.parse().expect("a line number"))
                    .collect();
                let old = this.sites.entry(p[0]).or_default().insert(p[1], lines);
                assert!(old.is_none(), "doors.txt: two `sites` lines for `{line}`");
            } else {
                panic!("doors.txt: `{line}` is none of `scope`, `door`, `calls`, `sites`");
            }
        }
        this
    }

    /// Holds the catalogue and the list to each other, on any machine: every `(owner, row)`
    /// a row declares has a line of source behind it and every pinned line is declared; every
    /// callback type the catalogue declares has its spellings; every spelling has its sites.
    /// It answers one line of what it compared.
    ///
    /// # Panics
    ///
    /// Where the two differ, with what differs.
    #[must_use]
    pub fn assert_catalogue(
        &self,
        rows: &[Prototype],
        dispatchers: &[Dispatcher],
        callbacks: &[&[Callback]],
    ) -> String {
        let pinned: BTreeSet<(&str, &str)> = self.doors.iter().map(|d| (d.owner, d.row)).collect();
        let mut declared = BTreeSet::new();
        let mut silent = 0;
        for row in rows {
            match row.dispatches {
                Some([]) => silent += 1,
                Some(owners) => declared.extend(owners.iter().map(|owner| (*owner, row.name))),
                None => {}
            }
        }
        let unread: Vec<_> = declared.difference(&pinned).collect();
        assert!(
            unread.is_empty(),
            "rows that say `dispatches:` with no line of source in doors.txt: {unread:?}"
        );
        let undeclared: Vec<_> = pinned.difference(&declared).collect();
        assert!(
            undeclared.is_empty(),
            "doors.txt has a line for a row that does not say `dispatches:` its owner: \
             {undeclared:?}"
        );
        let owners: BTreeSet<&str> = dispatchers.iter().map(|d| d.name).collect();
        assert!(pinned.iter().all(|(owner, _)| owners.contains(owner)));
        let types: BTreeSet<&str> = callbacks
            .iter()
            .flat_map(|g| g.iter())
            .map(|c| c.name)
            .collect();
        let named: BTreeSet<&str> = self.calls.keys().copied().collect();
        let unspelled: Vec<_> = types.difference(&named).collect();
        assert!(
            unspelled.is_empty(),
            "callback types the catalogue declares with no `calls` line in doors.txt (how does \
             the library call each?): {unspelled:?}"
        );
        let unknown: Vec<_> = named.difference(&types).collect();
        assert!(
            unknown.is_empty(),
            "doors.txt has a `calls` line for a type the catalogue does not declare: {unknown:?}"
        );
        let unpinned: Vec<_> = self
            .calls
            .values()
            .flatten()
            .filter(|pattern| !self.sites.contains_key(*pattern))
            .collect();
        assert!(
            unpinned.is_empty(),
            "spellings of a callback's call with no `sites` line: {unpinned:?}"
        );
        format!(
            "doors: {} rows dispatch ({} owner and row pairs, {} lines of source); {silent} rows \
             say `dispatches: none`; {} callback types, {} spellings",
            declared
                .iter()
                .map(|(_, row)| row)
                .collect::<BTreeSet<_>>()
                .len(),
            declared.len(),
            self.doors.len(),
            types.len(),
            self.sites.len(),
        )
    }

    /// Holds the list to the source under `root`: each door's line holds its text, and each
    /// pattern is found, in every file of the scope, at exactly the pinned lines. It answers
    /// one line of what it compared.
    ///
    /// # Panics
    ///
    /// Where the source differs, with each difference and the `sites` lines the source would
    /// give; where a directory of the scope cannot be read.
    #[must_use]
    pub fn assert_source(&self, root: &Path) -> String {
        let mut files: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for dir in &self.scope {
            gather(root, &root.join(dir), &mut files);
        }
        let mut wrong = Vec::new();
        for door in &self.doors {
            let lines = files
                .entry(door.file.to_owned())
                .or_insert_with(|| read(&root.join(door.file)));
            if !lines
                .get(door.line - 1)
                .is_some_and(|l| l.contains(door.text))
            {
                wrong.push(format!(
                    "{}:{} no longer holds `{}` ({} through {})",
                    door.file, door.line, door.text, door.owner, door.row
                ));
            }
        }
        let mut compared = 0;
        for (pattern, pinned) in &self.sites {
            let mut found: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
            for (file, lines) in &files {
                let at: BTreeSet<usize> = lines
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| l.contains(pattern))
                    .map(|(i, _)| i + 1)
                    .collect();
                if !at.is_empty() {
                    found.insert(file, at);
                }
            }
            compared += found.len();
            if &found != pinned {
                let mut now = String::new();
                for (file, at) in &found {
                    let at: Vec<String> = at.iter().map(ToString::to_string).collect();
                    let _ = writeln!(now, "sites {pattern} | {file} | {}", at.join(" "));
                }
                wrong.push(format!(
                    "`{pattern}` is not where the list has it. The source gives:\n{now}"
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "the source differs from doors.txt; read each place and say which rows reach it:\n{}",
            wrong.join("\n")
        );
        format!(
            "doors: {} lines and {} patterns in {} files ({} files searched) match the source at {}",
            self.doors.len(),
            self.sites.len(),
            compared,
            files.len(),
            root.display()
        )
    }
}

fn read(path: &Path) -> Vec<String> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Every `.c` and `.h` file under `dir`, by its path from `root`.
fn gather(root: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<String>>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            gather(root, &path, files);
        } else if path.extension().is_some_and(|x| x == "c" || x == "h") {
            let name = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            files.insert(name, read(&path));
        }
    }
}
