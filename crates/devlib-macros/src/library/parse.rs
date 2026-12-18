//! What a `library!` block says, read from its `key: value` grammar.

use proc_macro2::TokenStream as Tokens;
use quote::{quote, quote_spanned};
use syn::{LitInt, LitStr, Path};

use crate::value::{Block, Value};

/// The codes an entry may list as `environmental`: the errno names that have one number on
/// every Linux architecture.
pub(super) const ERRNO: [(&str, i32); 12] = [
    ("EPERM", 1),
    ("ENOENT", 2),
    ("EIO", 5),
    ("ENXIO", 6),
    ("EAGAIN", 11),
    ("ENOMEM", 12),
    ("EACCES", 13),
    ("EFAULT", 14),
    ("EBUSY", 16),
    ("ENODEV", 19),
    ("EINVAL", 22),
    ("ENOSPC", 28),
];

pub(super) const KEYS: &str =
    "name, family, sonames, needs, version, compare, resolve, resolve_per_device, nodes, requires";
pub(super) const VERSION_KEYS: &str = "function or functions, read, on, moves_ownership, fails, environmental, may_wait; or nodes, release; or pinned";
pub(super) const GETTER_KEYS: &str =
    "getter, ask, takes_version, on, moves_ownership, fails, environmental, may_wait";

/// What a row says of the call beside its name and how it is made.
pub(super) struct Facts {
    pub(super) fails: Tokens,
    pub(super) codes: Vec<(String, i32)>,
    pub(super) may_wait: bool,
}

/// One object of the library.
pub(super) struct Soname {
    pub(super) name: LitStr,
    pub(super) witness: Option<LitStr>,
    pub(super) version: Option<LitStr>,
}

/// One file the library's own files use and do not record.
pub(super) struct Need {
    pub(super) name: LitStr,
    pub(super) optional: bool,
}

pub(super) enum Version {
    /// The release the declaration names: nothing is called.
    Pinned(LitStr),
    Function {
        name: LitStr,
        read: Path,
        facts: Facts,
    },
    Pair {
        names: [LitStr; 2],
        read: Path,
        facts: Facts,
    },
    Nodes {
        nodes: Vec<(LitStr, LitStr)>,
        release: Option<LitInt>,
    },
}

pub(super) struct Getter {
    pub(super) name: LitStr,
    pub(super) ask: Path,
    pub(super) takes_version: bool,
    pub(super) on_device: bool,
    pub(super) facts: Facts,
}

pub(super) enum Resolve {
    Dlsym,
    Dlvsym,
    Getter(Getter),
}

/// The facts every row of a call gives: `on`, `moves_ownership`, `fails` and what follows it.
/// Returns whether the call is made on a device.
pub(super) fn facts(
    row: &mut Block,
    what: &str,
    may_be_on_device: bool,
) -> syn::Result<(Facts, bool)> {
    let on = row.require("on", what)?;
    let on_device = if on.is_word("none") {
        false
    } else if may_be_on_device && on.is_word("device") {
        true
    } else if may_be_on_device {
        return Err(syn::Error::new(on.span(), "`on` is `none` or `device`"));
    } else {
        return Err(syn::Error::new(
            on.span(),
            "`on` is `none`: the call is made on nothing",
        ));
    };
    let moves = row.require("moves_ownership", what)?;
    let span = moves.span();
    if moves.into_bool("moves_ownership")? {
        return Err(syn::Error::new(
            span,
            "a call made while a library opens creates and destroys nothing: `moves_ownership: false`",
        ));
    }
    let fails = row.require("fails", what)?;
    let fails = if fails.is_word("never") {
        quote!(::devlib::__private::worldports::CannotFail)
    } else {
        let span = fails.span();
        let refused = || syn::Error::new(span, "`fails` is `never` or `{ code: returned }`");
        let Value::Block(mut how) = fails else {
            return Err(refused());
        };
        if !how.take("code").is_some_and(|c| c.is_word("returned")) {
            return Err(refused());
        }
        how.finish("`fails`", "code")?;
        quote!(::devlib::__private::worldports::ByCode)
    };
    let mut codes = Vec::new();
    if let Some(list) = row.take("environmental") {
        for code in list.into_list("environmental")? {
            let name = code.into_name("a code")?;
            let known = ERRNO.iter().find(|(n, _)| name.is_ident(n));
            let Some(&(n, number)) = known else {
                let names: Vec<_> = ERRNO.iter().map(|(n, _)| *n).collect();
                return Err(syn::Error::new_spanned(
                    &name,
                    format!("not a code this macro knows: {}", names.join(", ")),
                ));
            };
            codes.push((n.to_owned(), number));
        }
    }
    let may_wait = match row.take("may_wait") {
        Some(v) => v.into_bool("may_wait")?,
        None => false,
    };
    Ok((
        Facts {
            fails,
            codes,
            may_wait,
        },
        on_device,
    ))
}

