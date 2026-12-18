//! Every declared interface, message, argument, constant and version equals the protocols' own
//! XML, committed beside this test with its licences. An undeclared event would be a silent
//! loss: only an event's declaration says whether a descriptor came with it.

use std::collections::BTreeMap;
use std::path::Path;

use devlib_wayland::wire::{Arg, ArgKind, Interface, Kind, Message};
use roxmltree::{Document, Node};

/// The XML files, by name.
fn files() -> BTreeMap<String, String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/protocols");
    std::fs::read_dir(dir)
        .expect("the committed protocols")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "xml"))
        .map(|path| {
            let name = path.file_name().expect("a name").to_string_lossy();
            let text = std::fs::read_to_string(&path).expect("a protocol file");
            (name.into_owned(), text)
        })
        .collect()
}

fn named<'a>(node: Node<'a, 'a>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    node.children().filter(move |n| n.has_tag_name(tag))
}

fn number(of: &str) -> u32 {
    of.strip_prefix("0x")
        .map_or_else(|| of.parse(), |hex| u32::from_str_radix(hex, 16))
        .expect("a number")
}

/// Whether `node` is in version `version` of its interface.
fn is_in(node: Node<'_, '_>, version: u32) -> bool {
    node.attribute("since")
        .is_none_or(|since| number(since) <= version)
}

fn kind(arg: Node<'_, '_>) -> ArgKind {
    let nullable = arg.attribute("allow-null") == Some("true");
    match arg.attribute("type").expect("an argument's type") {
        "int" => ArgKind::Int,
        "uint" => ArgKind::Uint,
        "string" if !nullable => ArgKind::String,
        "array" => ArgKind::Array,
        "object" if nullable => ArgKind::ObjectOrNull,
        "object" => ArgKind::Object,
        "new_id" if arg.attribute("interface").is_none() => ArgKind::Bound,
        "new_id" => ArgKind::NewId,
        "fixed" => ArgKind::Fixed,
        "fd" => ArgKind::Fd,
        other => panic!("no such kind is declared: {other}"),
    }
}

/// `message` is the XML's `opcode`th of its tag, with the same name and arguments.
fn compare(interface: &Interface, xml: &[Node<'_, '_>], message: &Message) {
    let at = format!("{}.{}", interface.name, message.name());
    let node = xml
        .get(usize::from(message.opcode))
        .unwrap_or_else(|| panic!("{at}: the XML has no opcode {}", message.opcode));
    assert_eq!(node.attribute("name"), Some(message.name()), "{at}: opcode");
    assert!(is_in(*node, interface.version), "{at}: too new");
    let args: Vec<_> = named(*node, "arg")
        .map(|a| (a.attribute("name").expect("a name"), kind(a)))
        .collect();
    let declared: Vec<_> = message
        .args
        .iter()
        .map(|&Arg { name, kind }| (name, kind))
        .collect();
    assert_eq!(declared, args, "{at}: arguments");
}

#[test]
fn the_declarations_are_the_xmls() {
    let files = files();
    let documents: BTreeMap<_, _> = files
        .iter()
        .map(|(name, text)| (name.as_str(), Document::parse(text).expect("XML")))
        .collect();
    for declared in Kind::ALL.iter().map(|kind| kind.interface()) {
        let root = documents[declared.file].root_element();
        let xml = named(root, "interface")
            .find(|i| i.attribute("name") == Some(declared.name))
            .unwrap_or_else(|| panic!("{} is not in {}", declared.name, declared.file));
        let offered = number(xml.attribute("version").expect("a version"));
        assert!(declared.version <= offered, "{}: version", declared.name);

        let requests: Vec<_> = named(xml, "request").collect();
        for request in declared.requests {
            compare(declared, &requests, request);
        }
        let events: Vec<_> = named(xml, "event").collect();
        for event in declared.events {
            compare(declared, &events, event);
        }
        // Every event of the version, not only those this crate reads.
        let due = events
            .iter()
            .filter(|e| is_in(**e, declared.version))
            .count();
        assert_eq!(declared.events.len(), due, "{}: every event", declared.name);

        for constants in declared.constants {
            let at = format!("{}.{}", declared.name, constants.name);
            let xml = named(xml, "enum")
                .find(|e| e.attribute("name") == Some(constants.name))
                .unwrap_or_else(|| panic!("{at} is not in the XML"));
            let values: Vec<_> = named(xml, "entry")
                .filter(|e| is_in(*e, declared.version))
                .map(|e| {
                    let name = e.attribute("name").expect("a name").to_uppercase();
                    (name, number(e.attribute("value").expect("a value")))
                })
                .collect();
            let declared: Vec<_> = constants
                .values
                .iter()
                .map(|&(name, value)| (name.to_owned(), value))
                .collect();
            assert_eq!(declared, values, "{at}");
        }
    }
}

#[test]
fn every_committed_protocol_is_used_and_carries_its_licence() {
    for (name, text) in files() {
        assert!(
            Kind::ALL.iter().any(|kind| kind.interface().file == name),
            "{name} declares nothing this crate speaks"
        );
        assert!(
            text.contains("Permission is hereby granted"),
            "{name}: licence"
        );
    }
}
