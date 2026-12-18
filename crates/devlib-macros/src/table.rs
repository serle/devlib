//! The `#[devlib::table]` attribute: its keys, and the expansion of a table whose entries are
//! written with their types. A table over a catalogue (`name: _`) is `table_catalogued`'s.

use proc_macro2::{Span, TokenStream as Tokens, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Attribute, Data, DeriveInput, Expr, Fields, Ident, LitStr, Path, Token, Type};

use crate::{Errors, table_catalogued};

/// The attribute's keys, for the messages.
const KEYS: &str = "library, requires, per_handle";

/// The derives the expansion writes itself.
const DERIVED: [&str; 2] = ["Clone", "Copy"];

/// One row: `"capability" = version`.
pub(crate) struct Row {
    pub capability: LitStr,
    pub required: Expr,
}

/// The attribute's arguments: `library = devlib_cuda::Cuda, requires("cap" = Version::…, …)`,
/// then `per_handle(handle = *mut abi::ibv_context)`.
#[derive(Default)]
pub(crate) struct Args {
    pub library: Option<Path>,
    pub rows: Vec<Row>,
    /// `per_handle(handle = <type>)`: the key, and the handle's type as C passes it.
    pub per_handle: Option<(Ident, Type)>,
}

/// Skips the tokens of one unknown key's value, up to the next top-level comma.
fn skip_value(input: ParseStream<'_>) -> syn::Result<()> {
    input.step(|cursor| {
        let mut rest = *cursor;
        while let Some((tt, next)) = rest.token_tree() {
            if matches!(&tt, TokenTree::Punct(p) if p.as_char() == ',') {
                return Ok(((), rest));
            }
            rest = next;
        }
        Ok(((), rest))
    })
}

fn parse_row(input: ParseStream<'_>) -> syn::Result<Row> {
    let capability: LitStr = input.parse()?;
    input.parse::<Token![=]>()?;
    let required: Expr = input.parse()?;
    Ok(Row {
        capability,
        required,
    })
}

fn parse_args(input: ParseStream<'_>, errors: &mut Errors) -> syn::Result<Args> {
    let mut args = Args::default();
    let mut requires_seen = false;
    while !input.is_empty() {
        let key: Ident = input.parse()?;
        let repeated = |errors: &mut Errors| {
            errors.push(syn::Error::new(
                key.span(),
                format!("key `{key}` is given twice; each key is given once"),
            ));
        };
        match key.to_string().as_str() {
            "library" => {
                input.parse::<Token![=]>()?;
                let path: Path = input.parse()?;
                if args.library.is_some() {
                    repeated(errors);
                } else {
                    args.library = Some(path);
                }
            }
            "requires" => {
                let content;
                syn::parenthesized!(content in input);
                let rows =
                    Punctuated::<Row, Token![,]>::parse_terminated_with(&content, parse_row)?;
                if requires_seen {
                    repeated(errors);
                } else {
                    requires_seen = true;
                    for row in rows {
                        let name = row.capability.value();
                        if args.rows.iter().any(|r| r.capability.value() == name) {
                            errors.push(syn::Error::new(
                                row.capability.span(),
                                format!("capability `{name}` is named twice in one table"),
                            ));
                        } else {
                            args.rows.push(row);
                        }
                    }
                }
            }
            "per_handle" => {
                let content;
                syn::parenthesized!(content in input);
                let word: Ident = content.parse()?;
                if word != "handle" {
                    return Err(syn::Error::new(
                        word.span(),
                        "`per_handle` names the handle's type: `per_handle(handle = *mut abi::ibv_context)`",
                    ));
                }
                content.parse::<Token![=]>()?;
                let handle: Type = content.parse()?;
                if args.per_handle.is_some() {
                    repeated(errors);
                } else {
                    args.per_handle = Some((key.clone(), handle));
                }
            }
            other => {
                errors.push(syn::Error::new(
                    key.span(),
                    format!("unknown key `{other}`; expected one of {KEYS}"),
                ));
                skip_value(input)?;
            }
        }
        if input.is_empty() {
            break;
        }
        input.parse::<Token![,]>()?;
    }
    Ok(args)
}