pub(super) fn parse_sonames(value: Value) -> syn::Result<Vec<Soname>> {
    let mut sonames = Vec::new();
    for item in value.into_list("sonames")? {
        sonames.push(match item {
            Value::Str(name) => Soname {
                name,
                witness: None,
                version: None,
            },
            Value::Block(mut b) => {
                let name = b.require("soname", "a soname")?.into_str("soname")?;
                let witness = b.take("witness").map(|v| v.into_str("witness")).transpose()?;
                let version = b.take("version").map(|v| v.into_str("version")).transpose()?;
                b.finish("a soname", "soname, witness, version")?;
                Soname {
                    name,
                    witness,
                    version,
                }
            }
            other => {
                return Err(syn::Error::new(
                    other.span(),
                    "a soname is a string, or `{ soname: \"..\", witness: \"..\", version: \"..\" }`",
                ));
            }
        });
    }
    Ok(sonames)
}

/// The files of `needs`, after the sonames: each a soname and no path, none written twice, none
/// a soname of the library's own.
pub(super) fn parse_needs(value: Value, sonames: Option<&[Soname]>) -> syn::Result<Vec<Need>> {
    let span = value.span();
    let mut needs: Vec<Need> = Vec::new();
    for item in value.into_list("needs")? {
        let need = match item {
            Value::Str(name) => Need {
                name,
                optional: false,
            },
            Value::Block(mut b) => {
                let name = b.require("soname", "a needed file")?.into_str("soname")?;
                let optional = match b.take("optional") {
                    Some(v) => v.into_bool("optional")?,
                    None => false,
                };
                b.finish("a needed file", "soname, optional")?;
                Need { name, optional }
            }
            other => {
                return Err(syn::Error::new(
                    other.span(),
                    "a needed file is a soname, or `{ soname: \"..\", optional: true }`",
                ));
            }
        };
        let text = need.name.value();
        let refuse = |why: &str| Err(syn::Error::new(need.name.span(), why));
        if text.contains('/') {
            return refuse(
                "a needed file is named by its soname, not by a path: the loader finds it as it finds the library's own",
            );
        }
        if needs.iter().any(|n| n.name.value() == text) {
            return refuse("this file is listed twice in `needs`");
        }
        if sonames.is_some_and(|all| all.iter().any(|s| s.name.value() == text)) {
            return refuse(
                "this file is one of the library's `sonames`, which are in its set already: `needs` lists the others",
            );
        }
        needs.push(need);
    }
    if needs.is_empty() {
        return Err(syn::Error::new(
            span,
            "`needs` lists at least one file: a library whose files load alone leaves the key out",
        ));
    }
    Ok(needs)
}

pub(super) fn parse_version(value: Value) -> syn::Result<Version> {
    let what = "`version`";
    let mut row = value.into_block("version")?;
    if row.has("pinned") {
        let release = row.require("pinned", what)?.into_str("pinned")?;
        let text = release.value();
        let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        if !text.split('.').all(digits) {
            return Err(syn::Error::new(
                release.span(),
                "a pinned version is a release, digits and dots: \"26.01\"",
            ));
        }
        row.finish(what, VERSION_KEYS)?;
        return Ok(Version::Pinned(release));
    }
    if row.has("nodes") {
        let mut nodes = Vec::new();
        for node in row.require("nodes", what)?.into_list("nodes")? {
            let mut node = node.into_block("a node")?;
            nodes.push((
                node.require("node", "a node")?.into_str("node")?,
                node.require("witness", "a node")?.into_str("witness")?,
            ));
            node.finish("a node", "node, witness")?;
        }
        let release = match row.take("release") {
            None => None,
            Some(release) => {
                let mut release = release.into_block("release")?;
                let part = release
                    .require("file_name_part", "`release`")?
                    .into_int("file_name_part")?;
                release.finish("`release`", "file_name_part")?;
                Some(part)
            }
        };
        row.finish(what, VERSION_KEYS)?;
        return Ok(Version::Nodes { nodes, release });
    }
    let pair = row.take("functions");
    let one = row.take("function");
    let read = row.require("read", what)?.into_name("read")?;
    let (facts, _) = facts(&mut row, what, false)?;
    let span = row.span;
    row.finish(what, VERSION_KEYS)?;
    match (one, pair) {
        (Some(name), None) => Ok(Version::Function {
            name: name.into_str("function")?,
            read,
            facts,
        }),
        (None, Some(names)) => {
            let span = names.span();
            let names: Vec<_> = names
                .into_list("functions")?
                .into_iter()
                .map(|n| n.into_str("a function"))
                .collect::<syn::Result<_>>()?;
            let names: [LitStr; 2] = names.try_into().map_err(|_| {
                syn::Error::new(span, "`functions` names the two functions read together")
            })?;
            Ok(Version::Pair { names, read, facts })
        }
        _ => Err(syn::Error::new(
            span,
            "`version` names one of `function`, `functions`, `nodes` or `pinned`",
        )),
    }
}

