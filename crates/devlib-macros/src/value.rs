//! The `key: value` grammar of `library!` and `catalogue!`: a value is a string, a number, a
//! boolean, a name, a type (a function's signature, a pointer), a field of an argument
//! (`entry.cb_fn`), a `{ key: value, .. }` block or a `[value, ..]` list. A key may carry `///` lines. Each error is spanned at the token it
//! concerns.

use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Attribute, Ident, LitBool, LitInt, LitStr, Path, Token, Type, braced, bracketed, token};

/// One value.
pub enum Value {
    Str(LitStr),
    Int(LitInt),
    Bool(LitBool),
    /// A bare name (`minimum`, `out_int`) or a path to one.
    Name(Path),
    /// A type that is no name: a function's signature, or a pointer.
    Type(Box<Type>),
    Block(Block),
    List(Span, Vec<Value>),
    /// A field of a structure argument (`entry.cb_fn`): the argument, then the field.
    Field(Ident, Ident),
}

/// The entries of a `{ .. }` block, or of the macro's own body, in the order written.
pub struct Block {
    pub span: Span,
    entries: Vec<(Ident, Value)>,
    /// The `///` lines written before a key, by key.
    docs: Vec<(Ident, Vec<Attribute>)>,
}

struct Entry(Vec<Attribute>, Ident, Value);

impl Parse for Entry {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let docs = input.call(Attribute::parse_outer)?;
        if let Some(other) = docs.iter().find(|a| !a.path().is_ident("doc")) {
            return Err(syn::Error::new_spanned(
                other,
                "only `///` lines go before a key",
            ));
        }
        let key = input.call(Ident::parse_any)?;
        input.parse::<Token![:]>()?;
        Ok(Self(docs, key, input.parse()?))
    }
}

impl Parse for Value {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(token::Brace) {
            let content;
            let brace = braced!(content in input);
            return Block::parse_entries(&content, brace.span.join()).map(Self::Block);
        }
        if input.peek(token::Bracket) {
            let content;
            let bracket = bracketed!(content in input);
            let items = Punctuated::<Self, Token![,]>::parse_terminated(&content)?;
            return Ok(Self::List(bracket.span.join(), items.into_iter().collect()));
        }
        if input.peek(LitStr) {
            return input.parse().map(Self::Str);
        }
        if input.peek(LitInt) || (input.peek(Token![-]) && input.peek2(LitInt)) {
            return input.parse().map(Self::Int);
        }
        let typed = input.peek(Token![unsafe])
            || input.peek(Token![extern])
            || input.peek(Token![fn])
            || input.peek(Token![*])
            || input.peek(Token![&]);
        if typed {
            return input.parse().map(Self::Type);
        }
        if input.peek(LitBool) {
            return input.parse().map(Self::Bool);
        }
        if input.peek(Ident) && input.peek2(Token![.]) {
            let of: Ident = input.parse()?;
            input.parse::<Token![.]>()?;
            return Ok(Self::Field(of, input.call(Ident::parse_any)?));
        }
        input.call(Path::parse_mod_style).map(Self::Name).map_err(|e| {
            syn::Error::new(
                e.span(),
                "a value is a string, a number, `true` or `false`, a name, a `{ key: value }` block or a `[..]` list",
            )
        })
    }
}

impl Value {
    pub fn span(&self) -> Span {
        match self {
            Self::Str(v) => v.span(),
            Self::Int(v) => v.span(),
            Self::Bool(v) => v.span(),
            Self::Name(v) => v.span(),
            Self::Type(v) => v.span(),
            Self::Block(v) => v.span,
            Self::List(span, _) => *span,
            Self::Field(of, _) => of.span(),
        }
    }

    fn refused(&self, key: &str, wanted: &str) -> syn::Error {
        syn::Error::new(self.span(), format!("`{key}` is {wanted}"))
    }

    pub fn into_str(self, key: &str) -> syn::Result<LitStr> {
        match self {
            Self::Str(v) => Ok(v),
            other => Err(other.refused(key, "a string")),
        }
    }