/// An entry's keys, `#[devlib(node = "…")]` and `#[devlib(since = …)]`, removed from the field
/// they sit on.
fn take_keys(field: &mut syn::Field, errors: &mut Errors) -> (Option<LitStr>, Option<Expr>) {
    let mut node: Option<LitStr> = None;
    let mut since: Option<Expr> = None;
    let mut kept = Vec::new();
    for attr in field.attrs.drain(..) {
        if !attr.path().is_ident("devlib") {
            kept.push(attr);
            continue;
        }
        let parsed = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("node") {
                let value = meta.value()?.parse::<LitStr>()?;
                if node.is_some() {
                    return Err(meta.error("an entry names its node once"));
                }
                node = Some(value);
                Ok(())
            } else if meta.path.is_ident("since") {
                let value = meta.value()?.parse::<Expr>()?;
                if since.is_some() {
                    return Err(meta.error("an entry says the version it appeared in once"));
                }
                since = Some(value);
                Ok(())
            } else {
                Err(meta.error("unknown entry key; expected `node` or `since`"))
            }
        });
        if let Err(e) = parsed {
            errors.push(e);
        }
    }
    field.attrs = kept;
    (node, since)
}

/// Refuses a caller's derive of what the expansion derives itself, at the derive's path.
fn check_derives(attrs: &[Attribute], errors: &mut Errors) {
    for attr in attrs.iter().filter(|a| a.path().is_ident("derive")) {
        let paths = attr.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated);
        let Ok(paths) = paths else { continue };
        for path in paths {
            let derived = path
                .segments
                .last()
                .is_some_and(|s| DERIVED.iter().any(|d| s.ident == d));
            if derived {
                errors.push(syn::Error::new_spanned(
                    &path,
                    "#[devlib::table] derives Clone and Copy itself: remove this derive",
                ));
            }
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one quote! of the expansion, read top to bottom"
)]
pub(crate) fn expand(args: Tokens, item: Tokens) -> syn::Result<Tokens> {
    let mut errors = Errors::default();
    let args = (|input: ParseStream<'_>| parse_args(input, &mut errors)).parse2(args)?;
    let mut input: DeriveInput = syn::parse2(item)?;
    if args.library.is_none() {
        errors.push(syn::Error::new(
            Span::call_site(),
            format!(
                "missing key `library`: #[devlib::table(library = devlib_cuda::Cuda, requires(…))]; the keys are {KEYS}"
            ),
        ));
    }
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        errors.push(syn::Error::new_spanned(
            &input.generics,
            "a table takes no generic parameters: its entries are one library's C symbols",
        ));
    }
    check_derives(&input.attrs, &mut errors);
    let fields = match &mut input.data {
        Data::Struct(data) => match &mut data.fields {
            Fields::Named(fields) => Some(fields),
            Fields::Unnamed(_) | Fields::Unit => {
                errors.push(syn::Error::new_spanned(
                    &input.ident,
                    "#[devlib::table] goes on a struct with named entries, each named as its C symbol",
                ));
                None
            }
        },
        Data::Enum(_) | Data::Union(_) => {
            errors.push(syn::Error::new_spanned(
                &input.ident,
                "#[devlib::table] goes on a struct of entries",
            ));
            None
        }
    };

    let mut names = Vec::new();
    let mut types = Vec::new();
    let mut nodes = Vec::new();
    let mut sinces = Vec::new();
    if let Some(fields) = fields {
        for field in &mut fields.named {
            let (node, since) = take_keys(field, &mut errors);
            if let Some(name) = field.ident.clone() {
                names.push(name);
                types.push(field.ty.clone());
                nodes.push(node);
                sinces.push(since);
            }
        }
    }
    // A table over a catalogue: every field written `name: _` or `name: Option<_>`.
    let inferred: Vec<Option<table_catalogued::Field>> =
        types.iter().map(table_catalogued::field).collect();
    if inferred.iter().any(Option::is_some) {
        let mut kinds = Vec::new();
        for (((kind, name), node), since) in inferred.iter().zip(&names).zip(&nodes).zip(&sinces) {
            match kind {
                Some(kind) => kinds.push(*kind),
                None => errors.push(syn::Error::new(
                    name.span(),
                    format!("`{name}` is given a type in a table over a catalogue: write `{name}: _`, or `{name}: Option<_>`"),
                )),
            }
            if node.is_some() || since.is_some() {
                errors.push(syn::Error::new(
                    name.span(),
                    format!("`{name}: _` takes its node and its version from the catalogue: remove the `#[devlib(..)]`"),
                ));
            }
        }
        return table_catalogued::expand(&args, &input, &names, &kinds, errors);
    }
    if let Some((key, _)) = &args.per_handle {
        errors.push(syn::Error::new(
            key.span(),
            "`per_handle` is for a table over a catalogue, whose entries are written `name: _`: a slot's type is its catalogue's",
        ));
    }
    errors.finish()?;
    let (Some(lib), Data::Struct(data)) = (&args.library, &input.data) else {
        unreachable!("refused above");
    };
    let fields = &data.fields;

    let non_snake = names
        .iter()
        .any(|n| n.to_string().chars().any(char::is_uppercase));
    let expect = non_snake.then(|| quote!(#[expect(non_snake_case, reason = "C entry names")]));

    let name = &input.ident;
    let vis = &input.vis;
    let attrs = &input.attrs;
    let decl = quote!(::devlib::__private::decl::<#name>());
    let count = args.rows.len();
    let entries = names.len();
    let caps: Vec<_> = args.rows.iter().map(|r| &r.capability).collect();
    let required: Vec<_> = args.rows.iter().map(|r| &r.required).collect();

    // The table names its library once: a type that is not one is refused here, at the value.
    let table_impl = quote_spanned! {lib.span()=>
        #[doc(hidden)]
        impl ::devlib::__private::Table for #name {
            type Library = #lib;
        }
    };
    let table_check = quote_spanned! {lib.span()=>
        const _: () = ::devlib::__private::check_table(#decl);
    };
    let getter_check = quote_spanned! {lib.span()=>
        const _: () = ::devlib::__private::check_getter_version(
            #decl, #name::__DEVLIB_AT, #count,
        );
    };
    let row_checks = required.iter().map(|r| {
        quote_spanned! {r.span()=>
            const _: () = ::devlib::__private::check_row(#decl, #r);
        }
    });
    let entry_checks = names.iter().zip(&nodes).map(|(n, node)| {
        let node = node.iter();
        quote_spanned! {n.span()=>
            const _: () = ::devlib::__private::check_entry(#decl, &[#(#node),*], #name::__DEVLIB_AT);
        }
    });
    let since_values: Vec<_> = sinces
        .iter()
        .map(|since| match since {
            Some(v) => quote_spanned!(v.span()=> ::core::option::Option::Some(#v)),
            None => quote!(::core::option::Option::None),
        })
        .collect();
    let since_checks = names
        .iter()
        .zip(&sinces)
        .zip(&since_values)
        .map(|((n, since), value)| {
            // at the key's value where there is one, at the entry where one is missing
            let span = since.as_ref().map_or_else(|| n.span(), Spanned::span);
            quote_spanned! {span=>
                const _: () = ::devlib::__private::check_since(
                    #decl, #value, #name::__DEVLIB_AT,
                );
            }
        });
    let entry_list = names.iter().zip(&nodes).map(|(n, node)| {
        let node = node.iter();
        quote!((::core::stringify!(#n), &[#(#node),*]))
    });
    let addrs: Vec<_> = (0..entries)
        .map(|i| format_ident!("__devlib_{}", i))
        .collect();
    let entry_values = names.iter().zip(&types).zip(&addrs).map(|((n, ty), addr)| {
        // the trait path at the entry's type, so a type that is not an entry is refused there
        let from_addr = quote_spanned!(ty.span()=> <#ty as ::devlib::__private::Entry>::from_addr);
        // SAFETY (of each block the expansion writes): the world's loader answered `addr`, non-null,
        // for this entry's name under the library's resolution, so it is that name's real
        // definition, at its declared type and ABI, and live (`Loader`'s `# Safety`); the
        // consumer wrote the vendor's signature, which its every call asserts again in `unsafe`.
        quote!(#n: unsafe { #from_addr(#addr) },)
    });

    let entry_point = quote! {
            /// The table, resolved once per world against the library's one binding in `w`.
            ///
            /// All or none; every later call in that world returns the same table, or the same
            /// refusal. On `Host` the world is the process. It never waits: while another thread
            /// of `w` resolves this table, the answer is `NotYet`.
            ///
            /// # Errors
            ///
            /// The binding's refusal, or `NotOffered` naming the first missing entry; `NotYet`
            /// while another thread resolves this table.
            #vis fn resolve(
                w: &impl ::devlib::__private::World,
            ) -> ::core::result::Result<&'static Self, ::devlib::LoadError> {
                let kept = ::devlib::__private::World::cached(w, &Self::__DEVLIB_TABLE, || {
                    ::devlib::__private::issued(w, || {
                        Self::__devlib_resolve(w)
                    })
                });
                ::devlib::__private::checked(w, kept, ::core::stringify!(#name))
            }

            /// The table as [`resolve`](Self::resolve) gives it, waiting until `deadline` on
            /// `w`'s clock while another thread of `w` resolves this table.
            ///
            /// # Errors
            ///
            /// As [`resolve`](Self::resolve); `NotYet` once `deadline` passes.
            #vis fn resolve_by(
                w: &impl ::devlib::__private::World,
                deadline: ::devlib::__private::Timestamp,
            ) -> ::core::result::Result<&'static Self, ::devlib::LoadError> {
                let kept = ::devlib::__private::World::cached_by(
                    w,
                    &Self::__DEVLIB_TABLE,
                    deadline,
                    || {
                        ::devlib::__private::issued(w, || {
                            Self::__devlib_resolve(w)
                        })
                    },
                );
                ::devlib::__private::checked(w, kept, ::core::stringify!(#name))
            }
    };

    // The cell of a table resolved once per world.
    let table_cell = quote! {
        #[doc(hidden)]
        const __DEVLIB_TABLE: &'static ::devlib::__private::WorldCell<
            ::devlib::__private::Issued<#name>,
        > = {
            static TABLE: ::devlib::__private::WorldCell<::devlib::__private::Issued<#name>> =
                ::devlib::__private::WorldCell::new();
            &TABLE
        };
    };

    Ok(quote! {
        #(#attrs)*
        #expect
        #vis struct #name #fields

        // Written out rather than derived, so the expansion is devlib's own text, not std's
        // derive of the day.
        impl ::core::clone::Clone for #name {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl ::core::marker::Copy for #name {}

        #table_impl

        impl #name {
            #[doc(hidden)]
            const __DEVLIB_ROWS: &'static [::devlib::Requirement] = {
                #[used]
                #[unsafe(link_section = "devlib_rows")]
                static ROWS: [::devlib::Requirement; #count] = [#(
                    ::devlib::Requirement {
                        library: ::devlib::__private::library_name::<#name>(),
                        capability: #caps,
                        consumer: ::core::env!("CARGO_PKG_NAME"),
                        required: #required,
                    },
                )*];
                &ROWS
            };

            #table_cell

            #[doc(hidden)]
            const __DEVLIB_AT: ::core::option::Option<::devlib::Version> =
                ::devlib::__private::table_version(#decl, &[#(#required),*]);

            #entry_point

            #[doc(hidden)]
            fn __devlib_resolve(
                w: &impl ::devlib::__private::World,
            ) -> ::core::result::Result<Self, ::devlib::LoadError> {
                static RESOLVED: ::devlib::__private::WorldCell<
                    ::core::sync::atomic::AtomicBool,
                > = ::devlib::__private::WorldCell::new();
                #[used]
                #[unsafe(link_section = "devlib_tables")]
                static RECORD: ::devlib::__private::TableRecord = ::devlib::__private::TableRecord {
                    library: ::devlib::__private::library_name::<#name>(),
                    consumer: ::core::env!("CARGO_PKG_NAME"),
                    resolved: &RESOLVED,
                };
                let [#(#addrs),*] = ::devlib::__private::resolve::<Self, _, #entries>(
                    w,
                    Self::__DEVLIB_ROWS,
                    &[#(#since_values),*],
                    &[#(#entry_list),*],
                    &RESOLVED,
                )?;
                ::core::result::Result::Ok(Self { #(#entry_values)* })
            }
        }

        #table_check
        #getter_check
        #(#row_checks)*
        #(#entry_checks)*
        #(#since_checks)*
    })
}
