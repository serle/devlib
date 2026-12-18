//! The rows of `globals:` and `thread_locals:`: entries that are data of the library, not
//! functions. A global is held in a table and read through `devlib::Global`; a thread-local is
//! resolved on the thread that reads it, by its type's own `resolve`.

use proc_macro2::TokenStream as Tokens;
use quote::{quote, quote_spanned};
use syn::{Attribute, Ident, LitStr, Type};

use super::Roots;
use super::parse::Catalogue;
use crate::Errors;
use crate::value::Block;

/// The keys of a row of data.
const KEYS: &str = "type, node, c_name, from, sources";

/// One global or thread-local.
pub(super) struct Datum {
    pub name: Ident,
    pub docs: Vec<Attribute>,
    /// The symbol's type; for an array, its element's.
    pub ty: Type,
    pub node: Option<LitStr>,
    pub c_name: Option<LitStr>,
    pub from: Option<LitStr>,
}

/// Reads the rows of one section; every mistake is kept in `errors`.
pub(super) fn parse_data(block: Block, errors: &mut Errors) -> Vec<Datum> {
    block
        .into_entries()
        .into_iter()
        .filter_map(|(name, docs, value)| {
            let what = format!("the row `{name}`");
            let mut b = errors.keep(value.into_block(&name.to_string()))?;
            let ty = errors.keep(b.require("type", &what).and_then(|v| v.into_type("type")));
            let node = errors
                .keep(
                    b.take("node")
                        .filter(|v| !v.is_word("unversioned"))
                        .map(|v| v.into_str("node"))
                        .transpose(),
                )
                .flatten();
            let mut text = |key: &str| {
                errors
                    .keep(b.take(key).map(|v| v.into_str(key)).transpose())
                    .flatten()
            };
            let c_name = text("c_name");
            let from = text("from");
            errors.keep(
                b.take("sources")
                    .map(|v| v.into_list("sources"))
                    .transpose(),
            );
            errors.keep(b.finish(&what, KEYS));
            Some(Datum {
                name,
                docs,
                ty: ty?,
                node,
                c_name,
                from,
            })
        })
        .collect()
}

/// The entry's type, an empty enum named as the C symbol, and its columns.
fn declared(d: &Datum, family: &str, kind: &str, r: &Roots) -> (Tokens, Tokens) {
    let devlib = &r.devlib;
    let name = &d.name;
    let text = name.to_string();
    let lead = format!("`{text}`: the {kind} `{family}.{text}`.");
    let c_named = text.starts_with(char::is_lowercase) || text.contains('_');
    let expect = c_named
        .then(|| quote!(#[expect(non_camel_case_types, reason = "an entry keeps its C name")]));
    let docs = &d.docs;
    let gap = (!docs.is_empty()).then(|| quote!(#[doc = ""]));
    let mut columns = quote!(#devlib::Columns::named(#text));
    if let Some(symbol) = &d.c_name {
        columns.extend(quote!(.symbol(#symbol)));
    }
    if let Some(node) = &d.node {
        columns.extend(quote!(.node(#node)));
    }
    let item = quote! {
        #[doc = #lead]
        #gap
        #(#docs)*
        #expect
        #[derive(Debug)]
        pub enum #name {}
    };
    (item, columns)
}

/// What the expansion writes for a global: its type, and its place in a table.
pub(super) fn global(c: &Catalogue, d: &Datum, family: &str, r: &Roots) -> Tokens {
    let Roots {
        devlib, private, ..
    } = r;
    let (name, library, unsafety, ty) = (&d.name, &c.library, &c.unsafety, &d.ty);
    let (item, columns) = declared(d, family, "global", r);
    let place = super::slots::process_wide(name, unsafety, r);
    let checked = quote_spanned! {name.span()=>
        const _: () = #private::check_columns(
            <#library as #private::Sealed>::DECL,
            &<#name as #devlib::Catalogued>::COLUMNS,
        );
    };
    quote! {
        #item

        // The author's `unsafe`: the symbol's type is the library's.
        #unsafety impl #devlib::Catalogued for #name {
            type Library = #library;
            type Raw = #devlib::Global<#ty>;
            const COLUMNS: #devlib::Columns = #columns;
        }

        impl #devlib::GlobalEntry for #name {
            type Item = #ty;
        }

        #place

        #checked
    }
}

/// What the expansion writes for a thread-local: its type, and its `resolve`.
pub(super) fn thread_local(c: &Catalogue, d: &Datum, family: &str, r: &Roots) -> Tokens {
    let Roots {
        devlib,
        private,
        wp,
    } = r;
    let (name, library, unsafety, ty) = (&d.name, &c.library, &c.unsafety, &d.ty);
    let (item, columns) = declared(d, family, "thread-local", r);
    let checked = quote_spanned! {name.span()=>
        const _: () = #private::check_thread_local::<#name>();
    };
    quote! {
        #item

        // The author's `unsafe`: the word's type is the library's.
        #unsafety impl #devlib::PerThread for #name {
            type Library = #library;
            type Item = #ty;
            const COLUMNS: #devlib::Columns = #columns;
        }

        impl #name {
            /// The calling thread's word: one lookup through `w`'s loader, then each read is
            /// one load. The handle cannot leave the thread; another thread resolves its own.
            ///
            /// # Errors
            ///
            /// The library's refusal, or `NotOffered` naming the symbol where the library
            /// lacks it.
            pub fn resolve<W: #wp::World>(
                w: &W,
            ) -> ::core::result::Result<#devlib::ThreadLocal<'_, #ty>, #devlib::LoadError> {
                #devlib::ThreadLocal::__resolve::<Self, W>(w)
            }
        }

        #checked
    }
}