    pub fn into_bool(self, key: &str) -> syn::Result<bool> {
        match self {
            Self::Bool(v) => Ok(v.value),
            other => Err(other.refused(key, "`true` or `false`")),
        }
    }

    pub fn into_int(self, key: &str) -> syn::Result<LitInt> {
        match self {
            Self::Int(v) => Ok(v),
            other => Err(other.refused(key, "a number")),
        }
    }

    pub fn into_name(self, key: &str) -> syn::Result<Path> {
        match self {
            Self::Name(v) => Ok(v),
            other => Err(other.refused(key, "a name")),
        }
    }

    pub fn into_block(self, key: &str) -> syn::Result<Block> {
        match self {
            Self::Block(v) => Ok(v),
            other => Err(other.refused(key, "a `{ key: value }` block")),
        }
    }

    pub fn into_type(self, key: &str) -> syn::Result<Type> {
        match self {
            Self::Type(v) => Ok(*v),
            Self::Name(v) => Ok(Type::Path(syn::TypePath {
                attrs: Vec::new(),
                qself: None,
                path: v,
            })),
            other => Err(other.refused(key, "a type")),
        }
    }

    pub fn into_list(self, key: &str) -> syn::Result<Vec<Self>> {
        match self {
            Self::List(_, v) => Ok(v),
            other => Err(other.refused(key, "a `[..]` list")),
        }
    }

    /// The one-word name `word`, as `on: none` is.
    pub fn is_word(&self, word: &str) -> bool {
        matches!(self, Self::Name(p) if p.is_ident(word))
    }
}

impl Block {
    /// Parses `key: value, ..` to the end of `input`, refusing a key written twice.
    pub fn parse_entries(input: ParseStream<'_>, span: Span) -> syn::Result<Self> {
        let parsed = Punctuated::<Entry, Token![,]>::parse_terminated(input)?;
        let mut entries: Vec<(Ident, Value)> = Vec::new();
        let mut docs = Vec::new();
        for Entry(lines, key, value) in parsed {
            if entries.iter().any(|(k, _)| *k == key) {
                return Err(syn::Error::new(
                    key.span(),
                    format!("the key `{key}` is written twice"),
                ));
            }
            if !lines.is_empty() {
                docs.push((key.clone(), lines));
            }
            entries.push((key, value));
        }
        Ok(Self {
            span,
            entries,
            docs,
        })
    }

    /// Every entry in the order written, each with its `///` lines: for a block whose keys
    /// are the author's own names.
    pub fn into_entries(self) -> Vec<(Ident, Vec<Attribute>, Value)> {
        let mut docs = self.docs;
        self.entries
            .into_iter()
            .map(|(key, value)| {
                let lines = docs
                    .iter()
                    .position(|(k, _)| *k == key)
                    .map(|at| docs.swap_remove(at).1)
                    .unwrap_or_default();
                (key, lines, value)
            })
            .collect()
    }

    /// Takes the value of `key`, if the block has one.
    pub fn take(&mut self, key: &str) -> Option<Value> {
        let at = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(at).1)
    }

    /// Whether the block has `key`.
    pub fn has(&self, key: &str) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }

    /// Takes the value of `key`, which `what` must have.
    pub fn require(&mut self, key: &str, what: &str) -> syn::Result<Value> {
        self.take(key)
            .ok_or_else(|| syn::Error::new(self.span, format!("{what} is missing the key `{key}`")))
    }

    /// Refuses whatever key is left, naming the keys `what` takes.
    pub fn finish(self, what: &str, keys: &str) -> syn::Result<()> {
        if let Some((key, _)) = self.docs.first() {
            return Err(syn::Error::new(
                key.span(),
                format!("`///` lines go before a row, not before the key `{key}` of {what}"),
            ));
        }
        match self.entries.first() {
            None => Ok(()),
            Some((key, _)) => Err(syn::Error::new(
                key.span(),
                format!("unknown key `{key}` in {what}; its keys are {keys}"),
            )),
        }
    }
}
