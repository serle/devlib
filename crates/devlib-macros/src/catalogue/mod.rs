//! `catalogue!`: a family's entries, from a `key: value` block.
//!
//! Per entry it writes the entry's type (an empty enum named as the C function), its
//! `LibraryCall` and `Catalogued` impls, its row in the family's `library_calls!` table, and
//! one method on the bound table and on each of its views. Every method makes the call
//! through the world, so a test can count it, label it, or refuse it.

use proc_macro2::{Span, TokenStream as Tokens};
use quote::{quote, quote_spanned};
use syn::parse::{ParseStream, Parser};
use syn::{Ident, LitStr, Token};

use crate::Errors;
use crate::value::{Block, Value};

mod callbacks;
mod calls;
mod data;
mod fails;
mod lists;
mod method;
mod parse;
mod slots;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_callbacks;
#[cfg(test)]
mod tests_kinds;
#[cfg(test)]
mod tests_slots;
mod views;

use method::method;
use parse::{Answer, Catalogue, Fails, Function, On, parse_catalogue};

/// The names of the bound table's own methods, which no entry may take.
const TAKEN: [&str; 7] = [
    "at",
    "always",
    "only",
    "offered",
    "world",
    "resolve_for",
    "global",
];

/// The paths the expansion names the core and the world contract by.
struct Roots {
    devlib: Tokens,
    private: Tokens,
    wp: Tokens,
}

impl Roots {
    fn new() -> Self {
        Self {
            devlib: quote!(::devlib),
            private: quote!(::devlib::__private),
            wp: quote!(::devlib::__private::worldports),
        }
    }
}

