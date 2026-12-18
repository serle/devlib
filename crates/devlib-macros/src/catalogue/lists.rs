//! The parts of a catalogue that name codes beyond a row's own lists: the `code_lists:`
//! section, whose names stand for a whole list in a row, and a row's `poll:` key.

use syn::{Ident, LitInt};

use crate::Errors;
use crate::value::Value;

/// The lists `code_lists:` names, in the order written.
#[derive(Default)]
pub(super) struct CodeLists(Vec<(Ident, Vec<Ident>)>);

/// One word: a code's name, an argument's, a key's bare value.
pub(super) fn word(value: Value, key: &str) -> syn::Result<Ident> {
    let span = value.span();
    value
        .into_name(key)?
        .get_ident()
        .cloned()
        .ok_or_else(|| syn::Error::new(span, format!("`{key}` is one word")))
}

/// A `[..]` list of words.
pub(super) fn words(value: Value, key: &str) -> syn::Result<Vec<Ident>> {
    value
        .into_list(key)?
        .into_iter()
        .map(|v| word(v, key))
        .collect()
}

impl CodeLists {
    /// Reads `code_lists: { NAME: [CODE, ..], .. }`.
    pub(super) fn parse(value: Value, errors: &mut Errors) -> Self {
        let mut lists: Vec<(Ident, Vec<Ident>)> = Vec::new();
        let Some(block) = errors.keep(value.into_block("code_lists")) else {
            return Self(lists);
        };
        for (name, _, codes) in block.into_entries() {
            let what = name.to_string();
            let codes = errors.keep(words(codes, &what));
            lists.push((name, codes.unwrap_or_default()));
        }
        Self(lists)
    }

    /// The codes of a row's `key`: a list written out, or the name of one of these lists.
    pub(super) fn codes(&self, value: Value, key: &str) -> syn::Result<Vec<Ident>> {
        if let Value::Name(path) = &value
            && let Some(name) = path.get_ident()
        {
            return self
                .0
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, codes)| codes.clone())
                .ok_or_else(|| {
                    syn::Error::new(
                        name.span(),
                        format!(
                            "`{key}: {name}` names no list of `code_lists`: write the codes as a list, or name one"
                        ),
                    )
                });
        }
        words(value, key)
    }
}

/// The answer of a poll that says "nothing yet".
pub(super) enum Empty {
    /// A code of the catalogue's `codes` module.
    Code(Ident),
    /// A number.
    Number(LitInt),
}

/// Reads `poll: { empty: <code or number> }`.
pub(super) fn parse_poll(value: Value) -> syn::Result<Empty> {
    let mut block = value.into_block("poll")?;
    let empty = block.require("empty", "`poll`")?;
    block.finish("`poll`", "empty")?;
    match empty {
        Value::Int(number) => Ok(Empty::Number(number)),
        other => word(other, "empty").map(Empty::Code),
    }
}