pub(super) fn parse_resolve(value: Value, key: &str) -> syn::Result<Resolve> {
    if value.is_word("dlsym") {
        return Ok(Resolve::Dlsym);
    }
    if value.is_word("dlvsym") {
        return Ok(Resolve::Dlvsym);
    }
    let span = value.span();
    let Value::Block(mut row) = value else {
        return Err(syn::Error::new(
            span,
            format!("`{key}` is `dlsym`, `dlvsym` or a getter's row: `{{ getter: \"..\", .. }}`"),
        ));
    };
    let what = "a getter's row";
    let name = row.require("getter", what)?.into_str("getter")?;
    let ask = row.require("ask", what)?.into_name("ask")?;
    let takes_version = row
        .require("takes_version", what)?
        .into_bool("takes_version")?;
    let (facts, on_device) = facts(&mut row, what, true)?;
    row.finish(what, GETTER_KEYS)?;
    Ok(Resolve::Getter(Getter {
        name,
        ask,
        takes_version,
        on_device,
        facts,
    }))
}

pub(super) fn parse_compare(value: Value, root: &Tokens) -> syn::Result<Tokens> {
    if value.is_word("minimum") {
        return Ok(quote!(#root::decl::Comparison::Minimum));
    }
    if value.is_word("report") {
        return Ok(quote!(#root::decl::Comparison::Report));
    }
    let refused = "`compare` is `minimum`, `report`, `{ line: { major: 3, minor: 6 } }` or `{ matches: <function> }`";
    let span = value.span();
    let Value::Block(mut how) = value else {
        return Err(syn::Error::new(span, refused));
    };
    let compare = if let Some(line) = how.take("line") {
        let mut line = line.into_block("line")?;
        let major = line.require("major", "`line`")?.into_int("major")?;
        let minor = line.require("minor", "`line`")?.into_int("minor")?;
        line.finish("`line`", "major, minor")?;
        quote!(#root::decl::Comparison::Line { major: #major, minor: #minor })
    } else if let Some(expected) = how.take("matches") {
        let expected = expected.into_name("matches")?;
        quote!(#root::decl::Comparison::Match { expected: #expected })
    } else {
        return Err(syn::Error::new(span, refused));
    };
    how.finish("`compare`", "line or matches")?;
    Ok(compare)
}

/// The rows of `requires`: each capability and the version it requires.
pub(super) fn parse_requires(value: Value, root: &Tokens) -> syn::Result<Vec<(LitStr, Tokens)>> {
    let mut rows = Vec::new();
    for row in value.into_list("requires")? {
        let mut row = row.into_block("a row")?;
        let capability = row.require("capability", "a row")?.into_str("capability")?;
        let mut required = row.require("required", "a row")?.into_block("required")?;
        let span = required.span;
        let version = if let Some(v) = required.take("release") {
            let v = v.into_str("release")?;
            quote_spanned!(v.span()=> #root::Version::release(#v))
        } else if let Some(v) = required.take("number") {
            let v = v.into_int("number")?;
            quote_spanned!(v.span()=> #root::Version::number(#v))
        } else if let Some(v) = required.take("node") {
            let v = v.into_str("node")?;
            quote_spanned!(v.span()=> #root::Version::node(#v))
        } else {
            return Err(syn::Error::new(
                span,
                "`required` is `{ release: \"1.1\" }`, `{ number: 12020 }` or `{ node: \"IBVERBS_1.8\" }`",
            ));
        };
        required.finish("`required`", "release, number or node")?;
        row.finish("a row", "capability, required")?;
        rows.push((capability, version));
    }
    Ok(rows)
}