/// The version a `since:` value stands for.
fn since(value: &Value, devlib: &Tokens) -> syn::Result<Tokens> {
    match value {
        Value::Int(n) => Ok(quote_spanned!(n.span()=> #devlib::Version::number(#n))),
        Value::Str(s) => Ok(quote_spanned!(s.span()=> #devlib::Version::release(#s))),
        other => Err(syn::Error::new(
            other.span(),
            "`since` is a number (`12020`) or a release (`\"25.11\"`)",
        )),
    }
}

/// A signature's type as the prototype check reads it: each pointer as `*mut ` or `*const `
/// before what it points at, and a named type by its last word (`abi::ibv_pd` is `ibv_pd`).
/// `Option<F>` is spelled as `F`: C has one type for a function pointer, null or not.
pub(crate) fn spelled(ty: &syn::Type) -> String {
    if let syn::Type::Path(p) = ty
        && let Some(last) = p.path.segments.last()
        && last.ident == "Option"
        && let syn::PathArguments::AngleBracketed(inner) = &last.arguments
        && let Some(syn::GenericArgument::Type(inner)) = inner.args.first()
    {
        return spelled(inner);
    }
    match ty {
        syn::Type::Ptr(p) => {
            let how = match p.mutability {
                syn::PointerMutability::Const(_) => "*const ",
                syn::PointerMutability::Mut(_) => "*mut ",
            };
            format!("{how}{}", spelled(&p.elem))
        }
        syn::Type::Path(p) => p
            .path
            .segments
            .last()
            .map(|s| s.ident.to_string())
            .unwrap_or_default(),
        syn::Type::Tuple(t) if t.elems.is_empty() => "()".to_owned(),
        // Anything else has no C spelling the check knows, and is refused by it by name.
        other => quote!(#other).to_string(),
    }
}

/// One function's row of `PROTOTYPES`: its name, what it returns and what it takes.
fn prototype(f: &Function, devlib: &Tokens) -> Tokens {
    let name = f.name.to_string();
    let returned = f.returned.as_ref().map_or_else(|| "()".to_owned(), spelled);
    let args = f.args.iter().map(|a| spelled(&a.ty));
    let (moves_ownership, undoes) = (f.moves_ownership, f.undoes);
    let documented = !f.docs.is_empty();
    let callbacks = callbacks::recorded(f, devlib);
    let slot = match f.slot.as_ref().map(|slot| &slot.source) {
        // A slot asked of the getter by name is a function of the header's, compared as one.
        None | Some(slots::Source::Getter { .. }) => quote!(::core::option::Option::None),
        Some(slots::Source::Table { table, field, .. }) => {
            let (table, field) = (spelled(table), field.to_string());
            quote!(::core::option::Option::Some((#table, #field)))
        }
    };
    quote! {
        #devlib::abi::Prototype {
            name: #name,
            returned: #returned,
            args: &[#(#args),*],
            moves_ownership: #moves_ownership,
            undoes: #undoes,
            documented: #documented,
            slot: #slot,
            #callbacks
        }
    }
}

/// One code of an entry: its name, and its number from the catalogue's `codes` module.
fn code(name: &Ident, codes: &Tokens, wp: &Tokens) -> Tokens {
    let text = name.to_string();
    if name == "FAILED" {
        return quote_spanned!(name.span()=> (#text, #wp::NO_CODE));
    }
    quote_spanned!(name.span()=> (#text, #codes::#name))
}

/// What the expansion writes for one entry beside its methods: its type and its impls.
fn entry(
    c: &Catalogue,
    f: &Function,
    family: &str,
    codes: &Tokens,
    r: &Roots,
) -> syn::Result<Tokens> {
    let Roots {
        devlib,
        private,
        wp,
    } = r;
    let (name, library, unsafety) = (&f.name, &c.library, &c.unsafety);
    let text = name.to_string();
    let entry = format!("{family}.{text}");
    let doc = format!("`{text}`: the entry `{entry}`.");
    let c_named = text.starts_with(char::is_lowercase) || text.contains('_');
    let expect = c_named
        .then(|| quote!(#[expect(non_camel_case_types, reason = "an entry keeps its C name")]));
    let handle = match &f.on {
        On::None => quote!(()),
        On::Arg(arg) => {
            let ty = f.args.iter().find(|a| a.name == *arg).map(|a| &a.ty);
            quote!(#ty)
        }
    };
    let returned = f
        .returned
        .as_ref()
        .map_or_else(|| quote!(()), |t| quote!(#t));
    let (fails, judged) = match &f.fails {
        Fails::Never => (quote!(#wp::CannotFail), None),
        Fails::Returned { except } if except.is_empty() => (quote!(#devlib::fails::Returned), None),
        Fails::Returned { except } => {
            let news = except.iter().map(|n| quote_spanned!(n.span()=> #codes::#n));
            (
                quote!(#devlib::fails::ReturnedExcept<#name>),
                Some(quote! {
                    impl #devlib::fails::Judged for #name {
                        const NEWS: &'static [::core::num::NonZeroI32] = &[#(#news),*];
                    }
                }),
            )
        }
        Fails::NegatedErrno => (quote!(#wp::NegatedErrno), None),
        Fails::Negative => (quote!(#devlib::fails::Negative), None),
        Fails::NegatedExcept { except } => {
            let news = except.iter().map(|n| quote_spanned!(n.span()=> #codes::#n));
            (
                quote!(#devlib::fails::NegatedErrnoExcept<#name>),
                Some(quote! {
                    impl #devlib::fails::Judged for #name {
                        const NEWS: &'static [::core::num::NonZeroI32] = &[#(#news),*];
                    }
                }),
            )
        }
        Fails::NegatedOrBare => {
            // Each code the row names, by its number: none is the one a bare -1 would read as.
            let told_apart = f
                .codes
                .iter()
                .chain(&f.misuse)
                .filter(|code| *code != "FAILED")
                .map(|code| {
                    quote_spanned! {code.span()=>
                        const _: () = #private::check_bare_code(#text, #codes::#code);
                    }
                });
            (
                quote!(#devlib::fails::NegatedOrBare),
                Some(quote!(#(#told_apart)*)),
            )
        }
        Fails::NullErrno => (quote!(#wp::NullErrno), None),
        Fails::MinusOneErrno => (quote!(#wp::MinusOneErrno), None),
        Fails::Convention(path) => (quote!(#path), None),
        Fails::Word { answer, word } => {
            let how = match answer {
                Answer::MinusOne => quote!(MinusOne),
                Answer::Null => quote!(Null),
                Answer::BelowZero => quote!(BelowZero),
            };
            (
                quote!(#devlib::word::ErrorWord<#word, #devlib::word::#how>),
                None,
            )
        }
        Fails::Unexplained(sentinel) => {
            let value = match sentinel {
                Value::Int(n) => quote!(#n),
                Value::Name(p) if p.is_ident("NULL") => quote!(::core::ptr::null_mut()),
                Value::Name(p) => quote!(#p),
                other => {
                    return Err(syn::Error::new(
                        other.span(),
                        "the sentinel is a number, `NULL`, or a constant's name",
                    ));
                }
            };
            (
                quote!(#devlib::word::Unexplained<#name>),
                Some(quote! {
                    impl #devlib::word::Marked<#returned> for #name {
                        const SENTINEL: #returned = #value;
                    }
                }),
            )
        }
        Fails::Count => (quote!(#devlib::word::Count), None),
    };
    let listed = f.codes.iter().map(|n| code(n, codes, wp));
    let late = f.async_error.iter().map(|n| code(n, codes, wp));
    let (may_wait, moves_ownership) = (f.may_wait, f.moves_ownership);
    let signature = &f.signature;
    let mut columns = quote!(#devlib::Columns::named(#text));
    if let Some(symbol) = &f.c_name {
        columns.extend(quote!(.symbol(#symbol)));
    }
    if let Some(node) = &f.node {
        columns.extend(quote!(.node(#node)));
    }
    if let Some(value) = &f.since {
        let at = since(value, devlib)?;
        columns.extend(quote!(.since(#at)));
    }
    if f.optional {
        columns.extend(quote!(.optional()));
    }
    // How a table comes by the entry: read from its handle, or found once for the process.
    let place = match &f.slot {
        Some(slot) => {
            columns = match &slot.source {
                slots::Source::Table { field, .. } => {
                    let field = field.to_string();
                    quote!(#devlib::Columns::named(#text).symbol(#field).slot())
                }
                slots::Source::Getter { symbol } => {
                    quote!(#devlib::Columns::named(#text).symbol(#symbol).per_device())
                }
            };
            slots::read_for(name, slot, unsafety, r)
        }
        None => slots::process_wide(name, unsafety, r),
    };
    let checked = quote_spanned! {name.span()=>
        const _: () = #private::check_columns(
            <#library as #private::Sealed>::DECL,
            &<#name as #devlib::Catalogued>::COLUMNS,
        );
    };
    // A call is no symbol: it has no pointer and no columns, only its place among the calls.
    let catalogued = f.body.is_none().then(|| {
        quote! {
            // The author's `unsafe`: the signature is the library's.
            #unsafety impl #devlib::Catalogued for #name {
                type Library = #library;
                type Raw = #signature;
                const COLUMNS: #devlib::Columns = #columns;
            }

            #checked

            #place
        }
    });
    Ok(quote! {
        #[doc = #doc]
        #expect
        #[derive(Debug)]
        pub enum #name {}

        impl #wp::Call for #name {
            const ENTRY: &'static str = #entry;
        }

        impl #wp::LibraryCall for #name {
            type Handle = #handle;
            type Returned = #returned;
            type Fails = #fails;
            const CODES: &'static [(&'static str, ::core::num::NonZeroI32)] = &[#(#listed),*];
            const MAY_WAIT: bool = #may_wait;
            const MOVES_OWNERSHIP: bool = #moves_ownership;
        }

        #judged

        impl #name {
            /// The failures of earlier work this call may report, by name: no test asks for
            /// one, since it is the earlier work that fails.
            pub const ASYNC_ERRORS: &'static [(&'static str, ::core::num::NonZeroI32)] =
                &[#(#late),*];
        }

        #catalogued
    })
}

/// How one method starts its call, and how it ends it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    /// `bound.f(..)`.
    Bound,
    /// `bound.at(site).f(..)`.
    Labelled,
    /// `bound.always().f(..)`.
    Always,
    /// `bound.at(site).always().f(..)`.
    LabelledAlways,
}

/// Refuses a name written twice, or one the bound table has itself.
fn check_names(c: &Catalogue, errors: &mut Errors) {
    let names: Vec<&Ident> = c
        .functions
        .iter()
        .chain(&c.slots)
        .map(|f| &f.name)
        .chain(c.globals.iter().map(|d| &d.name))
        .chain(c.thread_locals.iter().map(|d| &d.name))
        .chain(c.calls.iter().map(|f| &f.name))
        .collect();
    for (i, name) in names.iter().enumerate() {
        if TAKEN.iter().any(|t| name == t) {
            errors.push(syn::Error::new(
                name.span(),
                format!("`{name}` is a method of the bound table itself: no entry takes the name"),
            ));
        }
        if names[..i].contains(name) {
            errors.push(syn::Error::new(
                name.span(),
                format!("the entry `{name}` is written twice"),
            ));
        }
    }
    // The library's own word is one of the catalogue's thread-locals.
    for f in c.functions.iter().chain(&c.slots).chain(&c.calls) {
        if let Fails::Word { word, .. } = &f.fails
            && !c.thread_locals.iter().any(|d| d.name == *word)
        {
            errors.push(syn::Error::new(
                word.span(),
                format!("`library: {word}` names no row of `thread_locals:`"),
            ));
        }
    }
}

pub fn expand(input: Tokens) -> syn::Result<Tokens> {
    let (unsafety, body) = (|input: ParseStream<'_>| {
        let unsafety: Token![unsafe] = input.parse().map_err(|e| {
            syn::Error::new(
                e.span(),
                "a catalogue vouches for every signature in it: its first key is `unsafe library: <the library's type>`, under a `// SAFETY:` comment",
            )
        })?;
        Ok((unsafety, Block::parse_entries(input, Span::call_site())?))
    })
    .parse2(input)?;
    let mut errors = Errors::default();
    let catalogue = parse_catalogue(unsafety, body, &mut errors);
    if let Some(c) = &catalogue {
        check_names(c, &mut errors);
        calls::check(c, &mut errors);
        // Against a block already refused, these would only repeat its mistakes.
        if errors.is_empty() {
            callbacks::check(c, &mut errors);
        }
    }
    errors.finish()?;
    let Some(c) = catalogue else {
        unreachable!("refused above");
    };
    let r = Roots::new();
    let Roots {
        devlib,
        private,
        wp,
    } = &r;
    let library = &c.library;
    let family = c
        .family
        .as_ref()
        .map_or_else(|| library.to_string().to_lowercase(), LitStr::value);
    let codes = c
        .codes
        .as_ref()
        .map_or_else(|| quote!(#devlib::errno), |p| quote!(#p));

    let entries = c
        .functions
        .iter()
        .chain(&c.slots)
        .chain(&c.calls)
        .map(|f| entry(&c, f, &family, &codes, &r))
        .collect::<syn::Result<Vec<_>>>()?;
    let globals = c.globals.iter().map(|d| data::global(&c, d, &family, &r));
    let thread_locals = c
        .thread_locals
        .iter()
        .map(|d| data::thread_local(&c, d, &family, &r));

    // One `library_calls!` key per file, in the order the files are first named.
    let mut files: Vec<(&LitStr, Vec<&Ident>)> = vec![(&c.file, Vec::new())];
    let mut own: Vec<&Ident> = Vec::new();
    // A slot's code is the library's, or a provider's the library loaded: filed with the library.
    for f in c.functions.iter().chain(&c.slots).chain(&c.calls) {
        // A call's body is the family's own code, unless it jumps into the library's.
        if f.body.as_ref().is_some_and(|b| !b.runs_library) {
            own.push(&f.name);
            continue;
        }
        let file = f.from.as_ref().unwrap_or(&c.file);
        match files
            .iter_mut()
            .find(|(known, _)| known.value() == file.value())
        {
            Some((_, of)) => of.push(&f.name),
            None => files.push((file, vec![&f.name])),
        }
    }
    let rows = files
        .iter()
        .filter(|(_, of)| !of.is_empty())
        .map(|(file, of)| quote!(#file: [#(#of),*]));
    let own = (!own.is_empty()).then(|| quote!(none: [#(#own),*]));
    let rows = rows.chain(own);
    // The files a datum names are the library's too.
    let mut file_names: Vec<&LitStr> = files.iter().map(|f| f.0).collect();
    for from in c
        .globals
        .iter()
        .chain(&c.thread_locals)
        .filter_map(|d| d.from.as_ref())
    {
        if !file_names.iter().any(|known| known.value() == from.value()) {
            file_names.push(from);
        }
    }
    // What the library exports or holds in a slot: a call is the family's own code, and no
    // library provides it.
    let names: Vec<String> = c
        .functions
        .iter()
        .chain(&c.slots)
        .map(|f| &f.name)
        .chain(c.globals.iter().map(|d| &d.name))
        .chain(c.thread_locals.iter().map(|d| &d.name))
        .map(ToString::to_string)
        .collect();
    // The columns of each, in the same order: a thread-local keeps its own outside `Catalogued`.
    let columns = c
        .functions
        .iter()
        .chain(&c.slots)
        .map(|f| &f.name)
        .chain(c.globals.iter().map(|d| &d.name))
        .map(|name| quote!(<#name as #devlib::Catalogued>::COLUMNS))
        .chain(c.thread_locals.iter().map(|d| {
            let name = &d.name;
            quote!(<#name as #devlib::PerThread>::COLUMNS)
        }));
    let prototypes = c
        .functions
        .iter()
        .chain(&c.slots)
        .map(|f| prototype(f, devlib));
    // Only the call is spanned at the library's name, where a refusal is reported: an item that
    // started there would start on the line of the block's `// SAFETY:` comment, which is the
    // `unsafe` impls', not this constant's.
    let check = quote_spanned! {library.span()=>
        #private::check_catalogue::<#library>(#family, &[#(#file_names),*])
    };
    let checks = quote!(const _: () = #check;);

    let dispatchers = callbacks::dispatchers(&c, devlib);
    let views = views::views(library, &r);
    let inside = calls::inside(&c, &family, &codes, &r);
    let on = |view: View| {
        let target = |name: &Ident| match view {
            View::Bound => quote!(Bound<W, T>),
            View::Labelled => quote!(Labelled<'_, W, T, #name>),
            View::Always => quote!(Always<'_, W, T>),
            View::LabelledAlways => quote!(Always<'_, W, T, #wp::Site<#name>>),
        };
        let methods = c
            .functions
            .iter()
            .chain(&c.slots)
            .map(|f| (&f.name, method(f, view, &family, &codes, &r)))
            .chain(
                c.calls
                    .iter()
                    .map(|f| (&f.name, calls::method(&c, f, view, &family, &r))),
            );
        // One impl holds every method of a view that is one type for all entries; a view
        // typed by its entry takes one impl each.
        match view {
            View::Bound | View::Always => {
                let target = target(library);
                let methods = methods.map(|(_, m)| m);
                quote! {
                    impl<W: #wp::World, T> #target {
                        #(#methods)*
                    }
                }
            }
            View::Labelled | View::LabelledAlways => {
                let each = methods.map(|(name, m)| {
                    let target = target(name);
                    quote! {
                        impl<W: #wp::World, T> #target {
                            #m
                        }
                    }
                });
                quote!(#(#each)*)
            }
        }
    };
    let bound = on(View::Bound);
    let always = on(View::Always);
    let labelled = on(View::Labelled);
    let labelled_always = on(View::LabelledAlways);

    Ok(quote! {
        #(#entries)*
        #(#globals)*
        #(#thread_locals)*

        #wp::library_calls! { #(#rows),* }

        impl #library {
            /// Every entry the library exports or holds in a slot that this catalogue lists, by
            /// name.
            pub const ENTRIES: &'static [&'static str] = &[#(#names),*];

            /// The calls of those entries, as a simulated world answers them: the table it finds
            /// linked into the program, under a name for where linked tables cannot be read
            /// (Miri).
            pub const CALLS: #wp::LibraryCalls = library_calls::TABLE;

            /// How each of those entries is come by, in the same order: the name asked for, and
            /// the node or the version it is asked at; for a slot, the field it is read from.
            pub const CATALOGUE: &'static [#devlib::Columns] = &[#(#columns),*];

            /// Each function's and each slot's signature as its row writes it, for a test to
            /// compare with the prototype, or the field's type, in the library's header.
            pub const PROTOTYPES: &'static [#devlib::abi::Prototype] = &[#(#prototypes),*];

            /// The owners whose callbacks the library runs or whose leases a row starts: each
            /// one's handles, how its completions are delivered, what the library does with
            /// leases still out when it ends, and the rows legal inside one of its callbacks.
            pub const DISPATCHERS: &'static [#devlib::abi::Dispatcher] = #dispatchers;
        }

        #checks
        #views
        #inside
        #bound
        #always
        #labelled
        #labelled_always
    })
}
