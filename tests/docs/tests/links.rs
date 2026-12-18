//! Every link of the documents: none is relative, since a relative link is dead where crates.io
//! shows a README, and one into this repository names a file and a heading that exist.

use std::fs::{self, read_to_string};
use std::path::{Path, PathBuf};

const HERE: &str = "https://github.com/serle/devlib";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The README, the guide and each crate's README.
fn documents() -> Vec<PathBuf> {
    let list = |at: &str| {
        let entries = fs::read_dir(root().join(at)).expect("a folder of the repository");
        entries.map(|entry| entry.expect("an entry").path())
    };
    let mut all = vec![root().join("README.md")];
    all.extend(list("docs/guide"));
    all.extend(list("crates").map(|path| path.join("README.md")));
    all
}

/// The text outside fenced blocks.
fn prose(text: &str) -> String {
    let mut fenced = false;
    let mut kept = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

/// The anchors GitHub gives a document's headings.
fn anchors(text: &str) -> Vec<String> {
    let headings = text.lines().filter(|line| line.starts_with('#'));
    headings
        .map(|line| {
            let title = line.trim_start_matches('#').trim().to_lowercase();
            let kept = title.chars().filter_map(|c| match c {
                ' ' => Some('-'),
                '-' | '_' => Some(c),
                _ => c.is_alphanumeric().then_some(c),
            });
            kept.collect()
        })
        .collect()
}

/// What is wrong with `link`, as it stands in a document whose prose is `text`.
fn fault(link: &str, text: &str) -> Option<&'static str> {
    if let Some(anchor) = link.strip_prefix('#') {
        let found = anchors(text).iter().any(|a| a == anchor);
        return (!found).then_some("no such heading here");
    }
    let Some(rest) = link.strip_prefix(HERE) else {
        return (!link.starts_with("https://")).then_some("a relative link");
    };
    let path = ["/blob/main/", "/tree/main/"]
        .iter()
        .find_map(|under| rest.strip_prefix(under))?;
    let (path, anchor) = path.split_once('#').unwrap_or((path, ""));
    let target = root().join(path);
    if !target.exists() {
        return Some("no such file");
    }
    if anchor.is_empty() {
        return None;
    }
    let text = prose(&read_to_string(target).expect("a document"));
    let found = anchors(&text).iter().any(|a| a == anchor);
    (!found).then_some("no such heading there")
}

#[test]
fn every_link_is_absolute_and_leads_somewhere() {
    let mut faults = Vec::new();
    let mut links = 0;
    for document in documents() {
        let name = document.display();
        let text = read_to_string(&document).unwrap_or_else(|e| panic!("{name}: {e}"));
        let text = prose(&text);
        for after in text.split("](").skip(1) {
            let link = after.split(')').next().unwrap_or_default();
            links += 1;
            if let Some(why) = fault(link, &text) {
                faults.push(format!("{name}: {link}: {why}"));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    assert!(links > 50, "the documents were read: {links} links");
}
